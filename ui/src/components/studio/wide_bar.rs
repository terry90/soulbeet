//! What the wide player bar gives up in a narrow window, its song menu and its drawer buttons.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::discovery_decision::DecisionMenuItem;
use super::{DecisionOff, DrawerTab, MenuTone, StudioMenuButton, StudioMenuDivider, StudioMenuItem};
use crate::{
    use_player, DecisionSong, IconInfo, IconListMusic, IconListPlus, IconMic2, IconRadio,
    IconShare2, IconTrash2, PlayerTrack, SongDecision,
};

/// The song, the middle and the right end. The right end is as wide as the song where it can be,
/// so that Play stands in the middle of the window. Reserve half the middle
/// (206 px) and a 12 px gap on either side before making room for the song.
pub(super) const COLUMNS: &str = "md:grid md:gap-[12px] md:[--side:max(32%,clamp(346px,50%_-_115px,var(--song)))] md:grid-cols-[var(--side)_minmax(206px,1fr)_minmax(max-content,var(--side))]";

/// The song without the buttons for its decision, the middle at its narrowest, and the gaps.
const SONG_AND_MIDDLE: f64 = 274.0 + 206.0 + 2.0 * 12.0;
/// Three round buttons for a decision. On a touch screen they are larger.
pub(super) const CHOICES: f64 = 112.0;
/// The right end with icons only: four buttons, a line, mute and the slider.
const ICONS: f64 = 265.0;
const BUTTON: f64 = 32.0 + 4.0;

/// What the bar has given up. Each step includes the ones before it, and every step leaves the
/// name of what it takes away in a tooltip or in the menu of the song.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum GivenUp {
    Nothing,
    /// Queue and Lyrics are icons.
    Words,
    /// Two round buttons for the decision, the third is in the menu.
    ThirdChoice,
    /// The Inspector is in the menu. The cover opens it too.
    Inspector,
    /// The volume slider shows over the mute button when it is used.
    Slider,
}

impl GivenUp {
    /// `words` is the width of Queue and Lyrics with their words, `choices` the one of the three
    /// buttons for a decision.
    pub(super) fn for_width(bar: f64, words: f64, choices: f64, has_mini_player: bool) -> Self {
        let mini_player = if has_mini_player { BUTTON } else { 0.0 };
        let icons = SONG_AND_MIDDLE + choices + ICONS + mini_player;
        let two_choices = icons - (choices + 8.0) / 3.0;
        let steps = [
            (Self::Nothing, icons - 32.0 - BUTTON + words),
            (Self::Words, icons),
            (Self::ThirdChoice, two_choices),
            (Self::Inspector, two_choices - BUTTON),
        ];
        // Sizes are rounded to fractions of a pixel.
        steps
            .into_iter()
            .find_map(|(step, needs)| (needs <= bar + 0.5).then_some(step))
            .unwrap_or(Self::Slider)
    }

    /// The width of the song, at least.
    pub(super) fn song_class(self) -> &'static str {
        match self {
            Self::Nothing | Self::Words => "md:[--song:386px] md:pointer-coarse:[--song:410px]",
            Self::ThirdChoice | Self::Inspector => "md:[--song:346px] md:pointer-coarse:[--song:362px]",
            // A touch screen of 768 px: the title gives the larger buttons what they need.
            Self::Slider => "md:[--song:346px] md:pointer-coarse:[--song:352px]",
        }
    }
}

const DRAWER_BUTTON: &str = "h-[32px] rounded-[8px] border inline-flex items-center justify-center text-[13px] font-medium whitespace-nowrap cursor-pointer transition-colors";
const WITH_WORD: &str = "gap-[6px] px-[7px]";

#[component]
fn DrawerButton(
    icon: Element,
    name: &'static str,
    tooltip: &'static str,
    #[props(default)] word: Option<&'static str>,
    active: bool,
    on_press: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_pressed: if active { "true" } else { "false" },
            aria_label: name,
            title: tooltip,
            class: "{DRAWER_BUTTON}",
            class: if word.is_some() { "{WITH_WORD}" } else { "w-[32px]" },
            class: if active {
                "bg-beet-accent-surface border-beet-accent/30 text-beet-accent-text hover:border-beet-accent/50"
            } else {
                "border-transparent text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high"
            },
            onclick: move |_| on_press.call(()),
            {icon}
            {word}
        }
    }
}

