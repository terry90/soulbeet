//! A search of the catalog, answered part by part: what this server knows first, then what
//! MusicBrainz adds.

use shared::catalog_search::{give_up, CatalogSection};
use shared::metadata::{CatalogAlbum, CatalogProvider, CatalogTrack, UnifiedCatalogSearch};
use shared::search_norm::search_text;
use soulbeet::local_catalog;
use soulbeet::MetadataError;
use tracing::warn;

use super::catalog_readers::Readers;
use super::metadata::provider_failure;
use super::running_searches::{Ask, Found, Progress};

pub(super) fn blank_answer(words: String) -> UnifiedCatalogSearch {
    UnifiedCatalogSearch {
        query: words,
        provider: CatalogProvider::Musicbrainz,
        fallback_used: false,
        tracks: Vec::new(),
        albums: Vec::new(),
        artists: Vec::new(),
        unanswered: Vec::new(),
        stage: 0,
        pending: Vec::new(),
    }
}

/// None when nobody waits for the rest any more.
pub(super) async fn search(readers: Readers, ask: Ask, progress: Progress) -> Option<Found> {
    let Ask {
        words,
        only_musicbrainz,
        limit,
    } = ask;
    let mut answer = blank_answer(words.clone());
    answer.pending = vec![
        CatalogSection::Tracks,
        CatalogSection::Albums,
        CatalogSection::Artists,
    ];
    if let Some(local) = readers.local.as_ref().filter(|_| !only_musicbrainz) {
        let found = local.catalog.search_all(&words, limit);
        let (tracks, albums, artists) = progress.while_asked(found).await?;
        answer.pending.clear();
        let pending = &mut answer.pending;
        answer.tracks = rows_of(tracks, CatalogSection::Tracks, pending);
        answer.albums = rows_of(albums, CatalogSection::Albums, pending);
        answer.artists = rows_of(artists, CatalogSection::Artists, pending);
        answer.stage = 1;
        progress.show(answer.clone());
    }

    let live = readers.live.as_ref();
    let mut failure = None;
    while let Some(section) = answer.pending.first().copied() {
        let _turn = progress.turn().await?;
        let asked = match section {
            CatalogSection::Tracks => (live.find_tracks(&words, limit).await)
                .map(|rows| add(&mut answer.tracks, rows, is_same_track)),
            CatalogSection::Albums => (live.find_albums(&words, limit).await)
                .map(|rows| add(&mut answer.albums, rows, is_same_album)),
            CatalogSection::Artists => (live.find_artists(&words, limit).await)
                .map(|rows| add(&mut answer.artists, rows, |one, other| one.id == other.id)),
        };
        match asked {
            Ok(()) => {
                answer.pending.remove(0);
                answer.fallback_used = !only_musicbrainz;
            }
            Err(e) => {
                warn!("MusicBrainz did not answer a search for {section:?}: {e}");
                failure = Some(provider_failure(&e));
                match e {
                    MetadataError::Unreadable { .. } | MetadataError::Rejected { .. } => {
                        answer.unanswered.push(answer.pending.remove(0));
                    }
                    // The next question would only wait for the same silence.
                    _ => give_up(&mut answer.pending, &mut answer.unanswered),
                }
            }
        }
        answer.stage += 1;
        if !answer.pending.is_empty() {
            progress.show(answer.clone());
        }
    }
    Some(match failure {
        Some(failure) if answer.is_empty() => Err(failure),
        _ => Ok(answer),
    })
}

/// The rows of one section of the local answer. A weak one is `pending` until MusicBrainz was
/// asked too.
fn rows_of<T>(
    found: Result<local_catalog::Found<T>, MetadataError>,
    section: CatalogSection,
    pending: &mut Vec<CatalogSection>,
) -> Vec<T> {
    match found {
        Ok(found) => {
            if found.is_weak() {
                pending.push(section);
            }
            found.rows
        }
        Err(e) => {
            warn!("The music catalog did not answer a search for {section:?}: {e}");
            pending.push(section);
            Vec::new()
        }
    }
}

