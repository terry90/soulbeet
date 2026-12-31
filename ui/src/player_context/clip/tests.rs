use std::cell::{Cell, RefCell};

use shared::clips::{CLIP_BUSY_MS, CLIP_DEADLINE_MS};
use shared::member_remote::{MemberAction, MemberCommand};

use super::*;
use crate::components::simple::testing::settle;
use crate::{PlayerState, PlayerTrack};

thread_local! {
    /// What the player for clips and the one for music were told, in its order.
    static TOLD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    static PARTS: RefCell<Option<Parts>> = const { RefCell::new(None) };
    /// The player reports a failure in the same moment as it is started.
    static FAILS_AT_ONCE: Cell<bool> = const { Cell::new(false) };
}

fn tell(what: impl Into<String>) {
    TOLD.with_borrow_mut(|told| told.push(what.into()));
}

#[derive(Clone, Copy)]
struct Parts {
    host: ClipHost,
    player: PlayerContext,
    on: Signal<bool>,
}

fn app() -> Element {
    let state = use_signal(PlayerState::default);
    let (mut pos, mut dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
    let apply = use_callback(move |command: PlayerCommand| {
        tell(match &command {
            PlayerCommand::TogglePlayPause => "music".into(),
            other => format!("{other:?}").split([' ', '(', '{']).next().unwrap().to_string(),
        });
        let mut state = state;
        let (mut at, mut end) = (*pos.peek(), *dur.peek());
        state.write().apply_local_command(&command, &mut at, &mut end);
        pos.set(at);
        dur.set(end);
    });
    let offline = use_memo(|| false);
    let player = use_hook(|| PlayerContext::new(state, pos, dur, offline, apply));
    let on = use_signal(|| true);
    let backend = ClipPlayer {
        start: use_callback(|(attempt, address): (u64, ClipAddress)| {
            tell(format!("start {attempt} {}", address.reveal()));
            if FAILS_AT_ONCE.get() {
                spawn(async move { HOST.peek().unwrap().report(attempt, ClipReport::Failed) });
            }
        }),
        sound: use_callback(|attempt| tell(format!("sound {attempt}"))),
        stop: use_callback(|attempt| tell(format!("stop {attempt}"))),
    };
    let find = use_callback(|_| Box::pin(async { None }) as Pending<Option<ClipAnswer>>);
    let host = use_clip_host(player, backend, move || on.cloned(), None, find);
    use_hook(|| PARTS.set(Some(Parts { host, player, on })));
    rsx! {}
}

struct App {
    dom: VirtualDom,
    parts: Parts,
}

impl App {
    /// Nothing plays.
    fn quiet() -> Self {
        // The clock begins at its first use.
        monotonic_ms();
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let parts = PARTS.take().unwrap();
        let mut app = Self { dom, parts };
        settle(&mut app.dom);
        TOLD.take();
        app
    }

    /// Plays `b` of a, b and c at 61 seconds.
    fn with_music() -> Self {
        let mut app = Self::quiet();
        let track = |id: &str| PlayerTrack { id: id.into(), duration_secs: Some(200), ..Default::default() };
        app.act(|on| on.player.play_queue(["a", "b", "c"].map(track).to_vec(), 1));
        app.act(|on| on.player.seek(61.0));
        app.status(PlaybackStatus::Playing);
        TOLD.take();
        app
    }

    fn act(&mut self, act: impl FnOnce(Parts)) {
        let parts = self.parts;
        self.dom.in_scope(ScopeId::APP, || act(parts));
        settle(&mut self.dom);
    }

    fn status(&mut self, status: PlaybackStatus) {
        self.act(|on| on.player.state_signal().write().status = status);
    }

    /// `act`, then what the players were told since the last call.
    fn told(&mut self, act: impl FnOnce(Parts)) -> String {
        self.act(act);
        TOLD.take().join(", ")
    }

    fn tap(&mut self, key: &str) -> String {
        let clip = Clip { address: ClipAddress::new(ADDRESS.into()), seconds: 30, other_edition: None };
        self.told(|on| on.host.tap(key, clip)).replace(ADDRESS, "it")
    }

    fn report(&mut self, attempt: u64, report: ClipReport) -> String {
        self.told(|on| on.host.report(attempt, report))
    }

    /// Timers may ring a millisecond late.
    async fn wait(&mut self, ms: u64) -> String {
        settle(&mut self.dom);
        tokio::time::advance(std::time::Duration::from_millis(ms)).await;
        settle(&mut self.dom);
        TOLD.take().join(", ")
    }

    fn phase(&self, key: &str) -> ClipPhase {
        self.dom.in_scope(ScopeId::APP, || self.parts.host.phase(key))
    }

    fn state(&self) -> PlayerState {
        self.dom.in_scope(ScopeId::APP, || self.parts.player.state_signal().peek().clone())
    }

    /// A member presses on what they saw last of `b`.
    fn member(&mut self, playing: bool, action: MemberAction) -> String {
        let command = MemberCommand { song_id: "b".into(), queue_index: 1, playing, action };
        self.told(|on| on.player.take_member_command(command, |action| on.player.dispatch(action)))
    }

    /// Taps, and the clip is heard.
    fn hear(&mut self, key: &str, attempt: u64) {
        assert!(self.tap(key).ends_with(&format!("start {attempt} it")));
        self.report(attempt, ClipReport::Ready);
        assert_eq!(self.report(attempt, ClipReport::Sounding), "");
        assert_eq!(self.phase(key), ClipPhase::Playing);
    }
}

const ADDRESS: &str = "https://audio-ssl.itunes.apple.com/tone.m4a";

#[tokio::test(start_paused = true)]
async fn the_music_waits_only_while_a_clip_is_heard() {
    let mut app = App::with_music();
    let (before, choices) = (app.state(), app.dom.in_scope(ScopeId::APP, peek_music_choices));
    assert_eq!(app.tap("x"), "start 1 it", "the music plays until the clip can sound");
    assert_eq!(app.report(1, ClipReport::Ready), "music, sound 1");
    assert_eq!(app.state().status, PlaybackStatus::Paused);
    assert_eq!(app.report(1, ClipReport::Sounding), "");
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1, music");
    // Queue, song, history and place are those from before.
    assert_eq!(app.state(), before);
    app.dom.in_scope(ScopeId::APP, || {
        assert_eq!(*app.parts.player.position_signal().peek(), 61.0);
        assert_eq!(peek_music_choices(), choices, "the listener chose no other music");
    });
}

#[tokio::test(start_paused = true)]
async fn a_clip_that_does_not_come_never_touches_the_music() {
    let mut app = App::with_music();
    app.tap("x");
    assert_eq!(app.report(1, ClipReport::Failed), "stop 1");
    app.tap("x");
    assert_eq!(app.phase("x"), ClipPhase::Starting);
    app.wait(CLIP_BUSY_MS + 1).await;
    assert_eq!(app.phase("x"), ClipPhase::Busy);
    assert_eq!(app.wait(CLIP_DEADLINE_MS - CLIP_BUSY_MS - 1).await, "", "just in time counts");
    assert_eq!(app.wait(2).await, "stop 2");
    assert_eq!(app.phase("x"), ClipPhase::Idle);
    assert_eq!(app.report(2, ClipReport::Ready), "stop 2", "too late to be heard");
    assert_eq!(app.wait(60_000).await, "", "nobody tries again");
    assert_eq!(app.state().status, PlaybackStatus::Playing);
}

#[test]
fn a_report_together_with_the_timer_of_the_clip_does_not_hang_the_app() {
    let (done, phase) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        FAILS_AT_ONCE.set(true);
        let mut runtime = tokio::runtime::Builder::new_current_thread();
        runtime.enable_time().start_paused(true).build().unwrap().block_on(async {
            let mut app = App::quiet();
            assert_eq!(app.tap("x"), "start 1 it, stop 1");
            done.send(app.phase("x")).unwrap();
        });
    });
    assert_eq!(phase.recv_timeout(std::time::Duration::from_secs(20)), Ok(ClipPhase::Idle));
}

