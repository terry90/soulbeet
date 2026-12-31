//! Albums that MusicBrainz has and the catalog on this server does not have yet.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use shared::catalog_search::CatalogSection;
use shared::metadata::{ArtistCatalog, CatalogAlbum};
use soulbeet::catalog_track::LATE_ALBUMS_KNOWN;
use soulbeet::knowledge::{self, DAY};
use soulbeet::release_rules::DiscographyPlace;
use soulbeet::traits::{CatalogReader, KnowledgeCache};
use soulbeet::MetadataError;
use tokio::sync::{watch, Semaphore};
use tokio::time::Instant;
use tracing::warn;

use super::catalog_readers::{OpenCatalog, Readers};

/// How long a busy MusicBrainz is left alone.
const REST: Duration = Duration::from_secs(10 * 60);
/// Until an artist whose question it refused, or whose answer was of no use, is asked for again.
const REFUSED: Duration = Duration::from_secs(60 * 60);
/// It counts as busy when it takes longer for one artist.
const PATIENCE: Duration = Duration::from_secs(60);

type Answer = watch::Receiver<Option<Vec<CatalogAlbum>>>;

#[derive(Default)]
struct State {
    running: HashMap<String, Answer>,
    rests_until: Option<Instant>,
}

pub(super) enum Late {
    Known(Vec<CatalogAlbum>),
    /// Being looked up.
    Pending,
    /// MusicBrainz has nothing to add or cannot be asked now.
    Nothing,
}

#[derive(Clone)]
pub(super) struct LateAlbums {
    cache: Arc<dyn KnowledgeCache>,
    state: Arc<Mutex<State>>,
    /// One artist at a time, so that a search gets its turns in between.
    turn: Arc<Semaphore>,
}

impl LateAlbums {
    pub fn kept_in(cache: Arc<dyn KnowledgeCache>) -> Self {
        Self {
            cache,
            state: Arc::default(),
            turn: Arc::new(Semaphore::new(1)),
        }
    }

    /// The stage of `page` after `seen`. The first one is there at once and says when albums are
    /// still being looked up. The next one waits for them, but no longer than `wait`.
    pub async fn stage(
        &self,
        readers: &Readers,
        mut page: ArtistCatalog,
        seen: u32,
        wait: Duration,
    ) -> ArtistCatalog {
        let wait = if seen == 0 { Duration::ZERO } else { wait };
        page.stage = seen.saturating_add(1);
        // Only a page that MusicBrainz made has such rows, and it lacks nothing.
        if (page.albums.iter()).any(|row| row.release_group_mbid.is_none()) {
            return page;
        }
        match self.find(readers, &page.artist.id, wait).await {
            Late::Known(late) => add(&mut page, late),
            Late::Pending if seen == 0 => page.pending = vec![CatalogSection::Albums],
            Late::Pending | Late::Nothing => {}
        }
        page
    }

