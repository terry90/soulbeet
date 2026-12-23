use crate::audio::is_audio_path;
use crate::matching::assign::assign_tracks;
use crate::matching::diagnostics::{
    classify_path_rejection, RejectionCollector, REASON_BELOW_THRESHOLD, REASON_LIVE_RECORDING,
    REASON_LOCKED_ONLY,
};
use crate::matching::direct::{
    direct_text_score, direct_tokens, file_display_name, folder_display_name,
};
use crate::matching::path::{rank_match, release_folder, remote_folder, Ranked, WantedTrack};
use crate::matching::score::{group_quality, group_score, MIN_SCORE_THRESHOLD};
use crate::matching::version::path_version_veto;
use crate::slskd::models::SearchResponse;
use itertools::Itertools;
use shared::download::{
    format_score, is_lossless_format, DirectSearchScope, RejectedCandidateSummary,
};
use shared::slskd::{declared_extension, AlbumResult, MatchResult, SearchResult, TrackResult};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

/// The albums of a search's responses, and what was left out or flagged.
pub struct Processed {
    pub albums: Vec<AlbumResult>,
    /// Files with an extension that is not audio.
    pub not_audio: u32,
    /// Audio files scored below the floor, kept or not.
    pub below_floor: u32,
    /// Machine-readable rejection counts across pre-enqueue filtering.
    pub rejection_counts: BTreeMap<String, u32>,
    /// Up to 5 closest rejected candidates with the reason each was dropped.
    pub top_rejected: Vec<RejectedCandidateSummary>,
}

/// Processing keeps a file as audio when its name has no extension or an audio one.
fn kept_as_audio(filename: &str) -> bool {
    let path = Path::new(filename);
    path.extension().is_none() || is_audio_path(path)
}

/// A file as one of the expected tracks it may be.
struct Candidate {
    /// The track's index in the expected tracks.
    track: usize,
    result: MatchResult,
    below_floor: bool,
}

/// The albums found in `responses`. A file scored under MIN_SCORE_THRESHOLD,
/// or matching no word of any wanted title, is dropped, or with
/// `keep_below_floor` kept and flagged `below_floor`.
pub fn process_search_responses(
    responses: &[SearchResponse],
    searched_artist: &str,
    searched_album: Option<&str>,
    expected_tracks: &[WantedTrack],
    keep_below_floor: bool,
    skip_live_recordings: bool,
) -> Processed {
    let mut not_audio = 0;
    let mut below_floor = 0;
    let mut rejections = RejectionCollector::default();
    let mut scored_files: Vec<(Vec<Candidate>, SearchResult)> = Vec::new();
    // A file that shares no word with any wanted title, scores under the floor,
    // or names a recording version the query did not ask for (live, remix, karaoke, etc.)
    // is rejected, or flagged `below_floor` when `keep_below_floor` is set.
    let under = |filename: &str, r: &Ranked| {
        if r.result.total_score < MIN_SCORE_THRESHOLD
            || (r.track.is_some() && r.result.track_score == 0.0)
        {
            return true;
        }
        let wanted_title = r
            .track
            .and_then(|idx| expected_tracks.get(idx))
            .map(|t| t.title.as_str())
            .unwrap_or("");
        let wanted_artist = (!searched_artist.trim().is_empty()).then_some(searched_artist);
        path_version_veto(filename, wanted_artist, wanted_title, searched_album)
    };
    for resp in responses {
        if resp.files.is_empty() && resp.locked_file_count > 0 {
            rejections.record(
                resp.username.clone(),
                format!("{} locked files", resp.locked_file_count),
                None,
                REASON_LOCKED_ONLY,
            );
        }
        let mut folder_audio_files: HashMap<&str, u32> = HashMap::new();
        for file in resp.files.iter().filter(|f| kept_as_audio(&f.filename)) {
            *folder_audio_files
                .entry(remote_folder(&file.filename))
                .or_default() += 1;
        }
        for file in &resp.files {
            if !kept_as_audio(&file.filename) {
                not_audio += 1;
                continue;
            }
            // A live take can win the single assignment for its folder. Remove
            // it before ranking so a studio take in that folder is still eligible.
            if skip_live_recordings && shared::live::is_live_file(&file.filename, searched_artist) {
                rejections.record(
                    resp.username.clone(),
                    file.filename.clone(),
                    None,
                    REASON_LIVE_RECORDING,
                );
                continue;
            }

            let ranked = rank_match(
                &file.filename,
                Some(searched_artist),
                searched_album,
                expected_tracks,
                file.length,
            );

            // Best first; flagged when every ranked assignment for this file falls below the floor
            // or triggers version_veto.
            let flagged = ranked.iter().all(|r| under(&file.filename, r));
            if flagged {
                below_floor += 1;
                let reason = classify_path_rejection(
                    &file.filename,
                    &ranked[0],
                    Some(searched_artist),
                    searched_album,
                    expected_tracks,
                    file.length,
                );
                rejections.record(
                    resp.username.clone(),
                    file.filename.clone(),
                    Some(ranked[0].result.total_score as f32),
                    reason,
                );
                if !keep_below_floor {
                    continue;
                }
            }

            let search_result = SearchResult {
                username: resp.username.clone(),
                filename: file.filename.clone(),
                size: file.size,
                bitrate: file.bit_rate,
                duration: file.length,
                sample_rate: file.sample_rate,
                bit_depth: file.bit_depth,
                has_free_upload_slot: resp.has_free_upload_slot,
                upload_speed: resp.upload_speed,
                queue_length: resp.queue_length,
                variable_bit_rate: file.is_variable_bit_rate,
                declared_extension: file.extension.as_deref().and_then(declared_extension),
                folder_audio_files: folder_audio_files[remote_folder(&file.filename)],
            };
            // A track the file scores below the floor as is one it may not be,
            // unless the search keeps such files.
            let candidates = ranked
                .into_iter()
                .filter_map(|r| {
                    let is_below = under(&file.filename, &r);
                    Some(Candidate {
                        below_floor: is_below,
                        track: r.track?,
                        result: r.result,
                    })
                })
                .filter(|c| keep_below_floor || !c.below_floor)
                .collect();
            scored_files.push((candidates, search_result));
        }
    }

    Processed {
        albums: find_best_albums(&scored_files, expected_tracks),
        not_audio,
        below_floor,
        rejection_counts: rejections.rejection_counts,
        top_rejected: rejections.top_rejected,
    }
}

