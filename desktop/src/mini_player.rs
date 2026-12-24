//! Floating `360×110px` always-on-top frameless Mini-Player window (`dioxus-desktop`).
//!
//! It never changes its size, and nothing in it moves while a song plays: 12px of room on every
//! side, the 80px cover, then title, artist with preview and quality, and the buttons. After a Drop
//! the cover is the Undo button.

use std::collections::HashSet;
use std::rc::Rc;

use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use dioxus_desktop::{Config, DesktopContext, LogicalSize, WindowBuilder};
use ui::{
    ConnectEqBars, DecisionSize, DecisionSong, DevicePlatformIcon, DiscoveryDecision,
    IconAlertTriangle, IconDiscover, IconPictureInPicture2, IconSkipBack, IconSkipForward, IconX,
    PendingDropItem, PlaceMark, PlayButton, PlaybackNoticeLine, SongDecision,
};

mod cover;

use cover::Cover;

use crate::assets::StudioAssets;
use crate::desktop_state::{
    use_cover_art_asset_handler, MiniPlayerAction, MiniPlayerBridge, MiniPlayerSnapshot,
};

/// Spawns the `360×110px` frameless always-on-top Mini-Player secondary window.
pub async fn open_mini_player_window(bridge: MiniPlayerBridge) -> DesktopContext {
    let dom = VirtualDom::new_with_props(MiniPlayerApp, MiniPlayerProps { bridge });
    let size = LogicalSize::new(360.0, 110.0);
    let cfg = Config::new()
        .with_menu(None)
        .with_window(
            WindowBuilder::new()
                .with_title("Soulbeet Mini")
                .with_inner_size(size)
                .with_min_inner_size(size)
                .with_max_inner_size(size)
                .with_resizable(false)
                .with_decorations(false)
                .with_always_on_top(true),
        )
        .with_background_color((15, 5, 24, 255));
    #[cfg(target_os = "linux")]
    let cfg = cfg.with_on_window(move |window, _| {
        use dioxus_desktop::tao::platform::unix::WindowExtUnix;
        use gtk::prelude::WidgetExt;

        // GTK makes a fixed window 200px high when its content asks for no height.
        if let Some(content) = window.default_vbox() {
            content.set_size_request(360, 110);
        }
        window.set_inner_size(size);
    });

    dioxus_desktop::window().new_window(dom, cfg).await
}

#[derive(Props, Clone)]
struct MiniPlayerProps {
    bridge: MiniPlayerBridge,
}

impl PartialEq for MiniPlayerProps {
    fn eq(&self, other: &Self) -> bool {
        self.bridge.generation == other.bridge.generation
    }
}

#[component]
fn MiniPlayerApp(props: MiniPlayerProps) -> Element {
    let initial_locale = props.bridge.snapshot_rx.borrow().locale;
    rsx! {
        ui::LocaleProvider {
            initial_locale,
            initial_preference: None,
            MiniPlayerBody { bridge: props.bridge }
        }
    }
}

#[component]
fn MiniPlayerBody(props: MiniPlayerProps) -> Element {
    let bridge = props.bridge.clone();
    let generation = bridge.generation;
    let core_for_art = bridge.core.clone();
    use_cover_art_asset_handler(move || core_for_art.clone());

    let mut locale_ctx = ui::use_locale_context();
    let mut snapshot = use_signal(|| bridge.snapshot_rx.borrow().clone());
    let action_tx = bridge.action_tx.clone();

    // Keep Mini-Player WebView <html lang> and <html dir> synchronized with active locale.
    use_effect(move || {
        let active = (locale_ctx.locale)();
        let lang = active.bcp47();
        let dir = active.dir().as_str();
        document::eval(&format!(
            "document.documentElement.lang = {lang:?}; document.documentElement.dir = {dir:?};"
        ));
    });

    // Emit `Closed(generation)` strictly once on window teardown so rapid close/reopen
    // never races with a newer Mini-Player window.
    {
        let tx_drop = action_tx.clone();
        use_drop(move || {
            let _ = tx_drop.send(MiniPlayerAction::Closed(generation));
        });
    }

    // Live-subscribe to main Studio playback snapshots (including active locale updates)
    {
        let rx_source = bridge.snapshot_rx.clone();
        use_future(move || {
            let mut rx = rx_source.clone();
            async move {
                while rx.changed().await.is_ok() {
                    let latest: MiniPlayerSnapshot = rx.borrow().clone();
                    if *locale_ctx.locale.peek() != latest.locale {
                        locale_ctx.set_override(latest.locale);
                    }
                    snapshot.set(latest);
                }
            }
        });
    }

    let undo_tx = action_tx.clone();
    use_undo_key(move || {
        if let Some(undo) = snapshot.peek().undo.clone() {
            let _ = undo_tx.send(MiniPlayerAction::Undo(undo.notice.key));
        }
    });

    rsx! {
        StudioAssets { include_mix_animations: false }
        MiniPlayerView {
            snap: snapshot(),
            on_action: move |action| {
                let _ = action_tx.send(action);
            },
            on_drag: move |_| dioxus_desktop::window().drag(),
            // `use_drop` emits `Closed(generation)` once the window closes.
            on_close: move |_| dioxus_desktop::window().close(),
        }
    }
}

