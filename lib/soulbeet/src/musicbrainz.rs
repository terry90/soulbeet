use musicbrainz_rs::{
    entity::{
        artist::{Artist, ArtistType},
        artist_credit::ArtistCredit,
        recording::Recording,
        release::{Media, Release, ReleaseStatus, Track as MediaTrack},
        release_group::{ReleaseGroup, ReleaseGroupPrimaryType, ReleaseGroupSecondaryType},
        search::SearchResult as SearchPage,
        BrowseResult,
    },
    ApiRequest, Browse, BrowseQuery, Fetch, MusicBrainzClient, Search,
};
use serde::{Deserialize, Serialize};
use shared::catalog_key::CatalogKey;
use shared::catalog_search::CatalogSection;
use shared::failure::{cut_chars, Service, RAW_MAX_CHARS};
use shared::metadata::{
    Album, AlbumEdition, AlbumWithTracks, ArtistCatalog, ArtistSummary, CatalogAlbum,
    CatalogAlbumDetail, CatalogArtist, CatalogProvider, CatalogTrack, Discography, SearchResult,
    Track, UnifiedCatalogSearch,
};
use shared::recommendation::{fold_name, without_marks};
use shared::search_norm::{
    base_song_title_key, canonical_album_key, canonical_artist_key, canonical_title_key,
    classify_track_variant, fold_search_text, is_compilation_album_title, is_karaoke_album_title,
    is_karaoke_or_tribute_artist, is_live_album_title, query_targets_artist, QueryVariantIntent,
    TrackVariantKind,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    future::Future,
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::time::sleep;
use tracing::{info, warn};

use crate::knowledge::{self, search_cache_fragment, TTL_MUSICBRAINZ_SEARCH};
use crate::traits::KnowledgeCache;
use crate::MetadataError;

mod reader;

/// Timeout for individual MusicBrainz requests (15 seconds)
const REQUEST_TIMEOUT_SECS: u64 = 15;

/// Maximum retries for transient errors
const MAX_RETRIES: u32 = 3;

/// Base delay for exponential backoff (milliseconds)
const BASE_DELAY_MS: u64 = 500;

/// Maximum backoff delay cap (milliseconds)
const MAX_BACKOFF_MS: u64 = 5000;

/// Upper bound on search query lengths sent to MusicBrainz.
const MAX_QUERY_CHARS: usize = 256;

fn truncate_chars(s: &str, max_chars: usize) -> &str {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn bound_query(query: &str) -> &str {
    truncate_chars(query.trim(), MAX_QUERY_CHARS).trim()
}

/// A MusicBrainz client for `host` (host[:port], no scheme), else for
/// musicbrainz.org. Each request it sends, a 503 sent again included, waits
/// on `http::mb_limiter` and gets REQUEST_TIMEOUT_SECS to be answered.
fn new_client(host: Option<&str>) -> MusicBrainzClient {
    let version = env!("CARGO_PKG_VERSION");
    let reqwest_client = reqwest::Client::builder()
        .user_agent(format!(
            "Soulbeet/{version} ( https://github.com/terry90/soulbeet )"
        ))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(REQUEST_TIMEOUT_SECS))
        // As MusicBrainzClient::new sets it (hyperium/hyper#2136).
        .pool_max_idle_per_host(0)
        .build()
        .expect("a client with a user agent and timeouts builds");
    let mut client = MusicBrainzClient::new_with_reqwest_client(reqwest_client);
    client.rate_limit = Some(crate::http::mb_limiter());
    if let Some(host) = host {
        client.musicbrainz_domain = host.to_string();
    }
    client
}

// This ensures the client is initialized only once with a proper user agent.
fn musicbrainz_client() -> &'static MusicBrainzClient {
    static CLIENT: OnceLock<MusicBrainzClient> = OnceLock::new();
    CLIENT.get_or_init(|| {
        // MUSICBRAINZ_HOST points the client at a MusicBrainz mirror
        // (host[:port], no scheme). Mirrors the `musicbrainz.host` option
        // beets exposes for the same purpose.
        let host = std::env::var("MUSICBRAINZ_HOST").ok();
        new_client(host.as_deref().map(str::trim).filter(|h| !h.is_empty()))
    })
}

/// The artist credits as one comma-separated text; None when MusicBrainz
/// sent no artist credit.
fn format_artist_credit(credits: &Option<Vec<ArtistCredit>>) -> Option<String> {
    credits.as_ref().map(|credits| {
        credits
            .iter()
            .map(|credit| credit.name.clone())
            .collect::<Vec<String>>()
            .join(", ")
    })
}

/// What the web UI shows as the artist of a track or album MusicBrainz
/// sent no artist credit for.
const NO_CREDIT: &str = "Unknown Artist";

/// `format_artist_credit` for the web UI's tracks and albums, NO_CREDIT for
/// none.
fn credited_artist(credits: &Option<Vec<ArtistCredit>>) -> String {
    format_artist_credit(credits).unwrap_or_else(|| NO_CREDIT.to_string())
}

/// Primary artist MBID from an artist credit list, if present and non-empty.
fn primary_artist_mbid(credits: &Option<Vec<ArtistCredit>>) -> Option<String> {
    credits
        .as_ref()
        .and_then(|c| c.first())
        .map(|ac| ac.artist.id.trim().to_string())
        .filter(|id| !id.is_empty())
}

/// Formats a duration from milliseconds to a MM:SS string.
fn format_duration(duration_ms: &Option<u32>) -> Option<String> {
    duration_ms.map(|ms| {
        let total_seconds = ms / 1000;
        let minutes = total_seconds / 60;
        let seconds = total_seconds % 60;
        format!("{minutes:02}:{seconds:02}")
    })
}

/// What MusicBrainz answered is cut to RAW_MAX_CHARS where it enters `raw`,
/// as a cause's text is: the error's text holds it, and serde's text quotes
/// the value it could not read in full.
impl From<musicbrainz_rs::Error> for MetadataError {
    fn from(e: musicbrainz_rs::Error) -> Self {
        use musicbrainz_rs::Error;
        let service = Service::Musicbrainz;
        let cut = |raw: String| cut_chars(raw, RAW_MAX_CHARS);
        match e {
            Error::NotFound(_) => MetadataError::NotFound {
                service,
                status: None,
                raw: cut(e.to_string()),
            },
            // MusicBrainz's own `{error, help}` body, other than "Not Found"
            // (musicbrainz_rs `src/entity/api.rs:8-24`).
            Error::MusicbrainzError(query, body) => MetadataError::Rejected {
                service,
                status: None,
                raw: cut(format!(
                    "{query}: {}",
                    serde_json::to_string(&body).expect("two strings serialize")
                )),
            },
            // musicbrainz_rs retries MusicBrainz's 503 rate-limit answer
            // (`src/config.rs:9`, `src/fetching.rs:33-59`) until it gives up.
            Error::MaxRetriesExceeded => MetadataError::RateLimited {
                service,
                status: None,
                raw: e.to_string(),
            },
            Error::ReqwestError(e) if e.is_timeout() => MetadataError::Unavailable {
                service,
                status: None,
                raw: format!("no answer within {REQUEST_TIMEOUT_SECS} s"),
            },
            Error::ReqwestError(e) => MetadataError::Unavailable {
                service,
                status: e.status().map(|s| s.as_u16()),
                raw: cut(e.to_string()),
            },
            Error::SerdeJsonError(e) => MetadataError::Unreadable {
                service,
                status: None,
                raw: cut(e.to_string()),
            },
            Error::MissingRetryToken | Error::InvalidUserAgent(_) => unreachable!(
                "musicbrainz_rs 44c25c8 never constructs MissingRetryToken, and gives \
                 InvalidUserAgent only from MusicBrainzClient::new, which Soulbeet calls \
                 once under expect: {e}"
            ),
        }
    }
}

/// Retries an async operation with exponential backoff. Only retries
/// transient errors (`MetadataError::is_transient`): no answer within
/// REQUEST_TIMEOUT_SECS, or an HTTP exchange that failed. The client waits on
/// the rate limit before each request it sends, so this does not.
async fn with_retry<T, F, Fut>(operation_name: &str, mut operation: F) -> Result<T, MetadataError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, musicbrainz_rs::Error>>,
{
    let mut attempt = 0;
    loop {
        let e = match operation().await {
            Ok(value) => return Ok(value),
            Err(e) => MetadataError::from(e),
        };
        attempt += 1;
        if !e.is_transient() || attempt == MAX_RETRIES {
            warn!(
                "{} failed (attempt {}/{}): {}",
                operation_name, attempt, MAX_RETRIES, e
            );
            return Err(e);
        }
        let delay = std::cmp::min(BASE_DELAY_MS * 2u64.pow(attempt - 1), MAX_BACKOFF_MS);
        warn!(
            "{} failed (attempt {}/{}), retrying in {}ms: {}",
            operation_name, attempt, MAX_RETRIES, delay, e
        );
        sleep(Duration::from_millis(delay)).await;
    }
}

/// `field:"value"`. Inside a quoted phrase only `"` and `\` mean anything to
/// Lucene, so they are escaped.
fn phrase(field: &str, value: &str) -> String {
    let value = value.replace('\\', "\\\\").replace('"', "\\\"");
    format!("{field}:\"{value}\"")
}

/// The `query=` parameter of a MusicBrainz search for the Lucene query
/// `lucene`, form-encoded so `&`, `#`, `+` and `%` reach MusicBrainz as text.
/// lucene_query_builder 0.3.0 quotes only a value holding a space and escapes
/// nothing (`QueryString`'s Display), and musicbrainz_rs appends the
/// parameter to the URL as it is (src/api/search_query.rs:114-127).
fn query_param(lucene: &str) -> String {
    format!(
        "query={}",
        url::form_urlencoded::byte_serialize(lucene.as_bytes()).collect::<String>()
    )
}

/// The artist search for `name`. Only the artist index holds aliases, such
/// as "Shirō Sagisu" for 鷺巣詩郎, and its `artist` field is the name alone.
fn artist_search_query(name: &str) -> String {
    let name = bound_query(name);
    query_param(&format!(
        "{} OR {}",
        phrase("artist", name),
        phrase("alias", name)
    ))
}

/// Extracts sanitized word tokens from a user query for multi-field Lucene
/// searches. Splits on whitespace, strips Lucene special syntax characters,
/// drops empty tokens and bare `&`/`|` connectors, and caps at 8 tokens.
fn extract_query_tokens(query: &str) -> Vec<String> {
    const MAX_QUERY_TOKENS: usize = 8;
    const LUCENE_SPECIAL: &[char] = &[
        '"', '\\', '(', ')', ':', '[', ']', '{', '}', '^', '~', '*', '?', '+', '-', '!',
    ];

    query
        .split_whitespace()
        .filter_map(|raw| {
            let cleaned = raw
                .replace("&&", "")
                .replace("||", "")
                .replace(LUCENE_SPECIAL, "");
            let trimmed = cleaned.trim();
            if trimmed.is_empty() || trimmed == "&" || trimmed == "|" {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .take(MAX_QUERY_TOKENS)
        .collect()
}

/// A track or album search for `title` in `title_field`. With an artist
/// filter, the artist's `name_field` holds the name as typed, or the artist
/// is one of `found`, the artists the artist search found for that name.
/// Without an artist filter, multi-word queries match either the exact title
/// phrase (boosted) or every sanitized token across `title_field` and
/// `name_field`, so single-box `"Artist Track"` / `"Artist Album"` queries work.
fn titled_query(
    title_field: &str,
    title: &str,
    name_field: &str,
    artist: Option<(&str, &[ArtistMatch])>,
) -> String {
    let title = bound_query(title);
    let is_recording = title_field == "recording";
    let exact = phrase(title_field, title);
    let lucene = match artist {
        None => {
            let tokens = extract_query_tokens(title);
            match tokens.len() {
                0 => exact,
                1 => {
                    if is_recording {
                        format!("{exact} AND NOT video:true")
                    } else {
                        exact
                    }
                }
                _ => {
                    let clauses: Vec<String> = tokens
                        .iter()
                        .map(|t| {
                            format!("({} OR {})", phrase(title_field, t), phrase(name_field, t))
                        })
                        .collect();
                    let combined = format!("({exact}^8 OR ({}))", clauses.join(" AND "));
                    if is_recording {
                        format!("{combined} AND NOT video:true")
                    } else {
                        combined
                    }
                }
            }
        }
        Some((name, found)) => {
            let by: Vec<String> = std::iter::once(phrase(name_field, name))
                .chain(found.iter().map(|a| phrase("arid", &a.mbid)))
                .collect();
            let base = format!("({}) AND {exact}", by.join(" OR "));
            if is_recording {
                format!("{base} AND NOT video:true")
            } else {
                base
            }
        }
    };
    query_param(&lucene)
}

/// `s` folded as `fold_name` folds it, without combining marks: the artist
/// index ignores them, so "Shiro Sagisu" finds the alias "Shirō Sagisu" and
/// "フィッシュマンス" finds "フィッシュマンズ".
fn search_fold(s: &str) -> String {
    fold_name(&without_marks(s))
}

/// Whether `wanted`, folded by `search_fold`, is the name or an alias of `m`.
fn carries_name(m: &ArtistMatch, wanted: &str) -> bool {
    search_fold(&m.name) == wanted || m.aliases.iter().any(|a| search_fold(a) == wanted)
}

/// The artists of `found` that carry `name` whole. The artist search matches
/// the name anywhere in a name or alias, so "Queen" also finds Ella
/// Fitzgerald by her alias "Queen of Jazz". Those named so come before those
/// that carry it only as an alias, each in MusicBrainz's order.
fn named_artists(name: &str, found: Vec<ArtistMatch>) -> Vec<ArtistMatch> {
    let wanted = search_fold(name);
    let (named, aliased): (Vec<_>, Vec<_>) = found
        .into_iter()
        .filter(|m| carries_name(m, &wanted))
        .partition(|m| search_fold(&m.name) == wanted);
    named.into_iter().chain(aliased).collect()
}

/// Artists the artist search returns for an artist filter, of which those
/// that carry the typed name are matched by MBID: MusicBrainz's default page,
/// which keeps their MBIDs within a short query URL.
const FILTER_ARTISTS: u8 = 25;

/// An enumeration to specify the type of search.
#[derive(Debug)]
pub enum SearchType {
    Track,
    Album,
}

/// Release tier for canonical release selection on a recording (lower is better):
/// - Tier 0: Official studio album (Album + empty secondary types)
/// - Tier 1: Official Single or EP (empty secondary types)
/// - Tier 2: Official Soundtrack album (not Compilation/Live/Remix/DJ-mix)
/// - Tier 3: Official Compilation (or no-status Album with empty secondary types)
/// - Tier 4: Official Live / Remix / DJ-mix (or other secondary types)
/// - Tier 5: No-status other
/// - Tier 6: Promotion / Bootleg / Pseudo-Release / unrecognized
fn recording_release_tier(release: &Release) -> u8 {
    let (primary, secondary) = match release.release_group.as_ref() {
        Some(rg) => (rg.primary_type.as_ref(), rg.secondary_types.as_slice()),
        None => (None, &[][..]),
    };
    let has_sec = |t: ReleaseGroupSecondaryType| secondary.contains(&t);
    let has_non_ost_variant = has_sec(ReleaseGroupSecondaryType::Compilation)
        || has_sec(ReleaseGroupSecondaryType::Live)
        || has_sec(ReleaseGroupSecondaryType::Remix)
        || has_sec(ReleaseGroupSecondaryType::DjMix);

    match release.status {
        Some(ReleaseStatus::Official) => {
            if primary == Some(&ReleaseGroupPrimaryType::Album) && secondary.is_empty() {
                0
            } else if matches!(
                primary,
                Some(ReleaseGroupPrimaryType::Single | ReleaseGroupPrimaryType::Ep)
            ) && secondary.is_empty()
            {
                1
            } else if primary == Some(&ReleaseGroupPrimaryType::Album)
                && has_sec(ReleaseGroupSecondaryType::Soundtrack)
                && !has_non_ost_variant
            {
                2
            } else if has_sec(ReleaseGroupSecondaryType::Compilation) {
                3
            } else if has_sec(ReleaseGroupSecondaryType::Live)
                || has_sec(ReleaseGroupSecondaryType::Remix)
                || has_sec(ReleaseGroupSecondaryType::DjMix)
            {
                4
            } else if secondary.is_empty() {
                3
            } else {
                4
            }
        }
        None => {
            if primary == Some(&ReleaseGroupPrimaryType::Album) && secondary.is_empty() {
                3
            } else {
                5
            }
        }
        Some(_) => 6,
    }
}

/// Picks the most canonical release from a recording's release list:
/// lowest `recording_release_tier`, then non-compilation album titles,
/// then earliest non-empty release date, then earliest index in list.
fn best_recording_release(recording: &Recording) -> Option<&Release> {
    let releases = recording.releases.as_deref()?;
    releases
        .iter()
        .enumerate()
        .min_by_key(|&(idx, r)| {
            let tier = recording_release_tier(r);
            let is_comp_title = is_compilation_album_title(&r.title);
            let date = r
                .date
                .as_ref()
                .map(|d| d.0.as_str())
                .filter(|d| !d.is_empty())
                .unwrap_or("9999");
            (tier, is_comp_title, date, idx)
        })
        .map(|(_, r)| r)
}

/// True when the recording has at least one release and every release is a live
/// release (has the `Live` secondary type or a live concert album title) with no
/// studio album/EP/single/soundtrack release.
fn is_live_release_only(recording: &Recording) -> bool {
    let Some(releases) = recording.releases.as_deref() else {
        return false;
    };
    if releases.is_empty() {
        return false;
    }
    let has_studio = releases.iter().any(|r| {
        recording_release_tier(r) <= 2 && !is_live_album_title(&fold_search_text(&r.title))
    });
    if has_studio {
        return false;
    }
    releases.iter().all(|r| {
        r.release_group
            .as_ref()
            .is_some_and(|rg| rg.secondary_types.contains(&ReleaseGroupSecondaryType::Live))
            || is_live_album_title(&fold_search_text(&r.title))
    })
}

fn recording_has_official_release(recording: &Recording) -> bool {
    recording.releases.as_deref().is_some_and(|releases| {
        releases
            .iter()
            .any(|r| r.status == Some(ReleaseStatus::Official))
    })
}

fn recording_is_bootleg_or_promo_only(recording: &Recording) -> bool {
    let Some(releases) = recording.releases.as_deref() else {
        return false;
    };
    !releases.is_empty()
        && releases.iter().all(|r| {
            matches!(
                r.status,
                Some(
                    ReleaseStatus::Bootleg
                        | ReleaseStatus::Promotion
                        | ReleaseStatus::PseudoRelease
                )
            )
        })
}

/// Query token coverage and exact-match relevance score against `artist` + `title`.
fn relevance_score(
    query: &str,
    artist_filter: Option<&str>,
    candidate_artist: &str,
    candidate_title: &str,
) -> f64 {
    let folded_query = fold_search_text(query);
    let mut query_tokens: Vec<String> = folded_query
        .split_whitespace()
        .map(String::from)
        .collect();
    if let Some(af) = artist_filter {
        for tok in fold_search_text(af).split_whitespace() {
            if !query_tokens.iter().any(|t| t == tok) {
                query_tokens.push(tok.to_string());
            }
        }
    }

    let folded_artist = fold_search_text(candidate_artist);
    let folded_title = fold_search_text(candidate_title);
    let canon_title = canonical_title_key(candidate_title);
    let combined = format!("{folded_artist} {folded_title}");
    let combined_words: Vec<&str> = combined.split_whitespace().collect();

    let mut score = if query_tokens.is_empty() {
        24.0
    } else {
        let mut matched_weight = 0.0_f64;
        let mut exact_matches = 0usize;
        for qt in &query_tokens {
            let qt_str = qt.as_str();
            if combined_words.contains(&qt_str) {
                matched_weight += 1.0;
                exact_matches += 1;
            } else if combined_words
                .iter()
                .any(|w| w.starts_with(qt_str) || w.contains(qt_str))
            {
                matched_weight += 0.6;
            }
        }
        let coverage = matched_weight / query_tokens.len() as f64;
        let mut rel = coverage * 24.0;
        if exact_matches == query_tokens.len() {
            rel += 8.0;
        }
        rel
    };

    if !folded_query.is_empty() {
        if folded_title == folded_query || canon_title == folded_query {
            score += 8.0;
        } else if artist_filter.is_some() && folded_title.contains(&folded_query) {
            score += 4.0;
        }
    }
    if let Some(af) = artist_filter {
        if canonical_artist_key(candidate_artist) == canonical_artist_key(af) {
            score += 6.0;
        }
    }

    score
}

/// Returns true if a recording's disambiguation string indicates a non-canonical
/// mix/cut (`dj-mix`, `5.1`, `re-recording`, etc.) that the user did not query for.
fn has_unrequested_disambiguation_penalty(disambiguation: &str, folded_query: &str) -> bool {
    let fd = fold_search_text(disambiguation);
    if fd.is_empty() {
        return false;
    }
    const NOISY_MARKERS: &[&str] = &[
        "dj mix",
        "5 1",
        "re recording",
        "rerecording",
        "radio edit",
        "mono",
        "video",
        "truncated",
        "censored",
        "mashup",
        "karaoke",
        "instrumental",
        "demo",
        "remix",
        "live",
        "edit",
    ];
    NOISY_MARKERS
        .iter()
        .any(|marker| fd.contains(marker) && !folded_query.contains(marker))
}

/// Ranks MusicBrainz recordings canonically (query relevance, studio release tier,
/// release-count popularity, metadata quality, variant intent), drops karaoke spam
/// and bootleg-only noise when official recordings exist, and deduplicates by
/// `(canonical_artist_key, canonical_title_key, variant)` while capping unrequested
/// secondary variants to at most 1 per studio song.
#[cfg(test)]
fn rank_and_select_tracks(
    recordings: Vec<Recording>,
    query: &str,
    artist_filter: Option<&str>,
    limit: usize,
) -> Vec<(Track, TrackVariantKind)> {
    rank_and_select_tracks_detailed(recordings, query, artist_filter, limit)
        .into_iter()
        .map(|(track, variant, _)| (track, variant))
        .collect()
}

fn rank_and_select_tracks_detailed(
    recordings: Vec<Recording>,
    query: &str,
    artist_filter: Option<&str>,
    limit: usize,
) -> Vec<(Track, TrackVariantKind, Option<String>)> {
    if limit == 0 || recordings.is_empty() {
        return Vec::new();
    }

    let intent = QueryVariantIntent::from_query(query);
    let folded_query = fold_search_text(query);
    let wants_bootleg = folded_query.split_whitespace().any(|w| w == "bootleg");
    let wants_non_studio =
        intent.live || intent.remix || intent.acoustic || intent.demo || intent.instrumental;

    struct Candidate {
        idx: usize,
        recording: Recording,
        artist_name: String,
        variant: TrackVariantKind,
        variant_allowed: bool,
        score: f64,
        best_date: String,
    }

    let mut preliminary: Vec<(usize, Recording, String, TrackVariantKind, bool)> = Vec::new();
    for (idx, recording) in recordings.into_iter().enumerate() {
        let artist_name = credited_artist(&recording.artist_credit);
        let targets_artist = query_targets_artist(query, &artist_name)
            || artist_filter.is_some_and(|af| query_targets_artist(af, &artist_name));
        let best_release_title = best_recording_release(&recording).map(|r| r.title.as_str());
        let live_only = is_live_release_only(&recording);
        let variant = classify_track_variant(
            if targets_artist { "" } else { &artist_name },
            &recording.title,
            best_release_title,
            recording.disambiguation.as_deref(),
            live_only,
        );
        if variant == TrackVariantKind::Karaoke
            && !(intent.karaoke || intent.cover || targets_artist)
        {
            continue;
        }
        let variant_allowed =
            intent.allows(variant) || (variant == TrackVariantKind::Karaoke && targets_artist);
        preliminary.push((idx, recording, artist_name, variant, variant_allowed));
    }

    let any_official = preliminary
        .iter()
        .any(|(_, rec, _, _, _)| recording_has_official_release(rec));

    let mut scored: Vec<Candidate> = preliminary
        .into_iter()
        .filter(|(_, rec, _, _, _)| {
            !(any_official && !wants_bootleg && recording_is_bootleg_or_promo_only(rec))
        })
        .map(|(idx, recording, artist_name, variant, variant_allowed)| {
            let best_release = best_recording_release(&recording);
            let best_tier = best_release.map(recording_release_tier);
            let best_date = best_release
                .and_then(|r| r.date.as_ref().map(|d| d.0.clone()))
                .filter(|d| !d.is_empty())
                .or_else(|| {
                    recording
                        .first_release_date
                        .as_ref()
                        .map(|d| d.0.clone())
                        .filter(|d| !d.is_empty())
                })
                .unwrap_or_else(|| "9999".to_string());

            let mut score = relevance_score(query, artist_filter, &artist_name, &recording.title);

            // Release tier bonus (variant-aware when the user explicitly asked for a live/remix cut)
            let tier_bonus = match best_tier {
                Some(0) => 25.0,
                Some(1) => 18.0,
                Some(2) => 15.0,
                Some(3) => 6.0,
                Some(4) => {
                    if variant != TrackVariantKind::Studio && variant_allowed {
                        18.0
                    } else {
                        -4.0
                    }
                }
                Some(5) => -8.0,
                Some(6) => -25.0,
                _ => -6.0,
            };
            score += tier_bonus;

            if let Some(r) = best_release {
                if best_tier.is_some_and(|t| t <= 2) && is_compilation_album_title(&r.title) {
                    score -= 6.0;
                }
            }

            // Popularity proxy: total release count + multi-studio-album pressings
            let releases = recording.releases.as_deref().unwrap_or(&[]);
            score += ((1 + releases.len()) as f64).ln() * 2.8;
            let studio_album_count = releases
                .iter()
                .filter(|r| recording_release_tier(r) == 0 && !is_compilation_album_title(&r.title))
                .count();
            if studio_album_count >= 2 {
                score += ((studio_album_count as f64).ln() * 2.0).min(6.0);
            }

            // Metadata quality
            if recording.length.is_some_and(|ms| ms > 0) {
                score += 3.0;
            }
            if let Some(disambig) = recording.disambiguation.as_deref().filter(|d| !d.is_empty()) {
                if has_unrequested_disambiguation_penalty(disambig, &folded_query) {
                    score -= 5.0;
                } else {
                    score -= 0.5;
                }
            }

            // Variant match
            score += if variant == TrackVariantKind::Studio {
                if wants_non_studio {
                    0.0
                } else {
                    10.0
                }
            } else if variant_allowed {
                25.0
            } else {
                -14.0
            };

            Candidate {
                idx,
                recording,
                artist_name,
                variant,
                variant_allowed,
                score,
                best_date,
            }
        })
        .collect();

    scored.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| a.best_date.cmp(&b.best_date))
            .then_with(|| a.idx.cmp(&b.idx))
    });

    let mut seen_exact: HashSet<(String, String, TrackVariantKind)> = HashSet::new();
    let mut has_studio_for_base: HashSet<(String, String)> = HashSet::new();
    let mut secondary_variant_count: HashMap<(String, String), usize> = HashMap::new();
    let mut selected = Vec::with_capacity(limit.min(scored.len()));

    for candidate in scored {
        if selected.len() >= limit {
            break;
        }
        let artist_key = canonical_artist_key(&candidate.artist_name);
        let title_key = canonical_title_key(&candidate.recording.title);
        let exact_key = (artist_key.clone(), title_key, candidate.variant);
        if seen_exact.contains(&exact_key) {
            continue;
        }

        let base_key = (artist_key, base_song_title_key(&candidate.recording.title));
        if candidate.variant == TrackVariantKind::Studio {
            has_studio_for_base.insert(base_key);
        } else if !candidate.variant_allowed && has_studio_for_base.contains(&base_key) {
            let count = secondary_variant_count.entry(base_key).or_insert(0);
            if *count >= 1 {
                continue;
            }
            *count += 1;
        }

        seen_exact.insert(exact_key);

        let artist_mbid = primary_artist_mbid(&candidate.recording.artist_credit);
        let track = track_of(candidate.recording, candidate.artist_name);
        selected.push((track, candidate.variant, artist_mbid));
    }

    selected
}

