//! The line and the button for a song that does not play, the same in every bar, in Now Playing
//! and in the mini player. The line borrows the artist's place, the button a place that already
//! holds one, so nothing around them moves.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::components::play::{DiscSign, SOLID};
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, DiscSize, DiscState, FailureAction,
    IconCloudOff, IconLoader, IconRefreshCw, IconSettings, PlaybackFailure, PlaybackNotice,
    PlaybackStatus,
};

/// The few words that fit in place of the artist.
pub fn playback_notice_label(t: Translator, notice: PlaybackNotice) -> &'static str {
    match notice {
        PlaybackNotice::Trying => t.player_trying_again(),
        PlaybackNotice::Retrying => t.player_retrying(),
        PlaybackNotice::Failed(failure) => match failure {
            PlaybackFailure::Load => t.player_failed_load(),
            PlaybackFailure::Offline => t.player_failed_offline(),
            PlaybackFailure::Server => t.player_failed_server(),
            PlaybackFailure::OfflineOnly => t.player_failed_offline_only(),
            PlaybackFailure::NoServer => t.player_failed_no_server(),
            PlaybackFailure::Missing => t.player_failed_missing(),
            PlaybackFailure::NotReady => t.player_failed_not_ready(),
        },
    }
}

/// The whole sentence, for the tooltip, the spoken message and the Inspector.
pub fn playback_failure_detail(t: Translator, failure: PlaybackFailure) -> &'static str {
    match failure {
        PlaybackFailure::Load => t.player_failed_load_detail(),
        PlaybackFailure::Offline => t.player_failed_offline_detail(),
        PlaybackFailure::Server => t.player_failed_server_detail(),
        PlaybackFailure::OfflineOnly => t.player_failed_offline_only_detail(),
        PlaybackFailure::NoServer => t.player_failed_no_server_detail(),
        PlaybackFailure::Missing => t.player_failed_missing_detail(),
        PlaybackFailure::NotReady => t.player_failed_not_ready_detail(),
    }
}

fn action_label(t: Translator, action: FailureAction) -> &'static str {
    match action {
        FailureAction::Retry => t.errors_retry(),
        FailureAction::GoOnline => t.player_go_online(),
        FailureAction::OpenSettings => t.search_open_settings(),
    }
}

fn action_name(t: Translator, action: FailureAction, song: &str) -> String {
    match action {
        FailureAction::Retry if !song.trim().is_empty() => t.player_retry_song(song),
        action => action_label(t, action).to_string(),
    }
}

fn action_icon(action: FailureAction, size: u32) -> Element {
    match action {
        FailureAction::Retry => rsx! { IconRefreshCw { size } },
        FailureAction::GoOnline => rsx! { IconCloudOff { size } },
        FailureAction::OpenSettings => rsx! { IconSettings { size } },
    }
}

impl PlaybackNotice {
    /// The song cannot be rated, kept or dropped until it plays again. Its tools leave their
    /// place empty.
    pub const fn hides_song_tools(self) -> bool {
        !matches!(self, Self::Trying)
    }

    /// The song waits for the listener, or for the attempt the listener asked for.
    pub const fn has_action(self) -> bool {
        match self {
            Self::Trying => false,
            Self::Retrying => true,
            Self::Failed(failure) => failure.action().is_some(),
        }
    }
}

/// The end of a double click on Retry is no second press.
pub(super) const DOUBLE_CLICK_MS: i64 = 500;

/// When the listener last asked for another attempt.
#[derive(Clone, Copy, PartialEq)]
pub struct LastAttempt(Signal<i64>);

pub(super) fn use_last_attempt() -> LastAttempt {
    LastAttempt(use_signal(|| 0))
}

impl LastAttempt {
    fn press(mut self) {
        self.0.set(chrono::Utc::now().timestamp_millis());
    }

    fn is_fresh(self) -> bool {
        (0..DOUBLE_CLICK_MS).contains(&(chrono::Utc::now().timestamp_millis() - *self.0.peek()))
    }
}