    pub async fn find(&self, readers: &Readers, artist: &str, wait: Duration) -> Late {
        let Some(generation) = readers.generation() else {
            return Late::Nothing;
        };
        let key = format!("kc1:late-albums:{artist}:{generation}");
        if let Some(kept) = self.kept(&key).await {
            return Late::Known(kept);
        }
        let Some(mut answer) = self.join(&key, readers, artist).await else {
            return Late::Nothing;
        };
        if wait.is_zero() {
            return Late::Pending;
        }
        let found = tokio::time::timeout(wait, answer.wait_for(Option::is_some)).await;
        match found {
            Ok(Ok(found)) => found.clone().map_or(Late::Nothing, Late::Known),
            Ok(Err(_)) => Late::Nothing,
            Err(_) => Late::Pending,
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn is_resting(&self) -> bool {
        self.lock()
            .rests_until
            .is_some_and(|until| Instant::now() < until)
    }

    async fn kept(&self, key: &str) -> Option<Vec<CatalogAlbum>> {
        let kept = knowledge::read(self.cache.as_ref(), key).await;
        kept.unwrap_or_else(|e| {
            warn!("Could not look for the late albums of an artist: {e}");
            None
        })
    }

    /// The lookup under `key`, which goes on without its askers. None when there is none to make.
    async fn join(&self, key: &str, readers: &Readers, artist: &str) -> Option<Answer> {
        if self.is_resting() {
            return None;
        }
        if let Some(running) = self.lock().running.get(key) {
            return Some(running.clone());
        }
        let local = readers.local.as_ref()?;
        let known = local.catalog.known_albums(artist, LATE_ALBUMS_KNOWN).await;
        let known = known.ok().flatten()?;
        let mut state = self.lock();
        if let Some(running) = state.running.get(key) {
            return Some(running.clone());
        }
        let (done, answer) = watch::channel(None);
        state.running.insert(key.to_string(), answer.clone());
        let (late, key) = (self.clone(), key.to_string());
        let ask = ask(
            readers.live.clone(),
            Arc::downgrade(local),
            artist.to_string(),
            known,
        );
        tokio::spawn(async move {
            let found = late.look_up(&key, ask).await;
            late.lock().running.remove(&key);
            done.send_replace(found);
        });
        Some(answer)
    }

    async fn look_up(
        &self,
        key: &str,
        ask: impl Future<Output = Result<Vec<CatalogAlbum>, Trouble>> + Send + 'static,
    ) -> Option<Vec<CatalogAlbum>> {
        let _turn = self.turn.acquire().await.ok()?;
        if let Some(kept) = self.kept(key).await {
            return Some(kept);
        }
        if self.is_resting() {
            return None;
        }
        // On its own, as musicbrainz_rs panics when a refusal does not say for how long.
        let asked = tokio::spawn(tokio::time::timeout(PATIENCE, ask)).await;
        let trouble = match asked {
            Ok(Ok(Ok(found))) => {
                self.keep(key, &found, DAY).await;
                return Some(found);
            }
            Ok(Ok(Err(Trouble::Busy(e)))) => e.to_string(),
            Ok(Ok(Err(Trouble::Other(e)))) => {
                warn!("Could not tell the late albums of an artist: {e}");
                self.keep(key, &Vec::new(), REFUSED).await;
                return None;
            }
            Ok(Ok(Err(Trouble::Replaced))) => return None,
            Ok(Err(_)) => format!("no answer within {} s", PATIENCE.as_secs()),
            Err(e) => e.to_string(),
        };
        warn!("Leaving MusicBrainz alone, which did not tell the late albums: {trouble}");
        self.lock().rests_until = Some(Instant::now() + REST);
        None
    }

    async fn keep(&self, key: &str, found: &Vec<CatalogAlbum>, ttl: Duration) {
        if let Err(e) = knowledge::store(self.cache.as_ref(), key, found, ttl).await {
            warn!("Could not keep the late albums of an artist: {e}");
        }
    }
}

/// Why the late albums of an artist are not known.
enum Trouble {
    /// MusicBrainz did not answer.
    Busy(MetadataError),
    /// It refused, or the catalog here could not be read.
    Other(MetadataError),
    /// The catalog that lacks them is no longer in use.
    Replaced,
}

impl Trouble {
    fn of_musicbrainz(e: MetadataError) -> Self {
        match e {
            MetadataError::RateLimited { .. } | MetadataError::Unavailable { .. } => Self::Busy(e),
            _ => Self::Other(e),
        }
    }
}

/// Holds the catalog only while it reads it: an update may have to remove it first.
async fn ask(
    live: Arc<dyn CatalogReader>,
    local: Weak<OpenCatalog>,
    artist: String,
    known: Vec<String>,
) -> Result<Vec<CatalogAlbum>, Trouble> {
    if local.strong_count() == 0 {
        return Err(Trouble::Replaced);
    }
    let all = live.late_albums(&artist, &known).await;
    let all = all.map_err(Trouble::of_musicbrainz)?;
    let local = local.upgrade().ok_or(Trouble::Replaced)?;
    let mut late = Vec::new();
    for found in all {
        let is_here = local.catalog.has_any_release(&found.releases).await;
        if !is_here.map_err(Trouble::Other)? {
            late.push(found.album);
        }
    }
    Ok(late)
}

/// Puts each of `late` where it belongs in the discography.
pub(super) fn add(page: &mut ArtistCatalog, late: Vec<CatalogAlbum>) {
    for album in late {
        let group = album.release_group_mbid.as_ref();
        if group.is_some()
            && page
                .albums
                .iter()
                .any(|row| row.release_group_mbid.as_ref() == group)
        {
            continue;
        }
        let place = DiscographyPlace::of_album(&album);
        let next = (page.albums.iter()).position(|row| DiscographyPlace::of_album(row) > place);
        page.albums.insert(next.unwrap_or(page.albums.len()), album);
    }
}

#[cfg(test)]
mod tests {
    use shared::metadata::CatalogProvider;
    use soulbeet::catalog_track::{ArtistRef, LateAlbum};

    use super::*;
    use crate::core::catalog_readers::test_readers::{
        artist, damaged_catalog, mbid, with_catalog, without_catalog, FakeLive,
    };
    use crate::db::test_db;
    use crate::models::knowledge_cache::SqliteKnowledgeCache;

    const SOON: Duration = Duration::from_secs(10);

    fn late(nth: u32, title: &str, kind: &str, date: &str) -> LateAlbum {
        let album = serde_json::json!({
            "id": mbid('c', nth), "title": title, "artist": "Nirvana", "provider": "musicbrainz",
            "release_types": [kind], "first_release_date": date,
            "release_group_mbid": mbid('b', nth),
        });
        LateAlbum {
            album: serde_json::from_value(album).unwrap(),
            releases: vec![mbid('c', nth)],
        }
    }

    fn some_late() -> FakeLive {
        FakeLive {
            late: vec![
                late(903, "Lithium", "Single", "1992"),
                late(902, "In Utero", "Album", "1993-09-21"),
                late(901, "Bleach", "Album", "1989-06-15"),
            ],
            takes: Duration::from_millis(50),
            ..FakeLive::default()
        }
    }

    async fn late_albums() -> LateAlbums {
        LateAlbums::kept_in(Arc::new(SqliteKnowledgeCache::new(
            test_db::migrated().await,
        )))
    }

    async fn nirvana(readers: &Readers) -> ArtistCatalog {
        let catalog = &readers.local.as_ref().unwrap().catalog;
        let id = mbid('a', 5);
        catalog
            .artist_catalog(ArtistRef::Mbid(&id), 50)
            .await
            .unwrap()
    }

    fn titles(page: &ArtistCatalog) -> Vec<&str> {
        page.albums
            .iter()
            .map(|album| album.title.as_str())
            .collect()
    }

    #[tokio::test]
    async fn the_albums_here_come_at_once_and_the_late_ones_take_their_place_after() {
        let (readers, live) = with_catalog(some_late()).await;
        let late = late_albums().await;
        let first = late.stage(&readers, nirvana(&readers).await, 0, SOON).await;
        assert_eq!(titles(&first), ["Nevermind", "MTV Unplugged in New York"]);
        assert_eq!(
            (first.stage, first.pending),
            (1, vec![CatalogSection::Albums])
        );

        let all = [
            "Bleach",
            "Nevermind",
            "In Utero",
            "MTV Unplugged in New York",
            "Lithium",
        ];
        let second = late.stage(&readers, nirvana(&readers).await, 1, SOON).await;
        assert_eq!(titles(&second), all);
        assert_eq!((second.stage, second.pending), (2, vec![]));
        let known = live.known.lock().unwrap().clone();
        assert!(
            known.contains(&mbid('b', 2)) && known.contains(&mbid('b', 3)),
            "{known:?}"
        );

        let next_view = late.stage(&readers, nirvana(&readers).await, 0, SOON).await;
        assert_eq!(titles(&next_view), all);
        assert!(next_view.pending.is_empty());
        assert_eq!(live.asked(), ["late"]);
    }

    #[tokio::test]
    async fn an_album_that_only_got_another_id_is_shown_once() {
        let mut moved = late(904, "Nevermind", "Album", "1991-09-24");
        moved.releases.push(mbid('c', 102));
        let same = late(3, "MTV Unplugged in New York", "Album", "1994");
        let live = FakeLive {
            late: vec![moved, same],
            ..FakeLive::default()
        };
        let (readers, _) = with_catalog(live).await;
        let page = nirvana(&readers).await;
        let page = late_albums().await.stage(&readers, page, 1, SOON).await;
        assert_eq!(titles(&page), ["Nevermind", "MTV Unplugged in New York"]);
    }

    #[tokio::test]
    async fn everybody_who_asks_for_an_artist_shares_one_lookup() {
        let (readers, live) = with_catalog(some_late()).await;
        let late = late_albums().await;
        let page = nirvana(&readers).await;
        let ask = |seen| late.stage(&readers, page.clone(), seen, SOON);
        let (first, second, third) = tokio::join!(ask(0), ask(1), ask(1));
        assert_eq!(first.albums.len(), 2);
        assert_eq!((second.albums.len(), third.albums.len()), (5, 5));
        assert_eq!(live.asked(), ["late"]);
    }

    #[tokio::test]
    async fn a_lookup_goes_on_when_nobody_waits_for_it() {
        let (readers, live) = with_catalog(some_late()).await;
        let late = late_albums().await;
        let page = nirvana(&readers).await;
        let wait = Duration::from_millis(5);
        let gave_up = late.stage(&readers, page.clone(), 1, wait).await;
        assert_eq!((gave_up.albums.len(), gave_up.pending), (2, vec![]));
        tokio::time::sleep(Duration::from_millis(500)).await;
        let later = late.stage(&readers, page, 0, SOON).await;
        assert_eq!(later.albums.len(), 5);
        assert_eq!(live.asked(), ["late"]);
    }

    #[tokio::test]
    async fn a_busy_musicbrainz_takes_nothing_away_and_is_left_alone_for_a_while() {
        let (readers, live) = with_catalog(FakeLive::default().down()).await;
        let late = late_albums().await;
        let page = nirvana(&readers).await;
        for seen in [0, 1, 0] {
            let shown = late.stage(&readers, page.clone(), seen, SOON).await;
            assert_eq!(titles(&shown), titles(&page));
        }
        let mut other = page.clone();
        other.artist.id = mbid('a', 2);
        let other = late.stage(&readers, other, 0, SOON).await;
        assert!(other.pending.is_empty());
        assert_eq!(live.asked(), ["late"]);

        tokio::time::pause();
        tokio::time::advance(REST).await;
        tokio::time::resume();
        let again = late.stage(&readers, page, 0, SOON).await;
        assert_eq!(again.pending, [CatalogSection::Albums]);
    }

    #[tokio::test]
    async fn a_catalog_that_cannot_be_read_is_no_busy_musicbrainz() {
        let (readers, live) = without_catalog(some_late());
        // What the lookup of a release needs that is not here.
        let local = Some(damaged_catalog("DROP TABLE redirect").await);
        let readers = Readers { local, ..readers };
        let late = late_albums().await;
        let page = nirvana(&readers).await;
        for _ in 0..2 {
            let shown = late.stage(&readers, page.clone(), 1, SOON).await;
            assert_eq!(titles(&shown), titles(&page));
        }
        assert_eq!(live.asked(), ["late"], "not at each view");
        let mut other = page.clone();
        other.artist.id = mbid('a', 2);
        let other = late.stage(&readers, other, 0, SOON).await;
        assert_eq!(other.pending, [CatalogSection::Albums]);
    }

    #[tokio::test]
    async fn waiting_for_musicbrainz_keeps_no_catalog_open() {
        let live = FakeLive {
            takes: Duration::from_millis(300),
            ..some_late()
        };
        let (readers, live) = with_catalog(live).await;
        let late = late_albums().await;
        for nth in [5, 2, 3] {
            let mut page = nirvana(&readers).await;
            page.artist.id = mbid('a', nth);
            let page = late.stage(&readers, page, 0, SOON).await;
            assert_eq!(page.pending, [CatalogSection::Albums]);
        }
        let catalog = Arc::downgrade(readers.local.as_ref().unwrap());
        tokio::time::sleep(Duration::from_millis(100)).await;
        drop(readers);
        assert!(catalog.upgrade().is_none(), "somebody still reads it");
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(live.asked(), ["late"], "nobody can use the others");
    }

    #[tokio::test]
    async fn only_an_artist_of_the_catalog_here_can_have_late_albums() {
        let page = |id: String| ArtistCatalog {
            artist: artist(&id, "Somebody"),
            provider: CatalogProvider::Musicbrainz,
            others: vec![],
            top_tracks: vec![],
            albums: vec![],
            albums_complete: true,
            singles_complete: true,
            stage: 0,
            pending: vec![],
        };
        let late = late_albums().await;
        let (readers, live) = without_catalog(some_late());
        let shown = late.stage(&readers, page(mbid('a', 5)), 0, SOON).await;
        assert_eq!((shown.albums, shown.pending), (vec![], vec![]));
        assert!(live.asked().is_empty());

        let (readers, live) = with_catalog(some_late()).await;
        let shown = late.stage(&readers, page(mbid('a', 999)), 0, SOON).await;
        assert!(shown.pending.is_empty());
        assert!(live.asked().is_empty());
    }

    #[tokio::test]
    async fn a_long_list_that_leaves_some_out_still_gets_the_newest_single() {
        let (readers, _) = with_catalog(some_late()).await;
        let mut page = nirvana(&readers).await;
        page.albums.truncate(1);
        page.singles_complete = false;
        let page = late_albums().await.stage(&readers, page, 1, SOON).await;
        assert_eq!(
            titles(&page),
            ["Bleach", "Nevermind", "In Utero", "Lithium"]
        );
    }

    #[tokio::test]
    async fn a_page_that_musicbrainz_made_itself_gets_no_album_twice() {
        let (readers, live) = with_catalog(some_late()).await;
        let mut page = nirvana(&readers).await;
        let mut same = some_late().late.remove(1).album;
        same.release_group_mbid = None;
        same.id = mbid('c', 950);
        page.albums = vec![same];
        let page = late_albums().await.stage(&readers, page, 1, SOON).await;
        assert_eq!(titles(&page), ["In Utero"]);
        assert!(live.asked().is_empty());
    }
}
