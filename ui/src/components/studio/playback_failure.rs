//! The line and the button for a song that does not play, the same in every bar, in Now Playing
//! and in the mini player. The line borrows the artist's place, the button a place that already
//! holds one, so nothing around them moves.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, FailureAction, IconCloudOff,
    IconLoader, IconPause, IconPlay, IconRefreshCw, IconSettings, PlaybackFailure, PlaybackNotice,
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
    /// Song tools make room while there is something to press, and until the press has worked.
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

/// The artist line, or the message in its place. The line underneath keeps its size, so the
/// title above it stays where it is.
#[component]
pub fn PlaybackNoticeLine(
    notice: Option<PlaybackNotice>,
    #[props(into)] class: String,
    children: Element,
) -> Element {
    let t = use_i18n();
    let Some(notice) = notice else {
        return children;
    };
    let label = playback_notice_label(t, notice);
    let (colour, detail) = match notice.failure() {
        Some(failure) => (
            "text-beet-crimson-text",
            playback_failure_detail(t, failure),
        ),
        None => ("text-beet-text-secondary", label),
    };
    rsx! {
        div { class: "grid grid-cols-[minmax(0,1fr)] items-baseline min-w-0",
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
    icon: u32,
    #[props(into)] class: String,
    #[props(default)] tooltip: Option<&'static str>,
    #[props(default)] disabled: bool,
    on_toggle: EventHandler<()>,
    on_action: EventHandler<FailureAction>,
    #[props(default)] onmounted: EventHandler<MountedEvent>,
) -> Element {
    let t = use_i18n();
    let action = notice
        .and_then(PlaybackNotice::failure)
        .and_then(PlaybackFailure::action);
    let retrying = notice == Some(PlaybackNotice::Retrying);
    let trying = notice == Some(PlaybackNotice::Trying);
    let stuck = action.is_none() && notice.is_some_and(|notice| notice.failure().is_some());
    let shows_pause = status.is_playing() || trying;
    let name = match action {
        Some(action) => action_name(t, action, &song),
        None if retrying => t.player_retrying().to_string(),
        None if shows_pause => t.player_pause().to_string(),
        None => t.player_play().to_string(),
    };
    let title = if action.is_some() || retrying {
        Some(name.clone())
    } else {
        tooltip.map(String::from)
    };

    rsx! {
        button {
            r#type: "button",
            aria_label: "{name}",
            aria_busy: retrying.then_some("true"),
            aria_disabled: retrying.then_some("true"),
            title,
            disabled: disabled || stuck,
            class,
            onmounted: move |evt| onmounted.call(evt),
            onclick: move |_| match action {
                Some(action) => on_action.call(action),
                None if retrying => {}
                None => on_toggle.call(()),
            },
            if let Some(action) = action {
                {action_icon(action, icon)}
            } else if shows_pause {
                IconPause { size: icon, filled: true }
            } else if status.is_busy() {
                IconLoader { size: icon }
            } else {
                IconPlay { size: icon, filled: true, class: "ml-0.5".to_string() }
            }
        }
    }
}

/// The action with its word, for bars with room beside the song. It shrinks to a circle before
/// the message loses a letter.
#[component]
pub fn PlaybackActionPill(
    notice: PlaybackNotice,
    song: String,
    on_action: EventHandler<FailureAction>,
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
        t.player_retrying().to_string()
    } else {
        action_name(t, action, &song)
    };
    let label = action_label(t, action);
    let icon = || {
        rsx! {
            span { class: "grid place-items-center shrink-0 w-[16px] h-[16px]",
                if waiting {
                    IconLoader { size: 16 }
                } else {
                    {action_icon(action, 16)}
                }
            }
        }
    };
    let look = |size: ButtonSize| button_classes(ButtonVariant::Secondary, size, ButtonShape::Pill);

    rsx! {
        button {
            r#type: "button",
            aria_label: "{name}",
            aria_busy: waiting.then_some("true"),
            aria_disabled: waiting.then_some("true"),
            title: "{name}",
            class: "hidden sm:flex flex-wrap justify-end min-w-[44px] h-[44px] shrink-[9999] overflow-hidden rounded-full cursor-pointer",
            onfocus: move |evt| onfocus.call(evt),
            onblur: move |evt| onblur.call(evt),
            onclick: move |_| {
                if !waiting {
                    on_action.call(action);
                }
            },
            // Without room for the word this is alone on the first line and shows its circle.
            span { class: "w-0 grow h-[44px] flex justify-end overflow-hidden",
                span { class: "{look(ButtonSize::IconLg)} shrink-0 w-[44px] h-[44px]", {icon()} }
            }
            span { class: "{look(ButtonSize::Lg)} shrink-0 h-[44px] px-[15px] gap-[8px] font-semibold whitespace-nowrap",
                {icon()}
                "{label}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use super::*;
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

    /// Presses each button called `name` twice, in a player of its own, and expects them all to do
    /// the same.
    fn press(state: PlayerState, name: &str) -> (Vec<PlayerCommand>, usize, String) {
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
        // An action has two places in the wide bar, and the width shows one of them.
        let places = if name == "Pause" { 3 } else { 4 };
        assert_eq!(targets.len(), places, "phone, wide and Now Playing have {name}");
        let mut results: Vec<_> = targets
            .into_iter()
            .map(|target| {
                let (mut dom, probe, _) = player();
                click(&mut dom, target);
                click(&mut dom, target);
                let commands = probe.commands.borrow().clone();
                let settings = *probe.settings.borrow();
                (commands, settings, dioxus_ssr::render(&dom))
            })
            .collect();
        let first = results.remove(0);
        for result in results {
            assert_eq!(result.0, first.0);
            // Now Playing closes to show the settings, so its second press finds nothing.
            assert_eq!(result.1 > 0, first.1 > 0);
        }
        first
    }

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
            // The place of the notice with Undo is empty.
            let said = html
                .split("role=\"status\"")
                .skip(1)
                .filter(|rest| !rest.split_once('>').unwrap().1.starts_with(EMPTY));
            assert_eq!(said.count(), 1, "said once: {html}");
            match button {
                Some(name) => {
                    let name = format!("aria-label=\"{name}\"");
                    assert_eq!(html.matches(&name).count(), 4, "{failure:?}: {html}");
                }
                None => {
                    assert!(!html.contains("Retry"), "{html}");
                    let play = opening_tag(&html, "aria-label=\"Play\"");
                    assert!(play.contains("disabled"), "{play}");
                }
            }
            assert!(
                !html.contains("Start track radio"),
                "song tools make room: {html}"
            );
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
        );
        assert_eq!(commands[0], PlayerCommand::TogglePlayPause);
    }

    #[test]
    fn pressing_retry_twice_starts_the_song_once() {
        let failed = state(PlaybackStatus::Error(PlaybackFailure::Load));
        let (commands, _, html) = press(failed, "Retry Wisteria");
        assert_eq!(commands, vec![PlayerCommand::TogglePlayPause]);
        assert!(html.contains("Retrying…"), "{html}");
        assert!(html.contains("aria-busy=\"true\""), "{html}");
    }

    #[test]
    fn going_online_turns_the_switch_off_and_starts_the_song() {
        let mut failed = state(PlaybackStatus::Error(PlaybackFailure::OfflineOnly));
        failed.offline_only = true;
        let (commands, _, _) = press(failed, "Go online");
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
        let (commands, settings, _) = press(failed, "Open Settings");
        assert_eq!(commands, vec![]);
        assert_eq!(settings, 2);
    }

    #[test]
    fn a_late_press_never_pauses_the_song_that_plays_again() {
        let (dom, probe, _) = bar(state(PlaybackStatus::Playing), false);
        let player = probe.player.borrow().unwrap();
        dom.in_runtime(|| player.recover_playback(FailureAction::Retry));
        assert!(probe.commands.borrow().is_empty());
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