/// Appends those of `more` that are not shown yet.
fn add<T>(shown: &mut Vec<T>, more: Vec<T>, is_same: impl Fn(&T, &T) -> bool) {
    for row in more {
        if !shown.iter().any(|other| is_same(other, &row)) {
            shown.push(row);
        }
    }
}

fn is_same_track(one: &CatalogTrack, other: &CatalogTrack) -> bool {
    let names = |track: &CatalogTrack| {
        let album = track.album_title.as_deref().map(search_text);
        (search_text(&track.artist), search_text(&track.title), album)
    };
    one.id == other.id || (one.variant_label == other.variant_label && names(one) == names(other))
}

/// Pressings of one album that a listener cannot tell apart are one row.
fn is_same_album(one: &CatalogAlbum, other: &CatalogAlbum) -> bool {
    let group = one.release_group_mbid.as_deref();
    let is_same_edition = one.edition.is_none() || other.edition.is_none() || one.edition == other.edition;
    one.id == other.id
        || (group.is_some()
            && group == other.release_group_mbid.as_deref()
            && is_same_edition
            && search_text(&one.title) == search_text(&other.title))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use shared::catalog_search::Staged;
    use shared::failure::{FailureCode, Service};

    use super::*;
    use crate::core::catalog_readers::test_readers::{
        album, artist, damaged_catalog, mbid, track, with_catalog, without_catalog, FakeLive,
        ENDLESS_SONGS,
    };
    use crate::core::metadata::search_with;
    use crate::core::running_searches::{RunningSearches, CATALOG_DEADLINE};
    use CatalogSection::{Albums, Artists, Tracks};

    const NEVERMIND: &str = "nirvana nevermind";

    fn songs() -> FakeLive {
        FakeLive {
            tracks: vec![track("t1", "Lithium", "Nirvana")],
            albums: vec![album("r1", "Nevermind", "Nirvana")],
            artists: vec![artist("a1", "Nirvana")],
            ..FakeLive::default()
        }
    }

    fn slow(live: FakeLive, seconds: u64) -> FakeLive {
        FakeLive {
            takes: Duration::from_secs(seconds),
            ..live
        }
    }

    async fn ask(
        searches: &RunningSearches,
        readers: &Readers,
        words: &str,
        seen: Option<u32>,
    ) -> Found {
        search_with(searches, readers.clone(), (words, None, 10), seen).await
    }

    fn ids(answer: &UnifiedCatalogSearch) -> Vec<String> {
        let tracks = answer.tracks.iter().map(|row| row.id.clone());
        let albums = answer.albums.iter().map(|row| row.id.clone());
        let artists = answer.artists.iter().map(|row| row.id.clone());
        tracks.chain(albums).chain(artists).collect()
    }

    #[tokio::test]
    async fn what_the_catalog_here_knows_well_is_asked_of_nobody_else() {
        let (readers, live) = with_catalog(songs()).await;
        let answer = ask(&RunningSearches::default(), &readers, "daft punk", Some(0)).await;
        let answer = answer.unwrap();
        assert!(answer.is_complete() && !answer.fallback_used);
        assert_eq!(answer.provider, CatalogProvider::Musicbrainz);
        assert_eq!(answer.artists[0].id, mbid('a', 2));
        assert!(!answer.tracks.is_empty() && !answer.albums.is_empty());
        assert!(live.asked().is_empty(), "{:?}", live.asked());
    }

    #[tokio::test]
    async fn a_weak_kind_of_row_is_asked_of_musicbrainz_and_added_below() {
        let live = FakeLive {
            tracks: vec![
                track(&mbid('d', 2), "Aerodynamic", "Daft Punk"),
                track("t9", "Aerodynamic (Live)", "Daft Punk"),
            ],
            takes: Duration::from_millis(100),
            ..FakeLive::default()
        };
        let (readers, live) = with_catalog(live).await;
        let searches = RunningSearches::default();
        let words = "daft punk aerodynamic live";

        let first = ask(&searches, &readers, words, Some(0)).await.unwrap();
        assert_eq!(first.stage, 1);
        assert_eq!(first.pending[0], Tracks);
        assert!(!first.tracks.is_empty());
        let mut shown = first.clone();
        while !shown.is_complete() {
            let next = ask(&searches, &readers, words, Some(shown.stage)).await;
            let next = next.unwrap();
            assert!(next.stage > shown.stage);
            assert!(next.tracks.starts_with(&shown.tracks));
            assert!(next.albums.starts_with(&shown.albums));
            assert!(next.artists.starts_with(&shown.artists));
            shown = next;
        }
        assert_eq!(shown.tracks.len(), first.tracks.len() + 1);
        assert_eq!(shown.tracks.last().unwrap().id, "t9");
        assert!(shown.fallback_used);
        let weak: Vec<&str> = (first.pending.iter())
            .map(|section| match section {
                Tracks => "tracks",
                Albums => "albums",
                Artists => "artists",
            })
            .collect();
        assert_eq!(live.asked(), weak);
    }

    #[tokio::test]
    async fn an_app_that_knows_no_stages_gets_everything_at_once() {
        let (readers, _) = with_catalog(FakeLive {
            tracks: vec![track("t9", "Aerodynamic (Live)", "Daft Punk")],
            ..FakeLive::default()
        })
        .await;
        let words = "daft punk aerodynamic live";
        let answer = ask(&RunningSearches::default(), &readers, words, None).await;
        let answer = answer.unwrap();
        assert!(answer.is_complete());
        assert_eq!(answer.tracks.last().unwrap().id, "t9");
        assert!(answer.unanswered.is_empty());
    }

    #[tokio::test]
    async fn rows_of_the_catalog_here_stay_when_musicbrainz_is_down() {
        let (readers, _) = with_catalog(FakeLive::default().down()).await;
        let searches = RunningSearches::default();
        let words = "daft punk aerodynamic live";
        let answer = ask(&searches, &readers, words, None).await.unwrap();
        assert!(!answer.tracks.is_empty());
        assert!(answer.unanswered.contains(&Tracks));
        assert!(!answer.fallback_used);

        let nothing = ask(&searches, &readers, "zzyzx qwertz", None).await;
        assert_eq!(
            nothing.unwrap_err().code,
            FailureCode::MetadataUnavailable
        );
    }

    #[tokio::test]
    async fn without_a_catalog_each_kind_of_row_is_shown_as_it_arrives() {
        let (readers, live) = without_catalog(songs());
        let searches = RunningSearches::default();
        let whole = ask(&searches, &readers, NEVERMIND, None).await.unwrap();
        assert_eq!(ids(&whole), ["t1", "r1", "a1"]);
        assert_eq!(whole.stage, 3);
        assert_eq!(live.asked(), ["tracks", "albums", "artists"]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_shows_the_songs_while_albums_and_artists_are_looked_up() {
        let (readers, live) = without_catalog(slow(songs(), 1));
        let searches = RunningSearches::default();
        let first = ask(&searches, &readers, NEVERMIND, Some(0)).await.unwrap();
        assert_eq!((first.stage, ids(&first)), (1, vec!["t1".to_string()]));
        assert_eq!(first.pending, [Albums, Artists]);
        let second = ask(&searches, &readers, NEVERMIND, Some(1)).await.unwrap();
        assert_eq!((second.stage, &second.pending[..]), (2, &[Artists][..]));
        let last = ask(&searches, &readers, NEVERMIND, Some(2)).await.unwrap();
        assert!(last.is_complete());
        assert_eq!(live.asked().len(), 3);
    }

    #[tokio::test]
    async fn asking_musicbrainz_itself_passes_the_catalog_here_by() {
        let (readers, live) = with_catalog(songs()).await;
        let search = (NEVERMIND, Some(CatalogProvider::Musicbrainz), 10);
        let answer = search_with(&RunningSearches::default(), readers, search, None).await;
        let answer = answer.unwrap();
        assert_eq!(ids(&answer), ["t1", "r1", "a1"]);
        assert!(!answer.fallback_used);
        assert_eq!(live.asked().len(), 3);
    }

    #[tokio::test]
    async fn a_blank_search_asks_nobody() {
        let (readers, live) = without_catalog(songs());
        let answer = ask(&RunningSearches::default(), &readers, "  ", None).await;
        assert!(answer.unwrap().is_empty());
        assert!(live.asked().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn four_who_ask_the_same_make_one_question() {
        let (readers, live) = without_catalog(slow(songs(), 1));
        let searches = RunningSearches::default();
        let one = || ask(&searches, &readers, NEVERMIND, None);
        let (a, b, c, d) = tokio::join!(one(), one(), one(), one());
        for answer in [a, b, c, d] {
            assert_eq!(ids(&answer.unwrap()), ["t1", "r1", "a1"]);
        }
        assert_eq!(live.asked().len(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn the_next_try_joins_the_question_that_was_too_slow() {
        let (readers, live) = without_catalog(slow(songs(), 14));
        let searches = Arc::new(RunningSearches::default());
        let e = ask(&searches, &readers, NEVERMIND, None).await.unwrap_err();
        assert_eq!(e.code, FailureCode::SearchTimeout);
        assert_eq!(e.cause.unwrap().service, Service::Musicbrainz);
        // The songs come 3 s later, the rest after its own deadline.
        let again = ask(&searches, &readers, NEVERMIND, None).await.unwrap();
        assert_eq!(ids(&again), ["t1"]);
        assert_eq!(again.unanswered, [Albums, Artists]);
        assert_eq!(live.asked(), ["tracks", "albums"]);
    }

    #[tokio::test(start_paused = true)]
    async fn musicbrainz_is_asked_no_more_once_everybody_left() {
        let (readers, live) = without_catalog(slow(songs(), 5));
        let searches = RunningSearches::default();
        let hung_up = tokio::time::timeout(
            Duration::from_secs(1),
            ask(&searches, &readers, NEVERMIND, None),
        );
        assert!(hung_up.await.is_err());
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(live.asked(), ["tracks"]);
        // The next one starts over.
        let answer = ask(&searches, &readers, NEVERMIND, None).await.unwrap();
        assert_eq!(ids(&answer), ["t1", "r1"]);
        assert_eq!(live.asked()[1..3], ["tracks", "albums"]);
    }

    #[tokio::test]
    async fn the_catalog_here_is_searched_no_more_once_everybody_left() {
        let (readers, _) = without_catalog(songs());
        let local = Some(damaged_catalog(ENDLESS_SONGS).await);
        let catalog = Arc::downgrade(local.as_ref().unwrap());
        let readers = Readers { local, ..readers };
        let searches = RunningSearches::default();
        let hung_up = tokio::time::timeout(
            Duration::from_millis(200),
            ask(&searches, &readers, NEVERMIND, None),
        );
        assert!(hung_up.await.is_err());
        drop(readers);
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(catalog.upgrade().is_none(), "somebody still reads it");
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_that_got_a_part_and_closed_is_not_waited_for() {
        let (readers, live) = without_catalog(slow(songs(), 3));
        let searches = RunningSearches::default();
        let first = ask(&searches, &readers, NEVERMIND, Some(0)).await.unwrap();
        assert_eq!(first.stage, 1);
        tokio::time::sleep(Duration::from_secs(60)).await;
        // The albums were asked for while the page could still come back.
        assert_eq!(live.asked(), ["tracks", "albums"]);
    }

    #[tokio::test(start_paused = true)]
    async fn words_that_nobody_waits_for_leave_the_line_of_a_slow_musicbrainz() {
        let (readers, live) = without_catalog(slow(songs(), 8));
        let searches = RunningSearches::default();
        let early = futures::future::join_all(
            ["a", "b", "c"].map(|words| ask(&searches, &readers, words, Some(0))),
        );
        let late = async {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let hung_up = ask(&searches, &readers, "d", Some(0));
            tokio::time::timeout(Duration::from_secs(1), hung_up).await
        };
        let (early, late) = tokio::join!(early, late);
        assert!(early.iter().all(Result::is_ok) && late.is_err());
        let asked = live.asked();
        assert_eq!(asked.iter().filter(|asked| **asked == "tracks").count(), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_page_keeps_its_rows_and_hears_of_a_failure_only_once() {
        let live = songs();
        live.down.lock().unwrap().insert("albums");
        let (readers, live) = without_catalog(slow(live, 1));
        let searches = RunningSearches::default();
        let first = ask(&searches, &readers, NEVERMIND, Some(0)).await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        // It ended before the page asked again.
        for _ in 0..2 {
            let last = ask(&searches, &readers, NEVERMIND, Some(first.stage)).await;
            let last = last.unwrap();
            assert_eq!(ids(&last), ["t1"]);
            assert_eq!(last.unanswered, [Albums, Artists]);
        }
        assert_eq!(live.asked(), ["tracks", "albums"]);

        // Try again does ask.
        live.down.lock().unwrap().clear();
        let again = ask(&searches, &readers, NEVERMIND, None).await.unwrap();
        assert_eq!(ids(&again), ["t1", "r1", "a1"]);
        assert!(again.unanswered.is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn what_is_there_at_the_deadline_is_given_out() {
        let (readers, _) = without_catalog(slow(songs(), 7));
        let started = tokio::time::Instant::now();
        let answer = ask(&RunningSearches::default(), &readers, NEVERMIND, None).await;
        assert_eq!(started.elapsed(), CATALOG_DEADLINE);
        let answer = answer.unwrap();
        assert_eq!(ids(&answer), ["t1"]);
        assert!(answer.pending.is_empty());
        assert_eq!(answer.unanswered, [Albums, Artists]);
    }

    #[test]
    fn a_row_is_added_once_and_other_versions_stay() {
        let of = |title: &str, on: &str, version: Option<&str>, id: &str| CatalogTrack {
            album_title: Some(on.to_string()),
            variant_label: version.map(str::to_string),
            ..track(id, title, "Daft Punk")
        };
        let mut shown = vec![of("Aerodynamic", "Discovery", None, "1")];
        let more = vec![
            of("AERODYNAMIC", "Discovery", None, "2"),
            of("Aerodynamic", "Discovery", Some("Live"), "3"),
            of("Aerodynamic", "Alive 2007", None, "4"),
            of("Aerodynamic (2021 Remaster)", "Discovery", None, "5"),
            of("Something else", "Elsewhere", None, "1"),
        ];
        add(&mut shown, more, is_same_track);
        let ids: Vec<&str> = shown.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["1", "3", "4", "5"]);

        let of = |title: &str, group: Option<&str>, id: &str| CatalogAlbum {
            release_group_mbid: group.map(str::to_string),
            ..album(id, title, "Daft Punk")
        };
        let mut shown = vec![of("Discovery", Some("g1"), "1")];
        let more = vec![
            of("Discovery", Some("g1"), "2"),
            of("Discovery (Deluxe)", Some("g1"), "3"),
            of("Discovery", Some("g2"), "4"),
            of("Discovery", None, "5"),
        ];
        add(&mut shown, more, is_same_album);
        let ids: Vec<&str> = shown.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["1", "3", "4", "5"]);
    }
}
