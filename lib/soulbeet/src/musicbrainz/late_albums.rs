//! The albums of an artist that a catalog made some time ago does not have.
//!
//! Many albums enter MusicBrainz years after they came out, so a date finds only some of them.
//! Leaving out what is known finds them all, mostly with one question.

use std::fmt::Display;

use itertools::Itertools;

use super::*;
use crate::catalog_track::LateAlbum;

/// So much of an MBID tells an album from the known ones. Whole ones would not fit an address.
const KNOWN_START: usize = 5;
/// Known albums that one question leaves out. MusicBrainz takes an address of 3.6 KB and refuses
/// one of 6.5 KB.
const KNOWN_AT_ONCE: usize = 450;
/// So much of an MBID finds a release.
const RELEASE_START: usize = 8;
const PAGE: u8 = 100;
const PAGES: u16 = 3;
/// What an MBID can start with.
const DIGITS: &str = "0123456789abcdef";

/// `rgid:(00a1b* 0c2d3*)`. Between words without an operator MusicBrainz reads OR, and an address
/// has no room for it.
fn starting_as(field: &str, starts: impl IntoIterator<Item = impl Display>) -> String {
    let mut starts = starts.into_iter().map(|start| format!("{start}*"));
    format!("{field}:({})", starts.join(" "))
}

/// `known`, which are sorted, in parts that one question can leave out, each with the first digits
/// of all albums that the question is about.
fn parts<'a>(known: &'a [&'a str]) -> Vec<(&'static str, &'a [&'a str])> {
    let before = |digit: usize| match DIGITS.get(digit..=digit) {
        Some(digit) => known.partition_point(|start| *start < digit),
        None => known.len(),
    };
    let (mut parts, mut from) = (Vec::new(), 0);
    for to in 1..=DIGITS.len() {
        let is_last = to == DIGITS.len();
        if is_last || before(to + 1) - before(from) > KNOWN_AT_ONCE {
            parts.push((&DIGITS[from..to], &known[before(from)..before(to)]));
            from = to;
        }
    }
    parts
}

/// Lucene for the releases by `artist` on albums, EPs and singles with an MBID that starts with one
/// of `digits` and as none of `known`. MusicBrainz ignores a range of MBIDs.
fn question(artist: &str, digits: &str, known: &[&str]) -> String {
    let mut lucene = format!(
        "{} AND (primarytype:album OR primarytype:ep OR primarytype:single) \
         AND NOT (status:* AND NOT status:official)",
        phrase("arid", artist)
    );
    if digits != DIGITS {
        lucene += &format!(" AND {}", starting_as("rgid", digits.chars()));
    }
    if !known.is_empty() {
        lucene += &format!(" AND NOT {}", starting_as("rgid", known));
    }
    query_param(&lucene)
}

/// The albums, EPs and singles of `artist` beside the release groups `known`.
pub(super) async fn late_albums(
    client: &MusicBrainzClient,
    artist: &str,
    known: &[String],
) -> Result<Vec<LateAlbum>, MetadataError> {
    let mut starts: Vec<&str> = known
        .iter()
        .filter_map(|id| id.get(..KNOWN_START))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let mut releases = Vec::new();
    for (digits, part) in parts(&starts) {
        read_releases(client, &question(artist, digits, part), &mut releases).await?;
    }
    without_videos(client, albums_of(releases)).await
}

async fn read_releases(
    client: &MusicBrainzClient,
    question: &str,
    releases: &mut Vec<Release>,
) -> Result<(), MetadataError> {
    for page in 0..PAGES {
        let found: SearchPage<Release> = with_retry("MusicBrainz late albums", || async {
            Release::search(question.to_string())
                .limit(PAGE)
                .offset(page * u16::from(PAGE))
                .execute_with_client(client)
                .await
        })
        .await?;
        let is_last = found.entities.len() < PAGE.into();
        releases.extend(found.entities);
        if is_last {
            break;
        }
    }
    Ok(())
}

/// One row for each release group that has music to listen to.
fn albums_of(releases: Vec<Release>) -> Vec<LateAlbum> {
    let mut groups: Vec<(String, Vec<Release>)> = Vec::new();
    for release in releases {
        let Some(group) = release.release_group.as_ref().map(|group| group.id.clone()) else {
            continue;
        };
        match groups.iter_mut().find(|(id, _)| *id == group) {
            Some((_, others)) => others.push(release),
            None => groups.push((group, vec![release])),
        }
    }
    groups
        .into_iter()
        .filter_map(|(_, releases)| late_album(releases))
        .collect()
}

