//! Devices: where the music is, and a tap away every other place to listen.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::client::{ConnectDevice, DevicePlatform, PlaybackSnapshot};
use shared::device_move::{in_order_of_arrival, title_there, DeviceMove, MusicThere};
use soulbeet_i18n::{use_i18n, Translator};

use super::device_words::{
    looks_for, moves_to, plays_on, short_name, DeviceNames, Elsewhere, MusicPlace, PlaceMark, Shown, ThisDevice,
};
use super::menu::{StudioMenuButton, StudioMenuItem};
use super::player_bar::{ConnectEqBars, ConnectHubStatus, DevicePlatformIcon};
use super::CoverImage;
use crate::components::simple::{
    use_press_place, Button, ButtonShape, ButtonSize, ButtonVariant, FieldLook, TextInput,
};
use crate::{
    gives_way, use_player, DeviceAct, DeviceMoves, IconAlertTriangle, IconCheck, IconChevronDown,
    IconChevronUp, IconCloudOff, IconLoader, IconPencil, IconPlay, IconSlidersHorizontal, IconSmartphone, IconX,
    MoveQuestion, Notices,
};

const DIALOG: &str = "soulbeet-devices";

/// Everything in the card and in the rows starts and ends here: 14 px inside the outer line on a
/// phone, 16 where Devices lies over the page.
const INSIDE: &str = "px-[14px] sm:px-[16px]";
const TILE: &str = "size-[44px] shrink-0 rounded-[12px] inline-flex items-center justify-center";
const NAME: &str = "text-[15px] leading-[20px] font-semibold";
const SMALL: &str = "text-[13px] leading-[18px] text-beet-text-secondary";
/// 44 px beside the words of a row, over the button that fills it.
const TRAILING: &str = "absolute top-[10px] size-[44px] inline-flex items-center justify-center";

/// A device in the list. A row keeps its place until Devices closes.
#[derive(Clone, PartialEq)]
struct Row {
    id: String,
    /// With a number if another device has the same name.
    name: String,
    own: bool,
    platform: DevicePlatform,
    /// `None` when the device is no longer there.
    held: Option<Held>,
}

#[derive(Clone, PartialEq)]
struct Held {
    snapshot: Option<PlaybackSnapshot>,
    music: MusicThere,
}

impl Row {
    /// Its own music, which only the listener may replace.
    fn own_music(&self) -> Option<&PlaybackSnapshot> {
        let held = self.held.as_ref()?;
        held.snapshot.as_ref().filter(|_| matches!(held.music, MusicThere::Own { .. }))
    }

    fn state(&self, t: Translator, this: ThisDevice, own_name: &str) -> String {
        if self.own {
            return own_name.to_string();
        }
        let Some(held) = &self.held else {
            return t.player_devices_gone().to_string();
        };
        let title = held.snapshot.as_ref().and_then(title_there);
        let state = match held.music {
            MusicThere::Nothing => t.player_devices_nothing().to_string(),
            MusicThere::Same { playing } | MusicThere::Own { playing, .. } => {
                let state = if playing { t.player_connect_playing() } else { t.player_connect_paused() };
                title.map_or_else(|| state.to_string(), |title| format!("{state} · {title}"))
            }
        };
        if this == ThisDevice::Browser && self.platform == DevicePlatform::Web {
            return format!("{} · {state}", t.player_devices_another_browser());
        }
        state
    }
}

/// The rows since Devices opened. This device lies in it as well, and what plays the music is in the
/// card instead: when the music goes to a device, the way back takes the place of its row.
#[derive(Default)]
struct Places {
    order: Vec<ConnectDevice>,
    in_card: String,
}

impl Places {
    fn update(&mut self, known: &[String], online: &[ConnectDevice], here: &ConnectDevice, in_card: &str) {
        let first = self.order.is_empty();
        if first {
            self.order.push(here.clone());
        }
        for device in in_order_of_arrival(known, online) {
            match self.order.iter_mut().find(|seen| seen.device_id == device.device_id) {
                Some(seen) => *seen = device.clone(),
                None => self.order.push(device.clone()),
            }
        }
        if self.in_card != in_card {
            if !first {
                let at = |id: &str| self.order.iter().position(|seen| seen.device_id == id);
                if let (Some(before), Some(now)) = (at(&self.in_card), at(in_card)) {
                    self.order.swap(before, now);
                }
            }
            self.in_card = in_card.to_string();
        }
    }

