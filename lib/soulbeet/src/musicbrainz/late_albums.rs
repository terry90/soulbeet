//! The albums of an artist that a catalog made some time ago does not have.
//!
//! Many albums enter MusicBrainz years after they came out, so a date finds only some of them.
//! Leaving out what is known finds them all, mostly with one question.

use itertools::Itertools;

use super::*;
use crate::catalog_track::LateAlbum;

/// So much of an MBID tells an album from the known ones. Whole ones would not fit an address.
const KNOWN_START: usize = 5;
/// Known albums that one question leaves out. MusicBrainz takes an address of 3.5 KB and refuses
/// one of 6.5 KB.
const KNOWN_AT_ONCE: usize = 450;
const PAGE: u8 = 100;
const PAGES: u16 = 3;

/// Lucene for the releases by `artist` on albums, EPs and singles that start like none of
/// `known`, which are sorted, for the album MBIDs from `from` to `to`.
fn question(artist: &str, known: &[&str], from: Option<&str>, to: Option<&str>) -> String {
    let mut lucene = format!(
        "{} AND (primarytype:album OR primarytype:ep OR primarytype:single) \
         AND NOT (status:* AND NOT status:official)",
        phrase("arid", artist)
    );
    if from.is_some() || to.is_some() {
        let (from, to) = (from.unwrap_or("*"), to.unwrap_or("*"));
        lucene += &format!(" AND rgid:[{from} TO {to}}}");
    }
    if !known.is_empty() {
        // Between words without an operator MusicBrainz reads OR, and an address has no room for it.
        let starts = known.iter().map(|start| format!("{start}*")).join(" ");
        lucene += &format!(" AND NOT rgid:({starts})");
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
    let parts: Vec<&[&str]> = match starts.is_empty() {
        true => vec![&[]],
        false => starts.chunks(KNOWN_AT_ONCE).collect(),
    };
    let mut releases = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        let from = (at > 0).then(|| part[0]);
        let to = parts.get(at + 1).map(|next| next[0]);
        read_releases(client, &question(artist, part, from, to), &mut releases).await?;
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
    let releases = asked
        .map(|late| format!("reid:{}", late.album.id))
        .join(" OR ");
    if releases.is_empty() {
        return Ok(albums);
    }
    let lucene = query_param(&format!("video:true AND ({releases})"));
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

    #[tokio::test]
    async fn many_known_albums_take_several_questions_that_leave_no_gap() {
        let (base, seen) = serve_fn(|_| page("releases", vec![]));
        let known: Vec<_> = (0..KNOWN_AT_ONCE * 2 + 1)
            .map(|nth| format!("{nth:05x}001-1111-4111-8111-111111111111"))
            .collect();
        let found = late_albums(&stub_client(&base), ARTIST, &known).await;
        assert_eq!(found.unwrap(), []);
        let seen = seen.lock().unwrap();
        let ranges: Vec<_> = (seen.iter().map(query))
            .map(|asked| {
                let from = asked.find("rgid:[").unwrap();
                asked[from..].split_once('}').unwrap().0.to_string()
            })
            .collect();
        assert_eq!(
            ranges,
            [
                "rgid:[* TO 001c2",
                "rgid:[001c2 TO 00384",
                "rgid:[00384 TO *"
            ]
        );
        assert!(seen.iter().all(|request| request.target.len() < 3500));
    }
}