#[tokio::test(start_paused = true)]
async fn a_second_tap_and_the_end_of_its_length_stop_a_clip() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.tap("x"), "stop 1, music");
    app.hear("x", 2);
    assert_eq!(app.wait(29_999).await, "");
    assert_eq!(app.wait(2).await, "stop 2, music");
    app.tap("x");
    assert_eq!(app.tap("x"), "stop 3");
}

#[tokio::test(start_paused = true)]
async fn the_music_stays_quiet_from_one_row_to_the_next() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.tap("y"), "stop 1, start 2 it");
    assert_eq!((app.phase("x"), app.phase("y")), (ClipPhase::Idle, ClipPhase::Starting));
    assert_eq!(app.report(1, ClipReport::Ended), "", "the end of the first says nothing any more");
    assert_eq!(app.report(2, ClipReport::Ready), "sound 2");
    assert_eq!(app.report(2, ClipReport::Ended), "stop 2, music");

    app.hear("x", 3);
    app.tap("y");
    assert_eq!(app.wait(CLIP_DEADLINE_MS + 2).await, "stop 4, music", "y never came");
}

#[tokio::test(start_paused = true)]
async fn whatever_the_listener_does_with_the_music_wins() {
    let track = || PlayerTrack { id: "n".into(), ..Default::default() };
    type Touch = fn(PlayerContext, PlayerTrack);
    let touches: [(&str, Touch); 7] = [
        ("music", |player, _| player.toggle_play_pause()),
        ("Next", |player, _| player.next()),
        ("Previous", |player, _| player.previous()),
        ("Seek", |player, _| player.seek(5.0)),
        ("PlayTrack", |player, track| player.play_track(track)),
        ("EnqueueLast", |player, track| player.enqueue_last(track)),
        ("ClearQueue", |player, _| player.dispatch(PlayerCommand::ClearQueue)),
    ];
    for (name, touch) in touches {
        let mut app = App::with_music();
        app.hear("x", 1);
        assert_eq!(app.told(|on| touch(on.player, track())), format!("{name}, stop 1"));
        assert_eq!(app.phase("x"), ClipPhase::Idle);
        assert_eq!(app.wait(60_000).await, "", "after {name}");

        // It loads still, so it would come into what was chosen.
        let mut app = App::with_music();
        app.tap("x");
        assert_eq!(app.told(|on| touch(on.player, track())), format!("{name}, stop 1"));

        // In one go with the end of the clip.
        let mut app = App::with_music();
        app.hear("x", 1);
        let both = app.told(|on| {
            touch(on.player, track());
            on.host.report(1, ClipReport::Ended);
        });
        assert_eq!(both, format!("{name}, stop 1"));
    }
    // How the music sounds is no choice.
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|on| on.player.set_volume(0.3)), "SetVolume");
    assert_eq!(app.phase("x"), ClipPhase::Playing);
}

