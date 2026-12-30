use async_trait::async_trait;
use shared::clips::ClipAddress;
use soulbeet::clips::Wording;
use soulbeet::local_catalog::LocalCatalog;

use super::*;
use crate::core::catalog_readers::test_readers::{mbid, small_catalog};
use crate::db::test_db;

type Reply = Box<dyn Fn(&ClipLookup) -> Result<Vec<ClipRow>, ClipError> + Send + Sync>;

struct FakeSource {
    reply: Mutex<Reply>,
    takes: Duration,
    asked: Mutex<Vec<Question>>,
}

#[async_trait]
impl ClipSource for FakeSource {
    async fn find(
        &self,
        lookup: &ClipLookup,
        region: ClipRegion,
    ) -> Result<Vec<ClipRow>, ClipError> {
        self.asked.lock().unwrap().push((region, lookup.clone()));
        tokio::time::sleep(self.takes).await;
        (self.reply.lock().unwrap())(lookup)
    }
}

impl FakeSource {
    fn new(
        reply: impl Fn(&ClipLookup) -> Result<Vec<ClipRow>, ClipError> + Send + Sync + 'static,
    ) -> (Clips, Arc<Self>) {
        let source = Arc::new(Self {
            reply: Mutex::new(Box::new(reply)),
            takes: Duration::from_millis(100),
            asked: Mutex::default(),
        });
        (Clips::new(source.clone()), source)
    }

    fn answers(
        &self,
        reply: impl Fn(&ClipLookup) -> Result<Vec<ClipRow>, ClipError> + Send + Sync + 'static,
    ) {
        *self.reply.lock().unwrap() = Box::new(reply);
    }

    fn asked(&self) -> Vec<ClipLookup> {
        let asked = self.asked.lock().unwrap();
        asked.iter().map(|(_, lookup)| lookup.clone()).collect()
    }
}

fn region(code: &str) -> ClipRegion {
    ClipRegion::parse(code).unwrap()
}

/// `track` as Apple would sell it.
fn sold(track: &TrackOccurrence) -> ClipRow {
    ClipRow {
        id: track.position.into(),
        release: 1,
        is_video: false,
        region: Some(region("FR")),
        artist: track.credits[0].name.clone(),
        title: track.title.clone(),
        album: track.release_title.clone(),
        album_artist: None,
        disc: track.disc,
        disc_count: track.disc_count,
        position: track.position,
        track_count: track.track_count,
        year: None,
        duration_ms: track.duration_ms,
        words: Wording::Plain,
        album_words: Wording::Plain,
        address: Some(ClipAddress::new(format!(
            "https://example.invalid/{}.m4a",
            track.position
        ))),
    }
}

async fn tracks_of(catalog: &LocalCatalog, release: u32) -> Vec<TrackOccurrence> {
    let album = catalog.album_detail(&mbid('c', release)).await.unwrap();
    let mut tracks = Vec::new();
    for row in album.tracks {
        let key = row.key.unwrap().parse().unwrap();
        if let TrackFound::One(track) = catalog.find_by_key(&key).await.unwrap() {
            tracks.push(*track);
        }
    }
    tracks
}

fn ask_for(tracks: &[TrackOccurrence]) -> ClipAsk {
    ClipAsk {
        keys: tracks.iter().map(|track| track.key.to_string()).collect(),
        ..ClipAsk::default()
    }
}

async fn found(clips: &Clips, catalog: &LocalCatalog, ask: &ClipAsk) -> Vec<ClipState> {
    let answer = clips.find(catalog, region("FR"), ask, clips.epoch()).await;
    answer.clips.into_iter().map(|clip| clip.state).collect()
}

fn is_ready(state: &ClipState) -> bool {
    matches!(state, ClipState::Ready { seconds: 30, .. })
}

fn later(minutes: u32) -> Vec<ClipState> {
    let retry_secs = minutes * 60;
    vec![ClipState::Later { retry_secs }; 2]
}

/// The clock stands still only here: a paused one gives up on a busy catalog.
async fn pass(time: Duration) {
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
}

fn words(text: &str) -> ClipLookup {
    ClipLookup::Words(text.to_string())
}

#[tokio::test]
async fn a_release_is_asked_once_and_remembered_for_ten_minutes() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    assert_eq!(tracks.len(), 2);
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    let ask = ask_for(&tracks);

    let states = found(&clips, &open.catalog, &ask).await;
    assert!(
        states.len() == 2 && states.iter().all(is_ready),
        "{states:?}"
    );
    assert_eq!(
        source.asked(),
        [ClipLookup::Barcode("0720642442524".to_string())]
    );

    pass(KEPT - Duration::from_secs(5)).await;
    found(&clips, &open.catalog, &ask_for(&tracks[..1])).await;
    assert_eq!(source.asked().len(), 1);
    pass(Duration::from_secs(10)).await;
    found(&clips, &open.catalog, &ask).await;
    assert_eq!(source.asked().len(), 2);
}

