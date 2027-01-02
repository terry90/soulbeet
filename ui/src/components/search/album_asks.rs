//! Albums asked for with one press. One place knows how far each of them is, so a row, a page and a
//! menu show the same and never ask twice.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::download::{AutoDownloadEvent, DownloadQuery, DownloadableGroup, ManualReason};
use shared::metadata::{Album, CatalogAlbum, CatalogTrack};
use shared::search_norm::{album_dedup_key, canonical_artist_key};
use shared::standing::{has_whole_album, Asked, OnItsWay};

use super::catalog_view::{catalog_state, CatalogState};
use super::{CatalogKind, Pending, PickMessage, PickNotice};
use crate::i18n::active_translator;
use crate::{album_failure, sleep_ms, InPlayer, PlayerContext};

/// By then the files of an album that was sent are among the transfers.
const LISTED_AFTER_MS: u32 = 5_000;
/// Events wait here for the answer that names their batch.
const MAX_EARLY: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// The server looks for a source.
    Asked,
    /// It has found one, and the files are not among the transfers yet.
    Coming,
    /// From here on only the transfers know more.
    Sent,
    /// The connection was gone while the server looked, so its last word may be lost. The transfers
    /// and the library decide, until it says more.
    Missed,
    /// None of the sources is clearly the right one.
    Choose {
        search_id: String,
        found: Vec<DownloadableGroup>,
    },
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
struct Ask {
    turn: u64,
    album: Album,
    artist: String,
    title: String,
    batch: Option<String>,
    step: Step,
    /// A new list came before the server had answered.
    overtaken: bool,
}

impl Ask {
    fn waits(&self) -> bool {
        matches!(self.step, Step::Asked | Step::Coming)
    }

    fn asked(&self) -> Asked<'_> {
        let batch = self.batch.as_deref();
        match self.step {
            Step::Asked | Step::Coming => Asked::Running(batch),
            Step::Sent | Step::Missed => Asked::Sent(batch),
            Step::Choose { .. } => Asked::Choose(batch),
            Step::Failed(_) => Asked::Failed(batch),
        }
    }
}

/// What the library has of an album.
#[derive(Debug, Default)]
struct InLibrary {
    songs: u32,
    /// Of all its editions. They stay after a new look-up, which may not find every one.
    ids: HashSet<String>,
}

/// An album of the library, by its names there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryAlbum {
    pub id: String,
    pub artist: String,
    pub title: String,
    pub songs: u32,
}

/// The editions of an album that the library has. A search finds names as they are written and not
/// folded, so it asks for the artist, and for the title only when that finds nothing of the album.
/// None when the library cannot be asked.
pub async fn search_for_album<T, F: std::future::Future<Output = Option<Vec<T>>>>(
    artist: &str,
    title: &str,
    look: impl Fn(String) -> F,
    names: impl Fn(&T) -> (String, String),
) -> Option<Vec<T>> {
    let wanted = album_dedup_key(artist, title);
    let mut found = look(artist.to_string()).await?;
    found.retain(|album| names(album) == wanted);
    if found.is_empty() {
        found = look(title.to_string()).await?;
        found.retain(|album| names(album) == wanted);
    }
    Some(found)
}

/// Belongs to the shell, so an answer counts after Search was left.
#[derive(Clone, Copy, PartialEq)]
pub struct AlbumAsks {
    asks: Signal<HashMap<String, Ask>>,
    turns: CopyValue<u64>,
    /// The turn from which on answers of the library count.
    looks: CopyValue<u64>,
    early: CopyValue<Vec<AutoDownloadEvent>>,
    notice: PickNotice,
    send: Callback<CatalogAlbum, Pending<Result<String, String>>>,
    look: Callback<String, Pending<Option<Vec<LibraryAlbum>>>>,
    library: Signal<HashMap<(String, String), InLibrary>>,
    run: Callback<Pending<()>>,
}