/// Ctrl+Z or Cmd+Z anywhere in this window. A text field keeps it for itself.
fn use_undo_key(on_undo: impl Fn() + 'static) {
    let on_undo = use_hook(|| Rc::new(on_undo));
    use_future(move || {
        let on_undo = on_undo.clone();
        async move {
            let mut keys = document::eval(
                r#"
                window.addEventListener("keydown", (evt) => {
                    const field = document.activeElement?.closest("textarea, select, input:not([type=range]), [contenteditable]");
                    if (evt.defaultPrevented || evt.repeat || field) return;
                    // On a Cyrillic keyboard the same key has another letter.
                    const key = evt.code === "KeyZ" && !/^[a-z]$/i.test(evt.key) ? "z" : evt.key;
                    dioxus.send([key, evt.ctrlKey || evt.metaKey, evt.shiftKey, evt.altKey]);
                });
                "#,
            );
            while let Ok((key, ctrl, shift, alt)) = keys.recv::<(String, bool, bool, bool)>().await {
                if ui::is_undo_chord(&key, ctrl, shift, alt) {
                    on_undo();
                }
            }
        }
    });
}

const WINDOW_BUTTON: &str = "w-6 h-6 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)] cursor-pointer transition-colors";
const SKIP_BUTTON: &str = "aria-disabled:opacity-40 aria-disabled:cursor-default w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)] disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors";
pub(crate) const ANSWER_MS: u32 = 4_000;

/// The first part of a quality like `FLAC · 16/44.1`, where a Discovery song has little room.
fn short_quality(badge: &str) -> &str {
    badge.split(" · ").next().unwrap_or(badge)
}