#[tokio::test]
async fn another_edition_is_named_also_from_what_is_remembered() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let mut rows: Vec<_> = tracks.iter().map(sold).collect();
    rows[1].album.push_str(" (Deluxe Edition)");
    rows[1].track_count += 9;
    rows[1].year = tracks[1].date.as_ref().map(|date| date[..4].to_string());
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    for _ in 0..2 {
        let states = found(&clips, &open.catalog, &ask_for(&tracks)).await;
        let named: Vec<_> = states
            .iter()
            .map(|state| match state {
                ClipState::Ready { other_edition, .. } => other_edition.as_deref(),
                other => panic!("no clip: {other:?}"),
            })
            .collect();
        assert_eq!(named, [None, Some("Nevermind (Deluxe Edition)")]);
    }
    assert_eq!(source.asked().len(), 1);
}

#[tokio::test]
async fn listeners_of_two_countries_never_share_an_answer() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    let ask = ask_for(&tracks);
    assert!(found(&clips, &open.catalog, &ask)
        .await
        .iter()
        .all(is_ready));
    // The rows are of the French store.
    let answer = clips.find(&open.catalog, region("US"), &ask, 0).await;
    let states = answer.clips.iter().map(|clip| &clip.state);
    assert_eq!(states.filter(|state| is_ready(state)).count(), 0);
    let asked = source.asked.lock().unwrap();
    assert_eq!(asked[0].0, region("FR"));
    assert!(asked[1..].iter().all(|(of, _)| *of == region("US")) && asked.len() > 1);
}

#[tokio::test]
async fn words_are_only_asked_when_the_barcode_leads_to_no_song() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |lookup| {
        let mut rows = rows.clone();
        rows.iter_mut()
            .for_each(|row| row.is_video = matches!(lookup, ClipLookup::Barcode(_)));
        Ok(rows)
    });
    let states = found(&clips, &open.catalog, &ask_for(&tracks)).await;
    assert!(states.iter().all(is_ready), "{states:?}");
    assert_eq!(source.asked()[1..], [words("Nirvana Nevermind")]);
}

#[tokio::test]
async fn everybody_who_sees_the_same_shares_one_request() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    let (first, second) = (ask_for(&tracks[..1]), ask_for(&tracks[1..]));
    let (first, second) = tokio::join!(
        found(&clips, &open.catalog, &first),
        found(&clips, &open.catalog, &second),
    );
    assert!(is_ready(&first[0]) && is_ready(&second[0]));
    assert_eq!(source.asked().len(), 1);
    assert!(lock(&clips.state).running.is_empty());
}

fn result(release: u32, recording: u32) -> CatalogKey {
    CatalogKey::recording(&mbid('c', release), &mbid('d', recording)).unwrap()
}

#[tokio::test]
async fn a_song_on_several_releases_is_the_one_on_the_shown_release() {
    let open = small_catalog().await;
    let song = &tracks_of(&open.catalog, 2).await[1];
    assert_eq!(song.recording_mbid, mbid('d', 9));
    let rows = vec![sold(song)];
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    for release in [2, 3] {
        let ask = ClipAsk {
            keys: vec![result(release, 9).to_string()],
            ..ClipAsk::default()
        };
        let states = found(&clips, &open.catalog, &ask).await;
        assert!(states.len() == 1 && is_ready(&states[0]), "{states:?}");
    }
    let barcodes = ["0720642442524", "720642442524"];
    assert_eq!(
        source.asked(),
        barcodes.map(|code| ClipLookup::Barcode(code.to_string()))
    );
}

#[tokio::test]
async fn a_song_twice_on_the_shown_release_or_unknown_is_not_looked_up() {
    let open = small_catalog().await;
    let (clips, source) = FakeSource::new(|_| Ok(Vec::new()));
    let gone = CatalogKey::track(&mbid('c', 2), &mbid('e', 999)).unwrap();
    let ask = ClipAsk {
        keys: vec![
            result(13, 9).to_string(),
            gone.to_string(),
            "nonsense".to_string(),
        ],
        words: Some("nirvana".to_string()),
        region: None,
    };
    assert_eq!(found(&clips, &open.catalog, &ask).await, []);
    assert_eq!(source.asked(), []);
}

#[tokio::test]
async fn one_request_serves_a_page_of_results_and_what_is_scrolled_to() {
    let open = small_catalog().await;
    let on_shown = tracks_of(&open.catalog, 2).await;
    let rows: Vec<_> = on_shown.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    let ask = |keys: &[CatalogKey]| ClipAsk {
        keys: keys.iter().map(CatalogKey::to_string).collect(),
        words: Some("nirvana".to_string()),
        region: None,
    };
    let page = ask(&[result(2, 8), result(2, 9), result(13, 8)]);
    let states = found(&clips, &open.catalog, &page).await;
    assert!(is_ready(&states[0]) && is_ready(&states[1]), "{states:?}");
    assert_eq!(states[2], ClipState::None);
    for key in [result(2, 9), result(3, 8)] {
        assert_eq!(found(&clips, &open.catalog, &ask(&[key])).await.len(), 1);
    }
    assert_eq!(source.asked(), [words("nirvana")]);
}