/// `send` asks the server for an album and answers with its batch, or with why it was refused.
/// `look` finds the albums of the library for a name, or none when it cannot be asked.
/// `said` is what the server tells about automatic downloads and is emptied here.
pub fn use_album_asks_provider(
    notice: PickNotice,
    send: Callback<CatalogAlbum, Pending<Result<String, String>>>,
    look: Callback<String, Pending<Option<Vec<LibraryAlbum>>>>,
    mut said: Signal<Vec<AutoDownloadEvent>>,
) -> AlbumAsks {
    let asks = use_signal(HashMap::new);
    let library = use_signal(HashMap::new);
    let turns = use_hook(|| CopyValue::new(0));
    let looks = use_hook(|| CopyValue::new(0));
    let early = use_hook(|| CopyValue::new(Vec::new()));
    let run = use_callback(|task: Pending<()>| {
        spawn(task);
    });
    let albums = use_context_provider(|| AlbumAsks {
        asks,
        turns,
        looks,
        early,
        notice,
        send,
        look,
        library,
        run,
    });
    use_effect(move || {
        if !said.read().is_empty() {
            let events = std::mem::take(&mut *said.write());
            events.into_iter().for_each(|event| albums.hear(event));
        }
    });
    albums
}

pub fn use_album_asks() -> AlbumAsks {
    use_context()
}

impl AlbumAsks {
    /// What the slot of an album shows, given what is on its way and its `songs` as far as they are
    /// known.
    pub fn state(
        self,
        album: &CatalogAlbum,
        songs: &[CatalogTrack],
        on_its_way: &OnItsWay,
    ) -> CatalogState {
        self.state_of(album, songs, on_its_way, false)
    }

    /// Like [`Self::state`] for another edition of an album that the library has, which is no reason
    /// not to download this one.
    pub fn edition_state(self, album: &CatalogAlbum, on_its_way: &OnItsWay) -> CatalogState {
        self.state_of(album, &[], on_its_way, true)
    }

    fn state_of(
        self,
        album: &CatalogAlbum,
        songs: &[CatalogTrack],
        on_its_way: &OnItsWay,
        is_edition: bool,
    ) -> CatalogState {
        let asks = self.asks.read();
        let ask = asks.get(&album.id);
        let names = album_dedup_key(&album.artist, &album.title);
        let in_library = self.library.read().get(&names).map_or(0, |album| album.songs);
        let asked = ask.map(Ask::asked).unwrap_or_default();
        let standing = on_its_way.album(
            asked,
            !is_edition && has_whole_album(in_library, album.track_count),
            (&album.artist, &album.title),
            songs.iter().map(|song| (song.artist.as_str(), song.title.as_str())),
        );
        let why = ask.and_then(|ask| match &ask.step {
            Step::Failed(why) => Some(why.clone()),
            _ => None,
        });
        let listed = on_its_way.lists_album(asked, &album.artist, &album.title);
        catalog_state(CatalogKind::Album, standing, why, listed)
    }

    /// How the album stands in the player, whichever edition of it the library has.
    pub fn in_player(self, album: &CatalogAlbum, player: PlayerContext) -> InPlayer {
        let library = self.library.read();
        let known = library.get(&album_dedup_key(&album.artist, &album.title));
        let ids = known.into_iter().flat_map(|album| &album.ids);
        ids.map(|id| player.album_in_player(id)).find(|now| now.is_here()).unwrap_or_default()
    }

    /// A press found the album in the library.
    pub fn found_as(self, album: &CatalogAlbum, id: String) {
        let mut library = self.library;
        let names = album_dedup_key(&album.artist, &album.title);
        library.write().entry(names).or_default().ids.insert(id);
    }