/// `recording` as shown on the release it is best known from.
fn track_of(recording: Recording, artist: String) -> Track {
    let release = best_recording_release(&recording);
    let album_id = release.map(|r| r.id.clone());
    let album_title = release.map(|r| r.title.clone());
    let release_date = release
        .and_then(|r| given(r.date.as_ref().map(|d| d.0.clone())))
        .or_else(|| given(recording.first_release_date.as_ref().map(|d| d.0.clone())));
    Track {
        id: recording.id.clone(),
        title: recording.title,
        artist,
        release_mbid: album_id.clone(),
        album_id,
        album_title,
        release_date,
        duration: format_duration(&recording.length),
        mbid: Some(recording.id),
        key: None,
        disc: None,
        position: None,
    }
}

/// An album row with the MBIDs of its first artist and of its release group.
type RankedAlbum = (Album, Option<String>, String);

/// Ranks MusicBrainz release groups canonically for album search, preferring
/// studio albums/EPs over compilations/live/remixes and deduplicating by
/// `(canonical_artist_key, canonical_album_key)`.
fn rank_and_select_albums(
    release_groups: Vec<ReleaseGroup>,
    query: &str,
    artist_filter: Option<&str>,
    limit: usize,
) -> Vec<RankedAlbum> {
    if limit == 0 || release_groups.is_empty() {
        return Vec::new();
    }

    let intent = QueryVariantIntent::from_query(query);
    let edition_tokens = crate::catalog_rank::query_edition_tokens(query);
    let mut scored: Vec<(usize, RankedAlbum, f64, String, usize)> = Vec::new();

    for (idx, group) in release_groups.into_iter().enumerate() {
        let Some(album) = album_result(&group) else {
            continue;
        };
        let allow_karaoke = intent.karaoke
            || intent.cover
            || query_targets_artist(query, &album.artist)
            || artist_filter.is_some_and(|af| query_targets_artist(af, &album.artist));
        if !allow_karaoke
            && (is_karaoke_or_tribute_artist(&album.artist)
                || is_karaoke_album_title(&fold_search_text(&album.title)))
        {
            continue;
        }
        let artist_mbid = primary_artist_mbid(&group.artist_credit);

        let mut score = relevance_score(query, artist_filter, &album.artist, &album.title);
        let group_disambig = (!group.disambiguation.trim().is_empty())
            .then_some(group.disambiguation.as_str());
        let edition_matches = crate::catalog_rank::album_edition_match_count(
            &album.title,
            group_disambig,
            &edition_tokens,
        );
        if edition_matches > 0 {
            score += 18.0 + (edition_matches as f64) * 6.0;
        }

        let has_sec = |t: ReleaseGroupSecondaryType| group.secondary_types.contains(&t);
        let is_comp = has_sec(ReleaseGroupSecondaryType::Compilation)
            || is_compilation_album_title(&album.title);
        let is_live = has_sec(ReleaseGroupSecondaryType::Live)
            || is_live_album_title(&fold_search_text(&album.title));
        let is_remix = has_sec(ReleaseGroupSecondaryType::Remix)
            || has_sec(ReleaseGroupSecondaryType::DjMix);
        let is_soundtrack = has_sec(ReleaseGroupSecondaryType::Soundtrack);

        score += if group.primary_type == Some(ReleaseGroupPrimaryType::Album)
            && group.secondary_types.is_empty()
            && !is_comp
            && !is_live
        {
            20.0
        } else if group.primary_type == Some(ReleaseGroupPrimaryType::Ep)
            && group.secondary_types.is_empty()
            && !is_comp
            && !is_live
        {
            14.0
        } else if is_soundtrack && !is_comp && !is_live && !is_remix {
            12.0
        } else if (is_live && intent.live) || (is_remix && intent.remix) {
            16.0
        } else if is_comp || is_live || is_remix {
            -4.0
        } else {
            4.0
        };

        let release_count = group.releases.as_deref().map_or(0, |r| r.len());
        score += ((1 + release_count) as f64).ln() * 2.0;

        let date = album
            .first_release_date
            .clone()
            .or_else(|| album.release_date.clone())
            .filter(|d| !d.is_empty())
            .unwrap_or_else(|| "9999".to_string());

        let row = (album, artist_mbid, group.id);
        scored.push((idx, row, score, date, edition_matches));
    }

    scored.sort_by(|a, b| {
        b.2.total_cmp(&a.2)
            .then_with(|| a.3.cmp(&b.3))
            .then_with(|| a.0.cmp(&b.0))
    });

    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut selected = Vec::with_capacity(limit.min(scored.len()));
    for (_, row, _, _, edition_matches) in scored {
        let album = &row.0;
        if selected.len() >= limit {
            break;
        }
        let title_key = if edition_matches > 0 {
            fold_search_text(&album.title)
        } else {
            canonical_album_key(&album.title)
        };
        let key = (canonical_artist_key(&album.artist), title_key);
        if seen.insert(key) {
            selected.push(row);
        }
    }

    selected
}

/// A recording can also have a studio release. Remove live editions before
/// choosing its album, and omit the recording if no other edition remains.
fn retain_studio_releases(recording: &mut Recording) -> bool {
    use shared::live::is_live_recording;

    if is_live_recording(&recording.title, recording.disambiguation.as_deref(), None) {
        return false;
    }
    let Some(releases) = recording.releases.as_mut().filter(|r| !r.is_empty()) else {
        return true;
    };
    releases.retain(|release| {
        let group = release.release_group.as_ref();
        !group.is_some_and(|g| g.secondary_types.contains(&ReleaseGroupSecondaryType::Live))
            && !is_live_recording("", Some(&release.title), None)
            && !is_live_recording("", group.map(|g| g.title.as_str()), None)
    });
    !releases.is_empty()
}

/// Where a search answer says each recording is, by recording MBID. musicbrainz_rs does not read
/// this: a search names the tracks of a medium `track`, not `tracks`.
type Places = HashMap<String, Vec<PlacedRelease>>;

#[derive(Deserialize)]
struct PlacedRecording {
    id: String,
    #[serde(default)]
    releases: Vec<PlacedRelease>,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct PlacedRelease {
    id: String,
    release_group: Option<PlacedId>,
    #[serde(default)]
    media: Vec<PlacedMedium>,
}

#[derive(Deserialize)]
struct PlacedMedium {
    #[serde(default, rename = "track")]
    tracks: Vec<PlacedId>,
}

#[derive(Deserialize)]
struct PlacedId {
    id: String,
}

async fn recording_search(
    client: &MusicBrainzClient,
    lucene: String,
    limit: u8,
) -> Result<(Vec<Recording>, Places), MetadataError> {
    with_retry("MusicBrainz track search", || {
        let request = Recording::search(lucene.clone())
            .limit(limit)
            .with_releases()
            .as_api_request(client);
        async move {
            let url = request.url.clone();
            let answer = request.get_json(client).await?;
            let places = Vec::<PlacedRecording>::deserialize(&answer["recordings"])
                .unwrap_or_default()
                .into_iter()
                .map(|r| (r.id, r.releases))
                .collect();
            let found: SearchPage<Recording> = ApiRequest::parse_json(answer, &url)?;
            Ok((found.entities, places))
        }
    })
    .await
}

/// Recordings asked for, to rank `limit` rows out of them.
fn track_pool(limit: u8) -> u8 {
    (u16::from(limit.max(1)) * 4).clamp(60, 100) as u8
}

async fn search_tracks_with(
    client: &MusicBrainzClient,
    query: &str,
    by_artist: Option<(&str, &[ArtistMatch])>,
    limit: u8,
    skip_live_recordings: bool,
) -> Result<Vec<(Track, TrackVariantKind, Option<String>)>, MetadataError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let lucene = titled_query("recording", query, "artistname", by_artist);
    let (mut recordings, _) = recording_search(client, lucene, track_pool(limit)).await?;

    if skip_live_recordings {
        recordings.retain_mut(retain_studio_releases);
    }
    Ok(rank_and_select_tracks_detailed(
        recordings,
        query,
        by_artist.map(|(name, _)| name),
        limit as usize,
    ))
}

async fn search_albums_with(
    client: &MusicBrainzClient,
    query: &str,
    by_artist: Option<(&str, &[ArtistMatch])>,
    limit: u8,
) -> Result<Vec<RankedAlbum>, MetadataError> {
    if limit == 0 {
        return Ok(Vec::new());
    }
    let fetch_limit = (limit.max(1) as u16 * 3).clamp(30, 100) as u8;
    let search_results = with_retry("MusicBrainz album search", || {
        let search_query = titled_query("releasegroup", query, "artist", by_artist);
        async move {
            ReleaseGroup::search(search_query)
                .limit(fetch_limit)
                .with_releases()
                .execute_with_client(client)
                .await
        }
    })
    .await?;

    Ok(rank_and_select_albums(
        search_results.entities,
        query,
        by_artist.map(|(name, _)| name),
        limit as usize,
    ))
}

/// Performs a refined search for music, prioritizing canonical releases.
pub async fn search(
    artist: &Option<String>,
    query: &str,
    search_type: SearchType,
    limit: u8,
) -> Result<Vec<SearchResult>, MetadataError> {
    search_with_options(artist.as_deref(), query, search_type, limit, false).await
}

async fn search_with_options(
    artist: Option<&str>,
    query: &str,
    search_type: SearchType,
    limit: u8,
    skip_live_recordings: bool,
) -> Result<Vec<SearchResult>, MetadataError> {
    let client = musicbrainz_client();

    info!(
        "Starting {:?} search for query: '{}', artist: '{:?}'",
        search_type, query, artist
    );

    // The recording and release group indexes hold artist names but no
    // aliases, and one search cannot reach into another index, so an artist
    // typed by an alias ("Shiro Sagisu" for 鷺巣詩郎) is found in the artist
    // index first. Only the artists that carry the typed name are matched by
    // MBID; the name clause still finds every result it found before.
    let found = match artist {
        Some(name) => named_artists(name, search_artists(name, FILTER_ARTISTS).await?),
        None => Vec::new(),
    };
    let by_artist = artist.map(|name| (name, found.as_slice()));

    let results = match search_type {
        SearchType::Track => {
            search_tracks_with(client, query, by_artist, limit, skip_live_recordings)
                .await?
                .into_iter()
                .map(|(track, _, _)| SearchResult::Track(track))
                .collect()
        }
        SearchType::Album => search_albums_with(client, query, by_artist, limit)
            .await?
            .into_iter()
            .map(|(album, _, _)| SearchResult::Album(album))
            .collect(),
    };

    Ok(results)
}

fn catalog_artist_from_match(a: ArtistMatch) -> CatalogArtist {
    CatalogArtist {
        id: a.mbid.clone(),
        name: a.name,
        disambiguation: a.disambiguation,
        picture_url: None,
        fan_count: None,
        mbid: Some(a.mbid),
        provider: CatalogProvider::Musicbrainz,
    }
}

fn catalog_artist_from_summary(a: ArtistSummary) -> CatalogArtist {
    CatalogArtist {
        id: a.mbid.clone(),
        name: a.name,
        disambiguation: a.disambiguation,
        picture_url: None,
        fan_count: None,
        mbid: Some(a.mbid),
        provider: CatalogProvider::Musicbrainz,
    }
}

/// Runs unified MusicBrainz search across tracks, albums, and artists for a
/// single search box query (at most 3 rate-limited API calls; returns empty
/// immediately without hitting the network for blank queries).
pub async fn search_unified(
    query: &str,
    limit: usize,
) -> Result<UnifiedCatalogSearch, MetadataError> {
    search_unified_with(musicbrainz_client(), query, limit).await
}

/// What a search for `query` said a while ago, else what `ask` says now. Its three questions take
/// seconds, so a full answer is kept. Without its cache it still answers.
pub async fn kept_search(
    cache: &dyn KnowledgeCache,
    query: &str,
    limit: usize,
    ask: impl Future<Output = Result<UnifiedCatalogSearch, MetadataError>>,
) -> Result<UnifiedCatalogSearch, MetadataError> {
    let words = search_cache_fragment(query);
    let key = format!("kc1:musicbrainz:search:{words}:{limit}");
    let whole = |found: &UnifiedCatalogSearch| found.unanswered.is_empty();
    let found = reader::remembered(cache, &key, whole, ask).await?;
    Ok(UnifiedCatalogSearch {
        query: query.to_string(),
        ..found
    })
}

async fn search_unified_with(
    client: &MusicBrainzClient,
    query: &str,
    limit: usize,
) -> Result<UnifiedCatalogSearch, MetadataError> {
    let trimmed = bound_query(query);
    let tracks = reader::track_rows(client, trimmed, limit).await?;

    let mut unanswered = Vec::new();
    let albums = match reader::album_rows(client, trimmed, limit).await {
        Ok(rows) => rows,
        Err(e) if tracks.is_empty() => return Err(e),
        Err(e) => {
            warn!("MusicBrainz unified album search failed after tracks succeeded: {e}");
            unanswered.push(CatalogSection::Albums);
            Vec::new()
        }
    };

    let artists = match reader::artist_rows(client, trimmed, limit).await {
        Ok(rows) => rows,
        Err(e) if tracks.is_empty() && albums.is_empty() => return Err(e),
        Err(e) => {
            warn!("MusicBrainz unified artist search failed after other sections succeeded: {e}");
            unanswered.push(CatalogSection::Artists);
            Vec::new()
        }
    };

    Ok(UnifiedCatalogSearch {
        query: trimmed.to_string(),
        provider: CatalogProvider::Musicbrainz,
        fallback_used: false,
        tracks,
        albums,
        artists,
        unanswered,
        stage: 0,
        pending: Vec::new(),
    })
}

fn discography_to_catalog(d: Discography) -> ArtistCatalog {
    let artist_mbid = d.artist.mbid.clone();
    ArtistCatalog {
        artist: catalog_artist_from_summary(d.artist),
        provider: CatalogProvider::Musicbrainz,
        others: d
            .others
            .into_iter()
            .map(catalog_artist_from_summary)
            .collect(),
        top_tracks: Vec::new(),
        albums: d
            .albums
            .into_iter()
            .map(|album| {
                let mut ca = CatalogAlbum::from_mb_album(album);
                ca.artist_id = Some(artist_mbid.clone());
                ca
            })
            .collect(),
        albums_complete: d.albums_complete,
        singles_complete: d.singles_complete,
    }
}

/// Returns an artist's catalog (artist summary, disambiguation matches, and
/// discography) backed by MusicBrainz `discography`.
pub async fn artist_catalog(
    artist_name: &str,
    mbid: Option<&str>,
    limit: usize,
) -> Result<Option<ArtistCatalog>, MetadataError> {
    artist_catalog_with(musicbrainz_client(), artist_name, mbid, limit).await
}

async fn artist_catalog_with(
    client: &MusicBrainzClient,
    artist_name: &str,
    mbid: Option<&str>,
    limit: usize,
) -> Result<Option<ArtistCatalog>, MetadataError> {
    let trimmed = bound_query(artist_name);
    if trimmed.is_empty() {
        return Ok(None);
    }
    match discography_with(client, trimmed, mbid, limit).await? {
        ArtistAlbums::Found(d) => Ok(Some(discography_to_catalog(d))),
        ArtistAlbums::NoArtist | ArtistAlbums::NotAmong(_) => Ok(None),
    }
}

/// Returns an artist's catalog by MusicBrainz artist MBID directly, fetching
/// their canonical name and disambiguation before loading their discography.
/// Returns `Ok(None)` when `mbid` is not a valid UUID or MusicBrainz answers 404.
pub async fn artist_catalog_by_mbid(
    mbid: &str,
    limit: usize,
) -> Result<Option<ArtistCatalog>, MetadataError> {
    artist_catalog_by_mbid_with(musicbrainz_client(), mbid, limit).await
}

async fn artist_catalog_by_mbid_with(
    client: &MusicBrainzClient,
    mbid: &str,
    limit: usize,
) -> Result<Option<ArtistCatalog>, MetadataError> {
    let Ok(parsed) = uuid::Uuid::parse_str(mbid.trim()) else {
        return Ok(None);
    };
    let canonical_mbid = parsed.hyphenated().to_string();
    let artist = match fetch_artist(client, &canonical_mbid).await {
        Ok(artist) => artist,
        Err(MetadataError::NotFound { .. }) => return Ok(None),
        Err(e) => return Err(e),
    };
    let discog = load_artist_discography(client, artist, Vec::new(), limit).await?;
    Ok(Some(discography_to_catalog(discog)))
}

async fn fetch_artist(
    client: &MusicBrainzClient,
    mbid: &str,
) -> Result<ArtistMatch, MetadataError> {
    let artist = with_retry("MusicBrainz artist fetch", || async {
        Artist::fetch().id(mbid).execute_with_client(client).await
    })
    .await?;
    // musicbrainz_rs deserializes MusicbrainzResult<Artist> as #[serde(untagged)] with
    // #[serde(default)] on Artist, so a 404 {"error":"Not Found"} body can read as an empty one.
    if artist.id.trim().is_empty() || artist.name.trim().is_empty() {
        return Err(MetadataError::NotFound {
            service: Service::Musicbrainz,
            status: None,
            raw: format!("no artist {mbid}"),
        });
    }
    Ok(artist_match(artist))
}