/// What the window shows. A rem is 14px in here, so the root sets the spacing in px.
#[component]
fn MiniPlayerView(
    snap: MiniPlayerSnapshot,
    on_action: EventHandler<MiniPlayerAction>,
    on_drag: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    let t = ui::use_i18n();
    let current = snap.current_track.clone();
    let idle = current.is_none();
    let is_busy = snap.status.is_busy();
    let known_length = snap.duration_secs.is_finite() && snap.duration_secs > 0.0;
    let max_dur = if known_length { snap.duration_secs } else { 1.0 };
    let clamped_pos = if snap.position_secs.is_finite() {
        snap.position_secs.clamp(0.0, max_dur)
    } else {
        0.0
    };
    let pct = if known_length { clamped_pos / max_dur * 100.0 } else { 0.0 };

    // Only the window where a button was pressed says so.
    let mut dropped_here = use_signal(|| None::<String>);
    let mut decided_here = use_signal(HashSet::<String>::new);
    let send = use_callback(move |action: MiniPlayerAction| {
        match action {
            MiniPlayerAction::Decide(ref track, SongDecision::Drop) => {
                dropped_here.set(Some(PendingDropItem::from(&**track).undo_key()));
            }
            MiniPlayerAction::Decide(ref track, _) => {
                decided_here.write().insert(track.id.clone());
            }
            _ => {}
        }
        on_action.call(action);
    });
    let said = snap
        .undo
        .as_ref()
        .filter(|undo| dropped_here.read().as_ref() == Some(&undo.notice.key))
        .map(|undo| format!("{}. {}", undo.notice.message, t.modal_undo()));

    // The notice of the big window would not be seen from here.
    let mut answered = use_signal(|| None::<u64>);
    let away = snap.not_reached.is_some();
    let not_reached = use_callback(move |()| {
        let now = ui::monotonic_ms();
        answered.set(Some(now));
        spawn(async move {
            ui::sleep_ms(ANSWER_MS).await;
            if *answered.peek() == Some(now) {
                answered.set(None);
            }
        });
    });
    let control = use_callback(move |action: MiniPlayerAction| {
        if away { not_reached.call(()) } else { send.call(action) }
    });
    // Good news has no title, so it is only for the song that still plays.
    let outcome = snap.outcome.as_ref().filter(|outcome| {
        outcome.song_ids.iter().any(|id| {
            decided_here.read().contains(id)
                && (outcome.failed || current.as_ref().is_some_and(|track| track.id == *id))
        })
    });
    let answer = snap
        .not_reached
        .clone()
        .filter(|_| answered().is_some())
        .or_else(|| outcome.map(|outcome| outcome.words.clone()));

    let mut undo_focused = use_signal(|| false);
    let mut play = use_signal(|| None::<Rc<MountedData>>);
    let mut restore = use_signal(|| None::<Rc<MountedData>>);
    let can_undo = snap.undo.is_some();
    use_effect(use_reactive!(|(can_undo, idle)| {
        if can_undo || !*undo_focused.peek() {
            return;
        }
        undo_focused.set(false);
        let next = if idle { restore.peek().clone() } else { play.peek().clone() };
        if let Some(next) = next {
            spawn(async move {
                let _ = next.set_focus(true).await;
            });
        }
    }));

    rsx! {
        div { class: "sr-only", role: "status", aria_live: "polite", {said.or(answer.clone())} }
        div {
            "data-oled": if snap.oled_mode { "true" } else { "false" },
            class: "[--spacing:4px] relative w-[360px] h-[110px] bg-beet-surface-low border border-beet-border-default rounded-[8px] overflow-hidden select-none flex flex-col justify-between",

            div {
                class: "flex gap-3 px-[11px] pt-[11px] pb-3 flex-1 min-h-0",
                onmousedown: move |evt| {
                    if evt.trigger_button() == Some(MouseButton::Primary) {
                        on_drag.call(());
                    }
                },

                Cover {
                    track: current.clone(),
                    undo: snap.undo.clone(),
                    focused: undo_focused,
                    on_undo: move |key| send.call(MiniPlayerAction::Undo(key)),
                }

                div { class: "flex-1 min-w-0 flex flex-col",
                    div { class: "flex items-start gap-1 h-4 shrink-0",
                        if let Some(ref track) = current {
                            p {
                                class: "flex-1 min-w-0 -mt-[5px] truncate text-[13px] leading-5 font-semibold text-beet-text-primary",
                                title: "{track.title}",
                                "{track.title}"
                            }
                        } else {
                            p { class: "flex-1 min-w-0 -mt-[5px] truncate text-[13px] leading-5 font-medium text-beet-text-secondary",
                                "Soulbeet Studio"
                            }
                        }
                        div {
                            class: "flex shrink-0 -mt-2 -me-2",
                            onmousedown: move |evt| evt.stop_propagation(),
                            button {
                                r#type: "button",
                                title: "{t.player_restore_studio_window()}",
                                aria_label: "{t.player_restore_studio_window()}",
                                class: "{WINDOW_BUTTON} hover:text-beet-text-primary hover:bg-beet-surface-high",
                                onmounted: move |evt| restore.set(Some(evt.data())),
                                onclick: move |_| on_action.call(MiniPlayerAction::RestoreStudio),
                                IconPictureInPicture2 { size: 12 }
                            }
                            button {
                                r#type: "button",
                                title: "{t.player_close_mini_player()}",
                                aria_label: "{t.player_close_mini_player()}",
                                class: "{WINDOW_BUTTON} hover:text-beet-crimson-text hover:bg-beet-crimson-surface",
                                onclick: move |_| on_close.call(()),
                                IconX { size: 14 }
                            }
                        }
                    }

                    SecondLine { snap: snap.clone(), answer, on_action }

                    div {
                        class: "flex items-center justify-between mt-3 h-8 shrink-0",
                        onmousedown: move |evt| evt.stop_propagation(),
                        div { class: "flex items-center gap-2 -ms-2",
                            button {
                                r#type: "button",
                                aria_label: "{t.player_previous_track()}",
                                disabled: idle,
                                aria_disabled: away.then_some("true"),
                                class: SKIP_BUTTON,
                                onclick: move |_| control.call(MiniPlayerAction::Previous),
                                IconSkipBack { size: 14 }
                            }
                            PlayButton {
                                status: snap.status.clone(),
                                notice: snap.notice,
                                song: current.as_ref().map(|t| t.title.clone()).unwrap_or_default(),
                                icon: 14,
                                disabled: idle,
                                away,
                                class: "w-8 h-8 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter,transform]",
                                on_toggle: move |_| control.call(MiniPlayerAction::TogglePlayPause),
                                on_action: move |action| on_action.call(MiniPlayerAction::Recover(action)),
                                onmounted: move |evt: MountedEvent| play.set(Some(evt.data())),
                            }
                            button {
                                r#type: "button",
                                aria_label: "{t.player_next_track()}",
                                disabled: idle,
                                aria_disabled: away.then_some("true"),
                                class: SKIP_BUTTON,
                                onclick: move |_| control.call(MiniPlayerAction::Next),
                                IconSkipForward { size: 14 }
                            }
                        }
                        if let Some(track) = current {
                            DiscoveryDecision {
                                song: DecisionSong::from(&track),
                                size: DecisionSize::Mini,
                                off: snap.off,
                                on_off: not_reached,
                                on_decide: move |decision| send.call(MiniPlayerAction::Decide(Box::new(track.clone()), decision)),
                            }
                        }
                    }
                }
            }

            // The line turns into the seam light while the song loads.
            div {
                class: "relative h-[5px] w-full bg-beet-surface-highest shrink-0",
                onmousedown: move |evt| evt.stop_propagation(),
                if is_busy {
                    div { class: "beet-seam-light absolute inset-0", aria_hidden: "true" }
                } else {
                    div {
                        class: "h-full bg-beet-leaf-solid transition-[width] duration-100 pointer-events-none",
                        style: "width: {pct:.2}%;",
                    }
                    input {
                        r#type: "range",
                        min: "0",
                        max: "{max_dur:.1}",
                        step: "0.5",
                        value: "{clamped_pos:.1}",
                        disabled: idle || snap.duration_secs <= 0.0,
                        aria_label: "{t.player_seek_aria()}",
                        class: "absolute inset-0 w-full h-full opacity-0 cursor-pointer disabled:cursor-default",
                        oninput: move |evt| {
                            if let Ok(next) = evt.value().parse::<f64>() {
                                control.call(MiniPlayerAction::Seek(next));
                            }
                        },
                    }
                }
            }
        }
    }
}

