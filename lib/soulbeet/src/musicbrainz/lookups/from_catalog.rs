//! Answers in the words of MusicBrainz, from the music catalog. They lack what it does not hold:
//! labels, catalogue numbers, genres, aliases and credits of works.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::LazyLock;

use itertools::Itertools;
use regex::Regex;
use serde_json::{json, Value};
use shared::catalog_key::CatalogKey;
use shared::search_norm::{canonical_album_key, fold_search_text};
use tracing::warn;

use crate::catalog_track::{CreditedArtist, EditionsOf, TrackFound, TrackOccurrence};
use crate::local_catalog::LocalCatalog;
use crate::traits::CatalogReader;

/// Albums of the same name and artist whose editions are listed.
const NAMESAKES: usize = 3;
const PRIMARY_TYPES: [&str; 5] = ["Album", "EP", "Single", "Broadcast", "Other"];

/// `field:(words)` with the escapes that beets writes.
static TERM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\w+):\(((?:\\.|[^\\)])*)\)").expect("the pattern is valid"));
static ESCAPED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\(.)").expect("the pattern is valid"));

fn terms(query: &str) -> HashMap<&str, String> {
    let terms = TERM.captures_iter(query).map(|term| {
        let (_, [field, words]) = term.extract();
        (field, ESCAPED.replace_all(words, "$1").into_owned())
    });
    terms.collect()
}

fn read<T>(answer: Result<T, impl Display>) -> Option<T> {
    answer
        .inspect_err(|e| warn!("Asking MusicBrainz in place of the music catalog: {e}"))
        .ok()
}

/// The songs with this very title and artist, the best known first. None when there is none, and
/// for a search that also looks for other names.
pub async fn songs(catalog: &LocalCatalog, query: &str, limit: usize) -> Option<Value> {
    let terms = terms(query);
    let (title, artist) = (terms.get("recording")?, terms.get("artist")?);
    if terms.contains_key("alias") {
        return None;
    }
    // The space ends the last word.
    let words = format!("{artist} {title} ");
    let is_it = |own: &str, asked: &str| fold_search_text(own) == fold_search_text(asked);
    let songs = read(catalog.search_tracks(&words, limit).await)?
        .rows
        .into_iter();
    let songs = songs.filter(|song| is_it(&song.title, title) && is_it(&song.artist, artist));
    let songs = songs.map(|song| {
        json!({
            "id": song.id,
            "title": song.title,
            "length": song.duration_secs.map(|secs| u64::from(secs) * 1000),
            "disambiguation": song.variant_label,
            "artist-credit": credit_text(&song.artist, song.artist_id.as_deref()),
            "releases": song.release_mbid.map(|id| json!({ "id": id })).as_slice(),
            "soulbeet": "catalog",
        })
    });
    let songs = songs.collect_vec();
    (!songs.is_empty()).then(|| json!({ "count": songs.len(), "offset": 0, "recordings": songs }))
}

/// The official editions of the album with this name and artist, or None.
pub async fn albums(catalog: &LocalCatalog, query: &str, limit: usize) -> Option<Value> {
    let terms = terms(query);
    let title = terms.get("release")?;
    // An album by many artists is searched for with the MBID of "Various Artists".
    let (artist, artist_id) = (terms.get("artist"), terms.get("arid"));
    let words = match artist {
        Some(artist) => format!("{artist} {title} "),
        None => format!("{title} "),
    };
    let found = read(catalog.search_albums(&words, limit).await)?;
    let albums = found.rows.into_iter().filter(|album| {
        let is_artist = match (artist, artist_id) {
            (Some(artist), _) => fold_search_text(&album.artist) == fold_search_text(artist),
            (None, id) => id.is_some() && id == album.artist_id.as_ref(),
        };
        is_artist && canonical_album_key(&album.title) == canonical_album_key(title)
    });
    let mut listed = Vec::new();
    for album in albums.take(NAMESAKES) {
        let Some(group) = &album.release_group_mbid else {
            continue;
        };
        let editions = read(catalog.editions(EditionsOf::Mbid(group)).await)?;
        listed.extend(editions.into_iter().map(|edition| {
            // Not of one like "2xCD", which says nothing of the order.
            let is_single = |format: &String| !format.contains(" + ") && !format.contains('x');
            let format = edition.format.filter(is_single);
            json!({
                "id": edition.id,
                "title": edition.title,
                "artist-credit": credit_text(&album.artist, album.artist_id.as_deref()),
                "date": edition.date,
                "country": edition.country,
                "barcode": edition.barcode,
                "disambiguation": edition.disambiguation,
                "track-count": edition.track_count,
                "media": format.map(|format| json!({ "format": format })).as_slice(),
                "release-group": {
                    "id": group,
                    "first-release-date": album.first_release_date,
                },
                "soulbeet": "catalog",
            })
        }));
    }
    (!listed.is_empty()).then(|| json!({ "count": listed.len(), "offset": 0, "releases": listed }))
}