/// The album an album search shows for `group`: None unless the group is an
/// album or an EP that `album_release` finds a release of.
fn album_result(group: &ReleaseGroup) -> Option<Album> {
    if !matches!(
        group.primary_type,
        Some(ReleaseGroupPrimaryType::Album | ReleaseGroupPrimaryType::Ep)
    ) {
        return None;
    }
    group_album(group)
}

/// The row of `group`, whatever its type: None when `album_release` finds
/// no release of it.
fn group_album(group: &ReleaseGroup) -> Option<Album> {
    let release = album_release(group)?;
    Some(Album {
        id: release.id.clone(),
        title: group.title.clone(),
        artist: credited_artist(&group.artist_credit),
        release_date: release.date.as_ref().map(|d| d.0.clone()),
        mbid: Some(release.id.clone()),
        cover_url: None,
        release_types: release_types(group),
        first_release_date: given(group.first_release_date.as_ref().map(|d| d.0.clone())),
    })
}

/// The release an album search shows for `group`: the one titled as the
/// group, else the first, among its official releases, or among its releases
/// with no status when it has no official one. A release with no status is
/// one no editor gave a status, such as the only release of Chevelle's
/// "Basement Tapes"; a group whose releases are all bootlegs, promotions or
/// of another status has none to show. A release titled otherwise is often
/// another edition of the album, such as its extended mixes alone. A release
/// group search sends each release's id, title and status but no date or
/// tracklist, so the order MusicBrainz lists them in decides among the rest.
fn album_release(group: &ReleaseGroup) -> Option<&Release> {
    let with_status = |status: Option<ReleaseStatus>| -> Vec<&Release> {
        (group.releases.iter().flatten())
            .filter(|r| r.status == status)
            .collect()
    };
    let official = with_status(Some(ReleaseStatus::Official));
    let candidates = if official.is_empty() {
        with_status(None)
    } else {
        official
    };
    let group_title = group.title.to_lowercase();
    (candidates.iter())
        .find(|r| r.title.to_lowercase() == group_title)
        .or(candidates.first())
        .copied()
}

/// Release groups a discography page asks for: the most MusicBrainz answers.
const DISCOGRAPHY_PAGE: u8 = 100;

/// Albums and EPs a discography reads at most. Bob Dylan's 210 official
/// albums and EPs fit.
const ALBUMS_MAX: usize = 300;

/// Singles a discography reads at most, apart from its albums and EPs, so
/// an artist's singles never take an album's place. Armin van Buuren's 329
/// fit (searched 2026-11-25); of an artist with more, the listing holds
/// those the search answered first, which are in no date order.
const SINGLES_MAX: usize = 400;

/// Rows a discography lists at most: its albums and EPs, then its singles.
pub const DISCOGRAPHY_MAX: usize = ALBUMS_MAX + SINGLES_MAX;

/// The order albums and EPs with secondary types list in, by those types.
const SECONDARY_ORDER: [ReleaseGroupSecondaryType; 11] = [
    ReleaseGroupSecondaryType::Compilation,
    ReleaseGroupSecondaryType::Soundtrack,
    ReleaseGroupSecondaryType::Live,
    ReleaseGroupSecondaryType::Remix,
    ReleaseGroupSecondaryType::DjMix,
    ReleaseGroupSecondaryType::MixtapeStreet,
    ReleaseGroupSecondaryType::Demo,
    ReleaseGroupSecondaryType::Spokenword,
    ReleaseGroupSecondaryType::Interview,
    ReleaseGroupSecondaryType::Audiobook,
    ReleaseGroupSecondaryType::AudioDrama,
];

/// The part of a discography one search reads: the albums and EPs with no
/// secondary type, those with one, or the singles. A search with only an
/// artist clause scores every group alike and answers them in index order,
/// so the studio albums are read whole before anything else.
#[derive(Debug, Clone, Copy)]
enum Tier {
    Studio,
    Other,
    Single,
}

/// The search for artist `mbid`'s release groups of `tier` that have an
/// official release or releases with no status at all, as `album_release`
/// takes them. The index holds no status for a release that has none, so
/// `NOT (status:* AND NOT status:official)` leaves out exactly the groups
/// that have a status and no official release: of Chevelle's 44 groups it
/// kept the 27 with an official release and "Basement Tapes", whose one
/// release has no status, and left out every bootleg-only and
/// promotion-only one (searched 2026-11-25). `status:official OR (*:* NOT
/// status:*)` found no group without a status there. A group mixing
/// bootlegs with releases of no status is left out too: the index cannot
/// tell it from a bootleg-only one.
fn discography_query(mbid: &str, tier: Tier) -> String {
    let types = match tier {
        Tier::Studio => "(primarytype:album OR primarytype:ep) AND NOT secondarytype:*",
        Tier::Other => "(primarytype:album OR primarytype:ep) AND secondarytype:*",
        Tier::Single => "primarytype:single",
    };
    query_param(&format!(
        "{} AND {types} AND NOT (status:* AND NOT status:official)",
        phrase("arid", mbid)
    ))
}

/// Artist `mbid`'s release groups of `tier`, read a page at a time up to
/// `budget` of them, and whether that is every group of the tier.
async fn tier_groups(
    client: &MusicBrainzClient,
    mbid: &str,
    tier: Tier,
    budget: usize,
) -> Result<(Vec<ReleaseGroup>, bool), MetadataError> {
    let mut groups = Vec::new();
    while groups.len() < budget {
        let limit = u8::try_from((budget - groups.len()).min(DISCOGRAPHY_PAGE.into()))
            .expect("a page is at most DISCOGRAPHY_PAGE");
        let offset = u16::try_from(groups.len()).expect("a tier's budget fits an offset");
        let page = with_retry("MusicBrainz discography", || {
            let search_query = discography_query(mbid, tier);
            async move {
                ReleaseGroup::search(search_query)
                    .limit(limit)
                    .offset(offset)
                    .with_releases()
                    .execute_with_client(client)
                    .await
            }
        })
        .await?;
        let Ok(count) = usize::try_from(page.count) else {
            return Err(MetadataError::Unreadable {
                service: Service::Musicbrainz,
                status: None,
                raw: "MusicBrainz answered a negative release group count".into(),
            });
        };
        let empty = page.entities.is_empty();
        groups.extend(page.entities);
        let whole = groups.len() >= count;
        if whole || empty {
            return Ok((groups, whole));
        }
    }
    Ok((groups, false))
}

/// Where `group` lists in a discography: albums with no secondary type,
/// then such EPs, then those with secondary types in SECONDARY_ORDER, then
/// singles whatever their secondary types; each oldest first, an undated
/// one last, then by title and id.
fn discography_key(group: &ReleaseGroup) -> (u8, u8, Vec<usize>, bool, String, String, String) {
    let (part, primary) = match group.primary_type {
        Some(ReleaseGroupPrimaryType::Single) => (2, 0),
        Some(ReleaseGroupPrimaryType::Album) => (u8::from(!group.secondary_types.is_empty()), 0),
        _ => (u8::from(!group.secondary_types.is_empty()), 1),
    };
    let mut secondary: Vec<usize> = if part == 2 {
        Vec::new()
    } else {
        (group.secondary_types.iter())
            .map(|t| {
                (SECONDARY_ORDER.iter())
                    .position(|o| o == t)
                    .unwrap_or(SECONDARY_ORDER.len())
            })
            .collect()
    };
    secondary.sort_unstable();
    let date = (group.first_release_date.as_ref())
        .map(|d| d.0.clone())
        .unwrap_or_default();
    (
        part,
        primary,
        secondary,
        date.is_empty(),
        date,
        fold_name(&group.title),
        group.id.clone(),
    )
}

/// The rows of `groups` in discography order, each group once. The groups
/// are those the tiers' searches found, so each is an album, an EP or a
/// single.
fn discography_albums(groups: Vec<ReleaseGroup>) -> Vec<Album> {
    let mut seen = HashSet::new();
    let mut groups: Vec<ReleaseGroup> = (groups.into_iter())
        .filter(|g| seen.insert(g.id.clone()))
        .collect();
    groups.sort_by_cached_key(discography_key);
    groups.iter().filter_map(group_album).collect()
}

/// The artist of `found` whose MBID is `chosen`, else the first, and the
/// others; `found` itself when there is no such artist.
fn pick_artist(
    mut found: Vec<ArtistMatch>,
    chosen: Option<&str>,
) -> Result<(ArtistMatch, Vec<ArtistMatch>), Vec<ArtistMatch>> {
    let at = match chosen {
        Some(mbid) => found.iter().position(|a| a.mbid == mbid),
        None => (!found.is_empty()).then_some(0),
    };
    match at {
        Some(at) => {
            let artist = found.remove(at);
            Ok((artist, found))
        }
        None => Err(found),
    }
}

fn artist_summary(a: ArtistMatch) -> ArtistSummary {
    ArtistSummary {
        mbid: a.mbid,
        name: a.name,
        disambiguation: a.disambiguation,
    }
}

/// The groups a tier's search gave, and whether that is every group of the
/// tier; None when the tier was not read.
type TierRead = Option<(Vec<ReleaseGroup>, bool)>;

/// Whether `tier` was read whole.
fn read_whole(tier: &TierRead) -> bool {
    tier.as_ref().is_some_and(|(_, whole)| *whole)
}

/// The discography of `artist` from the groups its tiers gave, cut to
/// `limit` rows.
fn discography_from(
    artist: ArtistMatch,
    others: Vec<ArtistMatch>,
    studio: (Vec<ReleaseGroup>, bool),
    other: TierRead,
    singles: TierRead,
    limit: usize,
) -> Discography {
    let (other_whole, singles_whole) = (read_whole(&other), read_whole(&singles));
    let (mut groups, studio_whole) = studio;
    groups.extend(other.into_iter().flat_map(|(groups, _)| groups));
    let mut albums = discography_albums(groups);
    let singles = discography_albums(singles.map(|(groups, _)| groups).unwrap_or_default());
    let albums_complete = studio_whole && other_whole && albums.len() <= limit;
    let singles_complete = singles_whole && albums.len() + singles.len() <= limit;
    albums.extend(singles);
    albums.truncate(limit);
    Discography {
        artist: artist_summary(artist),
        others: others.into_iter().map(artist_summary).collect(),
        albums,
        albums_complete,
        singles_complete,
    }
}

/// What an artist-only search found for a name.
#[derive(Debug, Clone, PartialEq)]
pub enum ArtistAlbums {
    /// No artist carries the name.
    NoArtist,
    /// The artists that carry the name, none of them the one chosen.
    NotAmong(Vec<ArtistSummary>),
    Found(Discography),
}

/// The first `limit` rows of the artist named `name`, its albums and EPs
/// then its singles: of the artist whose MBID is `chosen` when given, else
/// of the first that carries the name.
pub async fn discography(
    name: &str,
    chosen: Option<&str>,
    limit: usize,
) -> Result<ArtistAlbums, MetadataError> {
    discography_with(musicbrainz_client(), name, chosen, limit).await
}

async fn load_artist_discography(
    client: &MusicBrainzClient,
    artist: ArtistMatch,
    others: Vec<ArtistMatch>,
    limit: usize,
) -> Result<Discography, MetadataError> {
    // Each tier read is read up to its whole budget, as the search answers in
    // no date order: a part read only in part could miss its oldest rows.
    let studio = tier_groups(client, &artist.mbid, Tier::Studio, ALBUMS_MAX).await?;
    let other = if studio.0.len() < limit.min(ALBUMS_MAX) {
        let budget = ALBUMS_MAX - studio.0.len();
        Some(tier_groups(client, &artist.mbid, Tier::Other, budget).await?)
    } else {
        None
    };
    let albums_read = studio.0.len() + other.as_ref().map_or(0, |(groups, _)| groups.len());
    let singles = if albums_read < limit {
        Some(tier_groups(client, &artist.mbid, Tier::Single, SINGLES_MAX).await?)
    } else {
        None
    };
    Ok(discography_from(
        artist, others, studio, other, singles, limit,
    ))
}

async fn discography_with(
    client: &MusicBrainzClient,
    name: &str,
    chosen: Option<&str>,
    limit: usize,
) -> Result<ArtistAlbums, MetadataError> {
    let found = named_artists(
        name,
        search_artists_with(client, name, FILTER_ARTISTS).await?,
    );
    let (artist, others) = match pick_artist(found, chosen) {
        Ok(picked) => picked,
        Err(found) if found.is_empty() => return Ok(ArtistAlbums::NoArtist),
        Err(found) => {
            return Ok(ArtistAlbums::NotAmong(
                found.into_iter().map(artist_summary).collect(),
            ))
        }
    };
    Ok(ArtistAlbums::Found(
        load_artist_discography(client, artist, others, limit).await?,
    ))
}

async fn fetch_release(
    client: &MusicBrainzClient,
    release_id: &str,
) -> Result<Release, MetadataError> {
    with_retry("MusicBrainz album fetch", || async {
        Release::fetch()
            .id(release_id)
            .with_recordings()
            .with_artist_credits()
            .with_release_groups()
            .with_isrcs()
            .execute_with_client(client)
            .await
    })
    .await
}

async fn fetch_recording(
    client: &MusicBrainzClient,
    mbid: &str,
) -> Result<Recording, MetadataError> {
    with_retry("MusicBrainz recording fetch", || async {
        Recording::fetch()
            .id(mbid)
            .with_artists()
            .execute_with_client(client)
            .await
    })
    .await
}

/// Fetches a release (album) by its ID and returns it with its full tracklist.
pub async fn find_album(release_id: &str) -> Result<AlbumWithTracks, MetadataError> {
    let release = fetch_release(musicbrainz_client(), release_id).await?;
    Ok(album_from_release(release))
}

/// Fetches a release (album) by its ID and returns a full `CatalogAlbumDetail`
/// with primary artist MBIDs populated on the album and each track.
pub async fn find_catalog_album_detail(
    release_id: &str,
) -> Result<CatalogAlbumDetail, MetadataError> {
    let release = fetch_release(musicbrainz_client(), release_id).await?;
    Ok(catalog_album_detail_from_release(release))
}

/// Returns true when a MusicBrainz medium format represents non-audio video or
/// data-only media (DVD-Video, Blu-ray, VCD, LaserDisc, VHS, CD-ROM, Data CD, etc.)
/// so bonus video discs do not inflate audio album tracklists.
///
/// Explicitly preserves audio-only high-resolution formats like `DVD-Audio`,
/// `Blu-ray Audio`, and `SACD`.
pub(crate) fn is_non_audio_medium_format(format: Option<&str>) -> bool {
    let Some(raw) = format.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();

    // High-resolution audio formats that contain "dvd" or "blu-ray" in their names.
    if lower.contains("dvd-audio")
        || lower.contains("dvd audio")
        || lower.contains("blu-ray audio")
        || lower.contains("bluray audio")
        || lower.contains("pure audio")
    {
        return false;
    }

    lower.contains("dvd")
        || lower.contains("blu-ray")
        || lower.contains("bluray")
        || lower == "bd-r"
        || lower == "bd-rom"
        || lower == "vcd"
        || lower == "svcd"
        || lower.contains("video cd")
        || lower.contains("video")
        || lower.contains("laserdisc")
        || lower.contains("laser disc")
        || lower == "vhs"
        || lower == "s-vhs"
        || lower.contains("betamax")
        || lower.contains("betacam")
        || lower == "umd"
        || lower == "ced"
        || lower == "hi8"
        || lower == "video8"
        || lower == "minidv"
        || lower.contains("data cd")
        || lower.contains("cd-rom")
        || lower.contains("cdrom")
        || lower == "cd-i"
        || lower.contains("floppy")
}

/// Older releases may have no video flag. Only an explicit video is excluded.
pub(crate) fn is_audio_recording(video: Option<bool>) -> bool {
    video != Some(true)
}

/// One audio track of a release and the disc it is on.
struct Placed<'a> {
    disc: u32,
    track: &'a MediaTrack,
    recording: &'a Recording,
}

impl<'a> Placed<'a> {
    /// As printed on the release, else as the recording is called.
    fn title(&self) -> &'a str {
        match self.track.title.as_str() {
            "" => &self.recording.title,
            printed => printed,
        }
    }

    fn credit(&self, release: &'a Release) -> &'a Option<Vec<ArtistCredit>> {
        let given = |credit: &&Option<Vec<ArtistCredit>>| credit.iter().any(|c| !c.is_empty());
        [&self.track.artist_credit, &self.recording.artist_credit]
            .into_iter()
            .find(given)
            .unwrap_or(&release.artist_credit)
    }

    fn length(&self) -> Option<u32> {
        self.track.length.or(self.recording.length)
    }
}

/// The audio tracks of `release` by disc and position. Video discs, data discs and video
/// recordings are left out.
fn audio_tracks(release: &Release) -> Vec<Placed<'_>> {
    let mut tracks: Vec<Placed> = (release.media.iter().flatten().enumerate())
        .filter(|(_, medium)| !is_non_audio_medium_format(medium.format.as_deref()))
        .flat_map(|(at, medium)| {
            let disc = medium.position.unwrap_or(at as u32 + 1);
            (medium.tracks.iter().flatten()).filter_map(move |track| {
                let recording = track.recording.as_ref()?;
                is_audio_recording(recording.video).then_some(Placed {
                    disc,
                    track,
                    recording,
                })
            })
        })
        .collect();
    tracks.sort_by_key(|placed| (placed.disc, placed.track.position));
    tracks
}

/// The row of one track of `release`, and the MBID of its first artist.
fn release_track(release: &Release, placed: &Placed) -> (Track, Option<String>) {
    let credit = placed.credit(release);
    let track = Track {
        id: placed.recording.id.clone(),
        title: placed.title().to_string(),
        artist: credited_artist(credit),
        album_id: Some(release.id.clone()),
        album_title: Some(release.title.clone()),
        release_date: release.date.as_ref().map(|d| d.0.clone()),
        duration: format_duration(&placed.length()),
        mbid: Some(placed.recording.id.clone()),
        release_mbid: Some(release.id.clone()),
        key: CatalogKey::track(&release.id, &placed.track.id).map(|key| key.to_string()),
        disc: Some(placed.disc),
        position: Some(placed.track.position),
    };
    (track, primary_artist_mbid(credit))
}

fn release_album(release: &Release) -> Album {
    let group = release.release_group.as_ref();
    Album {
        id: release.id.clone(),
        title: release.title.clone(),
        artist: credited_artist(&release.artist_credit),
        release_date: release.date.as_ref().map(|d| d.0.clone()),
        mbid: Some(release.id.clone()),
        cover_url: None,
        release_types: group.and_then(release_types),
        first_release_date: group
            .and_then(|g| given(g.first_release_date.as_ref().map(|d| d.0.clone()))),
    }
}

fn catalog_album_detail_from_release(release: Release) -> CatalogAlbumDetail {
    let group_mbid = release
        .release_group
        .as_ref()
        .and_then(|g| given(Some(g.id.clone())));
    let tracks: Vec<CatalogTrack> = audio_tracks(&release)
        .iter()
        .map(|placed| {
            let (track, artist_id) = release_track(&release, placed);
            let mut row = CatalogTrack::from_mb_track(track, None);
            row.artist_id = artist_id;
            row.release_group_mbid = group_mbid.clone();
            row
        })
        .collect();

    let mut album = CatalogAlbum::from_mb_album(release_album(&release));
    album.artist_id = primary_artist_mbid(&release.artist_credit);
    album.track_count = (!tracks.is_empty()).then_some(tracks.len() as u32);
    album.release_group_mbid = group_mbid;
    album.format = format_audio_media_summary(&audio_media(&release));
    album.country = trimmed(release.country);
    album.edition = trimmed(release.disambiguation);
    CatalogAlbumDetail { album, tracks }
}

/// `find_album`'s answer from the release it fetched.
fn album_from_release(release: Release) -> AlbumWithTracks {
    let tracks = audio_tracks(&release)
        .iter()
        .map(|placed| release_track(&release, placed).0)
        .collect();
    AlbumWithTracks {
        album: release_album(&release),
        tracks,
    }
}

/// Extracts a 4-digit release year (`YYYY`) from a MusicBrainz date string.
fn extract_year(date: Option<&str>) -> Option<String> {
    let raw = date?.trim();
    if raw.len() >= 4 && raw.as_bytes()[..4].iter().all(u8::is_ascii_digit) {
        Some(raw[..4].to_string())
    } else {
        None
    }
}

/// Summarizes the audio media formats of a release (e.g. `"CD"`, `"2xCD"`,
/// `"Digital Media"`, `"CD + 12\" Vinyl"`).
fn format_audio_media_summary(audio_media: &[&Media]) -> Option<String> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for m in audio_media {
        let Some(fmt) = m.format.as_deref().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        if let Some((_, count)) = counts.iter_mut().find(|(name, _)| name.eq_ignore_ascii_case(fmt))
        {
            *count += 1;
        } else {
            counts.push((fmt.to_string(), 1));
        }
    }
    if counts.is_empty() {
        return None;
    }
    let summary = counts
        .into_iter()
        .map(|(name, n)| if n > 1 { format!("{n}x{name}") } else { name })
        .collect::<Vec<_>>()
        .join(" + ");
    Some(summary)
}

fn audio_track_count_for_medium(medium: &Media) -> u32 {
    if is_non_audio_medium_format(medium.format.as_deref()) {
        return 0;
    }
    if let Some(tracks) = medium.tracks.as_deref() {
        tracks
            .iter()
            .filter(|t| is_audio_recording(t.recording.as_ref().and_then(|rec| rec.video)))
            .count() as u32
    } else {
        medium.track_count
    }
}

fn format_preference_rank(format: Option<&str>) -> u8 {
    let Some(f) = format.map(|s| s.to_ascii_lowercase()) else {
        return 5;
    };
    if f.contains("digital") {
        0
    } else if f == "cd" || f.ends_with("xcd") || f.contains("cd") {
        1
    } else if f.contains("vinyl") {
        2
    } else if f.contains("sacd") || f.contains("dvd-audio") || f.contains("blu-ray audio") {
        3
    } else {
        4
    }
}

fn country_preference_rank(country: Option<&str>) -> u8 {
    match country.map(str::trim) {
        Some("XW") => 0,
        Some("US") => 1,
        Some("GB") => 2,
        Some("XE") => 3,
        Some(c) if !c.is_empty() => 4,
        _ => 5,
    }
}