/// Measures Queue and Lyrics with their words and the buttons for a decision, shown or not.
#[component]
pub(super) fn BarRuler(on_words: EventHandler<f64>, on_choices: EventHandler<f64>) -> Element {
    let t = use_i18n();
    let tell = |on_width: EventHandler<f64>| {
        move |e: Event<ResizeData>| {
            // The desktop app would hand the size on to the elements around it.
            e.stop_propagation();
            if let Ok(size) = e.get_border_box_size() {
                on_width.call(size.width);
            }
        }
    };

    rsx! {
        div { class: "absolute h-0 overflow-hidden invisible", aria_hidden: "true",
            div { class: "h-px w-[112px] pointer-coarse:w-[136px]", onresize: tell(on_choices) }
            div {
                class: "w-max flex gap-[4px]",
                onresize: tell(on_words),
                span { class: "{DRAWER_BUTTON} {WITH_WORD}",
                    IconListMusic { size: 16 }
                    "{t.player_queue_short()}"
                }
                span { class: "{DRAWER_BUTTON} {WITH_WORD}",
                    IconMic2 { size: 16 }
                    "{t.player_lyrics()}"
                }
            }
        }
    }
}

/// Queue, Lyrics and Inspector, in the order of the drawer.
#[component]
pub(super) fn DrawerButtons(
    active: Option<DrawerTab>,
    given_up: GivenUp,
    on_toggle: EventHandler<DrawerTab>,
) -> Element {
    let t = use_i18n();
    let words = given_up == GivenUp::Nothing;

    rsx! {
        DrawerButton {
            icon: rsx! { IconListMusic { size: 16 } },
            name: t.player_toggle_queue(),
            tooltip: t.player_queue_shortcut(),
            word: words.then(|| t.player_queue_short()),
            active: active == Some(DrawerTab::Queue),
            on_press: move |()| on_toggle.call(DrawerTab::Queue),
        }
        DrawerButton {
            icon: rsx! { IconMic2 { size: 16 } },
            name: t.player_toggle_lyrics(),
            tooltip: t.player_lyrics_shortcut(),
            word: words.then(|| t.player_lyrics()),
            active: active == Some(DrawerTab::Lyrics),
            on_press: move |()| on_toggle.call(DrawerTab::Lyrics),
        }
        if given_up < GivenUp::Inspector {
            DrawerButton {
                icon: rsx! { IconInfo { size: 16 } },
                name: t.player_toggle_inspector(),
                tooltip: t.player_inspector_shortcut(),
                active: active == Some(DrawerTab::Inspector),
                on_press: move |()| on_toggle.call(DrawerTab::Inspector),
            }
        }
    }
}