    fn rows(
        &self,
        names: &DeviceNames,
        online: &[ConnectDevice],
        here: &str,
        moving_song: Option<&str>,
    ) -> Vec<Row> {
        (self.order.iter())
            .filter(|device| device.device_id != self.in_card)
            .map(|device| {
                let own = device.device_id == here;
                let there = own || online.iter().any(|seen| seen.device_id == device.device_id);
                Row {
                    id: device.device_id.clone(),
                    name: names.of(&device.device_id, &device.name),
                    own,
                    platform: device.platform,
                    held: there.then(|| Held {
                        snapshot: device.snapshot.clone(),
                        music: MusicThere::of(device, moving_song),
                    }),
                }
            })
            .collect()
    }
}

/// What stands in the place of the rows when no other device is there.
#[derive(Clone, Copy, PartialEq)]
enum NoDevices {
    Looking,
    Offline,
    Unreachable,
    None,
}

#[component]
pub fn DevicesSheet(
    this: ThisDevice,
    #[props(default)] devices: Vec<ConnectDevice>,
    status: ConnectHubStatus,
    local_device_id: String,
    /// The name of this device, also when nothing can be reached.
    own_name: String,
    #[props(default)] elsewhere: Option<Elsewhere>,
    moves: DeviceMoves,
    on_act: EventHandler<DeviceAct>,
    #[props(default)] on_rename: Option<EventHandler<String>>,
    #[props(default)] on_open_status: Option<EventHandler<()>>,
    #[props(default)] on_go_online: Option<EventHandler<()>>,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let state = use_player().snapshot();
    let notices = try_use_context::<Notices>();
    let mut renaming = use_signal(|| false);
    let mut places = use_hook(|| CopyValue::new(Places::default()));
    let mut card = use_signal(|| None::<Rc<MountedData>>);

    let shown = use_hook(|| Rc::new(std::cell::Cell::new(false)));
    let open = {
        let shown = shown.clone();
        move |_| {
            shown.set(true);
            if let Some(notices) = notices {
                notices.open_dialog(DIALOG.to_string());
            }
            let script = include_str!("devices.js");
            document::eval(&format!("const id = \"{DIALOG}\";\n{script}"));
        }
    };
    use_drop(move || {
        moves.ask_which(None);
        if shown.get() {
            if let Some(notices) = notices {
                notices.close_dialog(DIALOG);
            }
            document::eval(&format!(
                r#"const dialog = document.getElementById("{DIALOG}");
                if (dialog?.open) dialog.close();
                const {{ back, held }} = window["{DIALOG}"] ?? {{}};
                delete window["{DIALOG}"];
                held?.abort();
                back?.focus({{ preventScroll: true }});"#
            ));
        }
    });

    let known = moves.known();
    let song = state.current_track.clone();
    let moving_song = (song.as_ref().map(|track| track.id.clone()))
        .or_else(|| state.queue.get(state.queue_index?).map(|track| track.id.clone()));
    let has_music = moving_song.is_some();
    let move_open = moves.open();
    let own_entry = devices.iter().find(|device| device.device_id == local_device_id);
    let here = ConnectDevice {
        device_id: local_device_id.clone(),
        name: own_name.clone(),
        platform: this.platform(),
        is_active: false,
        last_seen_unix: 0,
        snapshot: own_entry.and_then(|device| device.snapshot.clone()),
    };
    let in_card = elsewhere.as_ref().map_or(&local_device_id, |there| &there.id);
    places.write().update(&known, &devices, &here, in_card);
    let names = DeviceNames::new(&known, &places.peek().order, &local_device_id);
    let place = Shown {
        this,
        own_name: &own_name,
        names: &names,
        elsewhere: elsewhere.as_ref(),
        open: move_open.as_ref(),
        has_music,
        playing: state.status.is_active(),
    }
    .place(t, &devices);

    let rows = places.peek().rows(&names, &devices, &local_device_id, moving_song.as_deref());
    let others = devices.iter().any(|device| device.device_id != local_device_id);
    let no_devices = (!others).then_some(match status {
        _ if state.offline_only => NoDevices::Offline,
        _ if !devices.is_empty() => NoDevices::None,
        ConnectHubStatus::Connected => NoDevices::None,
        ConnectHubStatus::Connecting => NoDevices::Looking,
        ConnectHubStatus::Unavailable => NoDevices::Unreachable,
    });
    let question = moves.question();
    let words = QuestionWords {
        this,
        song: song.as_ref().map(|track| track.title.clone()),
        cover: song.as_ref().and_then(|track| track.cover_art_url.clone()),
        elsewhere: elsewhere.clone(),
    };
    // The room of the list is decided once, so that title and card stay where they are.
    let at_first = use_hook(|| (rows.clone(), no_devices, words.clone()));
    let waits = move_open.clone().filter(|open| !open.is_moving());
    let unanswered = waits.is_some();
    let goes_to = (move_open.as_ref())
        .filter(|open| open.is_moving())
        .map(|open| open.to.as_ref().map_or(&local_device_id, |end| &end.device_id).clone());
    let label = if has_music { t.player_devices_move_to() } else { t.player_devices_control_another() };
    let music_stays = elsewhere.is_none() && state.status.is_active();

    let rename = use_callback(move |name: Option<String>| {
        renaming.set(false);
        if let (Some(name), Some(on_rename)) = (name, on_rename) {
            on_rename.call(name);
        }
    });
    let act = use_callback(move |act: DeviceAct| {
        // The button that was pressed goes away with its row or its question.
        if matches!(act, DeviceAct::Again | DeviceAct::Stay) {
            if let Some(card) = card.peek().clone() {
                spawn(async move {
                    let _ = card.set_focus(true).await;
                });
            }
        }
        on_act.call(act);
    });

    rsx! {
        dialog {
            id: DIALOG,
            class: "m-0 h-full w-full max-h-none max-w-none overflow-hidden bg-transparent text-beet-text-primary backdrop:bg-beet-scrim sm:backdrop:bg-transparent",
            aria_modal: "true",
            aria_labelledby: "{DIALOG}-title",
            onmounted: open,
            // Escape
            oncancel: move |event| {
                event.prevent_default();
                if renaming() {
                    renaming.set(false);
                } else {
                    on_close.call(());
                }
            },
            if let Some(notices) = notices {
                crate::FloatingNotice { notices, dialog: DIALOG.to_string() }
            }
            div { class: "h-full w-full", onclick: move |_| on_close.call(()),
                div {
                    "data-devices": "",
                    class: "absolute inset-x-0 bottom-0 flex max-h-[85dvh] flex-col overflow-hidden rounded-t-[16px] border-t border-beet-border-default bg-beet-surface-high px-[14px] pb-[calc(20px+env(safe-area-inset-bottom,0px))] shadow-2xl sm:left-auto sm:right-[calc(var(--player-end,0px)+20px)] sm:bottom-[calc(var(--player-height,84px)+8px)] sm:max-h-[min(85dvh,calc(100dvh-var(--player-height,84px)-16px))] sm:w-[380px] sm:rounded-[12px] sm:border sm:px-[15px] sm:pt-[7px] sm:pb-[15px]",
                    onclick: move |event| event.stop_propagation(),
                    div { class: "sm:hidden shrink-0 mx-auto mt-[8px] h-[4px] w-[40px] rounded-full bg-beet-border-strong", aria_hidden: "true" }
                    div { class: "flex h-[44px] shrink-0 items-center justify-between gap-[8px]",
                        h2 { id: "{DIALOG}-title", class: "min-w-0 truncate font-display text-[20px] leading-[28px] font-bold", "{t.player_devices_title()}" }
                        button {
                            r#type: "button",
                            "data-devices-close": "",
                            aria_label: t.modal_close(),
                            class: "group/close -mr-[17px] size-[44px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:shadow-none transition-colors cursor-pointer",
                            onclick: move |_| on_close.call(()),
                            span { class: "size-[32px] inline-flex items-center justify-center rounded-full group-hover/close:bg-beet-surface-highest group-focus-visible/close:shadow-[var(--beet-focus-ring)] transition-colors",
                                IconX { size: 20 }
                            }
                        }
                    }
                    p { class: "sr-only", role: "status", aria_live: "polite", "{place.line}" }
                    div { class: "mt-[8px] flex min-h-0 flex-col overflow-y-auto studio-scrollbar",
                        div {
                            class: "relative shrink-0 overflow-hidden rounded-[12px] border border-beet-border-subtle bg-beet-surface outline-none",
                            tabindex: "-1",
                            onmounted: move |event| card.set(Some(event.data())),
                            if place.moving {
                                div { class: "absolute inset-x-0 top-0 beet-seam-light", aria_hidden: "true" }
                            }
                            if let Some(track) = song.as_ref() {
                                div { class: "flex items-center gap-[12px] py-[14px] sm:py-[16px] {INSIDE}",
                                    CoverImage {
                                        src: track.cover_art_url.clone(),
                                        alt: "",
                                        img_class: "size-[60px] shrink-0 rounded-[8px] object-cover",
                                        fallback_class: "size-[60px] shrink-0 rounded-[8px]",
                                    }
                                    div { class: "min-w-0 flex-1",
                                        p { class: "truncate text-[17px] leading-[24px] font-semibold", title: "{track.title}", "{track.title}" }
                                        p { class: "truncate {SMALL}", "{track.artist}" }
                                    }
                                }
                                div { class: "mx-[14px] sm:mx-[16px] h-px bg-beet-border-subtle" }
                            }
                            PlaceRow {
                                place: place.clone(),
                                can_say: every_place(t, this, &own_name, on_rename.is_some(), &at_first.0),
                                own_name: own_name.clone(),
                                renaming: renaming() && elsewhere.is_none(),
                                // Its own name stands there only while the music is here.
                                can_rename: on_rename.is_some() && place.alone.is_none(),
                                on_rename_open: move |()| renaming.set(true),
                                on_rename: rename,
                            }
                        }
                        div { class: "relative h-[52px] shrink-0",
                            h3 {
                                id: "{DIALOG}-list",
                                class: if unanswered { "sr-only" } else { "absolute inset-x-[15px] sm:inset-x-[17px] bottom-[8px] truncate text-[14px] leading-[20px] font-semibold text-beet-text-secondary" },
                                "{label}"
                            }
                            if let Some(waits) = waits {
                                WaitsForListener {
                                    can_try: waits.to.as_ref().is_none_or(|to| {
                                        devices.iter().any(|device| device.device_id == to.device_id)
                                    }),
                                    waits,
                                    on_act: act,
                                }
                            }
                        }
                        div { class: "relative min-h-[128px] overflow-hidden",
                            // Only gives the list its height.
                            div { class: "invisible min-h-[128px]", aria_hidden: "true",
                                for index in 0..at_first.0.len() {
                                    div { key: "{index}", class: "h-[64px]" }
                                }
                                if let Some(none) = at_first.1 {
                                    NoDevicesRow { none, music_stays, on_open_status, on_go_online }
                                }
                                div { class: "grid",
                                    for (row, held) in at_first.0.iter().filter_map(|row| Some((row, row.own_music()?))) {
                                        div { key: "{row.id}", class: "col-start-1 row-start-1",
                                            WhichMusic {
                                                id: row.id.clone(),
                                                name: row.name.clone(),
                                                own: row.own,
                                                held: held.clone(),
                                                words: at_first.2.clone(),
                                                on_act: |_| {},
                                            }
                                        }
                                    }
                                }
                            }
                            div { class: "absolute inset-0 overflow-y-auto studio-scrollbar",
                                ul { role: "list", aria_labelledby: "{DIALOG}-list",
                                    // A row keeps its element when the way back takes its place, and with it the focus.
                                    for (index, row) in rows.iter().enumerate() {
                                        DeviceRow {
                                            key: "{index}",
                                            first: index == 0,
                                            row: row.clone(),
                                            this,
                                            own_name: own_name.clone(),
                                            has_music,
                                            moves,
                                            question: question.clone().filter(|open| open.device_id == row.id),
                                            words: words.clone(),
                                            arrives: goes_to.as_deref() == Some(row.id.as_str()),
                                            disabled: goes_to.is_some(),
                                            renaming: renaming() && row.own,
                                            on_rename_open: on_rename.map(|_| EventHandler::new(move |()| renaming.set(true))),
                                            on_rename: rename,
                                            on_act: act,
                                        }
                                    }
                                }
                                if let Some(none) = no_devices {
                                    NoDevicesRow { none, music_stays, on_open_status, on_go_online }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, PartialEq)]
struct Said {
    line: String,
    detail: String,
    /// The pencil stands beside it.
    narrow: bool,
}

/// Everything the card can say about the devices that were there when it opened.
fn every_place(
    t: Translator,
    this: ThisDevice,
    own_name: &str,
    can_rename: bool,
    rows: &[Row],
) -> Vec<Said> {
    let here = [true, false].map(|playing| Said {
        line: this.plays(t, playing).to_string(),
        detail: own_name.to_string(),
        narrow: can_rename,
    });
    let names: Vec<String> = rows.iter().filter(|row| !row.own).map(|row| short_name(&row.name)).collect();
    let longest = names.iter().max_by_key(|name| name.chars().count()).cloned().unwrap_or_default();
    let there = names.iter().flat_map(|name| {
        let controls = t.player_devices_control_from_here().to_string();
        let no_answer = t.player_devices_no_answer(name);
        [
            (plays_on(t, name, true), controls.clone()),
            (plays_on(t, name, false), controls),
            (looks_for(t, name), t.player_devices_tries_again().to_string()),
            (moves_to(t, name), t.player_devices_paused_moment().to_string()),
            (moves_to(t, name), t.player_devices_stays_paused().to_string()),
            (moves_to(t, name), t.player_devices_paused_moment_on(&longest)),
            (t.player_devices_moving_here().to_string(), t.player_devices_paused_moment_on(name)),
            (no_answer.clone(), this.paused_at(t, "00:00")),
            (no_answer.clone(), t.player_devices_paused_on_at(&longest, "00:00")),
            (no_answer.clone(), plays_on(t, name, true)),
            (no_answer, plays_on(t, name, false)),
        ]
        .map(|(line, detail)| Said { line, detail, narrow: false })
    });
    here.into_iter().chain(there).collect()
}

#[component]
fn PlaceRow(
    place: MusicPlace,
    can_say: Vec<Said>,
    own_name: String,
    renaming: bool,
    can_rename: bool,
    on_rename_open: EventHandler<()>,
    on_rename: Callback<Option<String>>,
) -> Element {
    let t = use_i18n();
    let (tile, line) = match place.mark {
        PlaceMark::Device { .. } => ("bg-beet-leaf-surface text-beet-leaf-text", "text-beet-leaf-text"),
        PlaceMark::Warning => ("bg-beet-gold-surface text-beet-gold", "text-beet-gold [&_.beet-eq-bar]:bg-beet-gold"),
        PlaceMark::Quiet(_) => ("bg-beet-surface-highest text-beet-text-secondary", "text-beet-text-primary"),
    };
    let quiet = matches!(place.mark, PlaceMark::Quiet(_));
    let playing = matches!(place.mark, PlaceMark::Device { playing: true, .. });
    let can_say: Vec<Said> = can_say.into_iter().filter(|say| (&say.line, &say.detail) != (&place.line, &place.detail)).collect();
    rsx! {
        div { class: "relative flex min-h-[64px] items-center gap-[12px] py-[8px] {INSIDE}",
            span { class: "{TILE} {tile}",
                match place.mark {
                    PlaceMark::Device { platform, .. } | PlaceMark::Quiet(platform) => rsx! {
                        DevicePlatformIcon { platform, size: 20 }
                    },
                    PlaceMark::Warning => rsx! { IconAlertTriangle { size: 20 } },
                }
            }
            if renaming {
                RenameField { name: own_name, on_done: on_rename }
            } else {
                div { class: "grid min-w-0 flex-1 items-center",
                    PlaceWords { line: place.line, detail: place.detail, tone: line, bars: !quiet, playing, narrow: can_rename }
                    for (index, say) in can_say.into_iter().enumerate() {
                        PlaceWords { key: "{index}", hidden: true, line: say.line, detail: say.detail, bars: true, narrow: say.narrow }
                    }
                }
            }
            if can_rename && !renaming {
                RenameButton { on_open: on_rename_open, label: t.player_connect_rename_aria() }
            }
        }
    }
}

#[component]
fn PlaceWords(
    line: String,
    detail: String,
    #[props(default)] tone: &'static str,
    #[props(default)] bars: bool,
    #[props(default)] playing: bool,
    #[props(default)] hidden: bool,
    /// The pencil needs its place.
    narrow: bool,
) -> Element {
    rsx! {
        div {
            class: "col-start-1 row-start-1 min-w-0",
            class: if hidden { "invisible" },
            class: if narrow { "pr-[36px]" },
            aria_hidden: hidden.then_some("true"),
            p { class: "flex text-[14px] leading-[20px] font-semibold {tone}",
                if bars {
                    span { class: "mr-[8px] inline-flex h-[20px] w-[12px] shrink-0 items-center",
                        if !hidden {
                            ConnectEqBars { still: !playing }
                        }
                    }
                }
                span { class: "min-w-0 line-clamp-2 [overflow-wrap:anywhere]", "{line}" }
            }
            p { class: "line-clamp-2 [overflow-wrap:anywhere] {SMALL}", "{detail}" }
        }
    }
}

#[component]
fn RenameButton(label: String, on_open: EventHandler<()>) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            title: "{label}",
            class: "absolute right-0 sm:right-[2px] top-1/2 -mt-[22px] size-[44px] inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:ring-inset transition-colors cursor-pointer",
            onclick: move |_| on_open.call(()),
            IconPencil { size: 18 }
        }
    }
}

/// Takes the place of the words. `None` leaves the name as it is.
#[component]
fn RenameField(name: String, on_done: Callback<Option<String>>) -> Element {
    let t = use_i18n();
    let mut draft = use_signal(|| name);
    let empty = draft.read().trim().is_empty();
    let save = use_callback(move |()| {
        let name = draft.peek().trim().to_string();
        if !name.is_empty() {
            on_done.call(Some(name));
        }
    });
    rsx! {
        div { class: "flex min-w-0 flex-1 items-center -mr-[14px]",
            div { class: "min-w-0 flex-1",
                TextInput {
                    look: FieldLook::Tall,
                    aria_label: t.player_connect_rename_aria(),
                    placeholder: t.player_devices_name_empty(),
                    invalid: empty,
                    value: "{draft}",
                    oninput: move |name: String| draft.set(name.chars().take(128).collect()),
                    on_enter: move |()| save.call(()),
                    enterkeyhint: "done",
                    onmounted: move |event: MountedEvent| {
                        spawn(async move {
                            let _ = event.set_focus(true).await;
                        });
                    },
                }
            }
            button {
                r#type: "button",
                aria_label: t.player_connect_save_name_aria(),
                title: t.settings_save(),
                disabled: empty,
                class: "size-[44px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-leaf-text focus-visible:ring-inset disabled:opacity-50 cursor-pointer",
                onclick: move |_| save.call(()),
                IconCheck { size: 18 }
            }
            button {
                r#type: "button",
                aria_label: t.player_connect_cancel_rename_aria(),
                title: t.settings_cancel(),
                class: "-ml-[8px] size-[44px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:ring-inset cursor-pointer",
                onclick: move |_| on_done.call(None),
                IconX { size: 18 }
            }
        }
    }
}

/// Nobody answered. The buttons lie where the label of the list was, so nothing below them moves.
#[component]
fn WaitsForListener(waits: DeviceMove, can_try: bool, on_act: Callback<DeviceAct>) -> Element {
    let t = use_i18n();
    let stay = match &waits.from {
        Some(from) => t.player_devices_play_on(short_name(&from.name)),
        None => t.player_play_here().to_string(),
    };
    rsx! {
        div { class: "absolute inset-x-0 top-[8px] grid h-[44px] grid-cols-2 gap-[8px]",
            Button {
                size: ButtonSize::Lg,
                shape: ButtonShape::Pill,
                class: "min-w-0 !px-[8px]",
                onclick: move |_| on_act.call(DeviceAct::Stay),
                // The triangle is the first to go when the words need the room: it wraps out of sight.
                span { class: "flex h-[20px] min-w-0 flex-wrap content-end justify-center gap-x-[8px] overflow-hidden",
                    span { class: "inline-flex h-[20px] items-center", IconPlay { size: 16 } }
                    span { class: "max-w-full truncate leading-[20px]", "{stay}" }
                }
            }
            if can_try {
                Button {
                    size: ButtonSize::Lg,
                    shape: ButtonShape::Pill,
                    variant: ButtonVariant::Secondary,
                    class: "min-w-0 !px-[8px]",
                    onclick: move |_| on_act.call(DeviceAct::Again),
                    span { class: "truncate", "{t.player_devices_try_again()}" }
                }
            }
        }
    }
}

#[component]
fn DeviceRow(
    row: Row,
    first: bool,
    this: ThisDevice,
    own_name: String,
    /// There is something to move.
    has_music: bool,
    moves: DeviceMoves,
    question: Option<MoveQuestion>,
    words: QuestionWords,
    /// The music is on its way to it.
    arrives: bool,
    disabled: bool,
    renaming: bool,
    on_rename_open: Option<EventHandler<()>>,
    on_rename: Callback<Option<String>>,
    on_act: Callback<DeviceAct>,
) -> Element {
    let t = use_i18n();
    let mut press = use_press_place();
    let mut button = use_signal(|| None::<Rc<MountedData>>);
    let gone = row.held.is_none();
    let asks = has_music && row.own_music().is_some();
    let open = question.is_some() && !gone && has_music;
    // Without a connection the list does not know the music of this device.
    let known = row.held.as_ref().and_then(|held| held.snapshot.clone());
    let asked = known.or_else(|| question.as_ref().map(|open| open.held.clone()));
    let name = if row.own { this.name(t).to_string() } else { row.name.clone() };
    let state = match open {
        true if row.own => t.player_devices_what_here().to_string(),
        true => t.player_devices_what_there().to_string(),
        false => row.state(t, this, &own_name),
    };
    let target = row.id.clone();
    let tap = {
        let target = target.clone();
        move |_| {
            if !press.press() || disabled || gone {
                return;
            }
            if open {
                moves.ask_which(None);
            } else {
                // Opens the question if the device has music of its own by now.
                on_act.call(DeviceAct::move_to(target.clone()));
            }
        }
    };
    let choose = use_callback(move |act: DeviceAct| {
        if let Some(button) = button.peek().clone() {
            spawn(async move {
                let _ = button.set_focus(true).await;
            });
        }
        on_act.call(act);
    });
    let stop = words.elsewhere.as_ref().map(|there| short_name(&there.name));
    rsx! {
        li {
            class: "relative rounded-[12px] border",
            class: if open { "border-beet-border-default bg-beet-surface" } else { "border-transparent" },
            "data-device": "{row.id}",
            "data-open": open.then_some("true"),
            if !first && !open {
                span { class: "[[data-open]+li>&]:hidden absolute top-[-1px] inset-x-[14px] sm:inset-x-[16px] h-px bg-beet-border-subtle", aria_hidden: "true" }
            }
            div { class: "relative -my-px",
                if renaming {
                    div { class: "flex h-[64px] items-center gap-[12px] {INSIDE}",
                        span { class: "{TILE} bg-beet-surface-highest text-beet-text-primary",
                            DevicePlatformIcon { platform: row.platform, size: 20 }
                        }
                        RenameField { name: own_name.clone(), on_done: on_rename }
                    }
                } else {
                    button {
                        r#type: "button",
                        aria_disabled: (disabled || gone).then_some("true"),
                        aria_expanded: asks.then_some(if open { "true" } else { "false" }),
                        aria_busy: arrives.then_some("true"),
                        class: "w-full min-h-[64px] flex items-center gap-[12px] py-[4px] {INSIDE} !pr-[48px] rounded-[12px] text-left focus-visible:ring-inset transition-colors",
                        class: if disabled || gone { "cursor-default" } else { "cursor-pointer hover:bg-beet-surface-highest/50" },
                        class: if gone || (disabled && !arrives) { "opacity-45" },
                        onmounted: move |event| button.set(Some(event.data())),
                        onclick: tap,
                        span { class: "{TILE} bg-beet-surface-highest text-beet-text-primary",
                            DevicePlatformIcon { platform: row.platform, size: 20 }
                        }
                        span { class: "min-w-0 flex-1",
                            span { class: "block truncate {NAME}", title: "{name}", "{name}" }
                            span { class: "line-clamp-2 [overflow-wrap:anywhere] {SMALL}", "{state}" }
                        }
                    }
                    if arrives {
                        span { class: "{TRAILING} right-[-1px] sm:right-[1px] text-beet-leaf-text pointer-events-none",
                            IconLoader { size: 18 }
                        }
                    } else if asks || open {
                        span {
                            class: "{TRAILING} right-[-3px] sm:right-[-1px] text-beet-text-secondary pointer-events-none",
                            class: if disabled { "opacity-45" },
                            if open { IconChevronUp { size: 18 } } else { IconChevronDown { size: 18 } }
                        }
                    } else if !gone && (has_music || row.own) {
                        div { class: "{TRAILING} right-[-1px] sm:right-[1px]", class: if disabled { "opacity-45" },
                            StudioMenuButton {
                                label: t.player_devices_more(&name),
                                class: "size-[44px] rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:ring-inset",
                                disabled,
                                title: name.clone(),
                                if row.own {
                                    if let Some(stop) = stop {
                                        StudioMenuItem {
                                            icon: rsx! { IconX { size: 18 } },
                                            label: t.player_devices_stop_controlling(&stop),
                                            on_pick: move |()| on_act.call(DeviceAct::Control(None)),
                                        }
                                    }
                                    if let Some(on_rename_open) = on_rename_open {
                                        StudioMenuItem {
                                            icon: rsx! { IconPencil { size: 18 } },
                                            label: this.rename(t),
                                            on_pick: move |()| on_rename_open.call(()),
                                        }
                                    }
                                } else {
                                    StudioMenuItem {
                                        icon: rsx! { IconSlidersHorizontal { size: 18 } },
                                        label: t.player_devices_control_only(),
                                        on_pick: move |()| on_act.call(DeviceAct::Control(Some(target.clone()))),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if open {
                div {
                    id: "{DIALOG}-question",
                    onmounted: move |_| {
                        document::eval(&format!(
                            r#"document.getElementById("{DIALOG}-question")?.closest("li").scrollIntoView({{ block: "nearest" }});"#
                        ));
                    },
                    if let Some(held) = asked {
                        WhichMusic { id: row.id.clone(), name: row.name.clone(), own: row.own, held, words, on_act: choose }
                    }
                }
            }
        }
    }
}

/// What the question says about the music that moves.
#[derive(Clone, PartialEq)]
struct QuestionWords {
    this: ThisDevice,
    song: Option<String>,
    cover: Option<String>,
    elsewhere: Option<Elsewhere>,
}

/// Which music should play on a device that has its own.
#[component]
fn WhichMusic(
    id: String,
    name: String,
    own: bool,
    held: PlaybackSnapshot,
    words: QuestionWords,
    on_act: Callback<DeviceAct>,
) -> Element {
    let t = use_i18n();
    let this = words.this;
    let name = short_name(&name);
    let title = title_there(&held);
    let replaces = match &title {
        Some(title) => t.player_devices_replaces(title),
        None => t.player_devices_replaces_queue().to_string(),
    };
    let from = words.elsewhere.as_ref().map(|there| short_name(&there.name));
    let (moves, stays) = match (&from, own) {
        (Some(from), true) => {
            let plays = words.elsewhere.as_ref().is_some_and(|there| there.playing && !there.away);
            let on = plays.then(|| t.player_devices_keeps_playing(from));
            let stays = [Some(t.player_devices_already_here().to_string()), on];
            (t.player_devices_comes_from(from), stays.into_iter().flatten().collect::<Vec<_>>())
        }
        (Some(from), false) => {
            let there = [t.player_devices_already_there().to_string(), t.player_devices_you_control(&name)];
            (t.player_devices_leaves(from), there.to_vec())
        }
        (None, _) => {
            let there = [t.player_devices_already_there().to_string(), this.pauses_and_controls(t, &name)];
            (this.music_leaves(t).to_string(), there.to_vec())
        }
    };
    let agreed = gives_way(&held);
    let to = id.clone();
    rsx! {
        div { class: "flex flex-col gap-[8px] px-[14px] pb-[14px] sm:px-[16px] sm:pb-[16px]",
            Choice {
                cover: words.cover.clone(),
                title: words.song.clone().unwrap_or_else(|| t.player_devices_own_queue().to_string()),
                text: format!("{moves} {replaces}"),
                on_pick: move |()| on_act.call(DeviceAct::MoveTo { device_id: to.clone(), replaces: Some(agreed.clone()) }),
            }
            Choice {
                cover: this.covers().url_for(held.cover_art_id.as_deref(), 96),
                title: title.unwrap_or_else(|| t.player_devices_own_queue().to_string()),
                text: stays.join(" "),
                on_pick: move |()| on_act.call(DeviceAct::Control((!own).then(|| id.clone()))),
            }
        }
    }
}

#[component]
fn Choice(cover: Option<String>, title: String, text: String, on_pick: EventHandler<()>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: "w-full flex items-center gap-[12px] px-[12px] py-[10px] rounded-[12px] bg-beet-surface-highest/70 hover:bg-beet-surface-highest text-left focus-visible:ring-inset transition-colors cursor-pointer",
            onclick: move |_| on_pick.call(()),
            CoverImage {
                src: cover,
                alt: "",
                img_class: "size-[48px] shrink-0 rounded-[6px] object-cover",
                fallback_class: "size-[48px] shrink-0 rounded-[6px]",
            }
            span { class: "min-w-0 flex-1",
                span { class: "block truncate {NAME}", title: "{title}", "{title}" }
                span { class: "block {SMALL}", "{text}" }
            }
        }
    }
}

#[component]
fn NoDevicesRow(
    none: NoDevices,
    music_stays: bool,
    on_open_status: Option<EventHandler<()>>,
    on_go_online: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let action = match none {
        NoDevices::Offline => on_go_online.map(|act| (t.player_go_online(), act)),
        NoDevices::Unreachable => on_open_status.map(|act| (t.settings_readiness_title(), act)),
        NoDevices::Looking | NoDevices::None => None,
    };
    let (title, text) = match none {
        NoDevices::Looking => (t.player_devices_looking(), None),
        NoDevices::Offline => (t.player_devices_offline(), Some(t.player_devices_offline_hint())),
        NoDevices::Unreachable if music_stays => {
            (t.player_devices_unreachable(), Some(t.player_devices_music_stays()))
        }
        NoDevices::Unreachable => (t.player_devices_unreachable(), Some(t.player_devices_tries_again())),
        NoDevices::None => (t.player_devices_none(), Some(t.player_devices_none_hint())),
    };
    let tile = if none == NoDevices::Unreachable {
        "bg-beet-gold-surface text-beet-gold"
    } else {
        "bg-beet-surface-highest text-beet-text-secondary"
    };
    rsx! {
        div { class: "flex min-h-[64px] gap-[12px] py-[10px] border border-transparent {INSIDE}",
            class: if text.is_none() { "items-center" },
            span { class: "{TILE} {tile}",
                match none {
                    NoDevices::Looking => rsx! { IconLoader { size: 20 } },
                    NoDevices::Offline => rsx! { IconCloudOff { size: 20 } },
                    NoDevices::Unreachable => rsx! { IconAlertTriangle { size: 20 } },
                    NoDevices::None => rsx! { IconSmartphone { size: 20 } },
                }
            }
            div { class: "min-w-0 flex-1",
                p { class: "{NAME}", "{title}" }
                if let Some(text) = text {
                    p { class: "{SMALL}", "{text}" }
                }
                if let Some((words, act)) = action {
                    button {
                        r#type: "button",
                        class: "-ml-[8px] -mb-[10px] h-[44px] px-[8px] rounded-[8px] text-[13px] font-semibold text-beet-leaf-text hover:underline focus-visible:ring-inset cursor-pointer",
                        onclick: move |_| act.call(()),
                        "{words}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