#[tokio::test]
async fn more_keys_than_a_screen_has_are_left_out() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let (clips, _) = FakeSource::new(|_| Ok(Vec::new()));
    let mut ask = ask_for(&tracks[..1]);
    ask.keys = vec!["nonsense".to_string(); MAX_CLIP_KEYS];
    ask.keys.extend(ask_for(&tracks).keys);
    assert_eq!(found(&clips, &open.catalog, &ask).await, []);
}

#[tokio::test]
async fn an_outage_is_not_remembered() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let (clips, source) = FakeSource::new(|_| Err(ClipError::Unavailable));
    let ask = ask_for(&tracks);
    assert_eq!(found(&clips, &open.catalog, &ask).await, later(1));
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    source.answers(move |_| Ok(rows.clone()));
    assert!(found(&clips, &open.catalog, &ask)
        .await
        .iter()
        .all(is_ready));
}

#[tokio::test]
async fn a_refusal_closes_for_longer_each_time() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let (clips, source) = FakeSource::new(|_| Err(ClipError::Refused));
    let ask = ask_for(&tracks);
    for (nth, minutes) in [1, 2, 4, 8, 16, 30, 30].into_iter().enumerate() {
        assert_eq!(found(&clips, &open.catalog, &ask).await, later(minutes));
        assert_eq!(found(&clips, &open.catalog, &ask).await, later(minutes));
        assert_eq!(source.asked().len(), nth + 1);
        pass(Duration::from_secs(u64::from(minutes) * 60)).await;
    }
    source.answers(|_| Ok(Vec::new()));
    found(&clips, &open.catalog, &ask).await;
    clips.forget();
    source.answers(|_| Err(ClipError::Refused));
    assert_eq!(found(&clips, &open.catalog, &ask).await, later(1));
}

#[tokio::test(start_paused = true)]
async fn the_sixteenth_request_of_a_minute_waits_a_second_at_most() {
    let (clips, source) = FakeSource::new(|_| Ok(Vec::new()));
    let ask = |nth: usize| clips.rows((region("FR"), words(&nth.to_string())), 0);
    for nth in 0..REQUESTS {
        assert!(ask(nth).await.is_ok());
    }
    let start = Instant::now();
    let wait = ask(REQUESTS).await.unwrap_err();
    assert!(wait > Duration::from_secs(50) && wait < WINDOW, "{wait:?}");
    assert_eq!(start.elapsed(), Duration::ZERO);

    tokio::time::advance(wait - Duration::from_millis(900)).await;
    assert!(ask(REQUESTS).await.is_ok());
    assert_eq!(source.asked().len(), REQUESTS + 1);
}

#[tokio::test]
async fn no_more_than_two_thousand_rows_are_held() {
    let open = small_catalog().await;
    let row = sold(&tracks_of(&open.catalog, 2).await[0]);
    tokio::time::pause();
    let (clips, _) = FakeSource::new(move |_| Ok(vec![row.clone(); 300]));
    for nth in 0..10 {
        let asked = clips.rows((region("FR"), words(&nth.to_string())), 0).await;
        assert_eq!(asked.unwrap().len(), 300);
    }
    let state = lock(&clips.state);
    assert_eq!(state.kept.len(), 6);
    assert_eq!(state.kept.back().unwrap().0 .1, words("9"));
}

#[tokio::test]
async fn nothing_is_told_after_a_change_of_the_settings_or_the_catalog() {
    let open = small_catalog().await;
    let tracks = tracks_of(&open.catalog, 2).await;
    let rows: Vec<_> = tracks.iter().map(sold).collect();
    let (clips, source) = FakeSource::new(move |_| Ok(rows.clone()));
    let ask = ask_for(&tracks);
    let changed = async {
        while source.asked().is_empty() {
            tokio::task::yield_now().await;
        }
        clips.forget();
    };
    let (states, ()) = tokio::join!(found(&clips, &open.catalog, &ask), changed);
    assert_eq!(states, []);
    assert!(lock(&clips.state).kept.is_empty());

    let before = clips.epoch();
    clips.forget();
    let late = clips.find(&open.catalog, region("FR"), &ask, before).await;
    assert_eq!(late, ClipAnswer::default());
    assert_eq!(source.asked().len(), 1);
}

#[tokio::test]
async fn previews_are_on_until_an_administrator_turns_them_off() {
    let db = test_db::migrated().await;
    let untouched = settings_in(&db).await.unwrap();
    assert!(untouched.enabled);
    assert_eq!(untouched, ClipSettings::default());
    for (enabled, chosen) in [(true, Some("CA")), (false, Some("CA")), (true, None)] {
        let settings = ClipSettings {
            enabled,
            region: chosen.and_then(ClipRegion::parse),
        };
        change_settings_in(&db, settings.clone()).await.unwrap();
        assert_eq!(settings_in(&db).await.unwrap(), settings);
    }
}