/// The artist line under the title, or the message in its place. The line underneath keeps its
/// size, so the title above it stays where it is.
///
/// "Trying again" needs no press, so it only takes the line where it fits whole. Elsewhere it
/// wraps into a line without height and the artist stays. The seam light of the bar shows the
/// attempt.
#[component]
pub fn PlaybackNoticeLine(
    notice: Option<PlaybackNotice>,
    #[props(into)] class: String,
    children: Element,
) -> Element {
    let t = use_i18n();
    let Some(notice) = notice else {
        return rsx! {
            div { class: "mt-0.5 min-w-0", {children} }
        };
    };
    let label = playback_notice_label(t, notice);
    let (colour, detail) = match notice.failure() {
        Some(failure) => (
            "text-beet-crimson-text",
            playback_failure_detail(t, failure),
        ),
        None => ("text-beet-text-secondary", label),
    };
    if notice == PlaybackNotice::Trying {
        return rsx! {
            div { class: "mt-0.5 flex flex-wrap content-start min-w-0",
                div { class: "@container grow basis-0 min-w-0",
                    div { class: "@max-[2px]:invisible", {children} }
                }
                div { class: "grow-[999999] shrink-0 flex items-center overflow-y-clip",
                    div { class: "flex items-center h-0",
                        p {
                            class: "whitespace-nowrap pr-px font-medium {colour} {class}",
                            title: "{detail}",
                            "{label}"
                        }
                    }
                }
            }
        };
    }
    rsx! {
        div { class: "mt-0.5 grid grid-cols-[minmax(0,1fr)] items-baseline min-w-0",
            div {
                class: "col-start-1 row-start-1 w-0 min-w-full overflow-hidden invisible",
                aria_hidden: "true",
                {children}
            }
            p {
                class: "col-start-1 row-start-1 min-w-0 truncate pr-px font-medium {colour} {class}",
                title: "{detail}",
                "{label}"
            }
        }
    }
}

/// Says the song and why it stopped, once.
#[component]
pub fn PlaybackFailureAnnouncer(notice: Option<PlaybackNotice>, song: String) -> Element {
    let t = use_i18n();
    let words = notice
        .and_then(PlaybackNotice::failure)
        .map(|failure| format!("{song}. {}", playback_failure_detail(t, failure)));
    rsx! {
        div { class: "sr-only", role: "status", aria_live: "polite", {words} }
    }
}

/// The round Play button. It becomes Retry, Go online or Open settings in its own place, and
/// stays the same element so the keyboard keeps its place too.
#[component]
pub fn PlayButton(
    status: PlaybackStatus,
    notice: Option<PlaybackNotice>,
    song: String,
    size: DiscSize,
    #[props(default, into)] class: String,
    #[props(default)] tooltip: Option<&'static str>,
    #[props(default)] disabled: bool,
    /// The controlled device cannot be reached. A press is handed on, and the answer says so.
    #[props(default)]
    away: bool,
    on_toggle: EventHandler<()>,
    on_action: EventHandler<FailureAction>,
    #[props(default)] onmounted: EventHandler<MountedEvent>,
    #[props(default)] onfocus: EventHandler<FocusEvent>,
    #[props(default)] onblur: EventHandler<FocusEvent>,
) -> Element {
    let t = use_i18n();
    let last_attempt = use_last_attempt();
    let action = notice
        .and_then(PlaybackNotice::failure)
        .and_then(PlaybackFailure::action);
    let retrying = notice == Some(PlaybackNotice::Retrying);
    let trying = notice == Some(PlaybackNotice::Trying);
    let stuck = action.is_none() && notice.is_some_and(|notice| notice.failure().is_some());
    let sign = if status.is_playing() || trying {
        DiscState::Pause
    } else if status.is_busy() {
        DiscState::Loading
    } else {
        DiscState::Play
    };
    let name = match action {
        Some(action) => action_name(t, action, &song),
        None if status.is_active() => t.player_pause().to_string(),
        None => t.player_play().to_string(),
    };
    let title = if action.is_some() {
        Some(name.clone())
    } else {
        tooltip.map(String::from)
    };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{name}",
            aria_busy: retrying.then_some("true"),
            aria_disabled: (stuck || away).then_some("true"),
            title,
            disabled,
            class: "{size.disc()} shrink-0 rounded-full inline-flex items-center justify-center {SOLID} hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter,transform] {class}",
            class: if stuck { "opacity-40 pointer-events-none" },
            class: if away { "opacity-40 aria-disabled:cursor-default" },
            onmounted: move |evt| onmounted.call(evt),
            onfocus: move |evt| onfocus.call(evt),
            onblur: move |evt| onblur.call(evt),
            onclick: move |_| match action {
                _ if stuck || last_attempt.is_fresh() => {}
                Some(action) => {
                    last_attempt.press();
                    on_action.call(action);
                }
                None => on_toggle.call(()),
            },
            if let Some(action) = action {
                {action_icon(action, size.sign())}
            } else {
                DiscSign { state: sign, size: size.sign() }
            }
        }
    }
}