    /// Asks once, however many times it is called before the album is there.
    pub fn get(self, album: CatalogAlbum) {
        let id = album.id.clone();
        if self.asks.peek().get(&id).is_some_and(Ask::waits) {
            return;
        }
        let turn = self.next_turn();
        let mut asks = self.asks;
        asks.write().insert(
            id.clone(),
            Ask {
                turn,
                album: album.to_album(),
                artist: album.artist.clone(),
                title: album.title.clone(),
                batch: None,
                step: Step::Asked,
                overtaken: false,
            },
        );
        self.run.call(Box::pin(async move {
            let answer = self.send.call(album).await;
            // It was let go in the meantime.
            if self.asks.peek().get(&id).is_none_or(|ask| ask.turn != turn) {
                return;
            }
            match answer {
                Ok(batch) => {
                    if let Some(ask) = asks.write().get_mut(&id) {
                        ask.batch = Some(batch.clone());
                        if ask.overtaken {
                            ask.step = Step::Missed;
                        }
                    }
                    let mut early = self.early;
                    let (own, others) = std::mem::take(&mut *early.write())
                        .into_iter()
                        .partition(|event| event.batch_id() == batch);
                    early.set(others);
                    let own: Vec<AutoDownloadEvent> = own;
                    own.into_iter().for_each(|event| self.hear(event));
                }
                Err(why) => self.fail(&id, why),
            }
        }));
    }

    /// A new complete list of the transfers is here. What the server said before it may be lost, so
    /// every album still on its way is settled: by its files in the list, then by the library.
    /// Otherwise it is free again.
    pub fn listed(self) {
        let mut asks = self.asks;
        if !asks.peek().values().any(Ask::waits) {
            return;
        }
        let mut names = Vec::new();
        for ask in asks.write().values_mut().filter(|ask| ask.waits()) {
            names.push((ask.artist.clone(), ask.title.clone()));
            match (&ask.batch, &ask.step) {
                // Its answer still has to come and says whether there is a batch at all.
                (None, _) => ask.overtaken = true,
                (_, Step::Coming) => ask.step = Step::Sent,
                _ => ask.step = Step::Missed,
            }
        }
        for (artist, title) in names {
            self.look_up(artist, Some(title));
        }
    }

    /// Finds out what the library has of an album, or of everything of an artist.
    pub fn look_up(self, artist: String, title: Option<String>) {
        let turn = self.next_turn();
        let (mut library, looks) = (self.library, self.looks);
        self.run.call(Box::pin(async move {
            let found = match &title {
                Some(title) => {
                    let names = |album: &LibraryAlbum| album_dedup_key(&album.artist, &album.title);
                    search_for_album(&artist, title, |text| self.look.call(text), names).await
                }
                None => self.look.call(artist.clone()).await,
            };
            // Finding nothing does not unsay what was found before.
            let Some(found) = found.filter(|found| !found.is_empty()) else {
                return;
            };
            if turn < *looks.peek() {
                // The account it was asked for was left.
                return;
            }
            let artist_key = canonical_artist_key(&artist);
            let names = title.map(|title| album_dedup_key(&artist, &title));
            let mut library = library.write();
            for (known, album) in library.iter_mut() {
                if names.as_ref().map_or(known.0 == artist_key, |names| known == names) {
                    album.songs = 0;
                }
            }
            for album in found {
                let known = library.entry(album_dedup_key(&album.artist, &album.title)).or_default();
                known.songs = album.songs.max(known.songs);
                known.ids.insert(album.id);
            }
        }));
    }

    fn next_turn(self) -> u64 {
        let mut turns = self.turns;
        let turn = turns() + 1;
        turns.set(turn);
        turn
    }

