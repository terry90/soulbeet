//! Loads the songs of a list and plays them, by the rules of [`SongList`].

use std::future::Future;
use std::ops::Deref;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::navidrome::LibrarySongSort;

use super::focus::PassingButton;
use super::{
    merge_library_song_page, QueuePlan, SongList, SongLoad, SongQuery, SongRow, SongRun, SongSource,
};
use crate::use_player;

/// Where a list stands. Read on every change of what it depends on.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SongListPlace {
    pub source: Option<SongSource>,
    /// Goes up when the library may have changed.
    pub revision: u64,
    /// Its section is on screen.
    pub open: bool,
    /// The songs can be asked for.
    pub online: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SongListLimits {
    /// The most songs one request may ask for.
    pub request: u32,
    /// The most songs Play All collects.
    pub queue: usize,
    /// The pause in typing that starts a search.
    pub pause_ms: u32,
}

/// One request to the service that has the songs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SongPageRequest {
    pub query: SongQuery,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SongPage<R> {
    pub songs: Vec<R>,
    pub total: u64,
}

/// The songs of a finished press on Play All or Shuffle.
#[derive(Debug, Clone, PartialEq)]
pub struct SongQueue<R> {
    pub songs: Vec<R>,
    pub shuffle: bool,
    /// The rest could not be loaded.
    pub cut_short: bool,
}

/// A run of songs in requests the service accepts. The flag says that all of them were answered.
/// `None` once nobody waits for the songs any more.
async fn collect<R: SongRow, F: Future<Output = Option<SongPage<R>>>>(
    fetch: impl Fn(SongPageRequest) -> F,
    query: &SongQuery,
    offset: u32,
    count: u32,
    limit: u32,
    wanted: impl Fn() -> bool,
) -> Option<(SongRun<R>, bool)> {
    let mut run = SongRun {
        next_offset: offset,
        ..SongRun::default()
    };
    let end = offset.saturating_add(count);
    while run.next_offset < end {
        let page = fetch(SongPageRequest {
            query: query.clone(),
            offset: run.next_offset,
            limit: (end - run.next_offset).min(limit),
        })
        .await;
        if !wanted() {
            return None;
        }
        let Some(page) = page else {
            return Some((run, false));
        };
        run.total = page.total;
        (run.next_offset, run.has_more) =
            merge_library_song_page(&mut run.songs, page.songs, run.next_offset, page.total);
        if !run.has_more {
            break;
        }
    }
    Some((run, true))
}

/// The time of day where the listener is, in the form their system uses. Its space is one that
/// keeps "2:32 PM" on one line.
#[cfg(target_arch = "wasm32")]
fn clock() -> String {
    let options = js_sys::Object::new();
    for (part, form) in [("hour", "numeric"), ("minute", "2-digit")] {
        let _ = js_sys::Reflect::set(&options, &part.into(), &form.into());
    }
    js_sys::Intl::DateTimeFormat::new(&js_sys::Array::new(), &options)
        .format()
        .call1(&wasm_bindgen::JsValue::UNDEFINED, &js_sys::Date::new_0())
        .ok()
        .and_then(|time| time.as_string())
        .unwrap_or_default()
        .replace(' ', "\u{a0}")
}

#[cfg(not(target_arch = "wasm32"))]
fn clock() -> String {
    chrono::Local::now().format("%H:%M").to_string()
}

/// A list of songs, its filter and everything that acts on it.
pub struct SongListHandle<R: 'static> {
    list: Signal<SongList<R>>,
    typed: Signal<String>,
    field: Signal<Option<Rc<MountedData>>>,
    line: Signal<Option<Rc<MountedData>>>,
    pub(super) focused: CopyValue<Option<PassingButton>>,
    /// How many songs were there when more were asked for.
    pub(super) before_more: CopyValue<usize>,
    queue_limit: usize,
    load: Callback<()>,
    load_after_pause: Callback<()>,
    load_more: Callback<()>,
    play: Callback<bool>,
}

impl<R> Clone for SongListHandle<R> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<R> Copy for SongListHandle<R> {}

impl<R> PartialEq for SongListHandle<R> {
    fn eq(&self, other: &Self) -> bool {
        self.list == other.list
    }
}