/// The action beside the song, for bars from 1024 px. Its word needs a wider bar. The width of the
/// message never changes the form, so a press leaves the button as it is.
#[component]
pub fn PlaybackActionPill(
    notice: PlaybackNotice,
    song: String,
    /// Drop stands beside the song, and nothing harmless may stand in its place before it.
    beside_drop: bool,
    last_attempt: LastAttempt,
    on_toggle: EventHandler<()>,
    on_action: EventHandler<FailureAction>,
    onmounted: EventHandler<MountedEvent>,
    onfocus: EventHandler<FocusEvent>,
    onblur: EventHandler<FocusEvent>,
) -> Element {
    let t = use_i18n();
    let mut pressed = use_signal(|| FailureAction::Retry);
    let waiting = notice == PlaybackNotice::Retrying;
    let action = match notice.failure().and_then(PlaybackFailure::action) {
        Some(action) => {
            if *pressed.peek() != action {
                pressed.set(action);
            }
            action
        }
        None => *pressed.peek(),
    };
    let name = if waiting {
        t.player_pause().to_string()
    } else {
        action_name(t, action, &song)
    };
    let label = action_label(t, action);
    let look = button_classes(
        ButtonVariant::Secondary,
        ButtonSize::IconLg,
        ButtonShape::Pill,
    );
    let (width, word) = match action {
        _ if beside_drop => ("", "hidden"),
        FailureAction::OpenSettings => (
            "min-[1360px]:w-auto min-[1360px]:px-[13px]",
            "hidden min-[1360px]:inline",
        ),
        _ => ("xl:w-auto xl:px-[13px]", "hidden xl:inline"),
    };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{name}",
            aria_busy: waiting.then_some("true"),
            title: "{name}",
            class: "{look} gap-[8px] text-[14px] font-semibold whitespace-nowrap cursor-pointer {width}",
            onmounted: move |evt| onmounted.call(evt),
            onfocus: move |evt| onfocus.call(evt),
            onblur: move |evt| onblur.call(evt),
            onclick: move |_| {
                if last_attempt.is_fresh() {
                    return;
                }
                if waiting {
                    on_toggle.call(());
                } else {
                    last_attempt.press();
                    on_action.call(action);
                }
            },
            span { class: "grid place-items-center shrink-0 w-[16px] h-[16px]",
                if waiting {
                    IconLoader { size: 16 }
                } else {
                    {action_icon(action, 16)}
                }
            }
            span { class: "{word}", "{label}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, time::Duration};

    use super::*;
    use crate::components::simple::testing;
    use crate::{
        click, opening_tag, PlayerCommand, PlayerContext, PlayerState, PlayerTrack, StudioPlayerBar,
    };
    use dioxus::core::{AttributeValue, ElementId, Mutation};

    #[derive(Clone, Default)]
    struct Probe {
        commands: Rc<RefCell<Vec<PlayerCommand>>>,
        settings: Rc<RefCell<usize>>,
        player: Rc<RefCell<Option<PlayerContext>>>,
    }

    #[derive(Clone)]
    struct BarProps {
        probe: Probe,
        state: PlayerState,
        sheet: bool,
    }

    fn harness(props: BarProps) -> Element {
        let mut state = use_signal(|| props.state.clone());
        let position = use_signal(|| 61.0f64);
        let duration = use_signal(|| 200.0f64);
        let offline = crate::use_offline_only_memo(state);
        let commands = props.probe.commands.clone();
        let dispatcher = Callback::new(move |command: PlayerCommand| {
            commands.borrow_mut().push(command.clone());
            let (mut position, mut duration) = (61.0, 200.0);
            state
                .write()
                .apply_local_command(&command, &mut position, &mut duration);
        });
        let player = use_context_provider(|| {
            PlayerContext::new(state, position, duration, offline, dispatcher)
        });
        props.probe.player.replace(Some(player));
        crate::use_undo_host();
        let settings = props.probe.settings.clone();
        rsx! {
            StudioPlayerBar {
                active_drawer_tab: None,
                on_toggle_drawer: |_| {},
                on_decide: |_| {},
                on_rate: |_| {},
                initial_mobile_sheet_open: props.sheet,
                on_open_settings: move |_| *settings.borrow_mut() += 1,
            }
        }
    }

    fn state(status: PlaybackStatus) -> PlayerState {
        let song = PlayerTrack {
            id: "w".into(),
            title: "Wisteria".into(),
            artist: "Mira Vance".into(),
            duration_secs: Some(200),
            ..PlayerTrack::default()
        };
        let mut state = PlayerState::default();
        state.queue = vec![song.clone()];
        state.queue_index = Some(0);
        state.current_track = Some(song);
        state.status = status;
        state
    }

    fn bar(state: PlayerState, sheet: bool) -> (VirtualDom, Probe, String) {
        let probe = Probe::default();
        let props = BarProps {
            probe: probe.clone(),
            state,
            sheet,
        };
        let mut dom = VirtualDom::new_with_props(harness, props);
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        (dom, probe, html)
    }

    /// Presses each of the `buttons` called `name` twice, in a player of its own, and `later` once
    /// more. Expects them all to do the same.
    fn press(
        state: PlayerState,
        name: &str,
        buttons: usize,
        later: bool,
    ) -> (Vec<PlayerCommand>, usize, String) {
        let player = || {
            let probe = Probe::default();
            let props = BarProps {
                probe: probe.clone(),
                state: state.clone(),
                sheet: true,
            };
            let mut dom = VirtualDom::new_with_props(harness, props);
            let edits = dom.rebuild_to_vec().edits;
            (dom, probe, edits)
        };
        let targets: Vec<ElementId> = player()
            .2
            .into_iter()
            .filter_map(|edit| match edit {
                Mutation::SetAttribute {
                    name: "aria-label",
                    value: AttributeValue::Text(label),
                    id,
                    ..
                } if label == name => Some(id),
                _ => None,
            })
            .collect();
        assert_eq!(targets.len(), buttons, "{name}");
        let mut results: Vec<_> = targets
            .into_iter()
            .map(|target| {
                let (mut dom, probe, _) = player();
                click(&mut dom, target);
                click(&mut dom, target);
                if later {
                    std::thread::sleep(std::time::Duration::from_millis(
                        DOUBLE_CLICK_MS as u64 + 20,
                    ));
                    click(&mut dom, target);
                }
                let commands = probe.commands.borrow().clone();
                let settings = *probe.settings.borrow();
                (commands, settings, dioxus_ssr::render(&dom))
            })
            .collect();
        let first = results.remove(0);
        for result in results {
            assert_eq!((result.0, result.1), (first.0.clone(), first.1));
        }
        first
    }

    #[test]
    fn a_second_failure_in_the_moment_the_tools_come_back_does_not_hang_the_app() {
        testing::comes_back(|| {
            let failed = || PlaybackStatus::Error(PlaybackFailure::Load);
            let (mut dom, probe, _) = bar(state(failed()), false);
            testing::settle(&mut dom);
            let mut state = probe.player.borrow().unwrap().state_signal();
            let mut becomes = |dom: &VirtualDom, status| {
                dom.in_scope(ScopeId::ROOT, || state.write().status = status);
            };
            becomes(&dom, PlaybackStatus::Playing);
            testing::settle(&mut dom);
            let left_ms = 200;
            std::thread::sleep(Duration::from_millis(DOUBLE_CLICK_MS as u64 - left_ms));
            becomes(&dom, failed());
            let busy = Duration::from_millis(left_ms * 2);
            testing::before_effects(&dom, move || std::thread::sleep(busy));
            testing::settle(&mut dom);
        });
    }

    /// The phone bar, the wide bar in both its forms and Now Playing.
    const WITH_ACTION: usize = 4;
    const WITHOUT_ACTION: usize = 3;

    #[test]
    fn a_failed_song_names_its_cause_and_offers_what_helps() {
        use PlaybackFailure::*;
        const EMPTY: &str = r#"<div aria-hidden="true"></div><div class="relative"></div></div>"#;
        for (failure, line, button) in [
            (Load, "Couldn&#39;t load this song", Some("Retry Wisteria")),
            (Offline, "You&#39;re offline", Some("Retry Wisteria")),
            (Server, "Server not answering", Some("Retry Wisteria")),
            (OfflineOnly, "Not saved here", Some("Go online")),
            (NoServer, "No server connected", Some("Open Settings")),
            (Missing, "Removed from library", None),
            (NotReady, "Not in your library yet", None),
        ] {
            let (_, _, html) = bar(state(PlaybackStatus::Error(failure)), true);
            assert_eq!(html.matches(line).count(), 3, "{failure:?}: {html}");
            assert!(!html.contains("role=\"alert\""));
            // The place of the notice with Undo and the line about another device are empty.
            let said = html
                .split("role=\"status\"")
                .skip(1)
                .map(|rest| rest.split_once('>').unwrap().1)
                .filter(|says| !says.starts_with(EMPTY) && !says.starts_with("</p>"));
            assert_eq!(said.count(), 1, "said once: {html}");
            match button {
                Some(name) => {
                    let name = format!("aria-label=\"{name}\"");
                    assert_eq!(
                        html.matches(&name).count(),
                        WITH_ACTION,
                        "{failure:?}: {html}"
                    );
                }
                None => {
                    assert!(!html.contains("Retry"), "{html}");
                    let play = opening_tag(&html, "aria-label=\"Play\"");
                    assert!(play.contains("aria-disabled=\"true\""), "{play}");
                    assert!(play.contains(" opacity-40 pointer-events-none"), "{play}");
                    assert!(!play.contains(" disabled="), "keeps the focus: {play}");
                }
            }
            assert!(html.contains(TOOLS_MAKE_ROOM), "{html}");
        }
        let (_, _, html) = bar(state(PlaybackStatus::Playing), true);
        assert!(!html.contains(TOOLS_MAKE_ROOM), "{html}");
    }

    const TOOLS_MAKE_ROOM: &str = "row-start-1 flex items-center gap-[8px] invisible";

    /// Lets the bar go on for `ms` of virtual time.
    async fn after(dom: &mut VirtualDom, ms: u64) {
        let until = tokio::time::Instant::now() + Duration::from_millis(ms);
        loop {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            if tokio::time::timeout_at(until, dom.wait_for_work())
                .await
                .is_err()
            {
                return;
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn no_tool_stands_under_the_second_press_on_the_button_beside_the_song() {
        let failed = PlaybackStatus::Error(PlaybackFailure::Load);
        let retrying = PlaybackStatus::Recovering(crate::Recovery::Retry);
        for (before, then) in [
            (&retrying, PlaybackStatus::Paused),
            (&retrying, PlaybackStatus::Playing),
            (&failed, PlaybackStatus::Playing),
            (&failed, PlaybackStatus::Loading),
        ] {
            for is_discovery in [false, true] {
                let mut start = state(before.clone());
                start.current_track.as_mut().unwrap().is_discovery = is_discovery;
                let (mut dom, probe, _) = bar(start, false);
                after(&mut dom, 2_000).await;
                let mut state = probe.player.borrow().unwrap().state_signal();
                dom.in_runtime(|| state.write().status = then.clone());
                for passed in [0, 50, 400] {
                    after(&mut dom, passed).await;
                    let html = dioxus_ssr::render(&dom);
                    assert!(
                        html.contains(TOOLS_MAKE_ROOM),
                        "{before:?} {then:?}: {html}"
                    );
                }
                after(&mut dom, 100).await;
                let html = dioxus_ssr::render(&dom);
                assert!(
                    !html.contains(TOOLS_MAKE_ROOM),
                    "{before:?} {then:?}: {html}"
                );
            }
        }
    }

    #[test]
    fn a_song_on_its_way_offers_pause() {
        use crate::Recovery::{Automatic, Retry};
        for (status, buttons) in [
            (PlaybackStatus::Loading, WITHOUT_ACTION),
            (PlaybackStatus::Buffering, WITHOUT_ACTION),
            (PlaybackStatus::Playing, WITHOUT_ACTION),
            (PlaybackStatus::Recovering(Automatic), WITHOUT_ACTION),
            (PlaybackStatus::Recovering(Retry), WITH_ACTION),
        ] {
            let (_, _, html) = bar(state(status.clone()), true);
            assert_eq!(
                html.matches("aria-label=\"Pause\"").count(),
                buttons,
                "{status:?}: {html}"
            );
            assert!(!html.contains("aria-label=\"Play\""), "{status:?}");
        }
    }

    #[test]
    fn an_automatic_attempt_says_so_and_can_still_be_paused() {
        let (_, _, html) = bar(
            state(PlaybackStatus::Recovering(crate::Recovery::Automatic)),
            false,
        );
        assert!(html.contains("Trying again…"), "{html}");
        assert!(!html.contains("Retry"), "{html}");
        // The artist stays where the words do not fit, so it is there to be read too.
        let artist = html.split("Mira Vance").next().unwrap();
        assert!(!artist.contains("overflow-hidden invisible"), "{artist}");
        assert!(
            html.contains("font-medium text-beet-text-secondary"),
            "{html}"
        );
        assert!(
            !html.contains("font-medium text-beet-crimson-text"),
            "{html}"
        );
        let (commands, _, _) = press(
            state(PlaybackStatus::Recovering(crate::Recovery::Automatic)),
            "Pause",
            WITHOUT_ACTION,
            false,
        );
        assert_eq!(commands[0], PlayerCommand::TogglePlayPause);
    }

    #[test]
    fn the_line_under_the_title_keeps_its_place_in_every_state() {
        use PlaybackNotice::{Failed, Retrying, Trying};
        #[component]
        fn Line(notice: Option<PlaybackNotice>) -> Element {
            rsx! {
                PlaybackNoticeLine { notice, class: "words", p { "Mira Vance" } }
            }
        }
        for notice in [
            None,
            Some(Trying),
            Some(Retrying),
            Some(Failed(PlaybackFailure::Load)),
        ] {
            let mut dom = VirtualDom::new_with_props(Line, LineProps { notice });
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert!(html.starts_with("<div class=\"mt-0.5 "), "{html}");
            if notice == Some(Trying) {
                assert!(
                    html.contains("shrink-0 flex items-center overflow-y-clip"),
                    "the words stand in the middle of the artist's line: {html}"
                );
                assert!(!html.contains("overflow-hidden"), "a badge stays whole");
            }
        }
    }

    #[test]
    fn retry_and_open_settings_have_the_same_sides() {
        for failure in [PlaybackFailure::Load, PlaybackFailure::NoServer] {
            let (_, _, html) = bar(state(PlaybackStatus::Error(failure)), false);
            assert!(html.contains("px-[13px]"), "{failure:?}: {html}");
            assert!(!html.contains("px-[15px]"), "{failure:?}: {html}");
        }
    }

    #[test]
    fn pressing_retry_twice_starts_the_song_once() {
        let failed = state(PlaybackStatus::Error(PlaybackFailure::Load));
        let (commands, _, html) = press(failed.clone(), "Retry Wisteria", WITH_ACTION, false);
        assert_eq!(commands, vec![PlayerCommand::TogglePlayPause]);
        assert!(html.contains("Retrying…"), "{html}");
        assert!(html.contains("aria-busy=\"true\""), "{html}");

        // A later press is the listener's pause.
        let (commands, _, html) = press(failed, "Retry Wisteria", WITH_ACTION, true);
        assert_eq!(commands, vec![PlayerCommand::TogglePlayPause; 2]);
        assert!(!html.contains("Retrying…"), "{html}");
        assert!(html.contains("aria-label=\"Play\""), "{html}");
    }

    #[test]
    fn going_online_turns_the_switch_off_and_starts_the_song() {
        let mut failed = state(PlaybackStatus::Error(PlaybackFailure::OfflineOnly));
        failed.offline_only = true;
        let (commands, _, html) = press(failed, "Go online", WITH_ACTION, false);
        assert!(html.contains("Retrying…"), "{html}");
        assert_eq!(
            commands,
            vec![
                PlayerCommand::SetOfflineOnly(false),
                PlayerCommand::TogglePlayPause
            ]
        );
    }

    #[test]
    fn a_missing_server_leads_to_settings_without_a_request() {
        let failed = state(PlaybackStatus::Error(PlaybackFailure::NoServer));
        let (commands, settings, _) = press(failed, "Open Settings", WITH_ACTION, false);
        assert_eq!(commands, vec![]);
        assert_eq!(settings, 1);
    }

    #[test]
    fn a_late_press_never_pauses_the_song_that_plays_again() {
        let (dom, probe, _) = bar(state(PlaybackStatus::Playing), false);
        let player = probe.player.borrow().unwrap();
        dom.in_runtime(|| player.recover_playback(FailureAction::Retry));
        assert!(probe.commands.borrow().is_empty());
    }

    #[test]
    fn another_attempt_is_no_new_choice_of_music() {
        for failure in [PlaybackFailure::Load, PlaybackFailure::OfflineOnly] {
            let (dom, probe, _) = bar(state(PlaybackStatus::Error(failure)), false);
            let player = probe.player.borrow().unwrap();
            let (before, after) = dom.in_runtime(|| {
                let before = player.music_choice();
                player.recover_playback(failure.action().unwrap());
                (before, player.music_choice())
            });
            assert_eq!(before, after, "{failure:?}");
            assert!(!probe.commands.borrow().is_empty());
        }
    }

    #[test]
    fn the_failure_of_this_device_stays_hidden_while_another_one_plays() {
        let mut remote = state(PlaybackStatus::Error(PlaybackFailure::Load));
        remote.remote_device_id = Some("kitchen".into());
        remote.remote_device_name = Some("Kitchen".into());
        let (_, _, html) = bar(remote, true);
        assert!(!html.contains("Couldn"), "{html}");
        assert!(!html.contains("Retry"), "{html}");
        assert!(html.contains("Mira Vance"), "{html}");
    }
}