/// The artist or the place where the music is, with what the song is at the right.
#[component]
fn SecondLine(
    snap: MiniPlayerSnapshot,
    /// To a press, for a few seconds.
    answer: Option<String>,
    on_action: EventHandler<MiniPlayerAction>,
) -> Element {
    let t = ui::use_i18n();
    let row = "flex items-center justify-between gap-2 mt-1 h-4 min-w-0 shrink-0";
    if snap.current_track.is_none() && snap.place.is_none() && answer.is_none() {
        return rsx! {
            div { class: row,
                p { class: "text-[11px] leading-4 text-beet-text-tertiary truncate", "{t.player_ready_to_play()}" }
            }
        };
    }
    let track = snap.current_track.unwrap_or_default();
    let warns = snap.place.as_ref().is_some_and(|place| place.mark == PlaceMark::Warning);
    let has_room = answer.is_none();
    let is_preview = track.waits_for_decision() && !warns && has_room;
    let notice = snap.notice.filter(|_| snap.place.is_none() && has_room);
    let line = answer.or_else(|| snap.place.as_ref().map(|place| place.alone.clone().unwrap_or(place.line.clone())));
    let line = line.unwrap_or_else(|| track.artist.clone());
    let preview_hint = ui::i18n::discovery_preview_badge_tooltip(t, snap.preview_can_count);
    let quality = track
        .codec_badge
        .as_deref()
        .filter(|_| snap.place.is_none() && has_room)
        .map(|badge| if track.waits_for_decision() { (short_quality(badge), badge) } else { (badge, badge) });

    rsx! {
        div { class: row,
            if let Some(place) = snap.place {
                button {
                    r#type: "button",
                    title: "{line}",
                    class: "flex items-center gap-1.5 min-w-0 -ms-0.5 pe-0.5 -my-1 py-1 rounded-[6px] text-[11px] leading-4 font-semibold focus-visible:shadow-[0_0_0_2px_var(--beet-leaf-solid)] cursor-pointer",
                    class: if warns { "text-beet-gold [&_.beet-eq-bar]:bg-beet-gold" } else { "text-beet-leaf-text" },
                    onmousedown: move |evt| evt.stop_propagation(),
                    onclick: move |_| on_action.call(MiniPlayerAction::ShowDevices),
                    match place.mark {
                        PlaceMark::Device { platform, playing } => rsx! {
                            DevicePlatformIcon { platform, size: 12 }
                            ConnectEqBars { height: "h-2", still: !playing }
                        },
                        PlaceMark::Warning => rsx! {
                            IconAlertTriangle { size: 12 }
                            ConnectEqBars { height: "h-2", still: true }
                        },
                        PlaceMark::Quiet(platform) => rsx! { DevicePlatformIcon { platform, size: 12 } },
                    }
                    span { class: "truncate", "{line}" }
                }
            } else {
                div { class: "flex-1 min-w-0 -mt-0.5",
                    PlaybackNoticeLine { notice, class: "text-[11px] leading-4",
                        p {
                            class: "text-[11px] leading-4 text-beet-text-secondary truncate",
                            title: "{line}",
                            "{line}"
                        }
                    }
                }
            }
            if notice.is_none() && (is_preview || quality.is_some()) {
                div { class: "flex items-center gap-2 shrink-0",
                    if is_preview {
                        span {
                            role: "img",
                            title: "{preview_hint}",
                            aria_label: "{preview_hint}",
                            class: "inline-flex items-center gap-1 h-4 px-1.5 max-w-[96px] leading-4 rounded-full bg-beet-accent-surface text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                            IconDiscover { size: 10 }
                            span { class: "truncate", "{t.player_preview_badge()}" }
                        }
                    }
                    if let Some((shown, full)) = quality {
                        span {
                            title: (shown != full).then_some(full),
                            class: "inline-flex items-center h-4 px-[5px] leading-4 whitespace-nowrap rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold shrink-0",
                            "{shown}"
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{any::Any, cell::RefCell, rc::Rc};

    use super::*;
    use crate::desktop_state::{MiniOutcome, MiniUndo};
    use dioxus::core::{AttributeValue, ElementId, Mutation};
    use dioxus::html::{PlatformEventData, SerializedHtmlEventConverter, SerializedMouseData};
    use shared::client::PlaybackSnapshot;
    use shared::device_move::{DeviceMove, MoveEnd, MovePhase};
    use ui::{Locale, PlaybackFailure, PlaybackNotice, PlaybackStatus, PlayerTrack, UndoNotice};

    const NOT_REACHED: &str = "Couldn’t reach Kitchen. Nothing was changed.";

    #[derive(Clone, Default)]
    struct Shown {
        snap: MiniPlayerSnapshot,
        sent: Rc<RefCell<Vec<MiniPlayerAction>>>,
        drags: Rc<RefCell<usize>>,
    }

    fn window(shown: &Shown) -> VirtualDom {
        VirtualDom::new_with_props(
            |shown: Shown| {
                let (sent, drags) = (shown.sent.clone(), shown.drags.clone());
                rsx! {
                    ui::LocaleProvider { initial_locale: shown.snap.locale, initial_preference: None,
                        MiniPlayerView {
                            snap: shown.snap,
                            on_action: move |action| sent.borrow_mut().push(action),
                            on_drag: move |_| *drags.borrow_mut() += 1,
                            on_close: |_| {},
                        }
                    }
                }
            },
            shown.clone(),
        )
    }

    fn html(snap: &MiniPlayerSnapshot) -> String {
        let mut dom = window(&Shown { snap: snap.clone(), ..Default::default() });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    async fn settle(dom: &mut VirtualDom) {
        while tokio::time::timeout(std::time::Duration::from_millis(1), dom.wait_for_work()).await.is_ok() {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
    }

    fn click(dom: &mut VirtualDom, name: &str) {
        send(dom, "click", name);
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
    }

    /// Sends `event` to the element whose `aria-label` or `title` is `name`.
    fn press(shown: &Shown, event: &str, name: &str) {
        send(&mut window(shown), event, name);
    }

    fn send(dom: &mut VirtualDom, event: &str, name: &str) {
        dioxus::html::set_event_converter(Box::new(SerializedHtmlEventConverter));
        let target: ElementId = dom
            .rebuild_to_vec()
            .edits
            .into_iter()
            .find_map(|edit| match edit {
                Mutation::SetAttribute { value: AttributeValue::Text(text), id, .. } if text == name => {
                    Some(id)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("no {name}"));
        let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
        dom.runtime().handle_event(event, Event::new(Rc::new(data) as Rc<dyn Any>, true), target);
    }

    fn playing(is_discovery: bool, badge: &str) -> MiniPlayerSnapshot {
        MiniPlayerSnapshot {
            current_track: Some(PlayerTrack {
                id: "s1".into(),
                discovery_track_id: is_discovery.then(|| "d1".into()),
                title: "Quiet Antenna".into(),
                artist: "Vela Norte".into(),
                codec_badge: Some(badge.into()),
                is_discovery,
                ..Default::default()
            }),
            status: PlaybackStatus::Playing,
            position_secs: 61.0,
            duration_secs: 200.0,
            locale: Locale::En,
            ..Default::default()
        }
    }

    fn on_kitchen(snap: MiniPlayerSnapshot) -> MiniPlayerSnapshot {
        let there = ui::Elsewhere {
            id: "k".into(),
            name: "Kitchen".into(),
            platform: shared::client::DevicePlatform::Android,
            playing: snap.status.is_playing(),
            away: snap.not_reached.is_some(),
        };
        placed(snap, Some(&there), None)
    }

    fn placed(
        snap: MiniPlayerSnapshot,
        elsewhere: Option<&ui::Elsewhere>,
        open: Option<&DeviceMove>,
    ) -> MiniPlayerSnapshot {
        let place = ui::Shown {
            this: ui::ThisDevice::Computer,
            own_name: "Studio desk",
            names: &ui::DeviceNames::default(),
            elsewhere,
            open,
            has_music: true,
            playing: snap.status.is_playing(),
        }
        .place(ui::Translator(snap.locale), &[]);
        MiniPlayerSnapshot { place: Some(place), ..snap }
    }

    fn sent_to_kitchen(snap: MiniPlayerSnapshot, phase: MovePhase) -> MiniPlayerSnapshot {
        let kitchen = MoveEnd { device_id: "k".into(), name: "Kitchen".into() };
        let song: PlaybackSnapshot = serde_json::from_value(serde_json::json!({
            "song_id": "s1", "is_playing": true, "position_ms": 61_000, "duration_ms": 200_000,
            "queue_song_ids": ["s1"], "queue_index": 0, "volume": 0.5, "updated_at_unix": 1
        }))
        .unwrap();
        let mut sent = DeviceMove::new("m1".into(), None, Some(kitchen), &song, 0);
        sent.phase = phase;
        placed(MiniPlayerSnapshot { status: PlaybackStatus::Paused, ..snap }, None, Some(&sent))
    }

    fn dropped(mut snap: MiniPlayerSnapshot, title: &str) -> MiniPlayerSnapshot {
        snap.undo = Some(MiniUndo {
            notice: UndoNotice {
                key: "remove:s0".into(),
                message: format!("Dropped “{title}”"),
                name: title.into(),
                deadline_ms: ui::monotonic_ms() + 4_000,
            },
            title: title.into(),
            removal: ui::Removal::Drop,
        });
        snap
    }

    /// The page without the cover, which is the only thing a Drop may change.
    fn beside_the_cover(html: &str) -> &str {
        html.split_once("class=\"flex-1 min-w-0 flex flex-col\"").expect("the right column").1
    }

    #[test]
    fn every_state_has_the_same_rows_in_the_same_places() {
        let failed = MiniPlayerSnapshot {
            notice: Some(PlaybackNotice::Failed(PlaybackFailure::Load)),
            ..playing(true, "FLAC")
        };
        let loading = MiniPlayerSnapshot { status: PlaybackStatus::Loading, ..playing(true, "FLAC") };
        let states = [
            playing(true, "OPUS 160"),
            playing(false, "FLAC · 16/44.1"),
            on_kitchen(playing(false, "FLAC")),
            on_kitchen(playing(true, "FLAC")),
            MiniPlayerSnapshot { off: Some(ui::DecisionOff::Leaving), ..on_kitchen(playing(true, "FLAC")) },
            on_kitchen(MiniPlayerSnapshot {
                off: Some(ui::DecisionOff::Away),
                not_reached: Some(NOT_REACHED.into()),
                ..playing(true, "FLAC")
            }),
            sent_to_kitchen(playing(true, "FLAC"), MovePhase::Moving),
            sent_to_kitchen(playing(true, "FLAC"), MovePhase::Unanswered),
            failed,
            loading,
            MiniPlayerSnapshot::default(),
        ];
        for snap in states {
            for &locale in Locale::selectable() {
                let html = html(&MiniPlayerSnapshot { locale, ..snap.clone() });
                for place in [
                    "class=\"[--spacing:4px] relative w-[360px] h-[110px] ",
                    "class=\"flex gap-3 px-[11px] pt-[11px] pb-3 flex-1 min-h-0\"",
                    "class=\"relative w-20 h-20 shrink-0\"",
                    "class=\"flex items-start gap-1 h-4 shrink-0\"",
                    "class=\"flex items-center justify-between gap-2 mt-1 h-4 min-w-0 shrink-0\"",
                    "class=\"flex items-center justify-between mt-3 h-8 shrink-0\"",
                    "class=\"flex items-center gap-2 -ms-2\"",
                    "class=\"relative h-[5px] w-full ",
                ] {
                    assert_eq!(html.matches(place).count(), 1, "{place} in {html}");
                }
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_drop_turns_the_cover_into_undo_and_changes_nothing_else() {
        let names = [
            (Locale::En, "Undo: dropped “\u{2068}Paper Lanterns\u{2069}”", "Undo"),
            (Locale::De, "Rückgängig: „\u{2068}Paper Lanterns\u{2069}“ verworfen", "Rückgängig"),
            (Locale::Fr, "Annuler : « \u{2068}Paper Lanterns\u{2069} » ignoré", "Annuler"),
            (Locale::Es, "Deshacer: se descartó «\u{2068}Paper Lanterns\u{2069}»", "Deshacer"),
            (Locale::Ru, "Отменить: трек «\u{2068}Paper Lanterns\u{2069}» убран", "Отменить"),
        ];
        for (locale, name, word) in names {
            for next in [
                playing(true, "OPUS 160"),
                playing(false, "FLAC · 16/44.1"),
                on_kitchen(playing(false, "FLAC")),
                MiniPlayerSnapshot::default(),
            ] {
                let next = MiniPlayerSnapshot { locale, ..next };
                let (plain, undo) = (html(&next), html(&dropped(next, "Paper Lanterns")));
                assert_eq!(beside_the_cover(&plain), beside_the_cover(&undo));
                assert!(!plain.contains("beet-countdown-edge") && !plain.contains("blur-["));
                assert!(undo.contains(&format!("aria-label=\"{name}\"")), "{undo}");
                assert!(undo.contains(&format!("title=\"{name}\"")));
                assert!(undo.contains(&format!("whitespace-nowrap\">{word}</span></button>")), "{undo}");
                assert!(undo.contains("animation-delay:-1000ms;"), "{undo}");
                let first = undo.find("<button").unwrap();
                assert!(undo[first..].starts_with("<button type=\"button\" title=\"") && undo[first..].contains(name));
            }
        }
    }

    #[test]
    fn undo_names_its_own_drop_and_is_never_a_drag() {
        let shown = Shown { snap: dropped(playing(true, "FLAC"), "Paper Lanterns"), ..Default::default() };
        let name = "Undo: dropped “\u{2068}Paper Lanterns\u{2069}”";
        press(&shown, "mousedown", name);
        press(&shown, "click", name);
        assert_eq!(*shown.sent.borrow(), [MiniPlayerAction::Undo("remove:s0".into())]);
        assert_eq!(*shown.drags.borrow(), 0);
    }

    #[test]
    fn a_discovery_song_has_three_circles_and_room_for_its_artist() {
        let snap = playing(true, "FLAC · 16/44.1");
        let page = html(&snap);
        assert!(page.contains("title=\"FLAC · 16/44.1\"") && page.contains(">FLAC</span>"), "{page}");
        assert!(page.contains("title=\"Vela Norte\"") && page.contains(">Preview</span>"));

        let shown = Shown { snap, ..Default::default() };
        let track = shown.snap.current_track.clone().unwrap();
        for name in ["Drop", "Favorite &\u{a0}keep", "Keep"] {
            press(&shown, "click", name);
        }
        let expected = [SongDecision::Drop, SongDecision::FavoriteAndKeep, SongDecision::Keep]
            .map(|decision| MiniPlayerAction::Decide(Box::new(track.clone()), decision));
        assert_eq!(*shown.sent.borrow(), expected);

        let leaving = Shown {
            snap: MiniPlayerSnapshot { off: Some(ui::DecisionOff::Leaving), ..shown.snap },
            ..Default::default()
        };
        press(&leaving, "click", "Drop");
        assert!(leaving.sent.borrow().is_empty(), "dropped already, the other device plays on");

        let own = html(&playing(false, "FLAC · 16/44.1"));
        assert!(own.contains(">FLAC · 16/44.1</span>") && !own.contains("Preview"), "{own}");
        // Icon 16 in a button of 28 that reaches 6 px past the right line.
        assert!(own.contains("size-[28px] -me-[6px]") && !page.contains("-me-[6px]"), "{own}");
    }

    #[test]
    fn a_seasonal_song_says_here_what_its_heart_does_and_what_became_of_it() {
        let name = "Add to favorites and library";
        let mut snap = playing(true, "FLAC");
        snap.current_track.as_mut().unwrap().is_seasonal = true;
        let page = html(&snap);
        assert!(page.contains(&format!("title=\"{name}\" aria-label=\"{name}\"")), "{page}");

        let outcome = |words: &str, failed| {
            let song_ids = vec!["s1".to_string()];
            Some(std::sync::Arc::new(MiniOutcome { song_ids, words: words.into(), failed }))
        };
        let next = |snap: &MiniPlayerSnapshot| {
            let mut snap = snap.clone();
            snap.current_track.as_mut().unwrap().id = "s2".into();
            snap
        };
        let pressed = |snap: &MiniPlayerSnapshot, then: &MiniPlayerSnapshot| {
            let shown = Rc::new(RefCell::new(snap.clone()));
            let mut dom = VirtualDom::new_with_props(
                |shown: Rc<RefCell<MiniPlayerSnapshot>>| {
                    let snap = shown.borrow().clone();
                    rsx! {
                        ui::LocaleProvider { initial_locale: Locale::En, initial_preference: None,
                            MiniPlayerView { snap, on_action: |_| {}, on_drag: |_| {}, on_close: |_| {} }
                        }
                    }
                },
                shown.clone(),
            );
            click(&mut dom, name);
            *shown.borrow_mut() = then.clone();
            dom.mark_dirty(ScopeId::APP);
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            dioxus_ssr::render(&dom)
        };
        for (words, failed) in [("Added to favorites and your library", false), ("Couldn’t add it.", true)] {
            for before in [snap.clone(), on_kitchen(snap.clone())] {
                let after = MiniPlayerSnapshot { outcome: outcome(words, failed), ..before.clone() };
                assert!(!html(&after).contains(words), "pressed in the other window");
                let said = pressed(&before, &after);
                assert!(said.contains(&format!("aria-live=\"polite\">{words}</div>")), "{said}");
                assert!(said.contains(&format!("title=\"{words}\"")), "{said}");
                // The same rows, and the same buttons below them.
                let below = |html: &str| html.split_once("mt-3 h-8 shrink-0").unwrap().1.to_string();
                let quiet = pressed(&before, &before);
                assert_eq!(below(&said), below(&quiet));
                assert_eq!(said.matches("mt-1 h-4 min-w-0 shrink-0").count(), 1);
                assert_eq!(pressed(&before, &next(&after)).contains(words), failed, "another song plays");
            }
        }
    }

    #[test]
    fn another_device_stands_in_for_the_artist_and_opens_devices() {
        let snap = on_kitchen(playing(false, "FLAC"));
        let page = html(&snap);
        let still = "ms;animation-play-state:paused;";
        assert!(page.contains(">Playing on Kitchen</span>") && page.contains("beet-eq-bar"));
        assert!(!page.contains(still));
        assert!(!page.contains("Vela Norte") && !page.contains(">FLAC<"), "{page}");

        let shown = Shown { snap, ..Default::default() };
        press(&shown, "mousedown", "Playing on Kitchen");
        press(&shown, "click", "Playing on Kitchen");
        assert_eq!(*shown.sent.borrow(), [MiniPlayerAction::ShowDevices]);
        assert_eq!(*shown.drags.borrow(), 0);

        let still = "ms;animation-play-state:paused;";
        assert!(!page.contains(still));
        let away = Shown {
            snap: on_kitchen(MiniPlayerSnapshot {
                off: Some(ui::DecisionOff::Away),
                not_reached: Some(NOT_REACHED.into()),
                ..shown.snap.clone()
            }),
            ..Default::default()
        };
        let page = html(&away.snap);
        assert!(page.contains(">Reconnecting to Kitchen…</span>"), "{page}");
        assert_eq!(page.matches(still).count(), 3, "nothing moves while it is away: {page}");
        press(&away, "click", "Reconnecting to Kitchen…");
        assert_eq!(*away.sent.borrow(), [MiniPlayerAction::ShowDevices]);
        let next = page.split("<button").find(|button| button.contains("Next track")).unwrap();
        assert!(next.contains("aria-disabled=\"true\"") && !next.contains(" disabled="), "{next}");
        press(&away, "click", "Next track");
        assert_eq!(*away.sent.borrow(), [MiniPlayerAction::ShowDevices], "this window says why");

        for status in [PlaybackStatus::Paused, PlaybackStatus::Loading] {
            let paused = html(&on_kitchen(MiniPlayerSnapshot { status, ..shown.snap.clone() }));
            assert!(paused.contains(">Paused on Kitchen</span>"), "{paused}");
            assert_eq!(paused.matches(still).count(), 3, "the words stay where they are: {paused}");
        }
    }

    #[test]
    fn a_move_says_where_the_music_goes_and_who_did_not_answer() {
        for (phase, words) in [
            (MovePhase::Moving, "Moving to Kitchen…"),
            (MovePhase::Unanswered, "Kitchen did not answer. Paused here."),
        ] {
            let shown = Shown {
                snap: sent_to_kitchen(playing(false, "FLAC"), phase),
                ..Default::default()
            };
            let page = html(&shown.snap);
            assert!(page.contains(&format!(">{words}</span>")), "{page}");
            assert!(!page.contains("Playing on Kitchen"), "nobody has said so: {page}");
            assert_eq!(page.matches("beet-eq-bar\"").count(), 3, "the words stay where they are: {page}");
            press(&shown, "click", words);
            assert_eq!(*shown.sent.borrow(), [MiniPlayerAction::ShowDevices]);
        }
    }

    #[test]
    fn without_a_song_the_window_still_names_the_device_and_opens_devices() {
        let snap = on_kitchen(MiniPlayerSnapshot { current_track: None, ..playing(false, "FLAC") });
        let shown = Shown { snap, ..Default::default() };
        let page = html(&shown.snap);
        assert!(page.contains(">Playing on Kitchen</span>") && !page.contains("Ready to play"), "{page}");
        press(&shown, "click", "Playing on Kitchen");
        assert_eq!(*shown.sent.borrow(), [MiniPlayerAction::ShowDevices]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_press_that_cannot_reach_the_device_is_answered_in_this_window() {
        let away = MiniPlayerSnapshot {
            off: Some(ui::DecisionOff::Away),
            not_reached: Some(NOT_REACHED.into()),
            ..playing(true, "FLAC")
        };
        for button in ["Previous track", "Next track", "Pause", "Drop"] {
            let shown = Shown { snap: on_kitchen(away.clone()), ..Default::default() };
            let mut dom = window(&shown);
            click(&mut dom, button);
            let page = dioxus_ssr::render(&dom);
            assert!(page.contains(&format!(">{NOT_REACHED}</span>")), "{button}: {page}");
            assert!(shown.sent.borrow().is_empty(), "{button}: the big window has nothing to say");
            tokio::time::sleep(std::time::Duration::from_millis(ANSWER_MS as u64 + 50)).await;
            settle(&mut dom).await;
            let page = dioxus_ssr::render(&dom);
            assert!(page.contains(">Reconnecting to Kitchen…</span>") && !page.contains(NOT_REACHED), "{page}");
        }
    }

    /// The page can be on the screen some tenths of a second after it was built.
    #[tokio::test(start_paused = true)]
    async fn the_line_of_undo_counts_from_the_moment_it_is_in_the_page() {
        dioxus::html::set_event_converter(Box::new(SerializedHtmlEventConverter));
        // The clock begins at its first use, which can lie after the one that is held still here.
        ui::monotonic_ms();
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        let snap = dropped(playing(true, "FLAC"), "Paper Lanterns");
        let mut dom = window(&Shown { snap, ..Default::default() });
        let mounted: Vec<ElementId> = dom
            .rebuild_to_vec()
            .edits
            .into_iter()
            .filter_map(|edit| match edit {
                Mutation::NewEventListener { name, id } if name == "mounted" => Some(id),
                _ => None,
            })
            .collect();
        tokio::time::advance(std::time::Duration::from_millis(300)).await;
        for target in mounted {
            let data = PlatformEventData::new(Box::new(()));
            let event = Event::new(Rc::new(data) as Rc<dyn Any>, false);
            dom.runtime().handle_event("mounted", event, target);
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let page = dioxus_ssr::render(&dom);
        assert!(page.contains("animation-delay:-1300ms;"), "{page}");
    }

    /// The line of the word is what `truncate` cuts, and a cedilla hangs out of one of 11 px.
    #[test]
    fn the_words_in_the_badges_have_a_line_of_16_px() {
        let page = html(&MiniPlayerSnapshot { locale: Locale::Fr, ..playing(true, "FLAC · 16/44.1") });
        assert!(page.contains("truncate\">Aperçu</span>") && page.contains(">FLAC</span>"), "{page}");
        assert_eq!(page.matches(" h-4 px-").count(), 2);
        assert_eq!(page.matches(" leading-4 rounded-full ").count(), 1);
        assert_eq!(page.matches(" leading-4 whitespace-nowrap ").count(), 1);
        assert!(!page.contains("leading-none"), "{page}");
    }
}