/// The official audio pressings among `releases`, best match first: earliest year, then fewest
/// tracks. Releases with no status count only when none is official, bootlegs and promotions
/// never. Video and data discs are not counted. Releases that show the same facts are one.
fn editions_from_releases(
    releases: Vec<Release>,
    release_group_id: Option<&str>,
) -> Vec<AlbumEdition> {
    let any_official_audio = releases.iter().any(|r| {
        r.status == Some(ReleaseStatus::Official)
            && r.media
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(audio_track_count_for_medium)
                .sum::<u32>()
                > 0
    });

    let mut editions: Vec<AlbumEdition> = releases
        .into_iter()
        .filter_map(|r| {
            let status_ok = r.status == Some(ReleaseStatus::Official)
                || (!any_official_audio && r.status.is_none());
            let audio_media = audio_media(&r);
            let track_count: u32 = audio_media
                .iter()
                .map(|m| audio_track_count_for_medium(m))
                .sum();
            let title = r.title.trim().to_string();
            if !status_ok || track_count == 0 || title.is_empty() {
                return None;
            }
            let format = format_audio_media_summary(&audio_media);
            Some(AlbumEdition {
                id: r.id,
                title,
                year: extract_year(r.date.as_ref().map(|d| d.0.as_str())),
                country: trimmed(r.country),
                disambiguation: trimmed(r.disambiguation),
                track_count,
                format,
                release_group_id: release_group_id.map(str::to_string),
                date: trimmed(r.date.map(|d| d.0)),
                barcode: trimmed(r.barcode),
            })
        })
        .collect();

    editions.sort_by_cached_key(|e| {
        (
            e.year.is_none(),
            e.year.clone(),
            e.track_count,
            e.disambiguation.is_some(),
            fold_search_text(&e.title),
            format_preference_rank(e.format.as_deref()),
            country_preference_rank(e.country.as_deref()),
            e.date.is_none(),
            e.date.clone(),
            e.id.clone(),
        )
    });
    let mut shown = HashSet::new();
    editions.retain(|e| {
        shown.insert((
            e.title.clone(),
            e.date.clone(),
            e.country.clone(),
            e.format.clone(),
            e.barcode.clone(),
            e.disambiguation.clone(),
            e.track_count,
        ))
    });
    editions
}

/// The discs of `release` that hold music.
fn audio_media(release: &Release) -> Vec<&Media> {
    release
        .media
        .iter()
        .flatten()
        .filter(|m| !is_non_audio_medium_format(m.format.as_deref()))
        .collect()
}

/// None for a text MusicBrainz leaves empty or blank.
fn trimmed(text: Option<String>) -> Option<String> {
    given(text.map(|t| t.trim().to_string()))
}

/// Pages of releases read for the pressings of one album, 100 releases at most on each.
const EDITION_PAGES: usize = 5;

/// Up to `pages` pages of the releases `query` browses, and whether that is all of them.
async fn browse_releases(
    client: &MusicBrainzClient,
    operation_name: &str,
    pages: usize,
    query: &BrowseQuery<Release>,
) -> Result<(Vec<Release>, bool), MetadataError> {
    let mut releases = Vec::new();
    for _ in 0..pages {
        let offset = u16::try_from(releases.len()).expect("a few pages fit an offset");
        let page = with_retry(operation_name, || {
            let mut query = query.clone();
            async move {
                query
                    .limit(100)
                    .offset(offset)
                    .execute_with_client(client)
                    .await
            }
        })
        .await?;
        let empty = page.entities.is_empty();
        releases.extend(page.entities);
        if empty || releases.len() >= usize::try_from(page.count).unwrap_or(0) {
            return Ok((releases, true));
        }
    }
    Ok((releases, false))
}

/// Fetches available official audio editions from MusicBrainz for `id` (which may be
/// either a MusicBrainz release MBID or a release-group MBID).
pub async fn find_album_editions(id: &str) -> Result<Vec<AlbumEdition>, MetadataError> {
    find_album_editions_with(musicbrainz_client(), id).await
}

async fn find_album_editions_with(
    client: &MusicBrainzClient,
    id: &str,
) -> Result<Vec<AlbumEdition>, MetadataError> {
    let Ok(parsed) = uuid::Uuid::parse_str(id.trim()) else {
        return Ok(Vec::new());
    };
    let canonical = parsed.hyphenated().to_string();

    // First try treating `id` as a Release MBID to resolve its parent ReleaseGroup.
    let rg_id = match with_retry("MusicBrainz release group lookup", || {
        let rid = canonical.clone();
        async move {
            Release::fetch()
                .id(&rid)
                .with_release_groups()
                .execute_with_client(client)
                .await
        }
    })
    .await
    {
        Ok(rel) if !rel.id.trim().is_empty() => rel
            .release_group
            .map(|rg| rg.id)
            .filter(|id| !id.trim().is_empty())
            .unwrap_or_else(|| canonical.clone()),
        Ok(_) | Err(MetadataError::NotFound { .. }) => canonical,
        Err(e) => return Err(e),
    };

    find_album_editions_for_release_group_with(client, &rg_id).await
}

async fn find_album_editions_for_release_group_with(
    client: &MusicBrainzClient,
    release_group_id: &str,
) -> Result<Vec<AlbumEdition>, MetadataError> {
    let mut query = Release::browse();
    query.by_release_group(release_group_id).with_medias();
    let (releases, _) = browse_releases(
        client,
        "MusicBrainz release-group editions",
        EDITION_PAGES,
        &query,
    )
    .await?;

    Ok(editions_from_releases(releases, Some(release_group_id)))
}

/// Resolves a MusicBrainz release group by `artist` and `title` (useful for Deezer
/// or local Navidrome albums without a release MBID) and returns its official audio editions.
pub async fn find_album_editions_by_artist_title(
    artist: &str,
    title: &str,
) -> Result<Vec<AlbumEdition>, MetadataError> {
    find_album_editions_by_artist_title_with(musicbrainz_client(), artist, title).await
}

fn contains_word_sequence(haystack: &[&str], needle: &[&str]) -> bool {
    !needle.is_empty()
        && needle.len() <= haystack.len()
        && haystack.windows(needle.len()).any(|w| w == needle)
}

fn edition_title_matches(rg_title: &str, target_title: &str) -> bool {
    if rg_title.is_empty() || target_title.is_empty() {
        return false;
    }
    if rg_title == target_title {
        return true;
    }
    let rg_tokens: Vec<&str> = rg_title.split_whitespace().collect();
    let target_tokens: Vec<&str> = target_title.split_whitespace().collect();
    if rg_tokens.is_empty() || target_tokens.is_empty() {
        return false;
    }
    let shorter_len = rg_title.len().min(target_title.len());
    if shorter_len >= 3
        && (contains_word_sequence(&rg_tokens, &target_tokens)
            || contains_word_sequence(&target_tokens, &rg_tokens))
    {
        return true;
    }
    let rg_set: HashSet<&str> = rg_tokens.iter().copied().collect();
    let target_set: HashSet<&str> = target_tokens.iter().copied().collect();
    let shared = rg_set.intersection(&target_set).count();
    let union = rg_set.union(&target_set).count();
    shared >= 2 && shared * 2 >= union
}

fn edition_artist_matches(rg_artist: &str, target_artist: &str) -> bool {
    if target_artist.is_empty() {
        return true;
    }
    if rg_artist.is_empty() {
        return false;
    }
    if rg_artist == target_artist {
        return true;
    }
    let rg_tokens: Vec<&str> = rg_artist.split_whitespace().collect();
    let target_tokens: Vec<&str> = target_artist.split_whitespace().collect();
    if rg_tokens.is_empty() || target_tokens.is_empty() {
        return false;
    }
    let shorter_len = rg_artist.len().min(target_artist.len());
    if shorter_len >= 3
        && (contains_word_sequence(&rg_tokens, &target_tokens)
            || contains_word_sequence(&target_tokens, &rg_tokens))
    {
        return true;
    }
    let rg_set: HashSet<&str> = rg_tokens.iter().copied().collect();
    let target_set: HashSet<&str> = target_tokens.iter().copied().collect();
    let shared = rg_set.intersection(&target_set).count();
    let union = rg_set.union(&target_set).count();
    shared >= 2 && shared * 2 >= union
}

async fn find_album_editions_by_artist_title_with(
    client: &MusicBrainzClient,
    artist: &str,
    title: &str,
) -> Result<Vec<AlbumEdition>, MetadataError> {
    let artist_trimmed = bound_query(artist);
    let title_trimmed = bound_query(title);
    if artist_trimmed.is_empty() || title_trimmed.is_empty() {
        return Ok(Vec::new());
    }

    // Prefer the canonical edition-stripped title when searching for the parent release group
    // (e.g. "Abbey Road (2009 Remaster)" -> "abbey road") so we find the whole release group.
    let base_title = canonical_album_key(title_trimmed);
    let lookup_title = if !base_title.is_empty() {
        base_title.as_str()
    } else {
        title_trimmed
    };

    let by_artist = Some((artist_trimmed, &[][..]));
    let search_results = with_retry("MusicBrainz release-group search for editions", || {
        let search_query = titled_query("releasegroup", lookup_title, "artist", by_artist);
        async move {
            ReleaseGroup::search(search_query)
                .limit(15)
                .with_releases()
                .execute_with_client(client)
                .await
        }
    })
    .await?;

    let target_artist = canonical_artist_key(artist_trimmed);
    let target_title = {
        let key = canonical_album_key(title_trimmed);
        if key.is_empty() {
            fold_search_text(title_trimmed)
        } else {
            key
        }
    };
    if target_title.is_empty() {
        return Ok(Vec::new());
    }

    let best_rg = search_results
        .entities
        .into_iter()
        .filter(|rg| {
            matches!(
                rg.primary_type,
                Some(ReleaseGroupPrimaryType::Album | ReleaseGroupPrimaryType::Ep) | None
            )
        })
        .filter(|rg| {
            let rg_artist = canonical_artist_key(&credited_artist(&rg.artist_credit));
            let rg_title = {
                let key = canonical_album_key(&rg.title);
                if key.is_empty() {
                    fold_search_text(&rg.title)
                } else {
                    key
                }
            };
            edition_title_matches(&rg_title, &target_title)
                && (target_artist.is_empty() || edition_artist_matches(&rg_artist, &target_artist))
        })
        .max_by(|a, b| {
            let score_rg = |rg: &ReleaseGroup| -> i32 {
                let mut s = 0;
                let rg_artist = canonical_artist_key(&credited_artist(&rg.artist_credit));
                let rg_title = {
                    let key = canonical_album_key(&rg.title);
                    if key.is_empty() {
                        fold_search_text(&rg.title)
                    } else {
                        key
                    }
                };
                if !target_artist.is_empty() && !rg_artist.is_empty() {
                    if rg_artist == target_artist {
                        s += 40;
                    } else if rg_artist.contains(&target_artist)
                        || target_artist.contains(&rg_artist)
                    {
                        s += 20;
                    }
                }
                if rg_title == target_title {
                    s += 50;
                } else if rg_title.contains(&target_title) || target_title.contains(&rg_title) {
                    s += 20;
                }
                if rg.primary_type == Some(ReleaseGroupPrimaryType::Album)
                    && rg.secondary_types.is_empty()
                {
                    s += 15;
                }
                s + rg.releases.as_deref().map_or(0, |r| r.len().min(20) as i32)
            };
            score_rg(a).cmp(&score_rg(b))
        });

    let Some(rg) = best_rg else {
        return Ok(Vec::new());
    };
    if rg.id.trim().is_empty() {
        return Ok(Vec::new());
    }
    find_album_editions_for_release_group_with(client, &rg.id).await
}

/// An artist a MusicBrainz artist search found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArtistMatch {
    pub mbid: String,
    pub name: String,
    pub sort_name: String,
    pub disambiguation: Option<String>,
    /// MusicBrainz's name for the artist type; None when it gives none or
    /// one musicbrainz_rs does not know.
    pub artist_type: Option<String>,
    pub country: Option<String>,
    pub begin: Option<String>,
    pub end: Option<String>,
    /// Other names MusicBrainz knows the artist by, such as a romanised one.
    /// Kept out of the tool answers, which show the artist as before.
    #[serde(skip)]
    pub aliases: Vec<String>,
}

/// The recording a recording's releases were looked up for.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordingInfo {
    pub mbid: String,
    pub title: String,
    /// The artist credit; None when MusicBrainz sent none.
    pub artist: Option<String>,
    pub duration_s: Option<u32>,
    pub disambiguation: Option<String>,
    pub first_release_date: Option<String>,
}

/// The release group a release belongs to.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReleaseGroupInfo {
    pub mbid: String,
    pub title: String,
    /// As `release_types` gives them.
    pub release_types: Option<Vec<String>>,
    pub first_release_date: Option<String>,
}

/// A release a recording is on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordingRelease {
    pub mbid: String,
    pub title: String,
    pub date: Option<String>,
    pub country: Option<String>,
    /// MusicBrainz's name for the release status; None when it gives none or
    /// one musicbrainz_rs does not know.
    pub status: Option<String>,
    pub release_group: Option<ReleaseGroupInfo>,
}

/// A recording and one page of the releases it is on.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RecordingReleases {
    pub recording: RecordingInfo,
    /// Every release the recording is on, not only this page's.
    pub release_count: u32,
    pub releases: Vec<RecordingRelease>,
}

/// Searches MusicBrainz for artists by name or alias.
pub async fn search_artists(query: &str, limit: u8) -> Result<Vec<ArtistMatch>, MetadataError> {
    search_artists_with(musicbrainz_client(), query, limit).await
}

async fn search_artists_with(
    client: &MusicBrainzClient,
    query: &str,
    limit: u8,
) -> Result<Vec<ArtistMatch>, MetadataError> {
    let found = with_retry("MusicBrainz artist search", || {
        let search_query = artist_search_query(query);
        async move {
            Artist::search(search_query)
                .limit(limit)
                .execute_with_client(client)
                .await
        }
    })
    .await?;
    Ok(found.entities.into_iter().map(artist_match).collect())
}

/// The MBID of the one artist whose name or alias equals `name` once folded;
/// None for no such artist or for several distinct ones, so a near name like
/// "Fishmans+" never stands in for "Fishmans".
pub fn exact_artist(name: &str, found: &[ArtistMatch]) -> Option<String> {
    let wanted = fold_name(name);
    let mut hits = found
        .iter()
        .filter(|m| {
            fold_name(&m.name) == wanted || m.aliases.iter().any(|a| fold_name(a) == wanted)
        })
        .map(|m| m.mbid.as_str());
    let first = hits.next()?;
    hits.all(|mbid| mbid == first).then(|| first.to_string())
}

/// The MusicBrainz web service root: `MUSICBRAINZ_HOST` is reached over
/// http, as musicbrainz_rs reaches it.
fn web_base(host: Option<String>) -> String {
    match host.as_deref().map(str::trim).filter(|h| !h.is_empty()) {
        Some(host) => format!("http://{host}"),
        None => "https://musicbrainz.org".to_string(),
    }
}

fn genre_list(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Every genre name MusicBrainz knows, one request.
pub async fn genre_names() -> Result<Vec<String>, MetadataError> {
    genre_names_at(&web_base(std::env::var("MUSICBRAINZ_HOST").ok())).await
}

async fn genre_names_at(base: &str) -> Result<Vec<String>, MetadataError> {
    let service = Service::Musicbrainz;
    let url = format!("{base}/ws/2/genre/all?fmt=txt");
    crate::http::mb_rate_limit().await;
    let unavailable = |raw: String| MetadataError::Unavailable {
        service,
        status: None,
        raw: cut_chars(raw, RAW_MAX_CHARS),
    };
    let client = crate::http::build_client(crate::polite::USER_AGENT);
    let response = client
        .get(&url)
        .send()
        .await
        .map_err(|e| unavailable(e.without_url().to_string()))?;
    let status = response.status();
    let body = response
        .text()
        .await
        .map_err(|e| unavailable(e.without_url().to_string()))?;
    if !status.is_success() {
        return Err(MetadataError::Rejected {
            service,
            status: Some(status.as_u16()),
            raw: cut_chars(body, RAW_MAX_CHARS),
        });
    }
    // An empty answer or a proxy's HTML page is no genre list. As an error it
    // is not cached for the 30 days a list is.
    let unreadable = |raw: String| MetadataError::Unreadable {
        service,
        status: Some(status.as_u16()),
        raw: cut_chars(raw, RAW_MAX_CHARS),
    };
    if body.trim().is_empty() {
        return Err(unreadable("MusicBrainz answered no genres".into()));
    }
    if body.trim_start().starts_with('<') {
        return Err(unreadable(body));
    }
    Ok(genre_list(&body))
}

/// The recording `mbid` and the page of releases it is on that starts at
/// `offset`. MusicBrainz answers at most 100 releases per page
/// (musicbrainz.org/doc/MusicBrainz_API "Browse").
pub async fn recording_releases(
    mbid: &str,
    offset: u16,
    limit: u8,
) -> Result<RecordingReleases, MetadataError> {
    let client = musicbrainz_client();
    let recording = fetch_recording(client, mbid).await?;
    let page = with_retry("MusicBrainz recording releases", || async {
        Release::browse()
            .by_recording(mbid)
            .with_release_groups()
            .limit(limit)
            .offset(offset)
            .execute_with_client(client)
            .await
    })
    .await?;
    recording_releases_from(recording, page)
}

fn artist_match(a: Artist) -> ArtistMatch {
    let life_span = a.life_span.unwrap_or_default();
    ArtistMatch {
        mbid: a.id,
        name: a.name,
        sort_name: a.sort_name,
        disambiguation: given(Some(a.disambiguation)),
        artist_type: a
            .artist_type
            .filter(|t| *t != ArtistType::UnrecognizedArtistType)
            .map(|t| serde_name(&t)),
        country: given(a.country),
        begin: given(life_span.begin.map(|d| d.0)),
        end: given(life_span.end.map(|d| d.0)),
        aliases: a
            .aliases
            .unwrap_or_default()
            .into_iter()
            .map(|alias| alias.name)
            .collect(),
    }
}

fn recording_releases_from(
    recording: Recording,
    page: BrowseResult<Release>,
) -> Result<RecordingReleases, MetadataError> {
    let Ok(release_count) = u32::try_from(page.count) else {
        return Err(MetadataError::Unreadable {
            service: Service::Musicbrainz,
            status: None,
            raw: "MusicBrainz answered a negative release count".into(),
        });
    };
    Ok(RecordingReleases {
        recording: RecordingInfo {
            artist: format_artist_credit(&recording.artist_credit),
            mbid: recording.id,
            title: recording.title,
            duration_s: recording.length.map(|ms| ms / 1000).filter(|&s| s > 0),
            disambiguation: given(recording.disambiguation),
            first_release_date: given(recording.first_release_date.map(|d| d.0)),
        },
        release_count,
        releases: page
            .entities
            .into_iter()
            .map(|r| RecordingRelease {
                mbid: r.id,
                title: r.title,
                date: given(r.date.map(|d| d.0)),
                country: given(r.country),
                status: r
                    .status
                    .filter(|s| *s != ReleaseStatus::UnrecognizedReleaseStatus)
                    .map(|s| serde_name(&s)),
                release_group: r.release_group.map(|g| ReleaseGroupInfo {
                    release_types: release_types(&g),
                    mbid: g.id,
                    title: g.title,
                    first_release_date: given(g.first_release_date.map(|d| d.0)),
                }),
            })
            .collect(),
    })
}

/// The release group's primary type (when it has one), then its secondary
/// types, by MusicBrainz's names for them. None when musicbrainz_rs does not
/// know one of them: it reads such a type as an `Unrecognized*` variant,
/// which does not carry MusicBrainz's name. None also when the group has no
/// type at all: a release group "can have" a primary type
/// (musicbrainz.org/doc/Release_Group/Type, "Description"), and one that
/// fits no other is given "Other" ("Any release that does not fit or can't
/// decisively be placed in any of the categories above"), so a group with
/// none is one whose type no editor set, not one known to have none.
/// musicbrainz_rs reads a missing or null "primary-type" as None and a
/// missing "secondary-types" as empty (`ReleaseGroup` is
/// `#[serde(default)]`, src/entity/release_group.rs:18-37).
fn release_types(group: &ReleaseGroup) -> Option<Vec<String>> {
    if group.primary_type == Some(ReleaseGroupPrimaryType::UnrecognizedReleaseGroupPrimaryType)
        || group
            .secondary_types
            .contains(&ReleaseGroupSecondaryType::UnrecognizedReleaseGroupSecondaryType)
        || (group.primary_type.is_none() && group.secondary_types.is_empty())
    {
        return None;
    }
    let primary = group.primary_type.iter().map(serde_name);
    Some(
        primary
            .chain(group.secondary_types.iter().map(serde_name))
            .collect(),
    )
}

/// The name serde gives a musicbrainz_rs type variant, which is MusicBrainz's
/// name for every variant other than the `Unrecognized*` ones.
fn serde_name(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        other => unreachable!("musicbrainz_rs type variants serialize to their name: {other:?}"),
    }
}

/// None for a text MusicBrainz leaves empty.
fn given(text: Option<String>) -> Option<String> {
    text.filter(|t| !t.is_empty())
}

pub struct MusicBrainzProvider {
    client: Cow<'static, MusicBrainzClient>,
    cache: Option<Arc<dyn KnowledgeCache>>,
}

impl MusicBrainzProvider {
    pub fn new() -> Self {
        Self {
            client: Cow::Borrowed(musicbrainz_client()),
            cache: None,
        }
    }
}

impl Default for MusicBrainzProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait::async_trait]
impl crate::traits::MusicBrainzLookup for MusicBrainzProvider {
    async fn search_artists(
        &self,
        name: &str,
        limit: u8,
    ) -> Result<Vec<ArtistMatch>, MetadataError> {
        search_artists(name, limit).await
    }

    async fn genre_names(&self) -> Result<Vec<String>, MetadataError> {
        genre_names().await
    }
}

