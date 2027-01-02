use std::cell::Cell;

use dioxus::core::ElementId;

use super::*;
use crate::components::simple::click;
use crate::components::simple::testing::Buttons;
use crate::{PlaybackStatus, PlayerCommand, PlayerContext, PlayerState, PlayerTrack};

const PAUSE: &str = "Pause Night Drive";
const PLAY: &str = "Play Night Drive";
const TRIANGLE: &str = "M6.43 4.7Q6.43 2.45";
const LEAF: &str = "bg-beet-leaf-solid text-beet-leaf-ink";

fn drawn(app: fn() -> Element) -> String {
    let mut dom = VirtualDom::new(app);
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

fn disc(size: DiscSize, state: DiscState) -> String {
    let mut dom = VirtualDom::new_with_props(
        |(size, state): (DiscSize, DiscState)| rsx! { PlayDisc { size, state } },
        (size, state),
    );
    dom.rebuild_in_place();
    dioxus_ssr::render(&dom)
}

#[test]
fn browsing_stays_neutral_and_the_triangle_needs_no_layout_offset() {
    let quiet = disc(DiscSize::Item, DiscState::Play);
    assert!(quiet.contains("play-idle") && !quiet.contains("beet-leaf"), "{quiet}");
    for size in [DiscSize::Item, DiscSize::Mini, DiscSize::Bar, DiscSize::Finger, DiscSize::Full] {
        let play = disc(size, DiscState::Play);
        let pause = disc(size, DiscState::Pause);
        assert!(play.contains(TRIANGLE) && !play.contains("ml-"), "{play}");
        assert!(pause.contains(LEAF) && pause.contains("<rect"), "{pause}");
        for html in [play, pause] {
            assert!(html.contains(&format!("width=\"{}\"", size.sign())), "{html}");
            assert_eq!(size.sign() % 2, 0);
        }
    }
}

#[test]
fn a_mix_uses_the_same_button_as_a_song_and_only_fills_while_active() {
    let item = disc(DiscSize::Item, DiscState::Play);
    assert!(item.contains("size-[32px]"));
    assert_eq!(drawn(|| rsx! { PlayDisc {} }), item);
    let mix = drawn(|| rsx! { MixPlay { slug: "night-drive", name: "Night Drive", on_play: |_| {} } });
    assert!(mix.contains(&item) && mix.contains("size-[44px]"), "{mix}");
    let playing = disc(DiscSize::Item, DiscState::Pause);
    assert!(playing.contains(LEAF) && !playing.contains(TRIANGLE), "{playing}");
    assert!(playing.contains("size-[32px]"));
    assert!(disc(DiscSize::Item, DiscState::Loading).contains(LEAF));
}

#[test]
fn a_disc_that_is_off_is_itself_at_40_percent_and_reacts_to_nothing() {
    for size in [DiscSize::Bar, DiscSize::Item] {
        let off = disc(size, DiscState::Off);
        assert!(off.contains("opacity-40") && off.contains(TRIANGLE), "{off}");
        assert!(!off.contains("group-hover/play") && !off.contains("group-focus"), "{off}");
    }
    assert!(disc(DiscSize::Bar, DiscState::Off).contains(LEAF));
    let loading = disc(DiscSize::Bar, DiscState::Loading);
    assert!(loading.contains("animate-spin") && !loading.contains(TRIANGLE), "{loading}");
}

#[test]
fn a_song_without_a_button_shows_bars_or_a_triangle_and_never_a_pause_sign() {
    let playing = drawn(|| rsx! { NowSign { now: InPlayer::Playing } });
    assert!(!playing.contains("<rect") && !playing.contains(TRIANGLE), "{playing}");
    let paused = drawn(|| rsx! { NowSign { now: InPlayer::Paused } });
    assert!(paused.contains(TRIANGLE) && paused.contains("text-beet-leaf-text"), "{paused}");
    assert_eq!(drawn(|| rsx! { CoverSign { now: InPlayer::No, can_play: false } }), "");
    let under_mouse = drawn(|| rsx! { CoverSign { now: InPlayer::No, can_play: true } });
    assert!(under_mouse.contains("text-beet-text-primary"), "{under_mouse}");
    assert!(!under_mouse.contains("rounded-full"), "no disc: {under_mouse}");
}

#[test]
fn a_busy_main_button_takes_no_press() {
    thread_local!(static PRESSES: Cell<u8> = const { Cell::new(0) });
    let mut dom = VirtualDom::new(|| {
        let onclick = |()| PRESSES.set(PRESSES.get() + 1);
        rsx! {
            PlayPill { word: "Play", name: "one", onclick }
            PlayPill { word: "Play", name: "two", loading: true, onclick }
        }
    });
    let buttons = Buttons::of(&mut dom);
    click(&mut dom, buttons.named("Play two"));
    assert_eq!(PRESSES.get(), 0);
    click(&mut dom, buttons.named("Play one"));
    assert_eq!(PRESSES.get(), 1);
}

thread_local! {
    static PLAYER: Cell<Option<PlayerContext>> = const { Cell::new(None) };
    static STARTS: Cell<u8> = const { Cell::new(0) };
}

fn songs(ids: &[&str]) -> Vec<PlayerTrack> {
    let song = |id: &&str| PlayerTrack {
        id: (*id).into(),
        duration_secs: Some(180),
        ..Default::default()
    };
    ids.iter().map(song).collect()
}

/// The card of the mix `night-drive`, whose list is a, b, c.
fn card() -> Element {
    let state = use_signal(PlayerState::default);
    let (mut pos, mut dur) = (use_signal(|| 0.0), use_signal(|| 180.0));
    let apply = use_callback(move |command: PlayerCommand| {
        let mut state = state;
        let (mut at, mut end) = (*pos.peek(), *dur.peek());
        state.write().apply_local_command(&command, &mut at, &mut end);
        pos.set(at);
        dur.set(end);
    });
    let offline = use_memo(|| false);
    let player = use_context_provider(|| PlayerContext::new(state, pos, dur, offline, apply));
    use_hook(|| PLAYER.set(Some(player)));
    rsx! {
        MixPlay {
            slug: "night-drive",
            name: "Night Drive",
            on_play: move |slug: String| {
                STARTS.set(STARTS.get() + 1);
                player.play_queue(songs(&["a", "b", "c"]), 0);
                player.set_playback_source(Some(slug), None);
            },
        }
    }
}

struct Shown {
    dom: VirtualDom,
    button: ElementId,
}

impl Shown {
    fn new() -> Self {
        STARTS.set(0);
        let mut dom = VirtualDom::new(card);
        let button = Buttons::of(&mut dom).named(PLAY);
        Self { dom, button }
    }

    fn press(&mut self) {
        click(&mut self.dom, self.button);
    }

    fn with<T>(&mut self, act: impl FnOnce(PlayerContext) -> T) -> T {
        let done = self.dom.in_scope(ScopeId::APP, || act(PLAYER.get().unwrap()));
        self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
        done
    }

    fn sound_comes(&mut self) {
        self.with(|player| player.state_signal().write().status = PlaybackStatus::Playing);
    }

    fn says(&self, label: &str) -> bool {
        dioxus_ssr::render(&self.dom).contains(&format!("aria-label=\"{label}\""))
    }

    /// The song, whether it waits, and how often the mix was started.
    fn playing(&mut self) -> (String, bool, u8) {
        self.with(|player| {
            let state = player.state_signal();
            let state = state.peek();
            let song = state.current_track.as_ref().map(|song| song.id.clone());
            (song.unwrap_or_default(), state.status == PlaybackStatus::Paused, STARTS.get())
        })
    }
}

#[test]
fn a_mix_that_plays_shows_pause_and_a_paused_one_goes_on_where_it_was() {
    let mut shown = Shown::new();
    shown.press();
    shown.sound_comes();
    assert!(shown.says(PAUSE));
    shown.with(|player| {
        player.next();
        player.seek(42.0);
    });
    shown.sound_comes();
    assert!(shown.says(PAUSE), "also for a later song of the mix");

    shown.press();
    assert!(shown.says(PLAY));
    assert_eq!(shown.playing(), ("b".into(), true, 1));
    shown.press();
    assert!(shown.says(PAUSE));
    assert_eq!(shown.playing(), ("b".into(), false, 1), "it does not start again");
    assert_eq!(shown.with(|player| player.position_secs()), 42.0);
}

#[test]
fn a_mix_starts_when_other_music_plays_or_when_it_is_over() {
    let mut shown = Shown::new();
    shown.with(|player| player.play_queue(songs(&["a"]), 0));
    shown.sound_comes();
    assert!(shown.says(PLAY), "one of its songs alone is not the mix");
    shown.press();
    assert_eq!(shown.playing(), ("a".into(), false, 1));
    shown.with(|player| {
        player.play_queue(songs(&["a", "b", "c"]), 2);
        player.seek(180.0);
        player.state_signal().write().status = PlaybackStatus::Paused;
    });
    shown.press();
    assert_eq!(shown.playing(), ("a".into(), false, 2));
}

#[test]
fn a_mix_pauses_on_the_device_under_control() {
    let mut shown = Shown::new();
    shown.with(|player| player.state_signal().write().remote_device_id = Some("kitchen".into()));
    shown.press();
    shown.sound_comes();
    assert!(shown.says(PAUSE));
    shown.press();
    assert!(shown.says(PLAY));
    assert_eq!(shown.playing(), ("a".into(), true, 1));
    shown.press();
    assert_eq!(shown.playing(), ("a".into(), false, 1));

    // Somebody chose other music there.
    shown.with(|player| player.state_signal().write().queue = songs(&["x"]));
    assert!(shown.says(PLAY));
    shown.press();
    assert_eq!(shown.playing().2, 2);
}

#[test]
fn a_song_can_join_a_mix_before_the_device_says_that_it_plays() {
    let mut shown = Shown::new();
    shown.with(|player| player.state_signal().write().remote_device_id = Some("kitchen".into()));
    shown.press();
    shown.with(|player| {
        let mut state = player.state_signal();
        let mut reported = state.peek().clone();
        reported.queue.extend(songs(&["x"]));
        state.write().queue.clear();
        player.enqueue_last(songs(&["x"]).remove(0));
        state.set(reported);
    });
    shown.sound_comes();
    assert!(shown.says(PAUSE));
}

#[test]
fn an_album_is_known_as_long_as_its_queue_stays() {
    let of_album = |ids: &[&str], album: &str| -> Vec<PlayerTrack> {
        let named = |song| PlayerTrack { album: Some(album.into()), ..song };
        songs(ids).into_iter().map(named).collect()
    };
    let mut shown = Shown::new();
    shown.with(|player| {
        let other = of_album(&["x"], "Hollow Pines");
        let start = || {
            player.play_queue(of_album(&["a", "b", "c"], "Driftwood"), 0);
            player.set_album_source(Some("driftwood".into()));
            player.enqueue_next(other[0].clone());
        };
        start();
        assert!(!player.state_signal().peek().is_album_context(), "for ReplayGain it is mixed");
        assert!(player.album_in_player("driftwood").is_here());
        player.next();
        assert!(player.album_in_player("driftwood").is_here(), "its queue goes on after this song");

        let others: [(&str, &dyn Fn()); 5] = [
            ("one of its songs", &|| player.play_track(of_album(&["b"], "Driftwood").remove(0))),
            ("a playlist of its songs", &|| {
                player.play_queue(of_album(&["a", "b", "c"], "Driftwood"), 0);
                player.set_playback_source(None, Some("p1".into()));
            }),
            ("a radio", &|| player.replace_upcoming(of_album(&["c", "b"], "Driftwood"))),
            ("an empty queue that is filled again", &|| {
                player.dispatch(PlayerCommand::ClearQueue);
                player.enqueue_last(other[0].clone());
            }),
            ("a new pick", &|| player.preview(|| player.play_queue(other.clone(), 0))),
        ];
        for (what, play) in others {
            start();
            play();
            assert!(!player.album_in_player("driftwood").is_here(), "{what}");
        }
        assert!(player.leave_preview());
        assert!(player.album_in_player("driftwood").is_here(), "it came back");
    });
}