fn songs_on(release: &Release) -> u32 {
    audio_media(release)
        .into_iter()
        .map(audio_track_count_for_medium)
        .sum()
}

fn late_album(releases: Vec<Release>) -> Option<LateAlbum> {
    let ids = releases.iter().map(|release| release.id.clone()).collect();
    let date = |release: &Release| trimmed(release.date.as_ref().map(|date| date.0.clone()));
    let first_date = releases.iter().filter_map(date).min();
    let shown = (releases.into_iter())
        .filter(|release| songs_on(release) > 0)
        .min_by_key(|release| {
            let title = release
                .release_group
                .as_ref()
                .map(|group| fold_name(&group.title));
            let date = date(release);
            (
                title != Some(fold_name(&release.title)),
                date.is_none(),
                date,
                release.id.clone(),
            )
        })?;
    let songs = songs_on(&shown);
    let mut album = catalog_album_detail_from_release(shown).album;
    album.track_count = Some(songs);
    album.first_release_date = album.first_release_date.or(first_date);
    Some(LateAlbum {
        album,
        releases: ids,
    })
}

/// A music video is a single to MusicBrainz, and only its recording tells it from a song.
async fn without_videos(
    client: &MusicBrainzClient,
    mut albums: Vec<LateAlbum>,
) -> Result<Vec<LateAlbum>, MetadataError> {
    let can_be = |late: &&LateAlbum| {
        let format = late.album.format.as_deref();
        format.is_none_or(|format| format.contains("Digital Media"))
    };
    let asked = albums.iter().filter(can_be).take(PAGE.into());
    let starts: Vec<&str> = asked
        .filter_map(|late| late.album.id.get(..RELEASE_START))
        .collect();
    if starts.is_empty() {
        return Ok(albums);
    }
    let lucene = query_param(&format!("video:true AND {}", starting_as("reid", starts)));
    let (_, places) = recording_search(client, lucene, PAGE).await?;
    let mut videos: HashMap<&str, u32> = HashMap::new();
    for release in places.values().flatten() {
        *videos.entry(release.id.as_str()).or_default() += 1;
    }
    albums.retain(|late| videos.get(late.album.id.as_str()).copied() < late.album.track_count);
    Ok(albums)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::musicbrainz::tests::stub_client;
    use crate::test_http::{serve_fn, Reply, Seen};
    use serde_json::{json, Value};

    const ARTIST: &str = "a0000001-2222-4222-8222-222222222222";

    fn id(kind: char, nth: usize) -> String {
        format!("{kind}{nth:07}-1111-4111-8111-111111111111")
    }

    fn release(nth: usize, group: usize, title: &str, date: &str, format: &str) -> Value {
        json!({
            "id": id('e', nth), "title": title, "status": "Official", "date": date, "country": "GB",
            "artist-credit": [{"name": "Marrow Choir", "artist": {
                "id": ARTIST, "name": "Marrow Choir", "sort-name": "Marrow Choir"}}],
            "release-group": {"id": id('c', group), "title": "Night Ferry", "primary-type": "Album"},
            "media": [{"format": format, "disc-count": 1, "track-count": 2}],
        })
    }

    fn page(kind: &str, rows: Vec<Value>) -> Reply {
        let body = json!({"created": "2026-12-30T00:00:00Z", "count": rows.len(), "offset": 0,
            kind: rows});
        Reply {
            status: 200,
            body: body.to_string(),
        }
    }

    fn query(request: &Seen) -> String {
        let (_, query) = request.target.split_once('?').unwrap();
        let mut pairs = url::form_urlencoded::parse(query.as_bytes());
        pairs
            .find(|(name, _)| name == "query")
            .unwrap()
            .1
            .into_owned()
    }

    #[tokio::test]
    async fn an_album_is_shown_by_its_earliest_release_that_has_its_name_and_songs() {
        let (base, seen) = serve_fn(|request| {
            if request.target.starts_with("/ws/2/recording") {
                return page("recordings", vec![]);
            }
            page(
                "releases",
                vec![
                    release(1, 1, "Night Ferry (deluxe)", "1994", "CD"),
                    release(2, 1, "Night Ferry", "2009", "Digital Media"),
                    release(3, 1, "Night Ferry", "1993", "DVD-Video"),
                    release(4, 2, "Harbour Film", "2001", "VHS"),
                ],
            )
        });
        let known = [id('c', 77), id('b', 5)];
        let found = late_albums(&stub_client(&base), ARTIST, &known)
            .await
            .unwrap();
        let [found] = found.as_slice() else {
            panic!("{found:?}");
        };
        assert_eq!(found.releases, [id('e', 1), id('e', 2), id('e', 3)]);
        let album = &found.album;
        assert_eq!((&album.id, album.track_count), (&id('e', 2), Some(2)));
        assert_eq!(album.release_group_mbid, Some(id('c', 1)));
        assert_eq!(album.artist_id.as_deref(), Some(ARTIST));
        assert_eq!(album.first_release_date.as_deref(), Some("1993"));

        let asked = query(&seen.lock().unwrap()[0]);
        assert!(asked.starts_with(&format!("arid:\"{ARTIST}\"")), "{asked}");
        assert!(asked.ends_with("NOT rgid:(b0000* c0000*)"), "{asked}");
    }

    #[tokio::test]
    async fn a_music_video_is_no_album() {
        let (base, _) = serve_fn(|request| {
            if !request.target.starts_with("/ws/2/recording") {
                return page(
                    "releases",
                    vec![
                        release(1, 1, "Night Ferry", "1994", "Digital Media"),
                        release(2, 2, "Night Ferry", "1995", "Digital Media"),
                    ],
                );
            }
            let video = |nth| {
                json!({"id": id('b', nth), "title": "Slack Tide", "video": true,
                    "releases": [{"id": id('e', 1), "title": "Night Ferry"}]})
            };
            page("recordings", vec![video(1), video(2)])
        });
        let found = late_albums(&stub_client(&base), ARTIST, &[]).await.unwrap();
        let shown: Vec<_> = found.iter().map(|late| late.album.id.clone()).collect();
        assert_eq!(shown, [id('e', 2)]);
    }

    /// The MBIDs starting as in `rgid:(...)` after `before`. MusicBrainz ignores a range of them.
    fn starts<'a>(asked: &'a str, before: &str) -> Option<Vec<&'a str>> {
        let (_, starts) = asked.split_once(&format!("{before} rgid:("))?;
        let (starts, _) = starts.split_once(')')?;
        Some(
            starts
                .split(' ')
                .map(|start| start.trim_end_matches('*'))
                .collect(),
        )
    }

    #[tokio::test]
    async fn many_known_albums_take_several_questions_that_find_every_other_one() {
        let group = |nth: usize| format!("{:05x}000-1111-4111-8111-111111111111", nth * 700);
        let is_late = |nth: usize| nth % 300 == 7;
        let (base, seen) = serve_fn(move |request| {
            if request.target.starts_with("/ws/2/recording") {
                return page("recordings", vec![]);
            }
            let asked = query(request);
            let (only, not) = (starts(&asked, "AND"), starts(&asked, "NOT").unwrap());
            let is_in =
                |starts: &[&str], id: &str| starts.iter().any(|start| id.starts_with(start));
            let rows = (0..1400).filter(|nth| {
                only.as_ref().is_none_or(|only| is_in(only, &group(*nth)))
                    && !is_in(&not, &group(*nth))
            });
            let rows = rows.take(PAGE.into()).map(|nth| {
                let mut release = release(nth, 1, "Night Ferry", "1994", "CD");
                release["release-group"]["id"] = group(nth).into();
                release
            });
            page("releases", rows.collect())
        });
        let known: Vec<_> = (0..1400).filter(|nth| !is_late(*nth)).map(group).collect();
        let found = late_albums(&stub_client(&base), ARTIST, &known)
            .await
            .unwrap();
        let found: Vec<_> = (found.into_iter())
            .filter_map(|late| late.album.release_group_mbid)
            .collect();
        assert_eq!(found, [7, 307, 607, 907, 1207].map(group));
        let seen = seen.lock().unwrap();
        assert!(seen.len() <= 5, "{} questions", seen.len());
        assert!(seen.iter().all(|request| request.target.len() < 3600));
    }

    #[tokio::test]
    async fn the_question_for_videos_fits_an_address_however_many_albums_are_late() {
        let (base, seen) = serve_fn(|request| {
            if request.target.starts_with("/ws/2/recording") {
                return page("recordings", vec![]);
            }
            let rows = (0..99).map(|nth| release(nth, nth, "Night Ferry", "1994", "Digital Media"));
            page("releases", rows.collect())
        });
        let found = late_albums(&stub_client(&base), ARTIST, &[]).await.unwrap();
        assert_eq!(found.len(), 99);
        let seen = seen.lock().unwrap();
        let longest = seen.iter().map(|request| request.target.len()).max();
        assert!(longest < Some(3600), "{longest:?}");
    }
}