#[async_trait::async_trait]
impl crate::MetadataProvider for MusicBrainzProvider {
    async fn search_albums(
        &self,
        artist: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchResult>, MetadataError> {
        let artist_opt = artist.map(String::from);
        search(&artist_opt, query, SearchType::Album, limit.min(100) as u8).await
    }

    async fn search_tracks(
        &self,
        artist: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchResult>, MetadataError> {
        let artist_opt = artist.map(String::from);
        search(&artist_opt, query, SearchType::Track, limit.min(100) as u8).await
    }

    async fn search_studio_tracks(
        &self,
        artist: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchResult>, MetadataError> {
        search_with_options(artist, query, SearchType::Track, limit.min(100) as u8, true).await
    }

    async fn get_album(&self, id: &str) -> Result<AlbumWithTracks, MetadataError> {
        find_album(id).await
    }

    async fn get_album_editions(&self, id: &str) -> Result<Vec<AlbumEdition>, MetadataError> {
        find_album_editions(id).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(mbid: &str, name: &str, aliases: &[&str]) -> ArtistMatch {
        ArtistMatch {
            mbid: mbid.into(),
            name: name.into(),
            sort_name: name.into(),
            disambiguation: None,
            artist_type: None,
            country: None,
            begin: None,
            end: None,
            aliases: aliases.iter().map(|a| a.to_string()).collect(),
        }
    }

    #[test]
    fn an_artist_resolves_only_on_one_exact_name_or_alias() {
        let fishmans = [
            found("dc436953-1dc3-437d-9656-da401a0e9134", "Fishmans+", &[]),
            found(
                "d0f25f16-7782-42e8-8047-c16a1cb2b450",
                "フィッシュマンズ",
                &["Fishmans"],
            ),
        ];
        assert_eq!(
            exact_artist("Fishmans", &fishmans).as_deref(),
            Some("d0f25f16-7782-42e8-8047-c16a1cb2b450")
        );
        let sleep = [
            found("aaaaaaaa-0000-4000-8000-000000000001", "Sleep", &[]),
            found("aaaaaaaa-0000-4000-8000-000000000002", "Sleep", &[]),
        ];
        assert_eq!(exact_artist("Sleep", &sleep), None);
        assert_eq!(exact_artist("Fishman", &fishmans), None);
    }

    #[test]
    fn aliases_come_from_the_search_answer() {
        let body: serde_json::Value = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/artist_search_arvo_part.json"
        ))
        .unwrap();
        let a: Artist = serde_json::from_value(body["artists"][0].clone()).unwrap();
        let m = artist_match(a);
        assert!(m.aliases.contains(&"Arvo Part".to_string()));
        assert_eq!(
            exact_artist("arvo part", &[m]).as_deref(),
            Some("ae0b2424-d4c5-4c54-82ac-fe3be5453270")
        );
    }

    #[test]
    fn the_genre_list_is_one_genre_per_line_from_the_mirror_when_set() {
        assert_eq!(
            genre_list(include_str!("fixtures/musicbrainz/genres.txt")).len(),
            10
        );
        assert_eq!(web_base(None), "https://musicbrainz.org");
        assert_eq!(web_base(Some("stubs:5050".into())), "http://stubs:5050");
    }

    #[tokio::test]
    async fn only_a_listed_genre_answer_is_a_genre_list() {
        use crate::test_http::{serve, Reply};
        let reply = |status, body: &str| Reply {
            status,
            body: body.into(),
        };
        let (base, _) = serve(vec![
            reply(404, "Not Found"),
            reply(200, ""),
            reply(
                200,
                "<!DOCTYPE html><html><body>Checking your browser</body></html>",
            ),
            reply(200, include_str!("fixtures/musicbrainz/genres.txt")),
        ]);
        assert!(matches!(
            genre_names_at(&base).await,
            Err(MetadataError::Rejected {
                status: Some(404),
                ..
            })
        ));
        assert!(matches!(
            genre_names_at(&base).await,
            Err(MetadataError::Unreadable { .. })
        ));
        assert!(matches!(
            genre_names_at(&base).await,
            Err(MetadataError::Unreadable { .. })
        ));
        assert_eq!(genre_names_at(&base).await.unwrap().len(), 10);
    }

    #[tokio::test]
    async fn musicbrainz_errors_keep_their_kind() {
        let mb_error: musicbrainz_rs::entity::api::MusicbrainzError =
            serde_json::from_value(serde_json::json!({"error": "Invalid mbid.", "help": "For usage, please see: https://musicbrainz.org/development/mmd"})).unwrap();
        let parse = serde_json::from_str::<u8>("x").unwrap_err();
        // A server that closes every connection unanswered: the port stays
        // bound for the test, so nothing else can take it and answer.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for connection in listener.incoming() {
                drop(connection);
            }
        });
        let dropped = reqwest::get(format!("http://{addr}")).await.unwrap_err();
        let kinds: Vec<&str> = [
            musicbrainz_rs::Error::NotFound("q".into()),
            musicbrainz_rs::Error::MusicbrainzError("q".into(), mb_error),
            musicbrainz_rs::Error::MaxRetriesExceeded,
            musicbrainz_rs::Error::SerdeJsonError(parse),
            musicbrainz_rs::Error::ReqwestError(dropped),
        ]
        .into_iter()
        .map(|e| match MetadataError::from(e) {
            MetadataError::NotFound { .. } => "not_found",
            MetadataError::Rejected { .. } => "rejected",
            MetadataError::RateLimited { .. } => "rate_limited",
            MetadataError::Unreadable { .. } => "unreadable",
            MetadataError::Unavailable { .. } => "unavailable",
        })
        .collect();
        assert_eq!(
            kinds,
            [
                "not_found",
                "rejected",
                "rate_limited",
                "unreadable",
                "unavailable"
            ]
        );
    }

    #[test]
    fn musicbrainz_busy_past_the_clients_retries_is_said_in_soulbeets_words() {
        let e = MetadataError::from(musicbrainz_rs::Error::MaxRetriesExceeded);
        assert_eq!(e.to_string(), "MusicBrainz is busy. Try again shortly.");
        // The client's own text stays the cause.
        let f = e.failure(shared::failure::Stage::Metadata, e.to_string());
        assert_eq!(
            f.cause.map(|c| c.raw),
            Some(musicbrainz_rs::Error::MaxRetriesExceeded.to_string())
        );
    }

    /// GET https://musicbrainz.org/ws/2/recording/4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8?inc=artists&fmt=json
    const RECORDING: &str = r#"{"title":"Silent Night","length":149000,"video":false,"first-release-date":"1995","id":"4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8","disambiguation":"","artist-credit":[{"artist":{"disambiguation":"","country":"US","sort-name":"Crosby, Bing","type-id":"b6e035f4-3ce9-331c-97df-83397230b0df","name":"Bing Crosby","id":"2437980f-513a-44fc-80f1-b90d9d7fcf8f","type":"Person"},"name":"Bing Crosby","joinphrase":""}]}"#;
    /// GET https://musicbrainz.org/ws/2/release?recording=4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8&inc=release-groups&limit=2&offset=0&fmt=json
    const RELEASES: &str = r#"{"release-count":1,"release-offset":0,"releases":[{"id":"317d1e85-3f9e-463e-939b-bebf47aa2178","title":"White Christmas","status":"Official","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","date":"1995","country":"GB","disambiguation":"","quality":"normal","release-group":{"primary-type-id":"f529b476-6e62-324f-b0aa-1f3e33d313fc","title":"Merry Christmas","first-release-date":"1945","secondary-type-ids":["dd2a21e1-0c00-3729-a7a0-de60b84eb5d1"],"id":"a82c4b78-9e9a-390c-af1f-3c8a8a44c555","disambiguation":"later known as “White Christmas”","primary-type":"Album","secondary-types":["Compilation"]}}]}"#;
    /// GET https://musicbrainz.org/ws/2/artist?query=artist:%22Bing%20Crosby%22&limit=2&fmt=json (first artist)
    const ARTISTS: &str = r#"{"created":"2026-11-15T11:44:54.893Z","count":3,"offset":0,"artists":[{"id":"2437980f-513a-44fc-80f1-b90d9d7fcf8f","type":"Person","type-id":"b6e035f4-3ce9-331c-97df-83397230b0df","score":100,"name":"Bing Crosby","sort-name":"Crosby, Bing","country":"US","life-span":{"begin":"1903-05-03","end":"1977-10-14","ended":true}}]}"#;

    #[test]
    fn a_recording_comes_with_its_length_and_the_releases_it_is_on() {
        let r = recording_releases_from(
            serde_json::from_str(RECORDING).unwrap(),
            serde_json::from_str(RELEASES).unwrap(),
        )
        .unwrap();
        assert_eq!(
            r,
            RecordingReleases {
                recording: RecordingInfo {
                    mbid: "4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8".into(),
                    title: "Silent Night".into(),
                    artist: Some("Bing Crosby".into()),
                    duration_s: Some(149),
                    disambiguation: None,
                    first_release_date: Some("1995".into())
                },
                release_count: 1,
                releases: vec![RecordingRelease {
                    mbid: "317d1e85-3f9e-463e-939b-bebf47aa2178".into(),
                    title: "White Christmas".into(),
                    date: Some("1995".into()),
                    country: Some("GB".into()),
                    status: Some("Official".into()),
                    release_group: Some(ReleaseGroupInfo {
                        mbid: "a82c4b78-9e9a-390c-af1f-3c8a8a44c555".into(),
                        title: "Merry Christmas".into(),
                        release_types: Some(vec!["Album".into(), "Compilation".into()]),
                        first_release_date: Some("1945".into())
                    })
                }],
            }
        );
    }

    #[test]
    fn a_search_sends_its_text_as_text() {
        // Each of these is URL or Lucene syntax when sent as it is.
        let name = r##"Simon & Garfunkel + "#1" \ (live): a/b"##;
        let url = Artist::search(query_param(&phrase("artist", name)))
            .limit(10)
            .as_api_request(musicbrainz_client())
            .url;
        let url = reqwest::Url::parse(&url).unwrap();
        assert_eq!(url.fragment(), None);
        let query: Vec<(String, String)> = url
            .query_pairs()
            .into_owned()
            .filter(|(key, _)| key != "fmt")
            .collect();
        assert_eq!(
            query,
            [
                (
                    "query".to_string(),
                    r##"artist:"Simon & Garfunkel + \"#1\" \\ (live): a/b""##.to_string()
                ),
                ("limit".to_string(), "10".to_string())
            ]
        );
        let none: &[ArtistMatch] = &[];
        assert_eq!(
            titled_query(
                "recording",
                "Silent Night",
                "artistname",
                Some(("Bing Crosby", none))
            ),
            "query=%28artistname%3A%22Bing+Crosby%22%29+AND+recording%3A%22Silent+Night%22+AND+NOT+video%3Atrue"
        );
    }

    /// The Lucene query a `query=` parameter carries.
    fn lucene(param: &str) -> String {
        let (key, value) = url::form_urlencoded::parse(param.as_bytes())
            .into_owned()
            .next()
            .unwrap();
        assert_eq!(key, "query");
        value
    }

    #[test]
    fn an_artist_typed_by_an_alias_is_matched_by_mbid() {
        assert_eq!(
            lucene(&artist_search_query("Shiro Sagisu")),
            r#"artist:"Shiro Sagisu" OR alias:"Shiro Sagisu""#
        );
        // GET https://musicbrainz.org/ws/2/artist?query=artist:"Shiro Sagisu" OR alias:"Shiro Sagisu"&limit=5&fmt=json,
        // fetched 2026-11-21: 鷺巣詩郎, found by the alias "Shirô Sagisu" (the artist index ignores diacritics).
        let body: serde_json::Value = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/artist_search_shiro_sagisu.json"
        ))
        .unwrap();
        let sagisu = artist_match(serde_json::from_value(body["artists"][0].clone()).unwrap());
        let kept = named_artists(
            "Shiro Sagisu",
            vec![
                found(
                    "7c3fd8f4-6ef1-4f3b-9d3a-6c1e5a0d2b11",
                    "Sagisu Tribute Band",
                    &["Shiro Sagisu Orchestra"],
                ),
                sagisu.clone(),
            ],
        );
        assert_eq!(kept, [sagisu]);
        let artist = Some(("Shiro Sagisu", kept.as_slice()));
        assert_eq!(
            lucene(&titled_query(
                "recording",
                "Here to Stay",
                "artistname",
                artist
            )),
            r#"(artistname:"Shiro Sagisu" OR arid:"9b127d23-f877-4541-83cd-44f46393dfb7") AND recording:"Here to Stay" AND NOT video:true"#
        );
        assert_eq!(
            lucene(&titled_query("releasegroup", "Bleach", "artist", artist)),
            r#"(artist:"Shiro Sagisu" OR arid:"9b127d23-f877-4541-83cd-44f46393dfb7") AND releasegroup:"Bleach""#
        );
        assert_eq!(
            lucene(&titled_query("releasegroup", "Bleach", "artist", None)),
            r#"releasegroup:"Bleach""#
        );
    }

    #[test]
    fn an_artist_whose_alias_only_holds_the_typed_name_is_not_matched() {
        // The first two hits of artist:"Queen" OR alias:"Queen", fetched 2026-11-21.
        let queen = found(
            "0383dadf-2a4e-4d10-a46a-e9e041da8eb3",
            "Queen",
            &["クイーン"],
        );
        let kept = named_artists(
            "queen",
            vec![
                queen.clone(),
                found(
                    "54799c0e-eb45-4eea-996d-c4d71a63c499",
                    "Ella Fitzgerald",
                    &["Queen of Jazz"],
                ),
            ],
        );
        assert_eq!(kept, [queen]);
        assert_eq!(
            lucene(&titled_query(
                "recording",
                "Love",
                "artistname",
                Some(("queen", kept.as_slice()))
            )),
            r#"(artistname:"queen" OR arid:"0383dadf-2a4e-4d10-a46a-e9e041da8eb3") AND recording:"Love" AND NOT video:true"#
        );
    }

    #[test]
    fn a_negative_release_count_is_unreadable() {
        let mut page: serde_json::Value = serde_json::from_str(RELEASES).unwrap();
        page["release-count"] = (-1).into();
        let e = recording_releases_from(
            serde_json::from_str(RECORDING).unwrap(),
            serde_json::from_value(page).unwrap(),
        )
        .unwrap_err();
        assert_eq!(
            e.to_string(),
            "Unreadable MusicBrainz answer: MusicBrainz answered a negative release count"
        );
    }

    #[test]
    fn a_release_type_the_crate_does_not_know_gives_no_release_types() {
        let mut page: serde_json::Value = serde_json::from_str(RELEASES).unwrap();
        page["releases"][0]["release-group"]["secondary-types"] =
            serde_json::json!(["Field recording"]);
        let page: musicbrainz_rs::entity::BrowseResult<Release> =
            serde_json::from_value(page).unwrap();
        let group = page.entities[0].release_group.as_ref().unwrap();
        assert_eq!(release_types(group), None);
    }

    #[test]
    fn a_recording_without_an_artist_credit_has_no_artist() {
        let mut recording: serde_json::Value = serde_json::from_str(RECORDING).unwrap();
        recording.as_object_mut().unwrap().remove("artist-credit");
        let r = recording_releases_from(
            serde_json::from_value(recording).unwrap(),
            serde_json::from_str(RELEASES).unwrap(),
        )
        .unwrap();
        assert_eq!(r.recording.artist, None);
    }

    #[test]
    fn a_release_group_with_no_type_set_has_unknown_types() {
        // A release group no editor gave a type: MusicBrainz sends "primary-type": null and an empty
        // "secondary-types" (a lookup or browse answer), or leaves both out (a search answer).
        let types = |primary: serde_json::Value, secondary: serde_json::Value| {
            let mut page: serde_json::Value = serde_json::from_str(RELEASES).unwrap();
            let group = &mut page["releases"][0]["release-group"];
            group["primary-type"] = primary;
            group["primary-type-id"] = serde_json::Value::Null;
            group["secondary-type-ids"] = serde_json::json!([]);
            group["secondary-types"] = secondary;
            let page: BrowseResult<Release> = serde_json::from_value(page).unwrap();
            release_types(page.entities[0].release_group.as_ref().unwrap())
        };
        assert_eq!(types(serde_json::Value::Null, serde_json::json!([])), None);
        let bare: ReleaseGroup = serde_json::from_str(
            r#"{"id":"a82c4b78-9e9a-390c-af1f-3c8a8a44c555","title":"Merry Christmas"}"#,
        )
        .unwrap();
        assert_eq!(release_types(&bare), None);
        // The secondary types an editor did set are known without a primary type.
        assert_eq!(
            types(serde_json::Value::Null, serde_json::json!(["Live"])),
            Some(vec!["Live".to_string()])
        );
    }

    #[test]
    fn an_artist_match_has_its_type_country_and_dates() {
        let page: musicbrainz_rs::entity::search::SearchResult<Artist> =
            serde_json::from_str(ARTISTS).unwrap();
        assert_eq!(
            artist_match(page.entities.into_iter().next().unwrap()),
            ArtistMatch {
                mbid: "2437980f-513a-44fc-80f1-b90d9d7fcf8f".into(),
                name: "Bing Crosby".into(),
                sort_name: "Crosby, Bing".into(),
                disambiguation: None,
                artist_type: Some("Person".into()),
                country: Some("US".into()),
                begin: Some("1903-05-03".into()),
                end: Some("1977-10-14".into()),
                aliases: vec![]
            }
        );
    }

    /// GET https://musicbrainz.org/ws/2/release/317d1e85-3f9e-463e-939b-bebf47aa2178?inc=recordings+artist-credits+release-groups&fmt=json,
    /// fetched 2026-11-15, trimmed to the fields above plus the medium holding track 6 (its other 16 tracks left out).
    const RELEASE: &str = r#"{"id":"317d1e85-3f9e-463e-939b-bebf47aa2178","title":"White Christmas","status":"Official","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","date":"1995","country":"GB","disambiguation":"","quality":"normal","artist-credit":[{"joinphrase":"","name":"Bing Crosby","artist":{"type-id":"b6e035f4-3ce9-331c-97df-83397230b0df","id":"2437980f-513a-44fc-80f1-b90d9d7fcf8f","type":"Person","sort-name":"Crosby, Bing","country":"US","disambiguation":"","name":"Bing Crosby"}}],"release-group":{"title":"Merry Christmas","primary-type":"Album","secondary-type-ids":["dd2a21e1-0c00-3729-a7a0-de60b84eb5d1"],"id":"a82c4b78-9e9a-390c-af1f-3c8a8a44c555","primary-type-id":"f529b476-6e62-324f-b0aa-1f3e33d313fc","disambiguation":"later known as “White Christmas”","secondary-types":["Compilation"],"first-release-date":"1945"},"media":[{"format":"CD","format-id":"9712d52a-4509-3d4b-a1a2-67c88c643e31","position":1,"track-count":17,"track-offset":0,"tracks":[{"artist-credit":[{"joinphrase":"","artist":{"country":"US","disambiguation":"","name":"Bing Crosby","sort-name":"Crosby, Bing","id":"2437980f-513a-44fc-80f1-b90d9d7fcf8f","type-id":"b6e035f4-3ce9-331c-97df-83397230b0df","type":"Person"},"name":"Bing Crosby"}],"number":"6","length":149000,"recording":{"id":"4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8","first-release-date":"1995","artist-credit":[{"joinphrase":"","name":"Bing Crosby","artist":{"id":"2437980f-513a-44fc-80f1-b90d9d7fcf8f","type-id":"b6e035f4-3ce9-331c-97df-83397230b0df","type":"Person","country":"US","disambiguation":"","name":"Bing Crosby","sort-name":"Crosby, Bing"}}],"disambiguation":"","video":false,"length":149000,"title":"Silent Night"},"id":"72b85e69-2569-30a8-a1f2-ad514cd8c9d7","title":"Silent Night","position":6}]}]}"#;

    #[test]
    fn a_looked_up_release_carries_its_release_groups_types() {
        let r = album_from_release(serde_json::from_str(RELEASE).unwrap());
        assert_eq!(
            (r.album.title.as_str(), r.album.release_types.clone()),
            (
                "White Christmas",
                Some(vec!["Album".to_string(), "Compilation".to_string()])
            )
        );
        assert_eq!(r.album.first_release_date.as_deref(), Some("1945"));
        assert_eq!(
            (r.tracks[0].id.as_str(), r.tracks[0].duration.as_deref()),
            ("4d04e9b5-ecd1-4ef3-bae0-5c98492af1c8", Some("02:29"))
        );
        let mut bare: serde_json::Value = serde_json::from_str(RELEASE).unwrap();
        bare.as_object_mut().unwrap().remove("release-group");
        assert_eq!(
            album_from_release(serde_json::from_value(bare).unwrap())
                .album
                .release_types,
            None
        );
    }

    /// GET https://musicbrainz.org/ws/2/release-group?query=releasegroup:%22Bigger%20Than%20All%20of%20Us%22%20AND%20artist:%22Above%20%26%20Beyond%22&inc=releases&limit=5&fmt=json,
    /// fetched 2026-11-21, its first release group with the artist's aliases and the tags left out.
    const RELEASE_GROUP: &str = r#"{"id":"58a8a8d6-3738-4339-b104-43bb75785dda","type-id":"f529b476-6e62-324f-b0aa-1f3e33d313fc","score":100,"primary-type-id":"f529b476-6e62-324f-b0aa-1f3e33d313fc","artist-credit-id":"ed3cc697-caa6-332d-bd10-789f9fd471b5","count":6,"title":"Bigger Than All of Us","first-release-date":"2025-07-18","primary-type":"Album","artist-credit":[{"name":"Above & Beyond","artist":{"id":"370bd5a3-4abf-4356-8576-3a8fc0c11d65","name":"Above & Beyond","sort-name":"Above & Beyond"}}],"releases":[{"id":"cf554d3c-52be-4609-8f87-ea7fb47a82fe","title":"Bigger Than All of Us"},{"id":"032e6446-2867-4ebe-b2d2-0a96ee460cd8","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","title":"Bigger Than All of Us (extended mixes)","status":"Official"},{"id":"cfe38b07-2375-43ee-81eb-09cc1e4beb1e","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","title":"Bigger Than All of Us (album & extended mixes)","status":"Official"},{"id":"e6f0e965-99cb-47ab-8ccd-616a11ce83e3","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","title":"Bigger Than All of Us","status":"Official"},{"id":"c44a58b2-025d-4835-bcd2-a8affc598d5d","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","title":"Bigger Than All of Us","status":"Official"},{"id":"14e4d22e-d686-4957-bb97-b686ec6459d2","status-id":"4e304316-386d-3409-af2e-78857eec5cfe","title":"Bigger Than All of Us","status":"Official"}]}"#;

    /// Issue #93: the search showed the extended mixes release (11 tracks), the
    /// first official one listed, for the album.
    #[test]
    fn an_album_search_shows_the_official_release_titled_as_its_group() {
        let group: ReleaseGroup = serde_json::from_str(RELEASE_GROUP).unwrap();
        assert_eq!(
            album_release(&group).map(|r| r.id.as_str()),
            Some("e6f0e965-99cb-47ab-8ccd-616a11ce83e3")
        );
        let album = album_result(&group).unwrap();
        assert_eq!(
            (
                album.id.as_str(),
                album.first_release_date.as_deref(),
                album.release_types
            ),
            (
                "e6f0e965-99cb-47ab-8ccd-616a11ce83e3",
                Some("2025-07-18"),
                Some(vec!["Album".to_string()])
            )
        );

        let mut others: serde_json::Value = serde_json::from_str(RELEASE_GROUP).unwrap();
        others["title"] = "Bigger Than All of Us: The Remixes".into();
        let others: ReleaseGroup = serde_json::from_value(others).unwrap();
        assert_eq!(
            album_release(&others).map(|r| r.id.as_str()),
            Some("032e6446-2867-4ebe-b2d2-0a96ee460cd8")
        );

        // With no official release, one with no status stands for the group; a bootleg never does.
        let only = |statuses: &[Option<&str>]| {
            let mut group: serde_json::Value = serde_json::from_str(RELEASE_GROUP).unwrap();
            let releases: Vec<serde_json::Value> = (statuses.iter().enumerate())
                .map(|(i, status)| {
                    let mut release = serde_json::json!({"id": format!("r{i}"), "title": "Bigger Than All of Us"});
                    if let Some(status) = status {
                        release["status"] = (*status).into();
                    }
                    release
                })
                .collect();
            group["releases"] = releases.into();
            let group: ReleaseGroup = serde_json::from_value(group).unwrap();
            album_release(&group).map(|r| r.id.clone())
        };
        assert_eq!(only(&[None]).as_deref(), Some("r0"));
        assert_eq!(only(&[Some("Bootleg"), None]).as_deref(), Some("r1"));
        assert_eq!(only(&[None, Some("Official")]).as_deref(), Some("r1"));
        assert_eq!(only(&[Some("Bootleg"), Some("Promotion")]), None);
    }

    #[test]
    fn a_discography_asks_for_one_tier_of_albums_eps_or_singles_with_a_release_to_show() {
        let chevelle = "8456e9f7-debf-4579-a86c-33a325a35d2d";
        let status = "NOT (status:* AND NOT status:official)";
        assert_eq!(
            lucene(&discography_query(chevelle, Tier::Studio)),
            format!(
                r#"arid:"{chevelle}" AND (primarytype:album OR primarytype:ep) AND NOT secondarytype:* AND {status}"#
            )
        );
        assert_eq!(
            lucene(&discography_query(chevelle, Tier::Other)),
            format!(
                r#"arid:"{chevelle}" AND (primarytype:album OR primarytype:ep) AND secondarytype:* AND {status}"#
            )
        );
        assert_eq!(
            lucene(&discography_query(chevelle, Tier::Single)),
            format!(r#"arid:"{chevelle}" AND primarytype:single AND {status}"#)
        );
    }

    /// The release groups GET https://musicbrainz.org/ws/2/release-group?query=arid:"8456e9f7-debf-4579-a86c-33a325a35d2d"
    /// AND NOT (status:* AND NOT status:official)&limit=100&fmt=json answered, fetched 2026-11-25: 28 of the 44.
    const CHEVELLE_WITH_A_RELEASE_TO_SHOW: [&str; 28] = [
        "0988939c-a318-4d97-87db-504ddd344ae5",
        "0c1dd7ec-f44f-4814-94b5-fe377d58b2bb",
        "13adbf35-1c95-4c14-a156-0839cf8c239c",
        "1d8e751e-2e24-4acd-999f-f2937119989d",
        "24f654ae-1316-3bcf-9805-14507646f86b",
        "3361c06e-d206-4516-866c-38a71172a737",
        "383fc228-fe32-4033-a9b4-6342dad33766",
        "41622d70-d319-4bbb-8b42-ea6d4f165f4a",
        "4ae1d590-4135-4fd4-8d98-922cdb9b53bd",
        "605778cf-c222-46cc-ad65-392ba8ba028d",
        "6d80fd4d-4de0-3b81-af98-c8b1584725ef",
        "76995141-f5d4-4148-a91f-5ad72384dfe3",
        "7d58e1cf-9490-4348-9535-2c1fcd4cefcf",
        "87b380eb-3101-3618-819b-38ddec289cf8",
        "92e1287f-c4bf-49b2-94cc-b18a28f3cd15",
        "97d1e844-c82a-3fab-a7a6-b4a6ffc9cde3",
        "99ac2205-efd7-4e00-9717-b17672142d1a",
        "ac57206e-2884-39a4-8969-eaf9a4c14232",
        "b5978973-537a-4f47-860e-ca7b6df79035",
        "c41b6870-01fe-42fe-a560-0e3d179fe972",
        "c64094f0-8f7d-4595-89f2-588aaa8b1120",
        "cae2397e-65d3-4ada-883f-e6a8ff4af610",
        "d132db5b-d7b4-4c06-b3ed-ea0d6e4b39ca",
        "d52f8bb2-5752-4edf-9e40-f3aed288b0fb",
        "dabb19c6-f5ac-354a-b49b-4823e954ee54",
        "eb397436-c727-4aa4-9cdd-57e98ebc4d62",
        "f031b0f9-501e-4506-ba79-c13f59604427",
        "fedf2ea7-6951-445e-bb3f-fcd4002fd963",
    ];

    #[test]
    fn the_status_clause_keeps_the_groups_album_release_has_a_release_of() {
        for g in chevelle_groups() {
            assert_eq!(
                album_release(&g).is_some(),
                CHEVELLE_WITH_A_RELEASE_TO_SHOW.contains(&g.id.as_str()),
                "{} {}",
                g.id,
                g.title
            );
        }
    }

    /// GET https://musicbrainz.org/ws/2/release-group?query=arid:"8456e9f7-debf-4579-a86c-33a325a35d2d"&limit=100&fmt=json,
    /// fetched 2026-11-24: all 44 of Chevelle's release groups, every one scored 100, in index order.
    /// Trimmed of the artists' aliases and the ids no code reads.
    fn chevelle_groups() -> Vec<ReleaseGroup> {
        let page: musicbrainz_rs::entity::search::SearchResult<ReleaseGroup> =
            serde_json::from_str(include_str!(
                "fixtures/musicbrainz/release_group_search_chevelle.json"
            ))
            .unwrap();
        assert_eq!(page.entities.len(), 44);
        page.entities
    }

    /// The client for the stub server at `base`, which needs no rate limit.
    pub(super) fn stub_client(base: &str) -> MusicBrainzClient {
        let mut client = new_client(Some(base.trim_start_matches("http://")));
        client.drop_ratelimit();
        client
    }

    /// A release group search answer of `count` groups in all, holding `ids`.
    fn groups_page(count: i64, ids: std::ops::Range<usize>) -> String {
        let groups: Vec<serde_json::Value> = ids
            .map(|i| serde_json::json!({"id": format!("g{i}"), "title": format!("Album {i}")}))
            .collect();
        serde_json::json!({"created": "2026-11-24T20:53:37.277Z", "count": count, "offset": 0,
            "release-groups": groups})
        .to_string()
    }

    #[tokio::test]
    async fn a_tier_is_read_page_by_page_up_to_its_budget() {
        use crate::test_http::{serve, Reply};
        let reply = |body: String| Reply { status: 200, body };
        let (base, seen) = serve(vec![
            reply(groups_page(250, 0..100)),
            reply(groups_page(250, 100..150)),
            reply(groups_page(3, 0..3)),
            reply(groups_page(-1, 0..0)),
        ]);
        let client = stub_client(&base);
        let mbid = "8456e9f7-debf-4579-a86c-33a325a35d2d";

        let (groups, whole) = tier_groups(&client, mbid, Tier::Other, 150).await.unwrap();
        assert_eq!((groups.len(), whole), (150, false));
        let targets: Vec<String> = seen
            .lock()
            .unwrap()
            .iter()
            .map(|s| s.target.clone())
            .collect();
        let query = discography_query(mbid, Tier::Other);
        assert!(
            targets[0].contains(&format!("&{query}&limit=100&offset=0")),
            "{}",
            targets[0]
        );
        assert!(
            targets[1].contains("&limit=50&offset=100"),
            "{}",
            targets[1]
        );

        let (groups, whole) = tier_groups(&client, mbid, Tier::Studio, ALBUMS_MAX)
            .await
            .unwrap();
        assert_eq!((groups.len(), whole), (3, true));
        assert_eq!(seen.lock().unwrap().len(), 3);

        let e = tier_groups(&client, mbid, Tier::Studio, ALBUMS_MAX)
            .await
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "Unreadable MusicBrainz answer: MusicBrainz answered a negative release group count"
        );
    }

    /// Chevelle's discography from every tier, each read whole, cut to `limit` rows.
    fn chevelle_discography(limit: usize) -> Discography {
        discography_from(
            found(CHEVELLE, "Chevelle", &[]),
            vec![],
            (chevelle_tier_groups(Tier::Studio), true),
            Some((chevelle_tier_groups(Tier::Other), true)),
            Some((chevelle_tier_groups(Tier::Single), true)),
            limit,
        )
    }

    #[test]
    fn a_discography_lists_studio_albums_first_and_singles_last_each_oldest_first() {
        let d = chevelle_discography(DISCOGRAPHY_MAX);
        let titles: Vec<&str> = d.albums.iter().map(|a| a.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "Point #1",
                "Wonder What’s Next",
                "This Type of Thinking (Could Do Us In)",
                "Vena Sera",
                "Sci‐Fi Crimes",
                "Hats Off to the Bull",
                "La Gárgola",
                "The North Corridor",
                "NIRATIAS",
                "Bright as Blasphemy",
                "The Collection: Chevelle",
                "Stray Arrows: A Collection of Favorites",
                "12 Bloody Spies: B‐sides and Rarities",
                "Live From the Road",
                "Live from the Norva",
                "Music as a Weapon II",
                "Any Last Words",
                "The Blue Album",
                "Basement Tapes",
                "The Red",
                "Jars",
                "Face to the Floor",
                "Hats Off to the Bull",
                "Take Out the Gunman",
                "Joyride (Omen)",
                "Self Destructor",
                "Rabbit Hole (Cowards, Pt. 1)",
                "Jim Jones (Cowards, Pt. 2)",
            ]
        );
        assert!(d.complete());
        // The official release titled as the group, here with its ’, not the first official one,
        // which writes "Wonder What's Next"; and for Point #1 the first official one, after a
        // release with no status.
        assert_eq!(d.albums[1].id, "accde5f7-04da-4c66-bb8e-7bb3d39ad326");
        assert_eq!(d.albums[0].id, "c9a3fe11-45a8-4045-9d15-1b80b8333f81");
        let facts = |a: &Album| {
            (
                a.id.clone(),
                a.first_release_date.clone(),
                a.release_types.clone(),
            )
        };
        let types = |t: &[&str]| Some(t.iter().map(|t| t.to_string()).collect::<Vec<_>>());
        assert_eq!(
            facts(&d.albums[1]),
            (
                "accde5f7-04da-4c66-bb8e-7bb3d39ad326".into(),
                Some("2002-08-27".into()),
                types(&["Album"])
            )
        );
        // Basement Tapes, whose one release has no status, is listed by that release.
        assert_eq!(
            facts(&d.albums[18]),
            (
                "37272390-9c78-485d-879e-95d4225e8ec5".into(),
                Some("1998".into()),
                types(&["Album", "Demo"])
            )
        );
        // The single titled as an album is listed as well as the album.
        assert_eq!(
            facts(&d.albums[22]),
            (
                "d625e30e-1668-4091-bac7-bf0c38b2d22e".into(),
                Some("2012-02-16".into()),
                types(&["Single"])
            )
        );
        assert_eq!(d.albums[5].release_types, types(&["Album"]));
    }

    /// A release group of `primary` and `secondary` types, first out on `date`, with one
    /// official release titled as itself.
    fn group(id: &str, title: &str, primary: &str, secondary: &[&str], date: &str) -> ReleaseGroup {
        let mut group = serde_json::json!({
            "id": id, "title": title, "primary-type": primary, "secondary-types": secondary,
            "releases": [{"id": format!("{id}-release"), "title": title, "status": "Official"}],
        });
        if !date.is_empty() {
            group["first-release-date"] = date.into();
        }
        serde_json::from_value(group).unwrap()
    }

    #[test]
    fn the_discography_order_is_type_then_secondary_then_date_then_title() {
        let groups = vec![
            group("01", "Live EP", "EP", &["Live"], "1990"),
            group("02", "Soundtrack", "Album", &["Soundtrack"], "1990"),
            group("03", "Live", "Album", &["Live"], "1980"),
            group("04", "Undated", "Album", &[], ""),
            group("05", "b", "Album", &[], "2004"),
            group(
                "06",
                "Compilation Live",
                "Album",
                &["Compilation", "Live"],
                "1970",
            ),
            group("07", "EP", "EP", &[], "1970"),
            group("08", "Compilation", "Album", &["Compilation"], "2000"),
            group("09", "A", "Album", &[], "2004"),
            group("10", "Later", "Album", &[], "2004-02-23"),
            group("11", "First", "Album", &[], "1999"),
            group("12", "Undated Single", "Single", &[], ""),
            group("13", "Single", "Single", &[], "1990"),
            group("14", "First", "Single", &[], "1999"),
            group("15", "Remix Single", "Single", &["Remix"], "1985"),
        ];
        let titles: Vec<String> = discography_albums(groups)
            .into_iter()
            .map(|a| a.title)
            .collect();
        assert_eq!(
            titles,
            [
                "First",
                "A",
                "b",
                "Later",
                "Undated",
                "EP",
                "Compilation",
                "Compilation Live",
                "Soundtrack",
                "Live",
                "Live EP",
                "Remix Single",
                "Single",
                "First",
                "Undated Single",
            ]
        );
    }

    #[test]
    fn a_discography_is_complete_only_when_every_tier_was_read_whole_and_fits() {
        let (studio, other, singles) = (
            chevelle_tier_groups(Tier::Studio),
            chevelle_tier_groups(Tier::Other),
            chevelle_tier_groups(Tier::Single),
        );
        let read = |studio_whole, other_whole: Option<bool>, singles_whole: Option<bool>, limit| {
            let d = discography_from(
                found(CHEVELLE, "Chevelle", &[]),
                vec![],
                (studio.clone(), studio_whole),
                other_whole.map(|whole| (other.clone(), whole)),
                singles_whole.map(|whole| (singles.clone(), whole)),
                limit,
            );
            (d.albums_complete, d.singles_complete, d.albums.len())
        };
        assert_eq!(
            read(true, Some(true), Some(true), DISCOGRAPHY_MAX),
            (true, true, 28)
        );
        assert_eq!(read(true, Some(true), Some(true), 28), (true, true, 28));
        assert_eq!(
            read(false, Some(true), Some(true), DISCOGRAPHY_MAX),
            (false, true, 28)
        );
        assert_eq!(
            read(true, Some(false), Some(true), DISCOGRAPHY_MAX),
            (false, true, 28)
        );
        assert_eq!(
            read(true, Some(true), Some(false), DISCOGRAPHY_MAX),
            (true, false, 28)
        );
        // A tier not read was not read whole.
        assert_eq!(read(true, None, None, DISCOGRAPHY_MAX), (false, false, 10));
        assert_eq!(
            read(true, Some(true), None, DISCOGRAPHY_MAX),
            (true, false, 19)
        );
        // Cut among the singles, every album and EP is listed.
        assert_eq!(read(true, Some(true), Some(true), 20), (true, false, 20));
        // Cut among the albums, no single is.
        let cut = chevelle_discography(12);
        assert_eq!((cut.albums_complete, cut.singles_complete), (false, false));
        assert_eq!(cut.albums.len(), 12);
        assert!(cut.albums[..10]
            .iter()
            .all(|a| a.release_types == Some(vec!["Album".to_string()])));
        assert_eq!(
            cut.artist,
            ArtistSummary {
                mbid: "8456e9f7-debf-4579-a86c-33a325a35d2d".into(),
                name: "Chevelle".into(),
                disambiguation: None
            }
        );
    }

    #[test]
    fn a_release_with_no_status_is_looked_up_with_its_tracks() {
        // GET https://musicbrainz.org/ws/2/release/37272390-9c78-485d-879e-95d4225e8ec5?inc=recordings+artist-credits+release-groups&fmt=json,
        // fetched 2026-11-25 and trimmed to the fields read: "status" and "status-id" are null.
        let release: Release = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/release_basement_tapes.json"
        ))
        .unwrap();
        assert_eq!(release.status, None);
        let r = album_from_release(release);
        assert_eq!(
            (
                r.album.id.as_str(),
                r.album.title.as_str(),
                r.album.artist.as_str(),
                r.album.release_types.clone()
            ),
            (
                "37272390-9c78-485d-879e-95d4225e8ec5",
                "Basement Tapes",
                "Chevelle",
                Some(vec!["Album".to_string(), "Demo".to_string()])
            )
        );
        let tracks: Vec<(&str, Option<&str>)> = (r.tracks.iter())
            .map(|t| (t.title.as_str(), t.duration.as_deref()))
            .collect();
        assert_eq!(
            tracks,
            [
                ("Open", Some("06:53")),
                ("Build", Some("04:14")),
                ("Commuter", Some("04:32")),
                ("Credit to You", Some("03:32")),
                ("Humidity", Some("04:32")),
                ("Untitled (Dos)", Some("06:04")),
            ]
        );
        assert!(r
            .tracks
            .iter()
            .all(|t| t.release_mbid.as_deref() == Some("37272390-9c78-485d-879e-95d4225e8ec5")));
    }

    /// GET https://musicbrainz.org/ws/2/artist?query=artist:"Nirvana" OR alias:"Nirvana"&limit=25&fmt=json,
    /// fetched 2026-11-24: eight of its artists, trimmed to their names, disambiguations and aliases.
    fn nirvanas() -> Vec<ArtistMatch> {
        let page: musicbrainz_rs::entity::search::SearchResult<Artist> = serde_json::from_str(
            include_str!("fixtures/musicbrainz/artist_search_nirvana.json"),
        )
        .unwrap();
        named_artists(
            "Nirvana",
            page.entities.into_iter().map(artist_match).collect(),
        )
    }

    const NIRVANA_US: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
    const NIRVANA_UK: &str = "9282c8b4-ca0b-4c6b-b7e3-4f7762dfc4d6";
    const NIRVANA_2002: &str = "f2dfdff9-3862-4be0-bf85-9c833fa3059e";

    #[test]
    fn an_artist_named_so_comes_before_one_aliased_so() {
        let kept = nirvanas();
        let mbids: Vec<&str> = kept.iter().map(|a| a.mbid.as_str()).collect();
        assert_eq!(mbids[0], NIRVANA_US);
        // Nirvana 2002 carries the name only as an alias; "Approaching Nirvana" not at all.
        assert_eq!(mbids.last(), Some(&NIRVANA_2002));
        assert!(kept[..kept.len() - 1].iter().all(|a| a.name == "Nirvana"));
        assert!(!mbids.contains(&"c3a64a25-251b-4d03-afba-1471440245b8"));
        assert_eq!(kept.len(), 7);
    }

    #[test]
    fn a_chosen_artist_is_picked_among_those_carrying_the_name() {
        let (first, others) = pick_artist(nirvanas(), None).unwrap();
        assert_eq!(first.mbid, NIRVANA_US);
        assert_eq!(others.len(), 6);
        assert!(others.iter().all(|a| a.mbid != NIRVANA_US));
        let (uk, others) = pick_artist(nirvanas(), Some(NIRVANA_UK)).unwrap();
        assert_eq!(
            (uk.mbid.as_str(), uk.disambiguation.as_deref()),
            (NIRVANA_UK, Some("60s band from the UK"))
        );
        assert_eq!(others[0].mbid, NIRVANA_US);
        assert_eq!(
            pick_artist(nirvanas(), Some("00000000-0000-4000-8000-000000000000")),
            Err(nirvanas())
        );
        assert_eq!(pick_artist(vec![], None), Err(vec![]));
    }

    const CHEVELLE: &str = "8456e9f7-debf-4579-a86c-33a325a35d2d";

    /// An artist search answer holding `artists`.
    fn artists_page(artists: serde_json::Value) -> String {
        let count = artists.as_array().unwrap().len();
        serde_json::json!({"created": "2026-11-24T20:53:37.277Z", "count": count, "offset": 0,
            "artists": artists})
        .to_string()
    }

    fn chevelle_found() -> String {
        artists_page(
            serde_json::json!([{"id": CHEVELLE, "name": "Chevelle", "sort-name": "Chevelle"}]),
        )
    }

    /// Chevelle's release groups of `tier` from the fixture that the tier's search finds, as one
    /// search answer: of the right types, and among those the status clause kept.
    fn chevelle_tier(tier: Tier) -> String {
        let mut page: serde_json::Value = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/release_group_search_chevelle.json"
        ))
        .unwrap();
        let groups: Vec<serde_json::Value> = page["release-groups"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|g| {
                let secondary = g["secondary-types"]
                    .as_array()
                    .is_some_and(|t| !t.is_empty());
                let types = match (g["primary-type"].as_str(), tier) {
                    (Some("Album" | "EP"), Tier::Studio) => !secondary,
                    (Some("Album" | "EP"), Tier::Other) => secondary,
                    (Some("Single"), Tier::Single) => true,
                    _ => false,
                };
                types && CHEVELLE_WITH_A_RELEASE_TO_SHOW.contains(&g["id"].as_str().unwrap())
            })
            .cloned()
            .collect();
        page["count"] = groups.len().into();
        page["release-groups"] = groups.into();
        page.to_string()
    }

    fn chevelle_tier_groups(tier: Tier) -> Vec<ReleaseGroup> {
        let page: musicbrainz_rs::entity::search::SearchResult<ReleaseGroup> =
            serde_json::from_str(&chevelle_tier(tier)).unwrap();
        page.entities
    }

    #[tokio::test]
    async fn a_discography_reads_only_the_tiers_its_limit_needs() {
        use crate::test_http::{serve, Reply};
        let reply = |body: String| Reply { status: 200, body };
        let (base, seen) = serve(vec![
            reply(chevelle_found()),
            reply(chevelle_tier(Tier::Studio)),
            reply(chevelle_found()),
            reply(chevelle_tier(Tier::Studio)),
            reply(chevelle_tier(Tier::Other)),
            reply(chevelle_found()),
            reply(chevelle_tier(Tier::Studio)),
            reply(chevelle_tier(Tier::Other)),
            reply(chevelle_tier(Tier::Single)),
            reply(artists_page(serde_json::json!([]))),
            reply(include_str!("fixtures/musicbrainz/artist_search_nirvana.json").into()),
        ]);
        let client = stub_client(&base);
        let sent = || seen.lock().unwrap().len();
        let listed = |found: ArtistAlbums| match found {
            ArtistAlbums::Found(d) => d,
            other => panic!("Chevelle is found: {other:?}"),
        };

        // Five rows are all studio albums: the other tiers are not asked for.
        let five = listed(
            discography_with(&client, "Chevelle", None, 5)
                .await
                .unwrap(),
        );
        assert_eq!(sent(), 2);
        assert_eq!((five.albums.len(), five.complete()), (5, false));
        assert_eq!(five.albums[1].title, "Wonder What’s Next");

        // Fifteen rows are albums: the singles are not asked for.
        let fifteen = listed(
            discography_with(&client, "Chevelle", None, 15)
                .await
                .unwrap(),
        );
        assert_eq!(sent(), 5);
        assert_eq!(
            (
                fifteen.albums.len(),
                fifteen.albums_complete,
                fifteen.singles_complete
            ),
            (15, false, false)
        );

        let all = listed(
            discography_with(&client, "Chevelle", None, DISCOGRAPHY_MAX)
                .await
                .unwrap(),
        );
        assert_eq!(sent(), 9);
        assert_eq!((all.albums.len(), all.complete()), (28, true));
        let targets: Vec<String> = (seen.lock().unwrap().iter())
            .map(|s| s.target.clone())
            .collect();
        assert!(targets[6].contains(&discography_query(CHEVELLE, Tier::Studio)));
        assert!(targets[7].contains(&discography_query(CHEVELLE, Tier::Other)));
        assert!(targets[8].contains(&discography_query(CHEVELLE, Tier::Single)));

        assert_eq!(
            discography_with(&client, "Zqxvb Plorbnik Quintet", None, DISCOGRAPHY_MAX)
                .await
                .unwrap(),
            ArtistAlbums::NoArtist
        );
        assert_eq!(sent(), 10);

        // A chosen artist not among those of the name gets them back, with no release search.
        let unknown = "00000000-0000-4000-8000-000000000000";
        let ArtistAlbums::NotAmong(named) =
            discography_with(&client, "Nirvana", Some(unknown), DISCOGRAPHY_MAX)
                .await
                .unwrap()
        else {
            panic!("the chosen artist is not among those named Nirvana");
        };
        assert_eq!(sent(), 11);
        assert_eq!(named.len(), 7);
        assert_eq!(named[0].mbid, NIRVANA_US);
    }

    #[tokio::test]
    async fn every_request_waits_its_turn_even_one_sent_again_after_a_503() {
        use crate::test_http::{serve_with_headers, Reply};
        let reply = |status, body: String| Reply { status, body };
        let (base, seen) = serve_with_headers(vec![
            (
                reply(503, String::new()),
                vec![("Retry-After", "0".to_string())],
            ),
            (reply(200, chevelle_found()), vec![]),
            (reply(200, chevelle_tier(Tier::Studio)), vec![]),
        ]);
        let client = new_client(Some(base.trim_start_matches("http://")));
        let found = search_artists_with(&client, "Chevelle", FILTER_ARTISTS)
            .await
            .unwrap();
        assert_eq!(found[0].mbid, CHEVELLE);
        tier_groups(&client, CHEVELLE, Tier::Studio, ALBUMS_MAX)
            .await
            .unwrap();
        let at: Vec<std::time::Instant> = seen.lock().unwrap().iter().map(|s| s.at).collect();
        assert_eq!(at.len(), 3);
        // MB_INTERVAL apart, less what the loopback may shift an arrival by.
        for pair in at.windows(2) {
            let gap = pair[1] - pair[0];
            assert!(gap >= Duration::from_millis(1050), "{gap:?}");
        }
    }

    #[test]
    fn a_recording_musicbrainz_does_not_have_is_not_found() {
        // GET https://musicbrainz.org/ws/2/recording/0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c?inc=artists&fmt=json answers
        // 404 {"help":"For usage, please see: https://musicbrainz.org/development/mmd","error":"Not Found"},
        // which musicbrainz_rs turns into NotFound(url) (src/entity/api.rs:14-19, src/api/api_request.rs:51-67)
        let url = "http://musicbrainz.org/ws/2/recording/0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c?fmt=json&inc=artists";
        let e = MetadataError::from(musicbrainz_rs::Error::NotFound(url.into()));
        assert_eq!(
            e.to_string(),
            format!(
                "MusicBrainz found nothing: Musicbrainz returned \"Not found\" for query \"{url}\""
            )
        );
    }

    fn make_release(
        id: &str,
        title: &str,
        status: Option<&str>,
        date: Option<&str>,
        primary: Option<&str>,
        secondary: &[&str],
    ) -> serde_json::Value {
        let mut r = serde_json::json!({
            "id": id,
            "title": title,
            "release-group": {
                "id": format!("rg-{id}"),
                "title": title,
                "secondary-types": secondary,
            }
        });
        if let Some(s) = status {
            r["status"] = s.into();
        }
        if let Some(d) = date {
            r["date"] = d.into();
        }
        if let Some(p) = primary {
            r["release-group"]["primary-type"] = p.into();
        }
        r
    }

    fn make_recording(
        id: &str,
        title: &str,
        artist: &str,
        length_ms: Option<u32>,
        disambiguation: Option<&str>,
        releases: Vec<serde_json::Value>,
    ) -> Recording {
        let mut rec = serde_json::json!({
            "id": id,
            "title": title,
            "artist-credit": [{
                "name": artist,
                "joinphrase": "",
                "artist": {
                    "id": format!("ar-{artist}"),
                    "name": artist,
                    "sort-name": artist,
                }
            }],
            "releases": releases,
        });
        if let Some(len) = length_ms {
            rec["length"] = len.into();
        }
        if let Some(dis) = disambiguation {
            rec["disambiguation"] = dis.into();
        }
        serde_json::from_value(rec).unwrap()
    }

    #[test]
    fn discovery_excludes_live_editions_before_choosing_the_recordings_album() {
        let live = make_release(
            "concert",
            "Any Last Words",
            Some("Official"),
            None,
            Some("Album"),
            &["Live"],
        );
        let studio = make_release("studio", "Wonder", None, None, Some("Album"), &[]);
        let recording = |releases| make_recording("r", "Song", "Band", None, None, releases);
        assert!(!retain_studio_releases(&mut recording(vec![live.clone()])));
        let mut both = recording(vec![live, studio]);
        assert!(retain_studio_releases(&mut both));
        assert_eq!(best_recording_release(&both).unwrap().id, "studio");

        assert!(retain_studio_releases(&mut recording(vec![])));
        let mut concert = make_recording("r", "Song", "Band", None, Some("live: 1994"), vec![]);
        assert!(!retain_studio_releases(&mut concert));
        let unplugged = make_release("r", "MTV Unplugged", None, None, None, &[]);
        assert!(!retain_studio_releases(&mut recording(vec![unplugged])));
    }

    #[test]
    fn single_box_multi_word_queries_search_across_title_and_artist_without_excluding_compilations()
    {
        let q = lucene(&titled_query(
            "recording",
            "Blue oyster the reaper",
            "artistname",
            None,
        ));
        assert_eq!(
            q,
            r#"(recording:"Blue oyster the reaper"^8 OR ((recording:"Blue" OR artistname:"Blue") AND (recording:"oyster" OR artistname:"oyster") AND (recording:"the" OR artistname:"the") AND (recording:"reaper" OR artistname:"reaper"))) AND NOT video:true"#
        );
        assert!(!q.contains("secondarytype"));

        // Single-token track query stays concise with NOT video:true
        assert_eq!(
            lucene(&titled_query("recording", "Reaper", "artistname", None)),
            r#"recording:"Reaper" AND NOT video:true"#
        );

        // Zero-token fallback
        assert_eq!(
            lucene(&titled_query("recording", "---", "artistname", None)),
            r#"recording:"---""#
        );

        // Multi-word album query searches releasegroup + artist without video clause
        assert_eq!(
            lucene(&titled_query(
                "releasegroup",
                "Blue oyster agents",
                "artist",
                None
            )),
            r#"(releasegroup:"Blue oyster agents"^8 OR ((releasegroup:"Blue" OR artist:"Blue") AND (releasegroup:"oyster" OR artist:"oyster") AND (releasegroup:"agents" OR artist:"agents")))"#
        );

        // Lucene special characters and boolean operators are neutralized and capped at 8 tokens
        let messy = lucene(&titled_query(
            "recording",
            "(Don't Fear) && The || Reaper - Blue: Oyster + Cult * 1976 ! extra9 extra10",
            "artistname",
            None,
        ));
        assert!(messy.contains(r#"(recording:"Don't" OR artistname:"Don't")"#));
        assert!(messy.contains(r#"(recording:"Fear" OR artistname:"Fear")"#));
        assert!(messy.contains(r#"(recording:"1976" OR artistname:"1976")"#));
        assert!(!messy.contains(r#"artistname:"extra9""#));
        assert!(!messy.contains(r#"artistname:"extra10""#));
        assert!(messy.ends_with("AND NOT video:true"));
    }

    #[test]
    fn canonical_agents_of_fortune_recording_beats_compilations_bootlegs_and_live_and_collapses_dupes(
    ) {
        // Canonical 1976 studio recording with 300 releases, 1st release is a compilation
        // and 2nd release is the 1976 official studio album "Agents of Fortune".
        let mut canonical_releases = vec![
            make_release(
                "rel-comp-0",
                "The Cöllection",
                Some("Official"),
                Some("1995"),
                Some("Album"),
                &["Compilation"],
            ),
            make_release(
                "rel-aof-1976",
                "Agents of Fortune",
                Some("Official"),
                Some("1976-05"),
                Some("Album"),
                &[],
            ),
            make_release(
                "rel-aof-2001",
                "Agents of Fortune",
                Some("Official"),
                Some("2001"),
                Some("Album"),
                &[],
            ),
        ];
        for i in 3..300 {
            canonical_releases.push(make_release(
                &format!("rel-comp-{i}"),
                &format!("Classic Rock Hits Vol. {i}"),
                Some("Official"),
                Some("2005"),
                Some("Album"),
                &["Compilation"],
            ));
        }
        let canonical = make_recording(
            "rec-canonical-1976",
            "(Don't Fear) The Reaper",
            "Blue Öyster Cult",
            Some(308_000),
            None,
            canonical_releases,
        );

        let mut pool = Vec::new();
        // Put bootleg, live, and 25 compilation duplicates AHEAD of the canonical studio recording
        pool.push(make_recording(
            "rec-bootleg",
            "(Don't Fear) The Reaper",
            "Blue Öyster Cult",
            Some(308_000),
            None,
            vec![make_release(
                "rel-boot",
                "Secret Bootleg Tape",
                Some("Bootleg"),
                Some("1977"),
                Some("Album"),
                &[],
            )],
        ));
        pool.push(make_recording(
            "rec-live-1",
            "(Don't Fear) The Reaper (Live 1978)",
            "Blue Öyster Cult",
            Some(360_000),
            None,
            vec![make_release(
                "rel-live-1",
                "Some Enchanted Evening",
                Some("Official"),
                Some("1978"),
                Some("Album"),
                &["Live"],
            )],
        ));
        pool.push(make_recording(
            "rec-live-2",
            "(Don't Fear) The Reaper (Live 1982)",
            "Blue Öyster Cult",
            Some(365_000),
            None,
            vec![make_release(
                "rel-live-2",
                "Extraterrestrial Live",
                Some("Official"),
                Some("1982"),
                Some("Album"),
                &["Live"],
            )],
        ));
        for i in 0..25 {
            pool.push(make_recording(
                &format!("rec-comp-dup-{i}"),
                if i % 2 == 0 {
                    "(Don't Fear) The Reaper"
                } else {
                    "Don’t Fear the Reaper (2001 Remaster)"
                },
                "Blue Öyster Cult",
                Some(308_000),
                None,
                vec![make_release(
                    &format!("rel-dup-{i}"),
                    &format!("The Essential Blue Öyster Cult {i}"),
                    Some("Official"),
                    Some("2003"),
                    Some("Album"),
                    &["Compilation"],
                )],
            ));
        }
        // Bury the canonical recording at the very end of the fetched pool
        pool.push(canonical);

        let ranked = rank_and_select_tracks(pool, "Blue oyster the reaper", None, 10);

        // #1 must be the canonical 1976 studio recording with "Agents of Fortune" (1976-05)
        assert_eq!(ranked[0].0.id, "rec-canonical-1976");
        assert_eq!(ranked[0].0.album_title.as_deref(), Some("Agents of Fortune"));
        assert_eq!(ranked[0].0.release_mbid.as_deref(), Some("rel-aof-1976"));
        assert_eq!(ranked[0].0.release_date.as_deref(), Some("1976-05"));
        assert_eq!(ranked[0].1, TrackVariantKind::Studio);

        // All 25 compilation/remaster duplicates collapse into the single Studio row
        let studio_count = ranked
            .iter()
            .filter(|(_, v)| *v == TrackVariantKind::Studio)
            .count();
        assert_eq!(studio_count, 1);

        // Bootleg-only recording is dropped when official recordings exist
        assert!(ranked.iter().all(|(t, _)| t.id != "rec-bootleg"));

        // At most 1 unrequested secondary (Live) variant is kept below the Studio row
        assert_eq!(ranked.len(), 2);
        assert_eq!(ranked[1].1, TrackVariantKind::Live);
    }

    #[test]
    fn explicit_live_query_promotes_live_recording_above_studio() {
        let studio = make_recording(
            "rec-studio",
            "(Don't Fear) The Reaper",
            "Blue Öyster Cult",
            Some(308_000),
            None,
            vec![make_release(
                "rel-aof",
                "Agents of Fortune",
                Some("Official"),
                Some("1976"),
                Some("Album"),
                &[],
            )],
        );
        let live = make_recording(
            "rec-live",
            "(Don't Fear) The Reaper (Live)",
            "Blue Öyster Cult",
            Some(360_000),
            None,
            vec![make_release(
                "rel-live",
                "Some Enchanted Evening",
                Some("Official"),
                Some("1978"),
                Some("Album"),
                &["Live"],
            )],
        );
        let ranked =
            rank_and_select_tracks(vec![studio, live], "Blue oyster the reaper live", None, 5);
        assert_eq!(ranked[0].0.id, "rec-live");
        assert_eq!(ranked[0].1, TrackVariantKind::Live);
    }

    #[test]
    fn false_positive_live_titles_stay_studio() {
        let cases = [
            ("Bee Gees", "Stayin' Alive", "Saturday Night Fever"),
            ("Palace", "Live Well", "So Long Forever"),
            ("Ours Samplus", "Saliverne", "One Day One Beat"),
        ];
        for (artist, title, album) in cases {
            let rec = make_recording(
                "rec-1",
                title,
                artist,
                Some(210_000),
                None,
                vec![make_release(
                    "rel-1",
                    album,
                    Some("Official"),
                    Some("2016"),
                    Some("Album"),
                    &[],
                )],
            );
            let ranked = rank_and_select_tracks(vec![rec], title, None, 5);
            assert_eq!(ranked.len(), 1);
            assert_eq!(
                ranked[0].1,
                TrackVariantKind::Studio,
                "false positive on {artist} - {title}"
            );
            assert_eq!(ranked[0].1.label(), None);
        }
    }

    #[test]
    fn karaoke_and_tribute_recordings_are_filtered_unless_queried() {
        let studio = make_recording(
            "rec-real",
            "(Don't Fear) The Reaper",
            "Blue Öyster Cult",
            Some(308_000),
            None,
            vec![make_release(
                "rel-aof",
                "Agents of Fortune",
                Some("Official"),
                Some("1976"),
                Some("Album"),
                &[],
            )],
        );
        let karaoke = make_recording(
            "rec-karaoke",
            "(Don't Fear) The Reaper (In the Style of Blue Oyster Cult)",
            "ProSource Karaoke",
            Some(305_000),
            None,
            vec![make_release(
                "rel-k",
                "Karaoke Hits",
                Some("Official"),
                Some("2010"),
                Some("Album"),
                &[],
            )],
        );
        let tribute = make_recording(
            "rec-tribute",
            "Don't Fear the Reaper",
            "Vitamin String Quartet",
            Some(290_000),
            None,
            vec![make_release(
                "rel-t",
                "String Quartet Tribute",
                Some("Official"),
                Some("2008"),
                Some("Album"),
                &[],
            )],
        );

        let default_res = rank_and_select_tracks(
            vec![karaoke.clone(), tribute.clone(), studio.clone()],
            "Blue oyster the reaper",
            None,
            10,
        );
        assert_eq!(default_res.len(), 1);
        assert_eq!(default_res[0].0.id, "rec-real");

        let karaoke_res = rank_and_select_tracks(
            vec![karaoke, tribute, studio],
            "reaper karaoke",
            None,
            10,
        );
        assert!(karaoke_res.iter().any(|(t, _)| t.id == "rec-karaoke"));
    }

    #[tokio::test]
    async fn search_unified_returns_tracks_albums_artists_and_skips_blank_queries() {
        use crate::test_http::{serve, Reply};
        let recordings_body = serde_json::json!({
            "created": "2026-11-27T00:00:00Z",
            "count": 2,
            "offset": 0,
            "recordings": [
                {
                    "id": "rec-aof",
                    "title": "(Don't Fear) The Reaper",
                    "length": 308000,
                    "artist-credit": [{"name": "Blue Öyster Cult", "joinphrase": "", "artist": {"id": "ar-boc", "name": "Blue Öyster Cult", "sort-name": "Blue Öyster Cult"}}],
                    "releases": [
                        make_release("rel-aof", "Agents of Fortune", Some("Official"), Some("1976"), Some("Album"), &[])
                    ]
                },
                {
                    "id": "rec-live",
                    "title": "(Don't Fear) The Reaper (Live)",
                    "length": 360000,
                    "artist-credit": [{"name": "Blue Öyster Cult", "joinphrase": "", "artist": {"id": "ar-boc", "name": "Blue Öyster Cult", "sort-name": "Blue Öyster Cult"}}],
                    "releases": [
                        make_release("rel-live", "Some Enchanted Evening", Some("Official"), Some("1978"), Some("Album"), &["Live"])
                    ]
                }
            ]
        })
        .to_string();
        let groups_body = serde_json::json!({
            "created": "2026-11-27T00:00:00Z",
            "count": 1,
            "offset": 0,
            "release-groups": [{
                "id": "rg-aof",
                "title": "Agents of Fortune",
                "primary-type": "Album",
                "first-release-date": "1976-05",
                "artist-credit": [{"name": "Blue Öyster Cult", "joinphrase": "", "artist": {"id": "ar-boc", "name": "Blue Öyster Cult", "sort-name": "Blue Öyster Cult"}}],
                "releases": [{"id": "rel-aof", "title": "Agents of Fortune", "status": "Official"}]
            }]
        })
        .to_string();
        let artists_body = artists_page(serde_json::json!([
            {"id": "ar-boc", "name": "Blue Öyster Cult", "sort-name": "Blue Öyster Cult"}
        ]));

        let (base, seen) = serve(vec![
            Reply {
                status: 200,
                body: recordings_body,
            },
            Reply {
                status: 200,
                body: groups_body,
            },
            Reply {
                status: 200,
                body: artists_body,
            },
        ]);
        let client = stub_client(&base);

        // Blank query returns empty immediately with zero network requests
        let empty = search_unified_with(&client, "   ", 10).await.unwrap();
        assert_eq!(seen.lock().unwrap().len(), 0);
        assert_eq!(empty.provider, CatalogProvider::Musicbrainz);
        assert!(!empty.fallback_used);
        assert!(empty.tracks.is_empty() && empty.albums.is_empty() && empty.artists.is_empty());

        let res = search_unified_with(&client, "Blue oyster the reaper", 10)
            .await
            .unwrap();
        assert_eq!(seen.lock().unwrap().len(), 3);
        assert_eq!(res.provider, CatalogProvider::Musicbrainz);
        assert!(!res.fallback_used);
        assert_eq!(res.tracks.len(), 2);
        assert_eq!(res.tracks[0].id, "rec-aof");
        assert_eq!(res.tracks[0].artist_id.as_deref(), Some("ar-boc"));
        assert_eq!(res.tracks[0].variant_label, None);
        assert_eq!(res.tracks[1].id, "rec-live");
        assert_eq!(res.tracks[1].artist_id.as_deref(), Some("ar-boc"));
        assert_eq!(res.tracks[1].variant_label.as_deref(), Some("Live"));
        assert_eq!(res.albums.len(), 1);
        assert_eq!(res.albums[0].title, "Agents of Fortune");
        assert_eq!(res.albums[0].artist_id.as_deref(), Some("ar-boc"));
        assert_eq!(res.artists.len(), 1);
        assert_eq!(res.artists[0].mbid.as_deref(), Some("ar-boc"));
        assert_eq!(res.artists[0].provider, CatalogProvider::Musicbrainz);

        // Verify track search requested wider candidate pool (clamp(10*4=40, 60, 100) => 60)
        assert!(seen.lock().unwrap()[0].target.contains("limit=60"));
        assert!(res.unanswered.is_empty());
    }

    #[tokio::test]
    async fn search_unified_names_the_kinds_musicbrainz_did_not_answer() {
        use crate::test_http::{serve_fn, Reply};
        let tracks = serde_json::json!({
            "created": "2026-11-27T00:00:00Z",
            "count": 1,
            "offset": 0,
            "recordings": [{
                "id": "rec-aof",
                "title": "(Don't Fear) The Reaper",
                "length": 308000,
                "artist-credit": [{"name": "Blue Öyster Cult", "joinphrase": "", "artist": {"id": "ar-boc", "name": "Blue Öyster Cult", "sort-name": "Blue Öyster Cult"}}],
                "releases": [
                    make_release("rel-aof", "Agents of Fortune", Some("Official"), Some("1976"), Some("Album"), &[])
                ]
            }]
        })
        .to_string();
        let (base, _) = serve_fn(move |req| {
            if req.target.contains("/recording") {
                Reply {
                    status: 200,
                    body: tracks.clone(),
                }
            } else {
                Reply {
                    status: 200,
                    body: "not what was asked for".into(),
                }
            }
        });

        let res = search_unified_with(&stub_client(&base), "Blue oyster the reaper", 10)
            .await
            .unwrap();
        assert_eq!(res.tracks.len(), 1);
        assert_eq!(
            res.unanswered,
            [CatalogSection::Albums, CatalogSection::Artists]
        );
    }

    #[tokio::test]
    async fn artist_catalog_wraps_discography_into_catalog_types() {
        use crate::test_http::{serve, Reply};
        let reply = |body: String| Reply { status: 200, body };
        let (base, _) = serve(vec![
            reply(chevelle_found()),
            reply(chevelle_tier(Tier::Studio)),
            reply(artists_page(serde_json::json!([]))),
        ]);
        let client = stub_client(&base);

        let cat = artist_catalog_with(&client, "Chevelle", None, 5)
            .await
            .unwrap()
            .expect("Chevelle catalog found");
        assert_eq!(cat.provider, CatalogProvider::Musicbrainz);
        assert_eq!(cat.artist.name, "Chevelle");
        assert_eq!(cat.artist.mbid.as_deref(), Some(CHEVELLE));
        assert!(cat.top_tracks.is_empty());
        assert_eq!(cat.albums.len(), 5);
        assert_eq!(cat.albums[0].provider, CatalogProvider::Musicbrainz);
        assert_eq!(cat.albums[0].artist_id.as_deref(), Some(CHEVELLE));
        assert!(!cat.albums_complete);
        assert!(!cat.singles_complete);

        assert_eq!(
            artist_catalog_with(&client, "Unknown Band XYZ", None, 5)
                .await
                .unwrap(),
            None
        );
        assert_eq!(artist_catalog_with(&client, "  ", None, 5).await.unwrap(), None);
    }

    #[tokio::test]
    async fn artist_catalog_by_mbid_fetches_artist_loads_discography_and_handles_not_found() {
        use crate::test_http::{serve, Reply};
        let chevelle_artist = serde_json::json!({
            "id": CHEVELLE,
            "name": "Chevelle",
            "sort-name": "Chevelle",
            "type": "Group",
            "disambiguation": "US rock band",
            "country": "US"
        })
        .to_string();
        let not_found_body =
            r#"{"error":"Not Found","help":"For usage, please see: https://musicbrainz.org/development/mmd"}"#;
        let (base, seen) = serve(vec![
            Reply {
                status: 200,
                body: chevelle_artist,
            },
            Reply {
                status: 200,
                body: chevelle_tier(Tier::Studio),
            },
            Reply {
                status: 404,
                body: not_found_body.into(),
            },
        ]);
        let client = stub_client(&base);

        // Invalid UUID returns Ok(None) without hitting MusicBrainz.
        assert_eq!(
            artist_catalog_by_mbid_with(&client, "../release/123", 5)
                .await
                .unwrap(),
            None
        );
        assert_eq!(seen.lock().unwrap().len(), 0);

        // Valid MBID fetches Artist and loads discography with artist_id populated.
        let cat = artist_catalog_by_mbid_with(&client, CHEVELLE, 5)
            .await
            .unwrap()
            .expect("Chevelle catalog by MBID");
        assert_eq!(cat.artist.id, CHEVELLE);
        assert_eq!(cat.artist.name, "Chevelle");
        assert_eq!(cat.artist.disambiguation.as_deref(), Some("US rock band"));
        assert_eq!(cat.albums.len(), 5);
        assert_eq!(cat.albums[0].artist_id.as_deref(), Some(CHEVELLE));
        assert_eq!(seen.lock().unwrap().len(), 2);

        // 404 NotFound maps to Ok(None).
        let missing = artist_catalog_by_mbid_with(
            &client,
            "00000000-0000-4000-8000-000000000000",
            5,
        )
        .await
        .unwrap();
        assert_eq!(missing, None);
    }

    #[test]
    fn an_album_lists_its_discs_in_order_with_what_is_printed_on_them() {
        let release: Release =
            serde_json::from_str(include_str!("fixtures/musicbrainz/release_two_discs.json"))
                .unwrap();
        let detail = catalog_album_detail_from_release(release.clone());

        let album = &detail.album;
        assert_eq!(
            album.release_group_mbid.as_deref(),
            Some("c0000001-5555-4555-8555-555555555555")
        );
        assert_eq!(album.country.as_deref(), Some("GB"));
        assert_eq!(album.format.as_deref(), Some("2xCD"));
        assert_eq!(album.edition.as_deref(), Some("remastered"));
        assert_eq!(album.track_count, Some(4));

        let rows: Vec<_> = (detail.tracks.iter())
            .map(|t| {
                let (disc, position) = (t.disc.unwrap(), t.position.unwrap());
                let duration = t.duration.as_deref().unwrap();
                (disc, position, t.title.as_str(), duration)
            })
            .collect();
        assert_eq!(
            rows,
            [
                (1, 1, "Slack Tide", "04:14"),
                (1, 3, "Lanterns", "03:00"),
                (2, 1, "Harbour (acoustic)", "03:21"),
                (2, 2, "Last Boat", "03:07"),
            ]
        );
        let first = &detail.tracks[0];
        assert_eq!(first.artist, "Marrow Choir, Ilse Vant");
        assert_eq!(
            first.mbid.as_deref(),
            Some("e0000001-4444-4444-8444-444444444444")
        );
        assert_eq!(
            first.release_group_mbid.as_deref(),
            album.release_group_mbid.as_deref()
        );
        assert_eq!(
            first.key.as_deref(),
            Some("mb:track:b0000001-1111-4111-8111-111111111111:70000001-3333-4333-8333-333333333333")
        );

        // What a download asks for is what the page shows.
        let hydrated = album_from_release(release);
        let titles = |rows: &[Track]| rows.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        let shown: Vec<Track> = detail.tracks.iter().map(CatalogTrack::to_track).collect();
        assert_eq!(titles(&hydrated.tracks), titles(&shown));
    }

    #[test]
    fn catalog_album_detail_from_release_populates_artist_ids() {
        let detail = catalog_album_detail_from_release(serde_json::from_str(RELEASE).unwrap());
        assert_eq!(
            detail.album.artist_id.as_deref(),
            Some("2437980f-513a-44fc-80f1-b90d9d7fcf8f")
        );
        assert_eq!(detail.album.track_count, Some(1));
        assert_eq!(detail.tracks.len(), 1);
        assert_eq!(
            detail.tracks[0].artist_id.as_deref(),
            Some("2437980f-513a-44fc-80f1-b90d9d7fcf8f")
        );
    }

    #[test]
    fn direct_tribute_artist_search_and_bounded_queries_work_on_musicbrainz() {
        let vsq = make_recording(
            "rec-vsq",
            "Bohemian Rhapsody",
            "Vitamin String Quartet",
            Some(350_000),
            None,
            vec![make_release(
                "rel-vsq",
                "Vitamin String Quartet Performs Queen",
                Some("Official"),
                Some("2009"),
                Some("Album"),
                &[],
            )],
        );
        let ranked =
            rank_and_select_tracks(vec![vsq], "Vitamin String Quartet", None, 10);
        assert_eq!(ranked.len(), 1);
        assert_eq!(ranked[0].0.id, "rec-vsq");
        assert_eq!(ranked[0].1, TrackVariantKind::Studio);

        // Multi-KB UTF-8 query is cleanly bounded inside titled_query.
        let huge = "é".repeat(4_000);
        let q = lucene(&titled_query("recording", &huge, "artistname", None));
        let expected_phrase = format!(r#"recording:"{}" AND NOT video:true"#, "é".repeat(MAX_QUERY_CHARS));
        assert_eq!(q, expected_phrase);
    }

    #[test]
    fn non_audio_medium_formats_are_filtered_while_audio_formats_are_preserved() {
        for rejected in [
            "DVD",
            "DVD-Video",
            "DVD-R",
            "Blu-ray",
            "Blu-ray-R",
            "VCD",
            "SVCD",
            "LaserDisc",
            "VHS",
            "Data CD",
            "CD-ROM",
            "HD-DVD",
            "DualDisc (DVD-Video side)",
        ] {
            assert!(
                is_non_audio_medium_format(Some(rejected)),
                "expected {rejected:?} to be filtered out as non-audio"
            );
        }
        for kept in [
            None,
            Some("CD"),
            Some("Enhanced CD"),
            Some("Digital Media"),
            Some("12\" Vinyl"),
            Some("Cassette"),
            Some("SACD"),
            Some("DVD-Audio"),
            Some("Blu-ray Audio"),
        ] {
            assert!(
                !is_non_audio_medium_format(kept),
                "expected {kept:?} to be preserved as audio"
            );
        }
    }

    #[tokio::test]
    async fn release_shares_and_catalog_filter_dvd_video_and_video_recordings() {
        use crate::playlist_import::listenbrainz::fetch_release_from;
        use crate::test_http::{serve, Reply};
        use shared::playlist_import::PlaylistPlatform;

        let release_json = serde_json::json!({
            "id": "11111111-2222-4333-8444-555555555555",
            "title": "Hybrid Deluxe Album",
            "status": "Official",
            "date": "2009-09-09",
            "artist-credit": [{
                "name": "Example Band",
                "joinphrase": "",
                "artist": {
                    "id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee",
                    "name": "Example Band",
                    "sort-name": "Example Band",
                    "disambiguation": ""
                }
            }],
            "media": [
                {
                    "position": 1,
                    "format": "Enhanced CD",
                    "track-count": 3,
                    "tracks": [
                        {
                            "id": "trk-1",
                            "number": "1",
                            "position": 1,
                            "title": "Opening Song",
                            "recording": {
                                "id": "rec-1",
                                "title": "Opening Song",
                                "length": 210000,
                                "video": false
                            }
                        },
                        {
                            "id": "trk-2",
                            "number": "2",
                            "position": 2,
                            "title": "Second Song",
                            "recording": {
                                "id": "rec-2",
                                "title": "Second Song",
                                "length": 195000,
                                "video": null
                            }
                        },
                        {
                            "id": "trk-3",
                            "number": "3",
                            "position": 3,
                            "title": "Music Video Bonus",
                            "recording": {
                                "id": "rec-video",
                                "title": "Music Video Bonus",
                                "length": 240000,
                                "video": true
                            }
                        }
                    ]
                },
                {
                    "position": 2,
                    "format": "DVD-Video",
                    "track-count": 2,
                    "tracks": [
                        {
                            "id": "dvd-1",
                            "number": "1",
                            "position": 1,
                            "title": "Making Of Documentary",
                            "recording": {
                                "id": "rec-dvd-1",
                                "title": "Making Of Documentary",
                                "length": 1800000,
                                "video": false
                            }
                        },
                        {
                            "id": "dvd-2",
                            "number": "2",
                            "position": 2,
                            "title": "Live Concert Film",
                            "recording": {
                                "id": "rec-dvd-2",
                                "title": "Live Concert Film",
                                "length": 3600000,
                                "video": true
                            }
                        }
                    ]
                }
            ]
        });

        let release: Release = serde_json::from_value(release_json.clone()).unwrap();
        let album = album_from_release(release);
        let titles: Vec<&str> = album.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["Opening Song", "Second Song"]);

        for (platform, host) in [
            (PlaylistPlatform::ListenBrainz, "listenbrainz.org"),
            (PlaylistPlatform::MusicBrainz, "musicbrainz.org"),
        ] {
            let (base, _) = serve(vec![Reply {
                status: 200,
                body: release_json.to_string(),
            }]);
            let id = release_json["id"].as_str().unwrap();
            let url = format!("https://{host}/release/{id}");
            let shared = fetch_release_from(&base, id, platform, &url, false).await.unwrap();
            assert_eq!(shared.platform, platform);
            assert_eq!(
                shared.tracks.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
                titles
            );
        }

        let detail = catalog_album_detail_from_release(serde_json::from_value(release_json).unwrap());
        assert_eq!(detail.album.track_count, Some(2));
        assert_eq!(detail.tracks.len(), 2);
        assert_eq!(detail.tracks[0].title, "Opening Song");
        assert_eq!(detail.tracks[1].title, "Second Song");
    }

    #[test]
    fn editions_from_releases_filters_non_audio_and_sorts() {
        let releases: Vec<Release> = serde_json::from_value(serde_json::json!([
            {
                "id": "rel-std-jp",
                "title": "Abbey Road",
                "status": "Official",
                "date": "1969-09-26",
                "country": "JP",
                "disambiguation": "",
                "media": [{"format": "12\" Vinyl", "track-count": 10}]
            },
            {
                "id": "rel-std-gb",
                "title": "Abbey Road",
                "status": "Official",
                "date": "1969-09-26",
                "country": "GB",
                "disambiguation": "",
                "media": [{"format": "CD", "track-count": 10}]
            },
            {
                "id": "rel-remaster-cd-dvd",
                "title": "Abbey Road",
                "status": "Official",
                "date": "2009-09-09",
                "country": "US",
                "disambiguation": "2009 Remastered Edition",
                "media": [
                    {"format": "CD", "track-count": 12},
                    {"format": "DVD-Video", "track-count": 9}
                ]
            },
            {
                "id": "rel-deluxe",
                "title": "Abbey Road (Deluxe Edition)",
                "status": "Official",
                "date": "2019-09-27",
                "country": "XW",
                "disambiguation": "Deluxe Edition",
                "media": [
                    {"format": "CD", "track-count": 10},
                    {"format": "CD", "track-count": 8},
                    {"format": "Blu-ray", "track-count": 15}
                ]
            },
            {
                "id": "rel-dvd-only",
                "title": "Abbey Road Video Disc",
                "status": "Official",
                "date": "2019-09-27",
                "country": "GB",
                "media": [{"format": "DVD-Video", "track-count": 12}]
            },
            {
                "id": "rel-bootleg",
                "title": "Abbey Road Bootleg",
                "status": "Bootleg",
                "date": "1970-01-01",
                "country": "US",
                "media": [{"format": "CD", "track-count": 14}]
            }
        ]))
        .unwrap();

        let editions = editions_from_releases(releases, Some("rg-abbey"));
        assert_eq!(editions.len(), 4, "no DVD-only disc and no bootleg");
        // Of the two 1969 pressings, CD from GB comes before vinyl from JP.
        assert_eq!(editions[1].id, "rel-std-jp");
        assert_eq!(editions[0].id, "rel-std-gb");
        assert_eq!(editions[0].year.as_deref(), Some("1969"));
        assert_eq!(editions[0].country.as_deref(), Some("GB"));
        assert_eq!(editions[0].track_count, 10);
        assert_eq!(editions[0].format.as_deref(), Some("CD"));
        assert_eq!(editions[0].release_group_id.as_deref(), Some("rg-abbey"));

        // 2009 remaster excludes the 9-track DVD-Video disc
        assert_eq!(editions[2].id, "rel-remaster-cd-dvd");
        assert_eq!(editions[2].year.as_deref(), Some("2009"));
        assert_eq!(
            editions[2].disambiguation.as_deref(),
            Some("2009 Remastered Edition")
        );
        assert_eq!(editions[2].track_count, 12);
        assert_eq!(editions[2].format.as_deref(), Some("CD"));

        // 2019 Deluxe combines 2 CDs into "2xCD" with 18 audio tracks (excluding 15-track Blu-ray)
        assert_eq!(editions[3].id, "rel-deluxe");
        assert_eq!(editions[3].year.as_deref(), Some("2019"));
        assert_eq!(editions[3].track_count, 18);
        assert_eq!(editions[3].format.as_deref(), Some("2xCD"));
    }

    #[test]
    fn pressings_that_differ_in_anything_shown_stay_apart() {
        let page: BrowseResult<Release> = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/release_browse_pressings.json"
        ))
        .unwrap();
        let editions = editions_from_releases(page.entities, None);
        let kept: Vec<&str> = editions.iter().map(|e| &e.id[..8]).collect();
        // The ninth shows what the first shows. Best match first: digital before CD.
        assert_eq!(
            kept,
            [
                "00000004", "00000001", "00000003", "00000005", "00000002", "00000007", "00000006",
                "00000008"
            ]
        );
        assert_eq!(editions[1].barcode.as_deref(), Some("0724384960650"));
    }

    #[tokio::test]
    async fn every_page_of_pressings_is_read() {
        use crate::test_http::{serve, Reply};
        let reply = |body: String| Reply { status: 200, body };
        let page: serde_json::Value = serde_json::from_str(include_str!(
            "fixtures/musicbrainz/release_browse_pressings.json"
        ))
        .unwrap();
        let slice = |range: std::ops::Range<usize>| {
            serde_json::json!({
                "release-count": 8,
                "release-offset": range.start,
                "releases": page["releases"].as_array().unwrap()[range].to_vec(),
            })
            .to_string()
        };
        let (base, seen) = serve(vec![reply(slice(0..5)), reply(slice(5..8))]);
        let editions =
            find_album_editions_for_release_group_with(&stub_client(&base), "a-release-group")
                .await
                .unwrap();
        assert_eq!(editions.len(), 8);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[1].target.contains("offset=5"), "{}", seen[1].target);
    }

    #[tokio::test]
    async fn find_album_editions_resolves_release_mbid_to_release_group_pressings() {
        use crate::test_http::{serve_fn, Reply};

        const REL_ID: &str = "11111111-2222-4333-8444-555555555555";
        const RG_ID: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee";

        let (base, seen) = serve_fn(|req| {
            if req.target.starts_with(&format!("/ws/2/release/{REL_ID}")) {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "id": REL_ID,
                        "title": "Demo Album",
                        "release-group": {
                            "id": RG_ID,
                            "title": "Demo Album"
                        }
                    })
                    .to_string(),
                }
            } else if req.target.contains(&format!("release-group={RG_ID}")) {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "release-count": 2,
                        "release-offset": 0,
                        "releases": [
                            {
                                "id": REL_ID,
                                "title": "Demo Album",
                                "status": "Official",
                                "date": "2001-05-01",
                                "country": "US",
                                "media": [{"format": "CD", "track-count": 10}]
                            },
                            {
                                "id": "22222222-3333-4444-8555-666666666666",
                                "title": "Demo Album (Deluxe)",
                                "status": "Official",
                                "date": "2011-05-01",
                                "country": "XW",
                                "disambiguation": "10th Anniversary",
                                "media": [{"format": "Digital Media", "track-count": 16}]
                            }
                        ]
                    })
                    .to_string(),
                }
            } else {
                panic!("unexpected MB target: {}", req.target);
            }
        });

        let client = stub_client(&base);
        let editions = find_album_editions_with(&client, REL_ID).await.unwrap();
        assert_eq!(editions.len(), 2);
        assert_eq!(editions[0].id, REL_ID);
        assert_eq!(editions[0].track_count, 10);
        assert_eq!(editions[1].id, "22222222-3333-4444-8555-666666666666");
        assert_eq!(editions[1].track_count, 16);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn find_album_editions_by_artist_title_rejects_unrelated_fuzzy_matches() {
        use crate::test_http::{serve_fn, Reply};

        const UNRELATED_RG: &str = "11111111-1111-4111-8111-111111111111";
        const WRONG_TITLE_RG: &str = "22222222-2222-4222-8222-222222222222";
        const WRONG_ARTIST_RG: &str = "33333333-3333-4333-8333-333333333333";

        let (base, seen) = serve_fn(|req| {
            if req.target.starts_with("/ws/2/release-group") {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "created": "2026-01-01T00:00:00.000Z",
                        "count": 3,
                        "offset": 0,
                        "release-groups": [
                            {
                                "id": UNRELATED_RG,
                                "title": "Greatest Hits",
                                "primary-type": "Album",
                                "artist-credit": [{"name": "Famous Pop Star", "artist": {"id": "a1", "name": "Famous Pop Star", "sort-name": "Famous Pop Star"}}],
                                "releases": [{"id": "r1", "title": "Greatest Hits"}, {"id": "r2", "title": "Greatest Hits"}]
                            },
                            {
                                "id": WRONG_TITLE_RG,
                                "title": "Completely Different Album",
                                "primary-type": "Album",
                                "artist-credit": [{"name": "Obscure Local Band", "artist": {"id": "a2", "name": "Obscure Local Band", "sort-name": "Obscure Local Band"}}],
                                "releases": [{"id": "r3", "title": "Completely Different Album"}]
                            },
                            {
                                "id": WRONG_ARTIST_RG,
                                "title": "Garage Demo 1998",
                                "primary-type": "Album",
                                "artist-credit": [{"name": "Someone Else Entirely", "artist": {"id": "a3", "name": "Someone Else Entirely", "sort-name": "Someone Else Entirely"}}],
                                "releases": [{"id": "r4", "title": "Garage Demo 1998"}]
                            }
                        ]
                    })
                    .to_string(),
                }
            } else {
                panic!("must not browse releases for unrelated release-group: {}", req.target);
            }
        });

        let client = stub_client(&base);
        let editions = find_album_editions_by_artist_title_with(
            &client,
            "Obscure Local Band",
            "Garage Demo 1998",
        )
        .await
        .unwrap();
        assert!(
            editions.is_empty(),
            "unrelated fuzzy MB matches must return empty editions, got {editions:?}"
        );
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn find_album_editions_by_artist_title_accepts_matching_release_group() {
        use crate::test_http::{serve_fn, Reply};

        const RG_ID: &str = "44444444-4444-4444-8444-444444444444";
        const REL_ID: &str = "55555555-5555-4555-8555-555555555555";

        let (base, seen) = serve_fn(|req| {
            if req.target.starts_with("/ws/2/release-group") {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "created": "2026-01-01T00:00:00.000Z",
                        "count": 1,
                        "offset": 0,
                        "release-groups": [
                            {
                                "id": RG_ID,
                                "title": "Abbey Road",
                                "primary-type": "Album",
                                "artist-credit": [{"name": "The Beatles", "artist": {"id": "b1", "name": "The Beatles", "sort-name": "Beatles, The"}}],
                                "releases": [{"id": REL_ID, "title": "Abbey Road"}]
                            }
                        ]
                    })
                    .to_string(),
                }
            } else if req.target.contains(&format!("release-group={RG_ID}")) {
                Reply {
                    status: 200,
                    body: serde_json::json!({
                        "release-count": 1,
                        "release-offset": 0,
                        "releases": [
                            {
                                "id": REL_ID,
                                "title": "Abbey Road",
                                "status": "Official",
                                "date": "1969-09-26",
                                "country": "GB",
                                "media": [{"format": "CD", "track-count": 17}]
                            }
                        ]
                    })
                    .to_string(),
                }
            } else {
                panic!("unexpected MB target: {}", req.target);
            }
        });

        let client = stub_client(&base);
        let editions = find_album_editions_by_artist_title_with(
            &client,
            "The Beatles",
            "Abbey Road (2009 Remaster)",
        )
        .await
        .unwrap();
        assert_eq!(editions.len(), 1);
        assert_eq!(editions[0].id, REL_ID);
        assert_eq!(seen.lock().unwrap().len(), 2);
    }
}