/// The candidate a file is as the expected track `track`.
fn candidate(file: &(Vec<Candidate>, SearchResult), track: usize) -> Option<&Candidate> {
    file.0.iter().find(|c| c.track == track)
}

fn find_best_albums(
    scored_files: &[(Vec<Candidate>, SearchResult)],
    expected_tracks: &[WantedTrack],
) -> Vec<AlbumResult> {
    if expected_tracks.is_empty() {
        return vec![];
    }

    // One album per release folder of a peer, so the discs of a release are
    // one album whatever names its folders.
    let album_groups = scored_files.iter().into_group_map_by(|(_, search)| {
        (
            search.username.clone(),
            release_folder(&search.filename).to_string(),
        )
    });

    album_groups
        .into_iter()
        .filter_map(|((username, _), files_in_group)| {
            // A file a peer lists twice is one file.
            let mut seen: HashSet<&str> = HashSet::new();
            let files: Vec<&(Vec<Candidate>, SearchResult)> = files_in_group
                .into_iter()
                .filter(|(_, search)| seen.insert(search.filename.as_str()))
                .collect();
            let taken: Vec<Option<(&Candidate, &SearchResult)>> = assign_tracks(
                expected_tracks,
                &files,
                |file, track, _| candidate(file, track).map(|c| c.result.total_score),
                |(_, search)| search.quality_score(),
            )
            .into_iter()
            .enumerate()
            .map(|(track, took)| {
                took.and_then(|(f, _)| Some((candidate(files[f], track)?, &files[f].1)))
            })
            .collect();

            let final_tracks: Vec<_> = taken
                .into_iter()
                .flatten()
                .map(|(candidate, search)| TrackResult {
                    below_floor: candidate.below_floor,
                    ..TrackResult::new(search.clone(), candidate.result.clone())
                })
                .collect();

            if final_tracks.is_empty() {
                return None;
            }

            let completeness = final_tracks.len() as f64 / expected_tracks.len() as f64;

            let total_size: i64 = final_tracks.iter().map(|t| t.base.size).sum();
            let dominant_quality = final_tracks
                .iter()
                .map(|t| t.base.quality())
                .counts()
                .into_iter()
                .max_by_key(|&(_, count)| count)
                .map(|(val, _)| val)
                .unwrap_or_default();

            let first_track = final_tracks[0].base.clone();
            let album_path = first_track.filename.clone();

            let avg_score: f64 =
                final_tracks.iter().map(|t| t.match_score).sum::<f64>() / final_tracks.len() as f64;
            let quality_score = group_quality(final_tracks.iter().map(|t| {
                let lossless = is_lossless_format(&t.base.quality());
                (lossless, t.base.quality_score())
            }));

            let album_quality_score = group_score(avg_score, completeness, quality_score);

            // Every file of a release folder guesses the same album.
            let album_title = final_tracks[0].album.clone();
            let artist = final_tracks[0].artist.clone();

            Some(AlbumResult {
                username,
                album_path,
                album_title,
                artist: Some(artist),
                track_count: final_tracks.len(),
                expected_count: (!expected_tracks.is_empty())
                    .then(|| u32::try_from(expected_tracks.len()).ok())
                    .flatten(),
                total_size,
                tracks: final_tracks,
                dominant_quality,
                has_free_upload_slot: first_track.has_free_upload_slot,
                upload_speed: first_track.upload_speed,
                queue_length: first_track.queue_length,
                score: album_quality_score,
            })
        })
        .collect()
}

/// Case-insensitive natural ordering so track/disc numbers like `2` vs `10`
/// and `Disc 1` vs `Disc 2` sort in human listening order.
fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0, 0);

    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let i_start = i;
            while i < ab.len() && ab[i].is_ascii_digit() {
                i += 1;
            }
            let j_start = j;
            while j < bb.len() && bb[j].is_ascii_digit() {
                j += 1;
            }
            let da = &ab[i_start..i];
            let db = &bb[j_start..j];
            let ta = &da[da.iter().position(|&c| c != b'0').unwrap_or(da.len())..];
            let tb = &db[db.iter().position(|&c| c != b'0').unwrap_or(db.len())..];
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
        } else {
            let ord = ab[i].to_ascii_lowercase().cmp(&bb[j].to_ascii_lowercase());
            if ord != Ordering::Equal {
                return ord;
            }
            i += 1;
            j += 1;
        }
    }

    ab.len()
        .saturating_sub(i)
        .cmp(&bb.len().saturating_sub(j))
        .then_with(|| a.cmp(b))
}