impl<R: SongRow> SongListHandle<R> {
    pub fn read(&self) -> impl Deref<Target = SongList<R>> + '_ {
        self.list.read()
    }

    pub fn peek(&self) -> impl Deref<Target = SongList<R>> + '_ {
        self.list.peek()
    }

    /// The filter as it was typed.
    pub fn typed(&self) -> String {
        (self.typed)()
    }

    /// The most songs Play All collects.
    pub fn queue_limit(&self) -> usize {
        self.queue_limit
    }

    fn ask(&mut self, change: impl FnOnce(&mut SongQuery)) {
        let mut query = self.list.peek().query().clone();
        change(&mut query);
        if *self.list.peek().query() != query {
            self.list.write().set_query(query);
        }
    }

    pub fn type_filter(&mut self, text: String) {
        self.ask(|query| query.text = text.trim().to_string());
        self.typed.set(text);
        self.load_after_pause.call(());
    }

    /// Enter: the search at once, or the same list again.
    pub fn submit(&mut self) {
        if self.list.peek().settled() {
            self.refresh();
        } else {
            self.retry();
        }
    }

    /// Back to the whole list in the chosen order.
    pub fn clear_filter(&mut self) {
        self.typed.set(String::new());
        self.ask(|query| query.text.clear());
        self.load.call(());
    }

    pub fn sort_by(&mut self, sort: LibrarySongSort) {
        self.ask(|query| {
            query.sort = sort;
            query.ascending = sort.default_ascending();
        });
        self.load.call(());
    }

    pub fn reverse(&mut self) {
        self.ask(|query| query.ascending = !query.ascending);
        self.load.call(());
    }

    pub fn refresh(&mut self) {
        self.list.write().refresh();
        self.load.call(());
    }

    pub fn retry(&mut self) {
        self.list.write().retry();
        self.load.call(());
    }

    pub fn load_more(&self) {
        let mut before_more = self.before_more;
        before_more.set(self.list.peek().songs().len());
        self.load_more.call(());
    }

    pub fn play(&self, shuffle: bool) {
        self.play.call(shuffle);
    }

    pub fn edit(&mut self, song_id: &str, change: impl FnOnce(&mut R)) {
        self.list.write().edit(song_id, change);
    }

    pub fn field_mounted(&mut self, element: Rc<MountedData>) {
        self.field.set(Some(element));
    }

    pub fn line_mounted(&mut self, element: Rc<MountedData>) {
        self.line.set(Some(element));
    }

    pub fn focus_field(&self) {
        focus(self.field);
    }

    /// Keeps the focus in the list when the button that had it goes away.
    pub fn focus_line(&self) {
        focus(self.line);
    }
}

fn focus(element: Signal<Option<Rc<MountedData>>>) {
    if let Some(element) = element.peek().clone() {
        spawn(async move {
            let _ = element.set_focus(true).await;
        });
    }
}