/// The dots of the playing song.
#[component]
pub(super) fn SongMenu(
    track: PlayerTrack,
    open: Signal<bool>,
    given_up: GivenUp,
    off: Option<DecisionOff>,
    on_decide: EventHandler<SongDecision>,
    on_share: Option<EventHandler<PlayerTrack>>,
    on_add_to_playlist: Option<EventHandler<PlayerTrack>>,
    on_inspect: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let ids = DecisionSong::from(&track).ids;
    let in_library = !track.is_discovery && !track.id.is_empty();
    let with_song = |on_pick: EventHandler<PlayerTrack>| {
        let track = track.clone();
        move |()| on_pick.call(track.clone())
    };

    rsx! {
        StudioMenuButton {
            label: t.track_row_more_actions_for(&track.title),
            class: "w-[32px] h-[32px] rounded-[8px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high",
            size: 16,
            title: track.title.clone(),
            subtitle: track.artist.clone(),
            open,
            if track.waits_for_decision() && given_up >= GivenUp::ThirdChoice {
                DecisionMenuItem { ids: ids.clone(), decision: SongDecision::FavoriteAndKeep, off, on_decide }
            }
            StudioMenuItem {
                icon: rsx! { IconRadio { size: 16 } },
                label: t.player_start_track_radio(),
                says_why: off.is_some(),
                on_pick: move |()| on_decide.call(SongDecision::Radio),
            }
            if track.leaves_with_season() {
                DecisionMenuItem { ids: ids.clone(), decision: SongDecision::AddToLibrary, off, on_decide }
            }
            if let Some(add) = on_add_to_playlist.filter(|_| in_library) {
                StudioMenuItem {
                    icon: rsx! { IconListPlus { size: 16 } },
                    label: t.track_row_add_to_playlist(),
                    on_pick: with_song(add),
                }
            }
            if let Some(share) = on_share.filter(|_| in_library) {
                StudioMenuItem {
                    icon: rsx! { IconShare2 { size: 16 } },
                    label: t.track_row_share_with_user(),
                    on_pick: with_song(share),
                }
            }
            if given_up >= GivenUp::Inspector {
                StudioMenuItem {
                    icon: rsx! { IconInfo { size: 16 } },
                    label: t.player_track_inspector(),
                    on_pick: move |()| on_inspect.call(()),
                }
            }
            if track.leaves_with_season() {
                StudioMenuDivider {}
                DecisionMenuItem { ids, decision: SongDecision::RemoveFromMix, off, on_decide }
            }
            if in_library && !player.offline_only() {
                StudioMenuDivider {}
                StudioMenuItem {
                    icon: rsx! { IconTrash2 { size: 16 } },
                    label: t.player_delete_from_library(),
                    tone: MenuTone::Danger,
                    says_why: off.is_some(),
                    on_pick: move |()| on_decide.call(SongDecision::Remove),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{click, element_with, listeners, resize, settle};
    use crate::{PlaybackFailure, PlaybackStatus};

    /// Queue and Lyrics with their words, from the shortest language to the longest.
    const WORDS: [f64; 3] = [132.0, 159.0, 170.0];

    /// Three buttons with a mouse, and with a finger.
    const BUTTONS: [f64; 2] = [CHOICES, 136.0];

    fn width_of(step: GivenUp, words: f64, choices: f64, has_mini_player: bool) -> f64 {
        let title = if step == GivenUp::Slider && choices > CHOICES { 112.0 } else { 122.0 };
        let one = (choices - 16.0) / 3.0;
        let choices = if step >= GivenUp::ThirdChoice { 2.0 * one + 8.0 } else { choices };
        let song = 52.0 + 12.0 + title + 12.0 + choices + 8.0 + 28.0 + 8.0 + 32.0;
        let tabs = if step == GivenUp::Nothing { words } else { 68.0 };
        let inspector = if step >= GivenUp::Inspector { 0.0 } else { 36.0 };
        let volume = 4.0 + 5.0 + 32.0 + if step == GivenUp::Slider { 0.0 } else { 84.0 };
        let mini = if has_mini_player { 36.0 } else { 0.0 };
        song + 12.0 + 206.0 + 12.0 + tabs + inspector + 36.0 + volume + mini
    }

    #[test]
    fn the_bar_gives_up_one_thing_after_the_other_and_never_overflows() {
        for (words, choices, has_mini_player) in WORDS.into_iter().flat_map(|words| {
            BUTTONS.into_iter().flat_map(move |c| [(words, c, false), (words, c, true)])
        }) {
            // The desktop window is never narrower than 960 px.
            let narrowest = if has_mini_player { 960 - 42 } else { 768 - 40 };
            let mut last = GivenUp::Slider;
            for bar in narrowest..=2560 {
                let step = GivenUp::for_width(f64::from(bar), words, choices, has_mini_player);
                assert!(step <= last, "{step:?} after {last:?} at {bar}");
                assert!(
                    width_of(step, words, choices, has_mini_player) <= f64::from(bar) + 0.5,
                    "{step:?} needs more than {bar}"
                );
                last = step;
            }
            assert_eq!(last, GivenUp::Nothing);
        }
    }

    #[test]
    fn words_and_all_icons_hold_as_long_as_they_have_room() {
        let at = |window: f64| GivenUp::for_width(window - 40.0, 159.0, CHOICES, false);
        assert_eq!(at(1012.0), GivenUp::Nothing);
        assert_eq!(at(1011.0), GivenUp::Words);
        assert_eq!(at(921.0), GivenUp::Words);
        assert_eq!(at(920.0), GivenUp::ThirdChoice);
        assert_eq!(at(768.0), GivenUp::Slider);
    }

    #[test]
    fn queue_and_lyrics_lose_their_words_together_and_keep_their_names() {
        fn bar() -> Element {
            let mut bar = use_signal(|| f64::INFINITY);
            let mut words = use_signal(|| 0.0);
            let mut choices = use_signal(|| 0.0);
            rsx! {
                div { onresize: move |e: Event<ResizeData>| bar.set(e.get_border_box_size().unwrap().width) }
                BarRuler {
                    on_words: move |width| words.set(width),
                    on_choices: move |width| choices.set(width),
                }
                DrawerButtons {
                    active: Some(DrawerTab::Queue),
                    given_up: GivenUp::for_width(bar(), words(), choices(), false),
                    on_toggle: |_| {},
                }
            }
        }
        let mut dom = VirtualDom::new(bar);
        let sizes = listeners(&mut dom, "resize");
        resize(&mut dom, sizes[1], CHOICES);
        resize(&mut dom, sizes[2], 159.0);
        // The copy that is only measured has no buttons.
        let buttons = |dom: &VirtualDom| {
            let html = dioxus_ssr::render(dom);
            html[html.find("<button").unwrap()..].to_string()
        };
        for (bar, shown) in [(972.0, true), (971.0, false), (1400.0, true)] {
            resize(&mut dom, sizes[0], bar);
            let html = buttons(&dom);
            assert_eq!(html.contains("Queue</button>"), shown, "{bar}: {html}");
            assert_eq!(html.contains("Lyrics</button>"), shown, "{bar}: {html}");
            for name in ["Toggle Queue", "Toggle Lyrics", "Toggle Track Inspector"] {
                assert!(html.contains(&format!("aria-label=\"{name}\"")), "{bar}: {html}");
            }
            for tooltip in ["Queue (Q)", "Lyrics (L)", "Inspector (I)"] {
                assert!(html.contains(&format!("title=\"{tooltip}\"")), "{bar}: {html}");
            }
        }
    }

    #[derive(Clone, Copy, Default, PartialEq)]
    struct Now {
        offline_only: bool,
        being_kept: bool,
        off: Option<DecisionOff>,
    }

    fn menu(track: PlayerTrack, given_up: GivenUp, now: Now) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(track, given_up, now): (PlayerTrack, GivenUp, Now)| {
                let state = use_signal(|| {
                    let mut state = crate::PlayerState::default();
                    state.offline_only = now.offline_only;
                    state
                });
                let offline = crate::use_offline_only_memo(state);
                let (position, duration) = (use_signal(|| 0.0), use_signal(|| 0.0));
                use_context_provider(|| {
                    crate::PlayerContext::new(
                        state,
                        position,
                        duration,
                        offline,
                        Callback::new(|_| {}),
                    )
                });
                let decisions = crate::use_decisions_provider();
                use_hook(|| {
                    now.being_kept.then(|| {
                        decisions.begin(&DecisionSong::from(&track).ids, SongDecision::Keep)
                    })
                });
                rsx! {
                    SongMenu {
                        track,
                        open: use_signal(|| true),
                        given_up,
                        off: now.off,
                        on_decide: |_| {},
                        on_share: |_| {},
                        on_add_to_playlist: |_| {},
                        on_inspect: |()| {},
                    }
                }
            },
            (track, given_up, now),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_menu_offers_only_what_a_press_can_do_now() {
        let own = PlayerTrack {
            id: "own".into(),
            ..Default::default()
        };
        let offline = menu(
            own.clone(),
            GivenUp::Nothing,
            Now {
                offline_only: true,
                ..Default::default()
            },
        );
        assert!(
            offline.contains("role=\"menuitem\"") && !offline.contains("Delete from Library"),
            "{offline}"
        );

        let new = PlayerTrack {
            is_discovery: true,
            ..own
        };
        for being_kept in [false, true] {
            let html = menu(
                new.clone(),
                GivenUp::ThirdChoice,
                Now {
                    being_kept,
                    ..Default::default()
                },
            );
            let item = html[..html.find("Favorite &#38;").unwrap()]
                .rsplit("<button")
                .next()
                .unwrap();
            assert_eq!(item.contains("disabled=true"), being_kept, "{html}");
        }
    }

    #[test]
    fn a_new_discovery_song_is_never_deleted_from_its_menu() {
        let own = PlayerTrack { id: "own".into(), ..Default::default() };
        let new = PlayerTrack { is_discovery: true, ..own.clone() };
        let entries = |html: &str| html.matches("role=\"menuitem\"").count();

        let html = menu(own.clone(), GivenUp::Nothing, Now::default());
        assert_eq!(entries(&html), 4, "{html}");
        assert!(html.contains("Delete from Library"), "{html}");
        let html = menu(new.clone(), GivenUp::Nothing, Now::default());
        assert_eq!(entries(&html), 1, "{html}");
        assert!(!html.contains("Delete from Library"), "{html}");
        // The third button has no room in the bar any more.
        for (off, faded) in [(None, 0), (Some(DecisionOff::Away), 2)] {
            let now = Now { off, ..Now::default() };
            let html = menu(new.clone(), GivenUp::ThirdChoice, now);
            assert_eq!(entries(&html), 2, "{html}");
            assert!(html.contains("Favorite &#38;\u{a0}keep"), "{html}");
            assert_eq!(html.matches("aria-disabled=true").count(), faded, "{html}");
        }
        let html = menu(own, GivenUp::Inspector, Now::default());
        assert!(html.contains("Track Inspector"), "{html}");
    }

    #[test]
    fn a_seasonal_song_can_be_added_and_taken_out_from_its_menu() {
        let seasonal = PlayerTrack {
            id: "carol".into(),
            is_discovery: true,
            is_seasonal: true,
            ..Default::default()
        };
        for (off, faded) in [(None, 0), (Some(DecisionOff::Away), 3)] {
            let html = menu(seasonal.clone(), GivenUp::ThirdChoice, Now { off, ..Now::default() });
            let at = |text: &str| html.find(text).unwrap_or_else(|| panic!("{text} in {html}"));
            assert_eq!(html.matches("role=\"menuitem\"").count(), 3, "{html}");
            assert!(at("Add to library") < at("role=\"separator\""), "{html}");
            assert!(at("role=\"separator\"") < at("Remove from mix"), "{html}");
            assert_eq!(html.matches("aria-disabled=true").count(), faded, "{html}");
            for never in ["Delete from Library", "Drop", "keep"] {
                assert!(!html.contains(never), "{never} in {html}");
            }
        }
        let added = PlayerTrack { is_discovery: false, ..seasonal };
        let html = menu(added, GivenUp::Nothing, Now::default());
        assert!(html.contains("Delete from Library") && !html.contains("Remove from mix"), "{html}");
    }

    #[component]
    fn Bar(song: PlayerTrack, status: PlaybackStatus) -> Element {
        let mut state = use_signal(|| {
            let mut state = crate::PlayerState::default();
            state.current_track = Some(song);
            state.status = status;
            state
        });
        let offline = crate::use_offline_only_memo(state);
        crate::use_undo_host();
        let position = use_signal(|| 0.0);
        let duration = use_signal(|| 0.0);
        use_context_provider(|| {
            crate::PlayerContext::new(state, position, duration, offline, Callback::new(|_| {}))
        });
        rsx! {
            button {
                onclick: move |_| {
                    let track = &mut state.write().current_track;
                    track.as_mut().unwrap().id = "lantern".into();
                },
            }
            crate::StudioPlayerBar {
                active_drawer_tab: None,
                on_toggle_drawer: |_| {},
                on_decide: |_| {},
                on_rate: |_| {},
            }
        }
    }

    fn wisteria() -> PlayerTrack {
        PlayerTrack { id: "wisteria".into(), title: "Wisteria".into(), ..Default::default() }
    }

    #[test]
    fn the_width_of_the_bar_decides_where_retry_stands_and_how_it_looks() {
        let failed = |song: PlayerTrack, failure| {
            let props = BarProps { song, status: PlaybackStatus::Error(failure) };
            let mut dom = VirtualDom::new_with_props(Bar, props);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        const BESIDE: &str = "hidden lg:flex justify-end\"";
        const WORD: &str = "xl:w-auto xl:px-[13px]";
        const LONG_WORD: &str = "min-[1360px]:w-auto min-[1360px]:px-[13px]";
        let html = failed(wisteria(), PlaybackFailure::Load);
        assert!(html.contains(BESIDE) && html.contains("lg:invisible"), "{html}");
        assert!(html.contains(WORD), "{html}");
        let html = failed(wisteria(), PlaybackFailure::NoServer);
        assert!(html.contains(LONG_WORD) && !html.contains(WORD), "{html}");
        // A wide one would lie where Drop was.
        let discovery = PlayerTrack { is_discovery: true, ..wisteria() };
        let html = failed(discovery, PlaybackFailure::Load);
        assert!(html.contains(BESIDE) && !html.contains(WORD), "{html}");
    }

    #[test]
    fn the_menu_closes_when_another_song_plays() {
        let bar = || {
            let props = BarProps { song: wisteria(), status: PlaybackStatus::Playing };
            VirtualDom::new_with_props(Bar, props)
        };
        let next_song = listeners(&mut bar(), "click")[0];
        let mut dom = bar();
        let dots = element_with(&mut dom, "aria-label", "More actions for");
        click(&mut dom, dots);
        settle(&mut dom);
        assert!(dioxus_ssr::render(&dom).contains("role=\"menu\""));
        click(&mut dom, next_song);
        settle(&mut dom);
        assert!(!dioxus_ssr::render(&dom).contains("role=\"menu\""));
    }
}