/// Group score for catalog-free direct search results on a `0.0..=1.0+` scale.
/// Combines text match relevance and audio format quality with small
/// bonuses for a free upload slot (+0.08), multi-track folders in `Folders`
/// scope, and fast peer upload speed.
fn direct_group_score(
    best_match_score: f64,
    format_quality_score: f64,
    has_free_upload_slot: bool,
    upload_speed: i32,
    queue_length: i64,
    track_count: usize,
    scope: DirectSearchScope,
) -> f64 {
    let mut score =
        (best_match_score.clamp(0.0, 1.0) * 0.60) + (format_quality_score.clamp(0.0, 1.0) * 0.30);
    if has_free_upload_slot {
        score += 0.08;
    }
    if scope == DirectSearchScope::Folders && track_count > 1 {
        let extra = ((track_count.min(12) - 1) as f64) / 11.0;
        score += 0.04 + (extra * 0.04);
    }
    let speed_bps = upload_speed.max(0) as f64;
    if speed_bps > 0.0 {
        let speed_ratio = (speed_bps / (2.0 * 1024.0 * 1024.0)).clamp(0.0, 1.0);
        score += speed_ratio * 0.05;
    }
    if !has_free_upload_slot && queue_length > 0 {
        score -= (0.04 * (1.0 + queue_length as f64).log10()).min(0.12);
    }
    score.max(0.0)
}