#[tokio::test(start_paused = true)]
async fn a_clip_is_silent_whatever_is_asked_right_after_a_touch() {
    let asks: [fn(Parts); 3] = [
        |on| on.host.stop("x"),
        |on| on.host.stop("y"),
        |on| on.host.tap("y", Clip { address: ClipAddress::new(ADDRESS.into()), seconds: 30, other_edition: None }),
    ];
    for (nth, ask) in asks.into_iter().enumerate() {
        let mut app = App::with_music();
        app.hear("x", 1);
        let told = app.told(|on| {
            on.player.state_signal().write().remote_device_id = Some("kitchen".into());
            ask(on);
        });
        assert!(told.starts_with("stop 1"), "{nth}: {told}");
    }
}

#[tokio::test(start_paused = true)]
async fn music_that_another_device_wants_silent_does_not_come_back() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|on| on.player.stay_silent()), "stop 1");
    assert_eq!(app.wait(60_000).await, "");
    assert_eq!(app.state().status, PlaybackStatus::Paused);
}

#[tokio::test(start_paused = true)]
async fn offline_only_ends_a_clip_and_the_music_goes_on() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|on| on.player.set_offline_only(true)), "stop 1, music, SetOfflineOnly");
    assert_eq!(app.state().status, PlaybackStatus::Playing);
}

#[tokio::test(start_paused = true)]
async fn music_that_comes_from_elsewhere_ends_a_clip() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|on| on.player.state_signal().write().status = PlaybackStatus::Playing), "stop 1");
    // A song that failed is tried again, which is no choice of music.
    app.status(PlaybackStatus::Paused);
    app.hear("x", 2);
    app.status(PlaybackStatus::Playing);
    assert_eq!(app.phase("x"), ClipPhase::Idle, "it held no music, and is never heard with it");
}

#[tokio::test(start_paused = true)]
async fn leaving_the_page_lets_the_music_go_on() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|on| on.host.stop("y")), "");
    assert_eq!(app.told(|on| on.host.stop("x")), "stop 1, music");
    app.hear("x", 2);
    assert_eq!(app.told(|on| on.host.leave()), "stop 2, music");
    assert_eq!(app.told(|on| on.host.leave()), "");
}

#[tokio::test(start_paused = true)]
async fn another_output_or_account_leaves_the_music_paused() {
    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.report(1, ClipReport::Interrupted), "stop 1");
    app.act(|on| on.player.toggle_play_pause());
    TOLD.take();
    app.hear("x", 2);
    assert_eq!(app.told(|on| on.host.cut()), "stop 2");
    assert_eq!(app.state().status, PlaybackStatus::Paused);
}