    /// Takes what the server says about its search for an album.
    pub fn hear(self, event: AutoDownloadEvent) {
        let asked = (self.asks.peek().iter())
            .find(|(_, ask)| ask.batch.as_deref() == Some(event.batch_id()))
            .map(|(id, ask)| (id.clone(), ask.title.clone()));
        let Some((id, title)) = asked else {
            let mut early = self.early;
            let mut early = early.write();
            if early.len() == MAX_EARLY {
                early.remove(0);
            }
            early.push(event);
            return;
        };
        let t = active_translator();
        match event {
            AutoDownloadEvent::Searching { .. } | AutoDownloadEvent::ScoringResults { .. } => {
                // It is not lost, the server still looks.
                let mut asks = self.asks;
                if let Some(ask) = asks.write().get_mut(&id) {
                    if ask.step == Step::Missed {
                        ask.step = Step::Asked;
                    }
                };
            }
            AutoDownloadEvent::PickedSource {
                quality,
                track_count,
                ..
            } => {
                let count = (track_count > 1).then(|| t.player_track_count(track_count as u64));
                let quality = Some(quality).filter(|quality| !quality.trim().is_empty());
                let detail: Vec<String> = count.into_iter().chain(quality).collect();
                self.coming(&id, &title, detail.join(" · "));
            }
            AutoDownloadEvent::Downloading { .. } => self.coming(&id, &title, String::new()),
            AutoDownloadEvent::FallbackToManual {
                search_id,
                results,
                reason,
                ..
            } => {
                let why = match reason {
                    ManualReason::NoConfidentMatch => t.search_toast_no_match(&title),
                    ManualReason::LossyOnly { backend } => {
                        t.search_toast_lossy_only(shared::backends::name(&backend), &title)
                    }
                    ManualReason::IncompleteAlbum { found, expected } => {
                        t.search_toast_incomplete(u64::from(expected), found, &title)
                    }
                };
                let found = results;
                self.set(&id, Step::Choose { search_id, found });
                let album = self.asks.peek().get(&id).map(|ask| ask.album.clone());
                self.notice.show(PickMessage {
                    text: why,
                    all_queued: false,
                    detail: None,
                    transfers: false,
                    choice: album.map(|album| DownloadQuery::new(Vec::new()).album(album)),
                    opened_for: None,
                });
            }
            AutoDownloadEvent::Failed { failure, .. } => {
                self.fail(&id, album_failure(&failure, t).to_string());
            }
        }
    }

    /// The sources that were found for an album that waits for a choice.
    pub fn found(self, id: &str) -> Option<(String, Vec<DownloadableGroup>)> {
        match &self.asks.peek().get(id)?.step {
            Step::Choose { search_id, found } => Some((search_id.clone(), found.clone())),
            _ => None,
        }
    }

    /// The listener has sent it from a page of sources, so nothing is left to choose.
    pub fn sent(self, id: &str) {
        let mut asks = self.asks;
        if asks.peek().contains_key(id) {
            asks.write().remove(id);
        }
    }

    /// What one account was asked for says nothing about another, and in Offline Only nobody says
    /// what becomes of it.
    pub fn forget(self) {
        let (mut asks, mut early, mut library) = (self.asks, self.early, self.library);
        let mut looks = self.looks;
        looks.set(self.next_turn());
        asks.write().clear();
        early.write().clear();
        library.write().clear();
    }

    fn set(self, id: &str, step: Step) {
        let mut asks = self.asks;
        if let Some(ask) = asks.write().get_mut(id) {
            ask.step = step;
        };
    }

    fn coming(self, id: &str, title: &str, detail: String) {
        let mut asks = self.asks;
        let turn = match self.asks.peek().get(id) {
            Some(ask) if matches!(ask.step, Step::Asked | Step::Missed) => ask.turn,
            // It is told once.
            _ => return,
        };
        self.set(id, Step::Coming);
        let text = active_translator().search_queued_item_download(title);
        self.tell(text, true, Some(detail).filter(|detail| !detail.is_empty()));
        let id = id.to_string();
        self.run.call(Box::pin(async move {
            sleep_ms(LISTED_AFTER_MS).await;
            if let Some(ask) = asks.write().get_mut(&id) {
                if ask.turn == turn && ask.step == Step::Coming {
                    ask.step = Step::Sent;
                }
            }
        }));
    }

    fn fail(self, id: &str, why: String) {
        let title = self.asks.peek().get(id).map(|ask| ask.title.clone());
        let title = title.unwrap_or_default();
        self.set(id, Step::Failed(why.clone()));
        let text = active_translator().search_auto_download_failed(&title);
        self.tell(text, false, Some(why));
    }