/// Processes raw slskd search responses for a catalog-free direct search
/// (`DirectSearchScope::Folders` or `DirectSearchScope::Files`).
pub fn process_direct_search_responses(
    responses: &[SearchResponse],
    query_text: &str,
    scope: DirectSearchScope,
) -> Processed {
    let mut not_audio = 0;
    let mut below_floor = 0;
    let mut rejections = RejectionCollector::default();
    let tokens = direct_tokens(query_text);
    let mut audio_files: Vec<SearchResult> = Vec::new();

    for resp in responses {
        if resp.files.is_empty() && resp.locked_file_count > 0 {
            rejections.record(
                resp.username.clone(),
                format!("{} locked files", resp.locked_file_count),
                None,
                REASON_LOCKED_ONLY,
            );
        }
        let mut folder_audio_files: HashMap<&str, u32> = HashMap::new();
        for file in resp.files.iter().filter(|f| kept_as_audio(&f.filename)) {
            *folder_audio_files
                .entry(remote_folder(&file.filename))
                .or_default() += 1;
        }
        for file in &resp.files {
            if !kept_as_audio(&file.filename) {
                not_audio += 1;
                continue;
            }
            audio_files.push(SearchResult {
                username: resp.username.clone(),
                filename: file.filename.clone(),
                size: file.size,
                bitrate: file.bit_rate,
                duration: file.length,
                sample_rate: file.sample_rate,
                bit_depth: file.bit_depth,
                has_free_upload_slot: resp.has_free_upload_slot,
                upload_speed: resp.upload_speed,
                queue_length: resp.queue_length,
                variable_bit_rate: file.is_variable_bit_rate,
                declared_extension: file.extension.as_deref().and_then(declared_extension),
                folder_audio_files: folder_audio_files[remote_folder(&file.filename)],
            });
        }
    }

    let grouped = audio_files.into_iter().into_group_map_by(|search| {
        (
            search.username.clone(),
            release_folder(&search.filename).to_string(),
        )
    });

    let mut albums: Vec<AlbumResult> = Vec::new();

    for ((username, folder), files_in_group) in grouped {
        // A file a peer lists twice is one file.
        let mut seen: HashSet<String> = HashSet::new();
        let unique_files: Vec<SearchResult> = files_in_group
            .into_iter()
            .filter(|search| seen.insert(search.filename.clone()))
            .collect();

        let folder_score = direct_text_score(&tokens, &folder).clamp(0.0, 1.0);
        let scored_files: Vec<(SearchResult, f64)> = unique_files
            .into_iter()
            .map(|search| {
                let file_score = direct_text_score(&tokens, &search.filename).clamp(0.0, 1.0);
                (search, file_score)
            })
            .collect();
        let max_file_score = scored_files
            .iter()
            .map(|(_, s)| *s)
            .fold(0.0_f64, f64::max);

        let mut kept: Vec<(SearchResult, f64)> = match scope {
            DirectSearchScope::Folders => {
                if folder_score > 0.0 || max_file_score > 0.0 {
                    scored_files
                        .into_iter()
                        .map(|(search, file_score)| {
                            (search, folder_score.max(file_score).clamp(0.0, 1.0))
                        })
                        .collect()
                } else {
                    for (search, file_score) in scored_files {
                        below_floor += 1;
                        rejections.record(
                            search.username,
                            search.filename,
                            Some(file_score as f32),
                            REASON_BELOW_THRESHOLD,
                        );
                    }
                    continue;
                }
            }
            DirectSearchScope::Files => {
                let mut matched = Vec::new();
                for (search, file_score) in scored_files {
                    let fname = file_display_name(&search.filename);
                    if let Some(score) = crate::matching::direct::direct_file_match(
                        &tokens,
                        &folder,
                        &fname,
                        &search.filename,
                    ) {
                        matched.push((search, score.clamp(0.0, 1.0)));
                    } else {
                        below_floor += 1;
                        rejections.record(
                            search.username,
                            search.filename,
                            Some(file_score as f32),
                            REASON_BELOW_THRESHOLD,
                        );
                    }
                }
                if matched.is_empty() {
                    continue;
                }
                matched
            }
        };

        kept.sort_by(|(a, _), (b, _)| natural_cmp(&a.filename, &b.filename));

        let folder_title = folder_display_name(&folder);
        let album_title = if folder_title.is_empty() {
            file_display_name(&kept[0].0.filename)
        } else {
            folder_title.clone()
        };

        let final_tracks: Vec<TrackResult> = kept
            .into_iter()
            .map(|(base, match_score)| {
                let title = file_display_name(&base.filename);
                TrackResult {
                    base,
                    artist: String::new(),
                    title,
                    album: folder_title.clone(),
                    match_score,
                    below_floor: false,
                }
            })
            .collect();

        let total_size: i64 = final_tracks.iter().map(|t| t.base.size).sum();
        let dominant_quality = final_tracks
            .iter()
            .map(|t| t.base.quality())
            .counts()
            .into_iter()
            .max_by(|(qa, ca), (qb, cb)| {
                ca.cmp(cb)
                    .then_with(|| {
                        format_score(qa, None)
                            .partial_cmp(&format_score(qb, None))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| qa.cmp(qb))
            })
            .map(|(val, _)| val)
            .unwrap_or_default();

        // One format counts, or a folder's lossy files when it mixes them with lossless ones.
        let is_lossless = |t: &TrackResult| is_lossless_format(&t.base.quality());
        let mixed = final_tracks.iter().any(is_lossless) && !final_tracks.iter().all(is_lossless);
        let format_quality_score = group_quality(
            final_tracks
                .iter()
                .filter(|t| mixed || t.base.quality() == dominant_quality)
                .map(|t| {
                    let bitrate = t.base.bitrate.and_then(|br| u32::try_from(br).ok());
                    (is_lossless(t), format_score(&t.base.quality(), bitrate))
                }),
        );

        let best_match_score = final_tracks
            .iter()
            .map(|t| t.match_score)
            .fold(0.0_f64, f64::max);

        let first_track = &final_tracks[0].base;
        let album_path = if folder.is_empty() {
            first_track.filename.clone()
        } else {
            folder
        };

        let score = direct_group_score(
            best_match_score,
            format_quality_score,
            first_track.has_free_upload_slot,
            first_track.upload_speed,
            first_track.queue_length,
            final_tracks.len(),
            scope,
        );

        albums.push(AlbumResult {
            username,
            album_path,
            album_title,
            artist: None,
            track_count: final_tracks.len(),
            expected_count: None,
            total_size,
            has_free_upload_slot: first_track.has_free_upload_slot,
            upload_speed: first_track.upload_speed,
            queue_length: first_track.queue_length,
            tracks: final_tracks,
            dominant_quality,
            score,
        });
    }

    albums.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.username.cmp(&b.username))
            .then_with(|| a.album_path.cmp(&b.album_path))
    });

    Processed {
        albums,
        not_audio,
        below_floor,
        rejection_counts: rejections.rejection_counts,
        top_rejected: rejections.top_rejected,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slskd::models::SearchResponseFile;

    #[test]
    fn a_folders_audio_files_are_counted_per_folder_whichever_separator_names_it() {
        assert_eq!(
            remote_folder("@@kqzbm\\Music\\Come Over\\07.flac"),
            "@@kqzbm\\Music\\Come Over"
        );
        assert_eq!(remote_folder("music/Come Over/07.flac"), "music/Come Over");
        assert_eq!(remote_folder("07.flac"), "");
        let file = |name: &str| SearchResponseFile {
            filename: name.into(),
            size: 1,
            bit_rate: None,
            length: None,
            sample_rate: None,
            bit_depth: None,
            extension: None,
            is_variable_bit_rate: None,
        };
        let response = SearchResponse {
            username: "carol_shares".into(),
            files: vec![
                file("music/Come Over/07 - Wake Up.flac"),
                file("music/Come Over/08 - Come Over.flac"),
                file("music/Come Over/cover.jpg"),
                file("music/Singles/01 - Wake Up.flac"),
            ],
            has_free_upload_slot: true,
            upload_speed: 1,
            queue_length: 0,
            locked_file_count: 0,
        };
        let wanted = [WantedTrack {
            title: "Wake Up".into(),
            duration_s: None,
        }];
        let processed =
            process_search_responses(&[response], "Kowloon", None, &wanted, true, false);
        let mut counts: Vec<(String, u32)> = (processed.albums.iter())
            .flat_map(|album| &album.tracks)
            .map(|track| (track.base.filename.clone(), track.base.folder_audio_files))
            .collect();
        counts.sort();
        assert_eq!(
            counts,
            // Come Over's two audio files, its cover not counted; the single's folder its one.
            vec![
                ("music/Come Over/07 - Wake Up.flac".to_string(), 2),
                ("music/Singles/01 - Wake Up.flac".to_string(), 1),
            ]
        );
    }

    #[test]
    fn a_file_matching_no_wanted_title_fills_no_track() {
        let file = |name: &str, length: i32| SearchResponseFile {
            filename: format!("@@kqzbm\\Music\\Marrow Choir\\Winter Songs\\{name}"),
            size: 1,
            bit_rate: None,
            length: Some(length),
            sample_rate: None,
            bit_depth: None,
            extension: None,
            is_variable_bit_rate: None,
        };
        // The peer lacks "Away in a Manger" and shares an interview of its length.
        let response = SearchResponse {
            username: "carol_shares".into(),
            files: vec![
                file("03 - O Holy Night.flac", 263),
                file("04 - Silent Night.flac", 149),
                file("12 - Interview.flac", 181),
            ],
            has_free_upload_slot: true,
            upload_speed: 1,
            queue_length: 0,
            locked_file_count: 0,
        };
        let tracks = wanted(&[
            ("O Holy Night", 263),
            ("Silent Night", 149),
            ("Away in a Manger", 181),
        ]);
        let processed = process_search_responses(
            &[response],
            "Marrow Choir",
            Some("Winter Songs"),
            &tracks,
            false,
            false,
        );
        assert_eq!(processed.below_floor, 1);
        assert_eq!(processed.albums.len(), 1);
        assert_eq!(
            album_files(&processed.albums[0]),
            vec![
                "@@kqzbm\\Music\\Marrow Choir\\Winter Songs\\03 - O Holy Night.flac",
                "@@kqzbm\\Music\\Marrow Choir\\Winter Songs\\04 - Silent Night.flac",
            ]
        );
    }

    /// slskd's answer to `GET /api/v0/searches/{id}/responses` (`Search/Types/Response.cs:38-48`)
    /// from a peer sharing a two-disc release, one folder per disc.
    const TWO_DISCS: &str = include_str!("fixtures/search_two_discs.json");
    /// The same from a peer whose second disc repeats a title of the first.
    const REPEATED_TITLE: &str = include_str!("fixtures/search_two_discs_repeated_title.json");

    fn wanted(tracks: &[(&str, u32)]) -> Vec<WantedTrack> {
        tracks
            .iter()
            .map(|&(title, duration_s)| WantedTrack {
                title: title.into(),
                duration_s: Some(duration_s),
            })
            .collect()
    }

    fn album_files(album: &AlbumResult) -> Vec<&str> {
        album
            .tracks
            .iter()
            .map(|t| t.base.filename.as_str())
            .collect()
    }

    #[test]
    fn a_two_disc_share_is_one_album_whatever_the_album_is_called() {
        assert_eq!(
            release_folder("@@lq4ve\\Album\\CD1\\01.flac"),
            "@@lq4ve\\Album"
        );
        assert_eq!(release_folder("music/Album/Disc 2/01.flac"), "music/Album");
        assert_eq!(release_folder("music/Album/01.flac"), "music/Album");
        assert_eq!(release_folder("CD1/01.flac"), "");

        let responses: Vec<SearchResponse> = serde_json::from_str(TWO_DISCS).unwrap();
        // Bigger Than All of Us, MusicBrainz release cf554d3c-52be-4609-8f87-ea7fb47a82fe:
        // three tracks of its first disc and two of its second.
        let tracks = wanted(&[
            ("Stepping In", 248),
            ("Start a Fire", 229),
            ("Carry Me Home", 256),
            ("Start a Fire (extended mix)", 333),
            ("Carry Me Home (extended mix)", 378),
        ]);
        let release =
            "@@lq4ve\\Music\\Above & Beyond\\Above & Beyond - Bigger Than All of Us (2026) [FLAC]";
        let in_release = |file: &str| format!("{release}\\{file}");
        let both_discs = [
            in_release("CD1\\01 - Stepping In.flac"),
            in_release("CD1\\02 - Start a Fire.flac"),
            in_release("CD1\\03 - Carry Me Home.flac"),
            in_release("CD2\\01 - Start a Fire (Extended Mix).flac"),
            in_release("CD2\\02 - Carry Me Home (Extended Mix).flac"),
        ];
        // The title the share names, and one no folder of it shares a word
        // with, as a translated or romanised title does.
        for title in ["Bigger Than All of Us", "Größer als wir alle"] {
            let processed = process_search_responses(
                &responses,
                "Above & Beyond",
                Some(title),
                &tracks,
                false,
                false,
            );
            assert_eq!(processed.albums.len(), 1, "{title}");
            let album = &processed.albums[0];
            assert_eq!(album_files(album), both_discs, "{title}");
            assert_eq!(album.album_title, "Above & Beyond - Bigger Than All of Us");
        }
    }

    /// Three tracks shared by `username`, one extension per track.
    fn album_share(
        username: &str,
        extensions: [&str; 3],
        has_free_upload_slot: bool,
        upload_speed: i32,
    ) -> SearchResponse {
        let titles = ["Grinding", "Humid", "Clap Back"];
        SearchResponse {
            username: username.into(),
            files: titles
                .iter()
                .zip(extensions)
                .map(|(title, ext)| SearchResponseFile {
                    filename: format!(r"{username}\Moody Good - SPEEEDBUMP 01\{title}.{ext}"),
                    size: 1,
                    bit_rate: (ext == "mp3").then_some(320),
                    bit_depth: None,
                    length: Some(240),
                    sample_rate: None,
                    extension: None,
                    is_variable_bit_rate: None,
                })
                .collect(),
            has_free_upload_slot,
            upload_speed,
            queue_length: 0,
            locked_file_count: 0,
        }
    }

    #[test]
    fn a_folder_mixing_flac_and_mp3_ranks_below_a_slower_all_flac_folder() {
        let responses = [
            album_share("mixed", ["flac", "mp3", "flac"], true, 720 * 1024),
            album_share("flac", ["flac"; 3], false, 50 * 1024),
        ];
        let score = |albums: &[AlbumResult], username: &str| {
            albums
                .iter()
                .find(|a| a.username == username)
                .unwrap_or_else(|| panic!("no album from {username}"))
                .score
        };

        let expected = wanted(&[("Grinding", 240), ("Humid", 240), ("Clap Back", 240)]);
        let albums = process_search_responses(
            &responses,
            "Moody Good",
            Some("SPEEEDBUMP 01"),
            &expected,
            false,
            false,
        )
        .albums;
        assert!(score(&albums, "flac") > score(&albums, "mixed"));

        let direct = process_direct_search_responses(
            &[
                album_share("mixed", ["flac", "mp3", "flac"], true, 720 * 1024),
                album_share("flac", ["flac"; 3], true, 720 * 1024),
            ],
            "Moody Good SPEEEDBUMP 01",
            DirectSearchScope::Folders,
        )
        .albums;
        assert!(score(&direct, "flac") > score(&direct, "mixed"));
    }

    #[test]
    fn a_title_on_both_discs_takes_a_file_from_each() {
        let responses: Vec<SearchResponse> = serde_json::from_str(REPEATED_TITLE).unwrap();
        // The second "O Holy Night" is the live one of the second disc.
        let deluxe = wanted(&[
            ("O Holy Night", 263),
            ("Silent Night", 149),
            ("O Holy Night", 301),
        ]);
        let release = "@@kqzbm\\Music\\Marrow Choir\\Winter Songs (Deluxe Edition)";
        let processed = process_search_responses(
            &responses,
            "Marrow Choir",
            Some("Winter Songs"),
            &deluxe,
            false,
            false,
        );
        assert_eq!(processed.albums.len(), 1);
        assert_eq!(
            album_files(&processed.albums[0]),
            vec![
                format!("{release}\\Disc 1\\03 - O Holy Night.flac"),
                format!("{release}\\Disc 1\\04 - Silent Night.flac"),
                format!("{release}\\Disc 2\\03 - O Holy Night.flac"),
            ]
        );

        // Without lengths the two files cannot be told apart, and each track still takes one.
        let unknown: Vec<WantedTrack> = deluxe
            .iter()
            .map(|t| WantedTrack {
                duration_s: None,
                ..t.clone()
            })
            .collect();
        let processed = process_search_responses(
            &responses,
            "Marrow Choir",
            Some("Winter Songs"),
            &unknown,
            false,
            false,
        );
        let mut files = album_files(&processed.albums[0]);
        files.sort();
        files.dedup();
        assert_eq!(files.len(), 3);
    }

    #[test]
    fn records_bounded_rejection_reasons_and_locked_only_peers() {
        use crate::matching::diagnostics::{
            REASON_DURATION_DELTA, REASON_LOCKED_ONLY, REASON_TITLE_MISMATCH,
        };
        use shared::download::MAX_TOP_REJECTED;

        let mk_file = |name: &str, length: Option<i32>| SearchResponseFile {
            filename: name.into(),
            size: 1,
            bit_rate: None,
            length,
            sample_rate: None,
            bit_depth: None,
            extension: None,
            is_variable_bit_rate: None,
        };
        let responses = vec![
            SearchResponse {
                username: "locked_peer".into(),
                files: vec![],
                has_free_upload_slot: false,
                upload_speed: 0,
                queue_length: 0,
                locked_file_count: 4,
            },
            SearchResponse {
                username: "bad_peer".into(),
                files: vec![
                    mk_file("Music/Other/01 - Interview.flac", Some(263)),
                    mk_file("Music/Other/02 - Commentary.flac", Some(263)),
                    mk_file("Music/Other/03 - Outro.flac", Some(263)),
                    mk_file("Music/Other/04 - Skit.flac", Some(263)),
                    mk_file("Music/Other/05 - Bonus.flac", Some(263)),
                    mk_file("Music/Other/06 - O Holy Night.flac", Some(450)),
                ],
                has_free_upload_slot: true,
                upload_speed: 1,
                queue_length: 0,
                locked_file_count: 0,
            },
        ];
        let tracks = wanted(&[("O Holy Night", 263)]);
        let processed = process_search_responses(
            &responses,
            "Marrow Choir",
            Some("Winter Songs"),
            &tracks,
            false,
            false,
        );
        assert!(processed.albums.is_empty());
        assert_eq!(processed.rejection_counts.get(REASON_LOCKED_ONLY), Some(&1));
        assert_eq!(
            processed.rejection_counts.get(REASON_TITLE_MISMATCH),
            Some(&5)
        );
        assert_eq!(
            processed.rejection_counts.get(REASON_DURATION_DELTA),
            Some(&1)
        );
        assert_eq!(processed.top_rejected.len(), MAX_TOP_REJECTED);
        // Closest candidate (matched title, wrong duration) ranks first.
        assert_eq!(processed.top_rejected[0].reason, REASON_DURATION_DELTA);
        assert_eq!(processed.top_rejected[0].source, "bad_peer");
    }

    #[test]
    fn version_veto_rejects_live_remix_karaoke_for_studio_queries_and_allows_when_requested() {
        use crate::matching::diagnostics::REASON_VERSION_VETO;

        let mk_file = |name: &str| SearchResponseFile {
            filename: name.into(),
            size: 30_000_000,
            bit_rate: Some(1411),
            length: Some(240),
            sample_rate: Some(44100),
            bit_depth: Some(16),
            extension: Some("flac".into()),
            is_variable_bit_rate: None,
        };
        let resp = |user: &str, files: Vec<SearchResponseFile>| SearchResponse {
            username: user.into(),
            files,
            has_free_upload_slot: true,
            upload_speed: 2_000_000,
            queue_length: 0,
            locked_file_count: 0,
        };

        let responses = vec![
            resp(
                "live_stem_peer",
                vec![mk_file("Music\\Kowloon\\Come Over\\01 - Wake Up (Live at Wembley).flac")],
            ),
            resp(
                "live_folder_peer",
                vec![mk_file("Music\\Kowloon\\Come Over (Live at Wembley)\\01 - Wake Up.flac")],
            ),
            resp(
                "remix_peer",
                vec![mk_file("Music\\Kowloon\\Come Over\\01 - Wake Up (Club Remix).flac")],
            ),
            resp(
                "karaoke_peer",
                vec![mk_file("Music\\Kowloon\\Come Over\\01 - Wake Up (Karaoke Version).flac")],
            ),
            resp(
                "slowed_peer",
                vec![mk_file("Music\\Kowloon\\Come Over\\01 - Wake Up (Slowed + Reverb).flac")],
            ),
            resp(
                "studio_peer",
                vec![mk_file("Music\\Kowloon\\Come Over\\01 - Wake Up.flac")],
            ),
        ];

        // Studio query: ONLY the studio FLAC passes; all 5 variants are rejected with REASON_VERSION_VETO.
        let studio_wanted = wanted(&[("Wake Up", 240)]);
        let processed = process_search_responses(
            &responses,
            "Kowloon",
            Some("Come Over"),
            &studio_wanted,
            false,
            false,
        );
        assert_eq!(processed.albums.len(), 1);
        assert_eq!(processed.albums[0].username, "studio_peer");
        assert_eq!(processed.albums[0].expected_count, Some(1));
        assert_eq!(
            processed.rejection_counts.get(REASON_VERSION_VETO),
            Some(&5)
        );

        // When keep_below_floor is true, vetoed tracks are kept but flagged `below_floor = true`.
        let kept = process_search_responses(
            &responses,
            "Kowloon",
            Some("Come Over"),
            &studio_wanted,
            true,
            false,
        );
        let remix_album = kept
            .albums
            .iter()
            .find(|a| a.username == "remix_peer")
            .unwrap();
        assert!(remix_album.tracks[0].below_floor);

        // Explicit Live query allows Live files.
        let live_wanted = wanted(&[("Wake Up (Live)", 240)]);
        let live_processed = process_search_responses(
            &responses[..2],
            "Kowloon",
            Some("Come Over (Live)"),
            &live_wanted,
            false,
            false,
        );
        assert_eq!(live_processed.albums.len(), 2);
        assert!(live_processed
            .albums
            .iter()
            .all(|a| !a.tracks[0].below_floor));

        // Explicit MTV Unplugged album query allows Live/Unplugged recordings.
        let unplugged_resp = vec![resp(
            "nirvana_peer",
            vec![mk_file(
                "Music\\Nirvana\\MTV Unplugged in New York (Live)\\01 - About a Girl.flac",
            )],
        )];
        let unplugged_wanted = wanted(&[("About a Girl", 240)]);
        let unplugged_processed = process_search_responses(
            &unplugged_resp,
            "Nirvana",
            Some("MTV Unplugged in New York"),
            &unplugged_wanted,
            false,
            false,
        );
        assert_eq!(unplugged_processed.albums.len(), 1);
        assert!(!unplugged_processed.albums[0].tracks[0].below_floor);

        // The band Live can have both versions in one folder. The studio
        // recording must still win when the artist's name permits either.
        let discovery = process_search_responses(
            &[resp(
                "peer",
                vec![
                    mk_file(r"Music\Live\Throwing Copper\01 - I Alone (Live).flac"),
                    mk_file(r"Music\Live\Throwing Copper\01 - I Alone.flac"),
                    mk_file(r"Live at Leeds\Live\Throwing Copper\01 - I Alone.flac"),
                ],
            )],
            "Live",
            Some("Throwing Copper"),
            &wanted(&[("I Alone", 240)]),
            false,
            true,
        );
        assert_eq!(
            discovery.rejection_counts.get(REASON_LIVE_RECORDING),
            Some(&2)
        );
        assert_eq!(discovery.albums.len(), 1);
        assert_eq!(discovery.albums[0].tracks.len(), 1);
    }

    #[test]
    fn direct_folders_mode_keeps_all_tracks_in_matched_multidisc_folder_and_excludes_unrelated() {
        let mk_file = |name: &str, ext: &str, bitrate: Option<i32>| SearchResponseFile {
            filename: name.into(),
            size: 25_000_000,
            bit_rate: bitrate,
            length: Some(320),
            sample_rate: Some(44100),
            bit_depth: Some(16),
            extension: Some(ext.into()),
            is_variable_bit_rate: None,
        };
        let release = r"@@peer\Music\Les Rallizes Dénudés - '77 Live";
        let responses = vec![
            SearchResponse {
                username: "archivist".into(),
                files: vec![
                    // Intentionally out of order to verify natural sorting across discs and track numbers.
                    mk_file(&format!(r"{release}\Disc 2\01 - The Last One.flac"), "flac", Some(980)),
                    mk_file(&format!(r"{release}\Disc 1\10 - White Awakening.flac"), "flac", Some(950)),
                    mk_file(&format!(r"{release}\Disc 1\02 - Night of the Assassins.flac"), "flac", Some(960)),
                    mk_file(&format!(r"{release}\Disc 1\01 - Enter the Mirror.flac"), "flac", Some(940)),
                    mk_file(&format!(r"{release}\Disc 1\cover.jpg"), "jpg", None),
                    mk_file(r"@@peer\Music\Taylor Swift - 1989\01 - Welcome to New York.flac", "flac", Some(900)),
                ],
                has_free_upload_slot: true,
                upload_speed: 2_500_000,
                queue_length: 0,
                locked_file_count: 0,
            },
            SearchResponse {
                username: "mp3_peer".into(),
                files: vec![mk_file(
                    r"@@mp3\Music\Les Rallizes Denudes - 77 Live\01 - Enter the Mirror.mp3",
                    "mp3",
                    Some(320),
                )],
                has_free_upload_slot: false,
                upload_speed: 50_000,
                queue_length: 12,
                locked_file_count: 0,
            },
            SearchResponse {
                username: "locked_only".into(),
                files: vec![],
                has_free_upload_slot: false,
                upload_speed: 0,
                queue_length: 0,
                locked_file_count: 5,
            },
        ];

        let processed = process_direct_search_responses(
            &responses,
            "Les Rallizes Denudes 77 Live",
            DirectSearchScope::Folders,
        );
        assert_eq!(processed.not_audio, 1);
        assert_eq!(processed.below_floor, 1);
        assert_eq!(processed.rejection_counts.get(REASON_LOCKED_ONLY), Some(&1));
        assert_eq!(processed.albums.len(), 2);

        // Multi-track lossless folder with free slot ranks first.
        let top = &processed.albums[0];
        assert_eq!(top.username, "archivist");
        assert_eq!(top.album_title, "Les Rallizes Dénudés - '77 Live");
        assert_eq!(top.artist, None);
        assert_eq!(top.expected_count, None);
        assert_eq!(top.track_count, 4);
        assert_eq!(top.dominant_quality, "flac");
        assert!(top.score > processed.albums[1].score);
        assert_eq!(
            album_files(top),
            vec![
                format!(r"{release}\Disc 1\01 - Enter the Mirror.flac"),
                format!(r"{release}\Disc 1\02 - Night of the Assassins.flac"),
                format!(r"{release}\Disc 1\10 - White Awakening.flac"),
                format!(r"{release}\Disc 2\01 - The Last One.flac"),
            ]
        );
        assert_eq!(top.tracks[0].title, "01 - Enter the Mirror");
        assert_eq!(top.tracks[0].artist, "");
        assert_eq!(top.tracks[0].album, "Les Rallizes Dénudés - '77 Live");
        assert!((top.tracks[0].match_score - 1.0).abs() < 1e-6);

        // Verify DownloadableGroup -> DownloadableItem -> to_slskd_track() round-trip.
        let group: shared::download::DownloadableGroup = top.clone().into();
        assert_eq!(group.expected_count, None);
        assert_eq!(group.artist, None);
        assert_eq!(group.items.len(), 4);
        let round_trip = group.items[0].to_slskd_track().expect("slskd track");
        assert_eq!(round_trip.base.username, "archivist");
        assert_eq!(
            round_trip.base.filename,
            format!(r"{release}\Disc 1\01 - Enter the Mirror.flac")
        );
        assert_eq!(round_trip.base.size, 25_000_000);
        assert_eq!(round_trip.base.bitrate, Some(940));
        assert_eq!(round_trip.base.sample_rate, Some(44100));
        assert_eq!(round_trip.base.bit_depth, Some(16));
        assert_eq!(round_trip.base.duration, Some(320));
        assert_eq!(round_trip.base.folder_audio_files, 3);
    }

    #[test]
    fn direct_files_mode_keeps_only_matching_audio_files_from_misc_folder() {
        let mk_file = |name: &str| SearchResponseFile {
            filename: name.into(),
            size: 12_000_000,
            bit_rate: Some(320),
            length: Some(210),
            sample_rate: Some(44100),
            bit_depth: None,
            extension: Some("mp3".into()),
            is_variable_bit_rate: None,
        };
        let responses = vec![
            SearchResponse {
                username: "misc_peer".into(),
                files: vec![
                    mk_file(r"@@misc\Downloads\Unsorted\Les Rallizes - White Awakening.mp3"),
                    mk_file(r"@@misc\Downloads\Unsorted\White Awakening (Demo).mp3"),
                    mk_file(r"@@misc\Downloads\Unsorted\Taylor Swift - Shake It Off.mp3"),
                    mk_file(r"@@misc\Downloads\Unsorted\Daft Punk - Around the World.mp3"),
                    mk_file(r"@@misc\Downloads\Unsorted\readme.txt"),
                ],
                has_free_upload_slot: true,
                upload_speed: 500_000,
                queue_length: 0,
                locked_file_count: 0,
            },
            SearchResponse {
                username: "unrelated_peer".into(),
                files: vec![mk_file(r"@@other\Pop\Completely Unrelated.mp3")],
                has_free_upload_slot: true,
                upload_speed: 1_000_000,
                queue_length: 0,
                locked_file_count: 0,
            },
        ];

        let processed = process_direct_search_responses(
            &responses,
            "White Awakening",
            DirectSearchScope::Files,
        );
        assert_eq!(processed.not_audio, 1);
        assert_eq!(processed.below_floor, 3);
        assert_eq!(processed.albums.len(), 1);
        let group = &processed.albums[0];
        assert_eq!(group.username, "misc_peer");
        assert_eq!(group.album_title, "Unsorted");
        assert_eq!(group.artist, None);
        assert_eq!(group.expected_count, None);
        assert_eq!(
            album_files(group),
            vec![
                r"@@misc\Downloads\Unsorted\Les Rallizes - White Awakening.mp3",
                r"@@misc\Downloads\Unsorted\White Awakening (Demo).mp3",
            ]
        );
        assert!(group.tracks.iter().all(|t| t.match_score > 0.0));
    }
}