#[tokio::test(start_paused = true)]
async fn there_are_no_clips_while_another_device_plays() {
    let mut app = App::with_music();
    app.hear("x", 1);
    let there = app.told(|on| {
        on.player.state_signal().write().remote_device_id = Some("kitchen".into());
    });
    assert_eq!(there, "stop 1");
    assert_eq!(app.tap("x"), "");
    app.act(|on| on.player.state_signal().write().remote_device_id = None);
    app.hear("x", 2);

    let mut app = App::with_music();
    app.hear("x", 1);
    assert_eq!(app.told(|mut on| on.on.set(false)), "stop 1, music");
    assert_eq!(app.tap("x"), "", "the server has none any more");
}

#[tokio::test(start_paused = true)]
async fn music_that_was_not_playing_never_starts() {
    let mut app = App::quiet();
    app.hear("x", 1);
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1");

    let mut app = App::with_music();
    app.status(PlaybackStatus::Paused);
    app.hear("x", 1);
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1");

    // The queue came to its end while the clip loaded.
    let mut app = App::with_music();
    app.tap("x");
    app.status(PlaybackStatus::Idle);
    assert_eq!(app.report(1, ClipReport::Ready), "sound 1");
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1");
}

#[tokio::test(start_paused = true)]
async fn music_that_the_system_silenced_for_the_clip_goes_on_too() {
    let mut app = App::with_music();
    app.tap("x");
    app.status(PlaybackStatus::Paused);
    assert_eq!(app.report(1, ClipReport::Ready), "sound 1");
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1, music");
}

#[tokio::test(start_paused = true)]
async fn the_next_song_of_the_queue_may_begin_while_a_clip_loads() {
    let mut app = App::with_music();
    app.tap("x");
    app.act(|on| on.player.track_ended());
    app.status(PlaybackStatus::Playing);
    TOLD.take();
    assert_eq!(app.report(1, ClipReport::Ready), "music, sound 1");
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1, music");
    assert_eq!(app.state().current_track.unwrap().id, "c");
}

#[tokio::test(start_paused = true)]
async fn a_client_that_ends_stops_its_clip() {
    let mut app = App::with_music();
    app.hear("x", 1);
    TOLD.take();
    drop(app);
    assert_eq!(TOLD.take(), ["stop 1"]);
}

#[tokio::test(start_paused = true)]
async fn a_member_decides_about_the_music_and_never_hears_it_over_a_clip() {
    let mut app = App::with_music();
    app.hear("x", 1);
    TOLD.take();
    assert_eq!(app.member(false, MemberAction::Play), "stop 1, music");
    assert_eq!(app.state().status, PlaybackStatus::Playing);

    // Each of these was on its way when the music began to wait.
    for (action, told, after) in [
        (MemberAction::Pause, "stop 2", PlaybackStatus::Paused),
        (MemberAction::Next, "", PlaybackStatus::Playing),
    ] {
        let mut app = App::with_music();
        app.hear("w", 1);
        app.tap("w");
        app.hear("x", 2);
        TOLD.take();
        assert_eq!(app.member(true, action), told);
        app.wait(60_000).await;
        assert_eq!(app.state().status, after, "{action:?}");
    }

    for action in [MemberAction::Pause, MemberAction::Next, MemberAction::Previous] {
        let mut app = App::with_music();
        app.tap("x");
        assert!(app.member(true, action).starts_with("stop 1, "), "it loads still");
        assert_eq!(app.report(1, ClipReport::Ready), "stop 1", "and never comes");
    }
}

#[tokio::test(start_paused = true)]
async fn music_that_waits_goes_on_where_a_member_chose() {
    let mut app = App::with_music();
    app.hear("x", 1);
    TOLD.take();
    assert_eq!(app.member(false, MemberAction::Seek { position_ms: 90_000 }), "Seek");
    assert_eq!(app.phase("x"), ClipPhase::Playing);
    assert_eq!(app.report(1, ClipReport::Ended), "stop 1, music");
    app.dom.in_scope(ScopeId::APP, || {
        assert_eq!(*app.parts.player.position_signal().peek(), 90.0);
    });

    // The listener still has the last word.
    app.hear("x", 2);
    app.member(false, MemberAction::Seek { position_ms: 30_000 });
    assert_eq!(app.told(|on| on.player.seek(5.0)), "Seek, stop 2");
    assert_eq!(app.member(false, MemberAction::Volume { volume: 0.4 }), "", "only while it plays");
}