    fn tell(self, text: String, queued: bool, detail: Option<String>) {
        self.notice.show(PickMessage {
            text,
            all_queued: queued,
            detail,
            transfers: queued,
            choice: None,
            opened_for: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::search::{bare_album, use_pick_notice, CatalogSlot};
    use crate::components::simple::settle;
    use crate::{PlaybackStatus, PlayerState, PlayerTrack};
    use futures::channel::oneshot;
    use shared::download::{AskedAlbum, DownloadProgress, DownloadState, IndexState};
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    use shared::metadata::CatalogProvider;
    use std::cell::RefCell;

    type Answer = Result<String, String>;

    thread_local! {
        static SENT: RefCell<Vec<oneshot::Sender<Answer>>> = const { RefCell::new(Vec::new()) };
        static ASKS: RefCell<Option<AlbumAsks>> = const { RefCell::new(None) };
        /// What is among the transfers, and what the library has.
        static ROWS: RefCell<Vec<DownloadProgress>> = const { RefCell::new(Vec::new()) };
        static LIBRARY: RefCell<Vec<LibraryAlbum>> = const { RefCell::new(Vec::new()) };
    }

    fn album(title: &str) -> CatalogAlbum {
        let id = format!("deezer:album:{title}");
        bare_album(id, title.into(), "Static Harbor".into(), CatalogProvider::Deezer)
    }

    fn app() -> Element {
        let notice = use_pick_notice();
        let send = use_callback(|_| -> Pending<Answer> {
            let (tx, rx) = oneshot::channel();
            SENT.with_borrow_mut(|sent| sent.push(tx));
            Box::pin(async move { rx.await.unwrap_or(Err("gone".into())) })
        });
        // As Navidrome searches: nothing under two bytes, else the text as it is written.
        let look = use_callback(|text: String| -> Pending<Option<Vec<LibraryAlbum>>> {
            let mut found = LIBRARY.with_borrow(Clone::clone);
            found.retain(|album| {
                text.len() >= 2 && (album.artist.contains(&text) || album.title.contains(&text))
            });
            Box::pin(std::future::ready(Some(found)))
        });
        let asks = use_album_asks_provider(notice, send, look, use_signal(Vec::new));
        ASKS.set(Some(asks));
        let on_its_way = ROWS.with_borrow(|rows| OnItsWay::of(rows));
        let CatalogState { slot, reason: why, .. } =
            asks.state(&album("Driftwood Codes"), &[], &on_its_way);
        let told = notice.message().map(|message| (message.text, message.detail));
        rsx! { "{slot:?} {why:?} {told:?}" }
    }

    fn start() -> VirtualDom {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dom
    }

    fn with(dom: &mut VirtualDom, act: impl FnOnce(AlbumAsks)) -> String {
        let asks = ASKS.with_borrow(|asks| asks.expect("mounted"));
        dom.in_scope(ScopeId::APP, || act(asks));
        dom.mark_dirty(ScopeId::APP);
        settle(dom);
        dioxus_ssr::render(dom).replace("&#34;", "\"")
    }

    fn answer(dom: &mut VirtualDom, answer: Answer) -> String {
        let tx = SENT.with_borrow_mut(|sent| sent.remove(0));
        let _ = tx.send(answer);
        settle(dom);
        dioxus_ssr::render(dom).replace("&#34;", "\"")
    }

    fn row(batch: &str, artist: &str, state: DownloadState, percent: f64) -> DownloadProgress {
        let file = DownloadProgress::queued(batch.into(), "peer".into(), batch.into(), 100);
        DownloadProgress {
            percent,
            asked_album: Some(AskedAlbum {
                artist: artist.into(),
                title: "Driftwood Codes".into(),
            }),
            ..file.with_state(state).with_batch(batch.into(), "Driftwood Codes".into())
        }
    }

    fn event(what: &str) -> AutoDownloadEvent {
        let batch_id = "batch-1".to_string();
        match what {
            "searching" => AutoDownloadEvent::Searching {
                batch_id,
                query: String::new(),
                backend_count: 1,
            },
            "downloading" => AutoDownloadEvent::Downloading { batch_id },
            _ => AutoDownloadEvent::Failed {
                batch_id,
                failure: Failure::new(
                    FailureCode::SearchNoResults,
                    Stage::SourceSearch,
                    RetryAdvice::SameSourceLater,
                    "raw words",
                ),
            },
        }
    }

    /// The album was asked for, and the server has answered with its batch.
    fn asked() -> VirtualDom {
        let mut dom = start();
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        answer(&mut dom, Ok("batch-1".into()));
        dom
    }

    #[tokio::test]
    async fn an_album_is_asked_for_once_from_wherever_it_is_pressed() {
        let mut dom = start();
        let shown = with(&mut dom, |asks| {
            asks.get(album("Driftwood Codes"));
            asks.get(album("Driftwood Codes"));
        });
        assert!(shown.starts_with("Getting"), "{shown}");
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        answer(&mut dom, Ok("batch-1".into()));
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert_eq!(SENT.with_borrow(Vec::len), 0, "the server still looks for a source");
    }

    #[tokio::test]
    async fn an_edition_is_asked_for_once_although_the_library_has_the_album() {
        let mut dom = asked();
        LIBRARY.set(vec![LibraryAlbum {
            id: "1".into(),
            artist: "Static Harbor".into(),
            title: "Driftwood Codes".into(),
            songs: 12,
        }]);
        let shown = with(&mut dom, |asks| asks.listed());
        LIBRARY.take();
        assert!(shown.starts_with("Ready"), "{shown}");
        let edition = |dom: &mut VirtualDom| {
            let mut slot = CatalogSlot::Ready;
            let rows: [&DownloadProgress; 0] = [];
            with(dom, |asks| {
                slot = asks.edition_state(&album("Driftwood Codes"), &OnItsWay::of(rows)).slot;
            });
            slot
        };
        assert_eq!(edition(&mut dom), CatalogSlot::Get);
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert_eq!(edition(&mut dom), CatalogSlot::Getting { percent: None });
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert_eq!(SENT.with_borrow(Vec::len), 1);
    }

    #[tokio::test]
    async fn an_event_that_comes_before_its_answer_counts() {
        let mut dom = start();
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        let shown = with(&mut dom, |asks| asks.hear(event("failed")));
        assert!(shown.starts_with("Getting"), "{shown}");
        let shown = answer(&mut dom, Ok("batch-1".into()));
        assert!(shown.starts_with("Failed Some(\"No matching files were found.\")"), "{shown}");
        assert!(shown.contains("Driftwood Codes"), "the message names it: {shown}");
        // Retry asks again.
        let shown = with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert!(shown.starts_with("Getting"), "{shown}");
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        assert!(answer(&mut dom, Err("Offline".into())).starts_with("Failed Some(\"Offline\")"));
    }

    #[tokio::test]
    async fn sources_that_need_a_choice_wait_in_the_row() {
        let mut dom = asked();
        let shown = with(&mut dom, |asks| {
            asks.hear(AutoDownloadEvent::FallbackToManual {
                batch_id: "batch-1".into(),
                search_id: "search-1".into(),
                results: Vec::new(),
                best_score: 0.4,
                threshold: 0.7,
                reason: ManualReason::NoConfidentMatch,
            });
            assert_eq!(asks.found("deezer:album:Driftwood Codes"), Some(("search-1".into(), vec![])));
        });
        assert!(shown.starts_with("Choose"), "{shown}");
        let shown = with(&mut dom, |asks| asks.sent("deezer:album:Driftwood Codes"));
        assert!(shown.starts_with("Get "), "{shown}");
    }

    #[tokio::test]
    async fn an_album_whose_last_message_was_lost_is_free_after_the_next_list() {
        let mut dom = asked();
        let shown = with(&mut dom, |asks| asks.listed());
        assert!(shown.starts_with("Get "), "{shown}");
        with(&mut dom, |asks| {
            asks.get(album("Driftwood Codes"));
            asks.get(album("Driftwood Codes"));
        });
        assert_eq!(SENT.with_borrow(Vec::len), 1, "a press asks once more");
    }

    #[tokio::test]
    async fn after_a_new_list_the_files_and_the_library_say_what_became_of_an_album() {
        let own = |state, percent| vec![row("batch-1", "Static Harbor", state, percent)];
        let after_list = |rows: Vec<DownloadProgress>, songs: u32| {
            let mut dom = asked();
            ROWS.set(rows);
            LIBRARY.set(vec![LibraryAlbum {
                id: "1".into(),
                artist: "Static Harbor".into(),
                title: "Driftwood Codes".into(),
                songs,
            }]);
            let shown = with(&mut dom, |asks| asks.listed());
            ROWS.take();
            LIBRARY.take();
            shown
        };
        let coming = after_list(own(DownloadState::InProgress, 40.0), 0);
        assert!(coming.starts_with("Getting { percent: Some(40) }"), "{coming}");
        let mut come = own(DownloadState::Imported, 100.0);
        let unsaid = after_list(come.clone(), 0);
        assert!(unsaid.starts_with("InTransfers"), "nobody says if it is listed: {unsaid}");
        come[0].index = Some(IndexState::Listed);
        let come = after_list(come, 0);
        assert!(come.starts_with("Ready"), "{come}");
        let lost = after_list(own(DownloadState::Failed("raw words".into()), 0.0), 0);
        assert!(lost.starts_with("Failed Some(\"The download did not finish\")"), "{lost}");
        assert!(after_list(vec![], 9).starts_with("Ready"), "the library has it");
        assert!(after_list(vec![], 0).starts_with("Get "));
    }

    #[tokio::test]
    async fn what_the_server_says_after_a_new_list_still_counts() {
        let mut dom = asked();
        with(&mut dom, |asks| asks.listed());
        let shown = with(&mut dom, |asks| asks.hear(event("searching")));
        assert!(shown.starts_with("Getting"), "the server still looks: {shown}");
        with(&mut dom, |asks| asks.listed());
        let shown = with(&mut dom, |asks| asks.hear(event("failed")));
        assert!(shown.starts_with("Failed"), "{shown}");
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        answer(&mut dom, Ok("batch-1".into()));
        with(&mut dom, |asks| asks.listed());
        let shown = with(&mut dom, |asks| asks.hear(event("downloading")));
        assert!(shown.starts_with("Getting"), "{shown}");
    }

    #[tokio::test]
    async fn a_list_that_comes_before_the_answer_does_not_hold_the_album() {
        let mut dom = start();
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        let shown = with(&mut dom, |asks| {
            asks.listed();
            asks.get(album("Driftwood Codes"));
        });
        assert!(shown.starts_with("Getting"), "it is not answered yet: {shown}");
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        assert!(answer(&mut dom, Ok("batch-1".into())).starts_with("Get "));
    }

    #[tokio::test]
    async fn what_was_asked_before_offline_only_or_by_another_account_is_let_go() {
        let mut dom = asked();
        let shown = with(&mut dom, AlbumAsks::forget);
        assert!(shown.starts_with("Get "), "{shown}");
        with(&mut dom, |asks| asks.get(album("Driftwood Codes")));
        assert_eq!(SENT.with_borrow(Vec::len), 1);
        with(&mut dom, AlbumAsks::forget);
        let shown = answer(&mut dom, Err("Offline".into()));
        assert!(shown.starts_with("Get "), "its answer comes too late: {shown}");
    }

    #[tokio::test]
    async fn another_album_with_the_same_title_stays_free() {
        let mut dom = start();
        ROWS.set(vec![row("theirs", "Hollow Pines", DownloadState::InProgress, 50.0)]);
        let shown = with(&mut dom, |_| ());
        assert!(shown.starts_with("Get "), "{shown}");
        ROWS.set(vec![row("theirs", "Static Harbor", DownloadState::InProgress, 50.0)]);
        let shown = with(&mut dom, |_| ());
        ROWS.take();
        assert!(shown.starts_with("Getting { percent: Some(50) }"), "{shown}");
    }

    #[tokio::test]
    async fn one_song_in_the_library_is_not_the_album() {
        let mut dom = start();
        let mut state = |songs: u32, track_count: Option<u32>| {
            LIBRARY.set(vec![LibraryAlbum {
                id: "1".into(),
                artist: "Static Harbor".into(),
                title: "Driftwood Codes (Deluxe Edition)".into(),
                songs,
            }]);
            with(&mut dom, |asks| {
                asks.look_up("Static Harbor".into(), Some("Driftwood Codes".into()));
            });
            let album = CatalogAlbum { track_count, ..album("Driftwood Codes") };
            let mut slot = None;
            with(&mut dom, |asks| slot = Some(asks.state(&album, &[], &OnItsWay::default()).slot));
            slot.unwrap()
        };
        assert_eq!(state(1, Some(10)), CatalogSlot::Get);
        assert_eq!(state(10, Some(10)), CatalogSlot::Ready);
        assert_eq!(state(1, None), CatalogSlot::Ready);
        LIBRARY.take();
    }

    #[tokio::test]
    async fn the_library_is_found_under_the_names_as_they_are_written() {
        let mut dom = start();
        let titles = ["1", "\u{bc24}\u{d3b8}\u{c9c0}"];
        LIBRARY.set(
            titles
                .iter()
                .map(|title| LibraryAlbum {
                    id: (*title).into(),
                    artist: "Static Harbor".into(),
                    title: (*title).into(),
                    songs: 8,
                })
                .collect(),
        );
        let slot = |dom: &mut VirtualDom, title: &str| {
            let mut slot = None;
            with(dom, |asks| slot = Some(asks.state(&album(title), &[], &OnItsWay::default()).slot));
            slot.unwrap()
        };
        for title in titles {
            with(&mut dom, |asks| asks.look_up("Static Harbor".into(), Some(title.into())));
            assert_eq!(slot(&mut dom, title), CatalogSlot::Ready, "{title}");
        }
        LIBRARY.take();
        for title in titles {
            with(&mut dom, |asks| asks.look_up("Static Harbor".into(), Some(title.into())));
            assert_eq!(slot(&mut dom, title), CatalogSlot::Ready, "{title} was known");
        }
        with(&mut dom, |asks| asks.look_up("Static Harbor".into(), None));
        assert_eq!(slot(&mut dom, "1"), CatalogSlot::Ready, "an empty answer");
    }

    #[tokio::test]
    async fn an_album_is_found_in_the_player_wherever_it_was_started() {
        let in_library = |id: &str, title: &str| LibraryAlbum {
            id: id.into(),
            artist: "Static Harbor".into(),
            title: title.into(),
            songs: 1,
        };
        let plays = |dom: &mut VirtualDom, id: &str| {
            let mut plays = false;
            with(dom, |asks| {
                let mut state = PlayerState::default();
                let song = PlayerTrack { id: "a".into(), ..Default::default() };
                state.hydrate_restored_session(vec![song], 0, PlaybackStatus::Playing);
                let (at, apply) = (Signal::new(0.0), Callback::new(|_| ()));
                let player = PlayerContext::new(Signal::new(state), at, at, Memo::new(|| false), apply);
                player.set_album_source(Some(id.into()));
                plays = asks.in_player(&album("Driftwood Codes"), player) == InPlayer::Playing;
            });
            plays
        };
        let look_up = |dom: &mut VirtualDom, title: Option<&str>| {
            with(dom, |asks| asks.look_up("Static Harbor".into(), title.map(str::to_string)));
        };
        let mut dom = start();
        LIBRARY.set(vec![
            in_library("first", "Driftwood Codes"),
            in_library("deluxe", "Driftwood Codes (Deluxe Edition)"),
            in_library("other", "Lantern Year"),
        ]);
        look_up(&mut dom, Some("Driftwood Codes"));
        assert!(plays(&mut dom, "first") && plays(&mut dom, "deluxe"));
        assert!(!plays(&mut dom, "other"));

        with(&mut dom, |asks| asks.found_as(&album("Driftwood Codes"), "pressed".into()));
        LIBRARY.set(vec![in_library("other", "Lantern Year")]);
        look_up(&mut dom, None);
        LIBRARY.take();
        look_up(&mut dom, None);
        assert!(plays(&mut dom, "deluxe") && plays(&mut dom, "pressed"), "a new look-up");
        with(&mut dom, AlbumAsks::forget);
        assert!(!plays(&mut dom, "deluxe"), "another account");
    }
}