/// Keeps the songs of the source and the filter up to date while `place` says they are on screen.
/// `play` gets the songs of a press on Play All or Shuffle that is still wanted.
pub fn use_song_list<R: SongRow, F: Future<Output = Option<SongPage<R>>> + 'static>(
    limits: SongListLimits,
    place: impl FnMut() -> SongListPlace + 'static,
    fetch: impl Fn(SongPageRequest) -> F + Copy + 'static,
    play: impl FnMut(SongQueue<R>) + 'static,
) -> SongListHandle<R> {
    let player = use_player();
    let mut list = use_signal(SongList::<R>::default);
    let typed = use_signal(String::new);
    let field = use_signal(|| None);
    let line = use_signal(|| None);
    let focused = use_hook(|| CopyValue::new(None));
    let before_more = use_hook(|| CopyValue::new(0));
    let play_songs = use_callback(play);

    let send = use_callback(move |load: SongLoad| {
        spawn(async move {
            let mut next = Some(load);
            while let Some(load) = next.take() {
                let answer = collect(
                    fetch,
                    &load.query,
                    load.offset,
                    load.count,
                    limits.request,
                    || list.peek().waits_for(&load),
                )
                .await;
                let Some((songs, complete)) = answer else {
                    return;
                };
                let mut list = list.write();
                list.finish(&load, complete.then_some(songs), clock());
                next = list.start();
            }
        });
    });

    let load = use_callback(move |()| {
        let load = list.write().start();
        if let Some(load) = load {
            send.call(load);
        }
    });

    let load_after_pause = use_callback(move |()| {
        let run = list.peek().run();
        spawn(async move {
            crate::sleep_ms(limits.pause_ms).await;
            if list.peek().run() == run {
                load.call(());
            }
        });
    });

    let load_more = use_callback(move |()| {
        let more = list.write().start_more();
        if let Some(more) = more {
            send.call(more);
        }
    });

    let mut pressed = use_hook(|| CopyValue::new((0, None)));
    use_effect(move || {
        let choice = player.music_choice();
        if list.peek().preparing().is_some() && *pressed.peek() != choice {
            list.write().drop_queue();
        }
    });
    let play = use_callback(move |shuffle: bool| {
        let press = match list.write().prepare(shuffle, limits.queue) {
            None => return,
            Some(QueuePlan::Ready(songs)) => {
                return play_songs.call(SongQueue {
                    songs,
                    shuffle,
                    cut_short: false,
                });
            }
            Some(QueuePlan::Collect(press)) => press,
        };
        pressed.set(player.music_choice());
        spawn(async move {
            let answer = collect(
                fetch,
                &press.query,
                0,
                limits.queue as u32,
                limits.request,
                || list.peek().prepares(&press) && player.music_choice() == *pressed.peek(),
            )
            .await;
            let Some((run, complete)) = answer else {
                return;
            };
            if !list.write().prepared(&press) {
                return;
            }
            let mut songs = run.songs;
            if !complete {
                let shown = list.peek().songs().to_vec();
                if shown.len() > songs.len() {
                    songs = shown;
                }
            }
            play_songs.call(SongQueue {
                songs,
                shuffle,
                cut_short: !complete,
            });
        });
    });

    let mut seen_revision = use_hook(|| CopyValue::new(None::<u64>));
    let place = use_memo(place);
    use_effect(move || {
        let place = place();
        let changed = seen_revision
            .replace(Some(place.revision))
            .is_some_and(|seen| seen != place.revision);
        {
            let mut list = list.write();
            list.set_source(place.source);
            list.set_reach(place.open, place.online);
            if changed {
                list.library_changed();
            }
        }
        load.call(());
    });

    SongListHandle {
        list,
        typed,
        field,
        line,
        focused,
        before_more,
        queue_limit: limits.queue,
        load,
        load_after_pause,
        load_more,
        play,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        LocalPlayerProvider, PlayerContext, PlayerProvider, PlayerState, PlayerTrack,
        SONG_PAGE_SIZE,
    };
    use futures::channel::oneshot;
    use futures::FutureExt;
    use shared::navidrome::LibrarySongItem;
    use std::cell::RefCell;

    type Answer = Option<SongPage<LibrarySongItem>>;

    #[derive(Default)]
    struct Stage {
        place: Option<Signal<SongListPlace>>,
        list: Option<SongListHandle<LibrarySongItem>>,
        asked: Vec<(SongPageRequest, oneshot::Sender<Answer>)>,
        played: Vec<(usize, bool, bool)>,
        player: Option<PlayerContext>,
    }

    thread_local! {
        static STAGE: RefCell<Stage> = RefCell::default();
    }

    const LIMITS: SongListLimits = SongListLimits {
        request: 200,
        queue: 500,
        pause_ms: 300,
    };

    #[component]
    fn Songs() -> Element {
        let place = use_signal(|| place("ann"));
        let list = use_song_list(
            LIMITS,
            move || place.read().clone(),
            |request| async move {
                let (answer, asked) = oneshot::channel();
                STAGE.with_borrow_mut(|s| s.asked.push((request, answer)));
                asked.await.expect("the test answers")
            },
            |queue: SongQueue<LibrarySongItem>| {
                let played = (queue.songs.len(), queue.shuffle, queue.cut_short);
                STAGE.with_borrow_mut(|s| s.played.push(played));
            },
        );
        let player = use_player();
        STAGE.with_borrow_mut(|s| {
            s.place = Some(place);
            s.list = Some(list);
            s.player = Some(player);
        });
        rsx! {}
    }

    /// Controls another device: its commands are sent there and change nothing here.
    #[component]
    fn SongsForTheKitchen() -> Element {
        let state = use_signal(|| {
            let mut state = PlayerState::default();
            state.remote_device_id = Some("kitchen".into());
            state
        });
        let clock = use_signal(|| 0.0);
        rsx! {
            PlayerProvider { state, position_secs: clock, duration_secs: clock, on_command: |_| {},
                Songs {}
            }
        }
    }

    fn place(username: &str) -> SongListPlace {
        SongListPlace {
            source: Some(SongSource {
                username: username.into(),
                ..SongSource::default()
            }),
            revision: 1,
            open: true,
            online: true,
        }
    }

    fn page(from: usize, songs: usize, total: u64) -> Answer {
        let songs = (from..from + songs)
            .map(|n| {
                serde_json::from_value(serde_json::json!({
                    "id": format!("song-{n}"), "title": "Moth Lantern",
                    "artist": "Hollow Pines", "album": "Night Garden"
                }))
                .unwrap()
            })
            .collect();
        Some(SongPage { songs, total })
    }

    struct Screen(VirtualDom);

    impl Screen {
        async fn open() -> Self {
            Self::show(|| rsx! { LocalPlayerProvider { Songs {} } }).await
        }

        async fn show(app: fn() -> Element) -> Self {
            STAGE.with_borrow_mut(|s| *s = Stage::default());
            let mut dom = VirtualDom::new(app);
            dom.rebuild_in_place();
            let mut screen = Self(dom);
            screen.settle().await;
            screen
        }

        async fn settle(&mut self) {
            for _ in 0..20 {
                self.0.render_immediate(&mut dioxus::core::NoOpMutations);
                if self.0.wait_for_work().now_or_never().is_none() {
                    tokio::task::yield_now().await;
                }
            }
        }

        async fn act(&mut self, act: impl FnOnce(&mut SongListHandle<LibrarySongItem>)) {
            let mut list = STAGE.with_borrow(|s| s.list).unwrap();
            self.0.in_scope(ScopeId::ROOT, || act(&mut list));
            self.settle().await;
        }

        async fn command(&mut self, command: impl FnOnce(PlayerContext)) {
            let player = STAGE.with_borrow(|s| s.player).unwrap();
            self.0.in_scope(ScopeId::ROOT, || command(player));
            self.settle().await;
        }

        async fn stand(&mut self, next: SongListPlace) {
            let mut place = STAGE.with_borrow(|s| s.place).unwrap();
            self.0.in_scope(ScopeId::ROOT, || place.set(next));
            self.settle().await;
        }

        async fn after_the_pause(&mut self) {
            let pause = u64::from(LIMITS.pause_ms) + 50;
            let pause = tokio::time::sleep(std::time::Duration::from_millis(pause));
            tokio::pin!(pause);
            loop {
                tokio::select! {
                    () = self.0.wait_for_work() => {
                        self.0.render_immediate(&mut dioxus::core::NoOpMutations);
                    }
                    () = &mut pause => return self.settle().await,
                }
            }
        }

        /// Answers the request that waits at `index`.
        async fn answer(&mut self, index: usize, answer: Answer) -> SongPageRequest {
            let (request, reply) = STAGE.with_borrow_mut(|s| s.asked.remove(index));
            let _ = reply.send(answer);
            self.settle().await;
            request
        }

        fn songs(&self) -> usize {
            self.list(|list| list.songs().len())
        }

        fn list<T>(&self, read: impl FnOnce(&SongList<LibrarySongItem>) -> T) -> T {
            let list = STAGE.with_borrow(|s| s.list).unwrap();
            self.0.in_scope(ScopeId::ROOT, || read(&list.peek()))
        }
    }

    fn asked() -> Vec<(String, u32, u32)> {
        STAGE.with_borrow(|s| {
            let asked = s.asked.iter();
            asked
                .map(|(r, _)| (r.query.text.clone(), r.offset, r.limit))
                .collect()
        })
    }

    fn played() -> Vec<(usize, bool, bool)> {
        STAGE.with_borrow(|s| s.played.clone())
    }

    #[tokio::test]
    async fn typing_searches_once_and_nothing_plays_before_its_answer() {
        let mut screen = Screen::open().await;
        assert_eq!(asked(), [(String::new(), 0, SONG_PAGE_SIZE)]);
        screen.answer(0, page(0, 4, 4)).await;

        for text in ["a", "ad", " adagio "] {
            screen.act(|list| list.type_filter(text.into())).await;
        }
        assert_eq!(asked(), [], "typing goes on");
        screen.act(|list| list.play(false)).await;
        assert_eq!(played(), [], "the songs of before are not what was asked for");
        screen.after_the_pause().await;
        assert_eq!(asked(), [("adagio".into(), 0, SONG_PAGE_SIZE)]);
        screen.act(|list| list.play(true)).await;
        assert_eq!(played(), []);
        screen.answer(0, page(0, 0, 0)).await;

        screen.act(SongListHandle::clear_filter).await;
        assert_eq!(asked(), [(String::new(), 0, SONG_PAGE_SIZE)], "without a pause");
        screen.answer(0, page(0, 4, 4)).await;
        screen.act(|list| list.play(true)).await;
        assert_eq!(played(), [(4, true, false)]);
    }

    #[tokio::test]
    async fn enter_searches_at_once_and_the_pause_adds_no_second_request() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 4, 4)).await;
        screen.act(|list| list.type_filter("moth".into())).await;
        screen.act(SongListHandle::submit).await;
        screen.act(SongListHandle::submit).await;
        screen.after_the_pause().await;
        assert_eq!(asked(), [("moth".into(), 0, SONG_PAGE_SIZE)]);
        screen.answer(0, page(0, 1, 1)).await;
        screen.act(SongListHandle::submit).await;
        assert_eq!(asked().len(), 1, "Enter on the shown words loads them again");
    }

    #[tokio::test]
    async fn a_slow_answer_of_another_account_or_query_is_dropped() {
        let mut screen = Screen::open().await;
        screen.stand(place("ben")).await;
        assert_eq!(asked().len(), 2);
        screen.answer(1, page(0, 2, 2)).await;
        screen.answer(0, page(0, 4, 4)).await;
        assert_eq!(screen.songs(), 2);
        screen
            .stand(SongListPlace {
                source: None,
                ..place("ben")
            })
            .await;
        assert_eq!((screen.songs(), asked().len()), (0, 0));
    }

    #[tokio::test]
    async fn play_all_waits_for_every_page_up_to_the_limit() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 100, 1_000)).await;
        screen.act(|list| list.play(false)).await;
        for from in [0, 200, 400] {
            assert_eq!(played(), []);
            let songs = if from == 400 { 100 } else { 200 };
            let request = screen.answer(0, page(from, songs, 1_000)).await;
            assert_eq!((request.offset, request.limit), (from as u32, songs as u32));
        }
        assert_eq!(played(), [(500, false, false)]);
        assert_eq!(asked(), []);
    }

    #[tokio::test]
    async fn play_all_gives_up_when_the_question_changes() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 100, 300)).await;
        screen.act(|list| list.play(false)).await;
        screen.answer(0, page(0, 200, 300)).await;
        screen.act(SongListHandle::reverse).await;
        screen.answer(0, page(200, 100, 300)).await;
        assert_eq!(played(), [], "the order changed");
        screen.answer(0, page(0, 100, 300)).await;
        screen.act(|list| list.play(false)).await;
        assert_eq!(asked().len(), 1, "and the button works again");
    }

    #[tokio::test]
    async fn a_late_play_all_never_replaces_what_was_started_after_it() {
        let here: fn() -> Element = || rsx! { LocalPlayerProvider { Songs {} } };
        type Press = fn(PlayerContext);
        let presses: [(&str, Press); 7] = [
            ("a song", |p| p.play_track(PlayerTrack::default())),
            ("an album", |p| p.play_queue(vec![PlayerTrack::default()], 0)),
            ("a mix", |p| p.play_queue_shuffled(vec![PlayerTrack::default()])),
            ("a song of the queue", |p| p.select_queue_index(0)),
            ("the next song", |p| p.next()),
            ("the end of the queue", |p| p.clear_queue()),
            ("Offline Only", |p| p.set_offline_only(true)),
        ];
        for (whose, app) in [("here", here), ("in the kitchen", SongsForTheKitchen)] {
            for (what, press) in presses {
                let mut screen = Screen::show(app).await;
                screen.answer(0, page(0, 100, 300)).await;
                screen.act(|list| list.play(false)).await;
                screen.command(press).await;
                let preparing = screen.list(SongList::preparing);
                assert_eq!(preparing, None, "{what} {whose}: the button stops working at once");
                screen.answer(0, page(0, 200, 300)).await;
                while !asked().is_empty() {
                    screen.answer(0, page(200, 100, 300)).await;
                }
                assert_eq!(played(), [], "{what} {whose}");
            }

            let mut screen = Screen::show(app).await;
            screen.answer(0, page(0, 100, 300)).await;
            screen.act(|list| list.play(true)).await;
            screen
                .command(|p| {
                    p.set_volume(0.4);
                    p.enqueue_last(PlayerTrack::default());
                })
                .await;
            screen.answer(0, page(0, 200, 300)).await;
            screen.answer(0, page(200, 100, 300)).await;
            assert_eq!(played(), [(300, true, false)], "volume and Up next start nothing");
        }
    }

    #[tokio::test]
    async fn play_all_for_one_device_never_starts_on_another() {
        let mut screen = Screen::show(SongsForTheKitchen).await;
        screen.answer(0, page(0, 100, 300)).await;
        screen.act(|list| list.play(false)).await;
        screen
            .command(|p| p.state_signal().write().remote_device_id = None)
            .await;
        screen.answer(0, page(0, 200, 300)).await;
        assert_eq!((played(), asked().len()), (vec![], 0));
    }

    #[tokio::test]
    async fn load_more_waits_for_a_refresh_and_runs_then() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 100, 400)).await;
        for (refreshed, loaded) in [(true, 100), (false, 200)] {
            screen.act(|list| list.refresh()).await;
            screen.act(|list| list.load_more()).await;
            assert_eq!(asked(), [(String::new(), 0, loaded as u32)]);
            assert!(screen.list(SongList::loading_more), "the press is seen at once");
            let answer = refreshed.then(|| page(0, loaded, 400)).flatten();
            screen.answer(0, answer).await;
            assert_eq!(asked(), [(String::new(), loaded as u32, 100)], "also after a failed one");
            screen.answer(0, page(loaded, 100, 400)).await;
            assert!(!screen.list(SongList::loading_more));
            assert_eq!((screen.songs(), asked().len()), (loaded + 100, 0));
        }

        screen.act(|list| list.refresh()).await;
        screen.act(|list| list.load_more()).await;
        screen.act(|list| list.reverse()).await;
        assert!(!screen.list(SongList::loading_more), "not for another question");
    }

    #[tokio::test]
    async fn play_all_says_when_the_rest_is_missing() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 100, 300)).await;
        screen.act(|list| list.play(false)).await;
        screen.answer(0, None).await;
        screen.act(|list| list.play(true)).await;
        screen.answer(0, page(0, 200, 300)).await;
        screen.answer(0, None).await;
        assert_eq!(played(), [(100, false, true), (200, true, true)]);
    }

    #[tokio::test]
    async fn a_change_in_the_library_loads_all_shown_pages_again() {
        let mut screen = Screen::open().await;
        screen.answer(0, page(0, 100, 250)).await;
        screen.act(|list| list.load_more()).await;
        screen
            .stand(SongListPlace {
                revision: 2,
                ..place("ann")
            })
            .await;
        assert_eq!(asked(), [(String::new(), 100, 100)], "after the page under way");
        screen.answer(0, page(100, 100, 250)).await;
        assert_eq!(asked(), [(String::new(), 0, 200)]);
        assert_eq!(screen.songs(), 200);
        screen.answer(0, None).await;
        assert_eq!(screen.songs(), 200, "a failure takes nothing away");
    }
}