/// The recording `id`, which the catalog finds on one of `releases`.
pub async fn recording(catalog: &LocalCatalog, id: &str, releases: &[String]) -> Option<Value> {
    for release in releases {
        let Some(key) = CatalogKey::recording(release, id) else {
            continue;
        };
        let places = match read(catalog.find_by_key(&key).await)? {
            TrackFound::One(place) => vec![*place],
            TrackFound::Several(places) => places,
            TrackFound::Gone => continue,
        };
        let first = places.first()?;
        let mut found = song(first, &first.recording_title);
        found["releases"] = places.iter().map(on_release).collect();
        return Some(found);
    }
    None
}

pub async fn release(catalog: &LocalCatalog, id: &str) -> Option<Value> {
    let release = read(catalog.whole_release(id).await)??;
    let first = release.tracks.first()?;
    let discs = release.discs.iter().map(|disc| {
        let tracks = release.tracks.iter().filter(|t| t.disc == disc.number);
        let tracks = tracks.map(|track| {
            json!({
                "id": track.release_track_mbid,
                "number": track.position.to_string(),
                "position": track.position,
                "title": track.title,
                "length": track.duration_ms,
                "artist-credit": credits(&track.credits),
                "recording": song(track, &track.recording_title),
            })
        });
        let tracks = tracks.collect_vec();
        json!({
            "position": disc.number,
            "format": disc.format,
            "title": disc.title.clone().unwrap_or_default(),
            "track-count": tracks.len(),
            "tracks": tracks,
        })
    });
    let mut group = release_group(first);
    group["first-release-date"] = json!(release.first_date.unwrap_or_default());
    Some(json!({
        "id": first.release_mbid,
        "title": first.release_title,
        "artist-credit": credits(&first.release_credits),
        "disambiguation": first.edition.clone().unwrap_or_default(),
        "status": release.status,
        "date": first.date.clone().unwrap_or_default(),
        "country": first.country,
        "barcode": first.barcode,
        "asin": null,
        "text-representation": { "language": null, "script": null },
        "release-group": group,
        "label-info": [],
        "aliases": [],
        "genres": [],
        "tags": [],
        "media": discs.collect_vec(),
    }))
}

/// Which releases the recordings of a search are on.
pub fn places(answer: &[u8]) -> Vec<(String, Vec<String>)> {
    serde_json::from_slice(answer).map_or_else(|_| Vec::new(), |found| places_in(&found))
}

pub fn places_in(found: &Value) -> Vec<(String, Vec<String>)> {
    let id = |of: &Value| Some(of["id"].as_str()?.to_string());
    let recordings = found["recordings"].as_array().into_iter().flatten();
    let places = recordings.filter_map(|recording| {
        let releases = recording["releases"].as_array()?;
        Some((id(recording)?, releases.iter().filter_map(id).collect()))
    });
    places.collect()
}

fn song(track: &TrackOccurrence, title: &str) -> Value {
    json!({
        "id": track.recording_mbid,
        "title": title,
        "length": track.duration_ms,
        "disambiguation": "",
        "video": false,
        "isrcs": track.isrcs,
        "aliases": [],
        "artist-credit": credits(&track.credits),
    })
}

fn on_release(track: &TrackOccurrence) -> Value {
    json!({
        "id": track.release_mbid,
        "title": track.release_title,
        "date": track.date.clone().unwrap_or_default(),
        "country": track.country,
        "release-group": release_group(track),
    })
}

fn release_group(track: &TrackOccurrence) -> Value {
    let (primary, secondary): (Vec<&String>, Vec<_>) =
        (track.release_types.iter()).partition(|kind| PRIMARY_TYPES.contains(&kind.as_str()));
    json!({
        "id": track.release_group_mbid,
        "title": track.release_title,
        "disambiguation": "",
        "first-release-date": "",
        "primary-type": primary.first(),
        "secondary-types": secondary,
        "aliases": [],
        "genres": [],
        "tags": [],
    })
}

fn credits(credits: &[CreditedArtist]) -> Value {
    let credits = credits.iter().map(|credit| {
        json!({
            "name": credit.name,
            "joinphrase": credit.join_phrase,
            "artist": {
                "id": credit.mbid,
                "name": credit.own_name,
                "sort-name": sort_name(&credit.own_name),
                "aliases": [],
            },
        })
    });
    credits.collect()
}

/// A credit of which only the text and the first artist are known.
fn credit_text(text: &str, first_artist: Option<&str>) -> Value {
    json!([{
        "name": text,
        "joinphrase": "",
        "artist": { "id": first_artist, "name": text },
    }])
}

/// The catalog has no sort names. An article goes to the end, as MusicBrainz has it.
fn sort_name(name: &str) -> String {
    match name.split_once(' ') {
        Some((article @ ("The" | "A" | "An"), rest)) => format!("{rest}, {article}"),
        _ => name.to_string(),
    }
}
