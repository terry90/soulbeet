//! Devices: where the music is, and a tap away every other place to listen.

pub(super) mod members;

use std::rc::Rc;

use dioxus::prelude::*;
use shared::client::{ConnectDevice, DevicePlatform, PlaybackSnapshot};
use shared::device_move::{in_order_of_arrival, title_there, KnownDevice, MusicThere};
use soulbeet_i18n::{use_i18n, Translator};

use super::device_words::{
    looks_for, moves_to, name_and_number, plays_on, short_name, DeviceNames, Elsewhere, MusicPlace, PlaceMark, Shown, ThisDevice,
};
use super::menu::{StudioMenuButton, StudioMenuItem};
use super::player_bar::{ConnectEqBars, ConnectHubStatus, DevicePlatformIcon};
use super::CoverImage;
use crate::components::simple::{
    use_press_place, Button, ButtonShape, ButtonSize, ButtonVariant, FieldLook, PressPlace, TextInput,
};
use crate::player_context::use_clip_ends_below;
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
    presence: Presence,
    /// What it held when it was heard last.
    snapshot: Option<PlaybackSnapshot>,
    music: MusicThere,
}

#[derive(Clone, Copy, PartialEq)]
enum Presence {
    There,
    Gone,
    /// This app itself has no connection, which says nothing about the device.
    Unknown,
}

impl Row {
    fn is_there(&self) -> bool {
        self.presence == Presence::There
    }

    /// Its own music, which only the listener may replace.
    fn own_music(&self) -> Option<&PlaybackSnapshot> {
        self.snapshot.as_ref().filter(|_| matches!(self.music, MusicThere::Own { .. }))
    }

    fn state(&self, t: Translator, this: ThisDevice, own_name: &str) -> String {
        if self.own {
            return own_name.to_string();
        }
        if self.presence == Presence::Gone {
            return t.player_devices_gone().to_string();
        }
        let title = self.snapshot.as_ref().and_then(title_there);
        let state = match self.music {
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
    fn update(
        &mut self,
        known: &[KnownDevice],
        online: &[ConnectDevice],
        here: &ConnectDevice,
        elsewhere: Option<&Elsewhere>,
    ) {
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
        // It has a place too while it is away, for the moment when its control ends.
        if let Some(there) = elsewhere.filter(|there| self.order.iter().all(|seen| seen.device_id != there.id)) {
            let (device_id, name) = (there.id.clone(), there.name.clone());
            self.order.push(ConnectDevice { device_id, name, platform: there.platform, snapshot: None, ..here.clone() });
        }
        let in_card = elsewhere.map_or(&here.device_id, |there| &there.id);
        if self.in_card != *in_card {
            if !first {
                let at = |id: &str| self.order.iter().position(|seen| seen.device_id == id);
                if let (Some(before), Some(now)) = (at(&self.in_card), at(in_card)) {
                    self.order.swap(before, now);
                }
            }
            self.in_card = in_card.clone();
        }
    }

    /// `asked_here`: this device is in the card and needs a row for its question.
    fn rows(
        &self,
        names: &DeviceNames,
        online: &[ConnectDevice],
        connected: bool,
        here: &str,
        moving_song: Option<&str>,
        asked_here: bool,
    ) -> Vec<Row> {
        let first = self.order.iter().filter(|device| asked_here && device.device_id == here);
        first
            .chain(self.order.iter().filter(|device| device.device_id != self.in_card))
            .map(|device| {
                let own = device.device_id == here;
                let presence = match online.iter().any(|seen| seen.device_id == device.device_id) {
                    there if there || own => Presence::There,
                    _ if connected => Presence::Gone,
                    _ => Presence::Unknown,
                };
                Row {
                    id: device.device_id.clone(),
                    name: names.of(&device.device_id, &device.name),
                    own,
                    platform: device.platform,
                    presence,
                    snapshot: device.snapshot.clone(),
                    music: MusicThere::of(device, moving_song),
                }
            })
            .collect()
    }
}

/// Why no other device is there.
#[derive(Clone, Copy, PartialEq)]
enum NoDevices {
    Looking,
    Offline,
    Unreachable,
    None,
}

impl NoDevices {
    fn title(self, t: Translator) -> &'static str {
        match self {
            Self::Looking => t.player_devices_looking(),
            Self::Offline => t.player_devices_offline(),
            Self::Unreachable => t.player_devices_unreachable(),
            Self::None => t.player_devices_none(),
        }
    }

    /// What helps, with the word of its button.
    fn action(
        self,
        t: Translator,
        on_open_status: Option<EventHandler<()>>,
        on_go_online: Option<EventHandler<()>>,
    ) -> Option<(&'static str, EventHandler<()>)> {
        match self {
            Self::Offline => on_go_online.map(|act| (t.player_go_online(), act)),
            Self::Unreachable => on_open_status.map(|act| (t.settings_readiness_title(), act)),
            Self::Looking | Self::None => None,
        }
    }
}

/// What a finger over the list aims at.
#[derive(Clone, PartialEq)]
struct Aim {
    rows: Vec<String>,
    nobody: bool,
    asked: Option<String>,
}

impl Aim {
    /// A place that was there before belongs to something else now.
    fn is_other_than(&self, before: Option<&Self>) -> bool {
        let Some(before) = before else {
            return self.asked.is_some();
        };
        self.asked != before.asked
            || !self.rows.starts_with(&before.rows)
            || (before.nobody && self.rows.len() > before.rows.len())
    }
}

/// The name of this device is changed in the card or in its row.
#[derive(Clone, Copy, PartialEq)]
struct Renaming {
    open: Signal<bool>,
    /// The next button that appears in the place of the field takes the focus.
    gives_back: CopyValue<bool>,
}

impl Renaming {
    fn start(mut self) {
        self.gives_back.set(false);
        self.open.set(true);
    }

    /// The listener did something else.
    fn stop(mut self) {
        if *self.open.peek() {
            self.open.set(false);
        }
    }

    fn done(mut self) {
        self.gives_back.set(true);
        self.open.set(false);
    }

    fn is_back(mut self, button: &MountedEvent) {
        if *self.gives_back.peek() {
            self.gives_back.set(false);
            focus(Some(button.data()));
        }
    }
}

fn focus(target: Option<Rc<MountedData>>) {
    if let Some(target) = target {
        spawn(async move {
            let _ = target.set_focus(true).await;
        });
    }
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
    let player = use_player();
    let state = player.snapshot();
    let notices = try_use_context::<Notices>();
    let renaming = Renaming { open: use_signal(|| false), gives_back: use_hook(|| CopyValue::new(false)) };
    let mut press = use_press_place();
    let mut aim = use_hook(|| CopyValue::new(None::<Aim>));
    let mut words_here = use_hook(|| CopyValue::new(None::<QuestionWords>));
    let mut places = use_hook(|| CopyValue::new(Places::default()));
    let mut card = use_signal(|| None::<Rc<MountedData>>);

    let member = try_use_context::<members::MemberRemote>();
    let account = member.as_ref().and_then(|client| (client.account)()).filter(|_| !state.offline_only);
    let mut member_page = use_signal(|| members::Page::List);
    let mut previous_account = use_hook(|| CopyValue::new(account.clone()));
    if *previous_account.peek() != account {
        previous_account.set(account.clone());
        member_page.set(members::Page::List);
    }
    let shown = use_hook(|| Rc::new(std::cell::Cell::new(false)));
    let leaves_page = use_hook(|| Rc::new(std::cell::Cell::new(false)));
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
    let opens_page = leaves_page.clone();
    use_drop(move || {
        moves.ask_which(None);
        if shown.get() {
            if let Some(notices) = notices {
                notices.close_dialog(DIALOG);
            }
            document::eval(&format!(
                r#"const dialog = document.getElementById("{DIALOG}");
                if (dialog?.open) dialog.close();
                const {{ back, home, held }} = window["{DIALOG}"] ?? {{}};
                delete window["{DIALOG}"];
                held?.abort();
                const seen = (one) => one?.isConnected && one !== document.body && one.getClientRects().length > 0;
                const buttons = (home?.isConnected ? home : document).querySelectorAll("[data-devices-button]");
                // The line over the player is gone once the music is here.
                const next = seen(back) ? back : [...buttons].filter(seen).pop();
                if (!{}) next?.focus({{ preventScroll: true }});"#,
                leaves_page.get()
            ));
        }
    });

    // Music that waits for a clip would arrive paused on another device.
    use_clip_ends_below();

    let known = moves.known();
    let song = state.current_track.clone();
    let moving_song = state.song_to_move();
    let has_music = moving_song.is_some();
    // Without a connection the list is empty, and this device is in every other one.
    let connected = !devices.is_empty() && !state.offline_only;
    if !connected && matches!(member_page(), members::Page::Player(_)) {
        member_page.set(members::Page::Unavailable);
    }
    let heading = member_page.read().heading(t);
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
    places.write().update(&known, &devices, &here, elsewhere.as_ref());
    let names = DeviceNames::new(&known, &devices, &local_device_id);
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

    let question = moves.question();
    // The music of another device was asked for, and this one is not in the list.
    let asked_here = elsewhere.is_none()
        && question.as_ref().is_some_and(|open| open.device.device_id == local_device_id);
    let rows = places.peek().rows(&names, &devices, connected, &local_device_id, moving_song, asked_here);
    let has_others = rows.iter().any(|row| !row.own);
    let others = devices.iter().any(|device| device.device_id != local_device_id);
    let no_devices = (!others || !connected).then_some(match status {
        _ if state.offline_only => NoDevices::Offline,
        _ if connected => NoDevices::None,
        // The list comes right after the connection.
        ConnectHubStatus::Connected if has_others => NoDevices::Looking,
        ConnectHubStatus::Connected => NoDevices::None,
        ConnectHubStatus::Connecting => NoDevices::Looking,
        ConnectHubStatus::Unavailable => NoDevices::Unreachable,
    });
    // A shared player is already somewhere to listen. Keep existing devices and
    // pending transfers visible, but avoid the contradictory no-devices hint.
    let empty_hint = if connected && !others && !has_others && move_open.is_none() {
        "group-has-[[data-member-player]]/devices:hidden"
    } else {
        ""
    };
    let words = QuestionWords {
        this,
        song: song.as_ref().map(|track| track.title.clone()),
        cover: song.as_ref().and_then(|track| track.cover_art_url.clone()),
        elsewhere: elsewhere.clone(),
    };
    let comes = (devices.iter())
        .find(|device| asked_here && device.is_active && device.device_id != local_device_id)
        .and_then(|device| Some((device, device.snapshot.as_ref()?)));
    if let Some((device, music)) = comes {
        words_here.set(Some(QuestionWords {
            this,
            song: title_there(music),
            cover: this.covers().url_for(music.cover_art_id.as_deref(), 96),
            elsewhere: Some(Elsewhere {
                id: device.device_id.clone(),
                name: names.of(&device.device_id, &device.name),
                platform: device.platform,
                playing: music.is_playing,
                away: false,
            }),
        }));
    } else if let Some(from) = words_here.write().as_mut().and_then(|words| words.elsewhere.as_mut()) {
        from.away = devices.iter().all(|device| device.device_id != from.id);
    }
    let words_of = |row: &Row| {
        let here = words_here.peek().clone().filter(|_| asked_here && row.own);
        here.unwrap_or_else(|| words.clone())
    };
    // The room of the list is decided once, so that title and card stay where they are.
    let at_first = use_hook(|| {
        let asks = rows.iter().filter_map(|row| {
            let open = question.as_ref().filter(|open| open.device.device_id == row.id);
            let held = open.map(|open| &open.held).or_else(|| row.own_music())?;
            Some((row.clone(), held.clone(), words_of(row)))
        });
        (rows.len(), no_devices, asks.collect::<Vec<_>>())
    });
    let now = Aim {
        rows: rows.iter().map(|row| row.id.clone()).collect(),
        nobody: no_devices.is_some(),
        asked: question.as_ref().map(|open| open.device.device_id.clone()),
    };
    if aim.peek().as_ref() != Some(&now) {
        if now.is_other_than(aim.peek().as_ref()) {
            press.changed();
        }
        aim.set(Some(now));
    }
    let waits = move_open.clone().filter(|open| !open.is_moving());
    let unanswered = waits.is_some();
    let can_try = waits.as_ref().and_then(|waits| waits.to.as_ref()).is_none_or(|to| {
        devices.iter().any(|device| device.device_id == to.device_id)
    });
    // Rows that were there before stay, so the reason stands over them.
    let above = no_devices.filter(|_| !connected && has_others && !(unanswered && can_try));
    let below = no_devices.filter(|_| above.is_none());
    let goes_to = (move_open.as_ref())
        .filter(|open| open.is_moving())
        .map(|open| open.to.as_ref().map_or(&local_device_id, |end| &end.device_id).clone());
    let label = if has_music { t.player_devices_move_to() } else { t.player_devices_control_another() };
    let music_stays = elsewhere.is_none() && state.status.is_active();
    let mut called: Vec<String> = names.all_short().collect();
    if let Some(name) = elsewhere.as_ref().map(|there| short_name(&there.name)).filter(|name| !called.contains(name)) {
        called.push(name);
    }
    let time = if player.duration_secs() >= 3600.0 { "0:00:00" } else { "00:00" };

    let rename = use_callback(move |name: Option<String>| {
        renaming.done();
        if let (Some(name), Some(on_rename)) = (name, on_rename) {
            on_rename.call(name);
        }
    });
    let act = use_callback(move |act: DeviceAct| {
        renaming.stop();
        // The button that was pressed goes away with its row or its question.
        if asked_here || matches!(act, DeviceAct::Again | DeviceAct::Stay) {
            focus(card.peek().clone());
        }
        on_act.call(act);
    });
    let take_back = use_callback(move |()| {
        renaming.stop();
        if asked_here {
            focus(card.peek().clone());
        }
        moves.ask_which(None);
    });
    let status = use_callback(move |()| {
        opens_page.set(true);
        document::eval(&format!(r#"document.getElementById("{DIALOG}")?.close();"#));
        on_close.call(());
        if let Some(on_open_status) = on_open_status {
            on_open_status.call(());
        }
    });
    let on_open_status = on_open_status.map(|_| EventHandler::new(move |()| status.call(())));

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
                if *renaming.open.peek() {
                    renaming.done();
                } else if heading.is_some() {
                    member_page.set(members::Page::List);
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
                    onclick: move |event| {
                        event.stop_propagation();
                        press.changed();
                    },
                    div { class: "sm:hidden shrink-0 mx-auto mt-[8px] h-[4px] w-[40px] rounded-full bg-beet-border-strong", aria_hidden: "true" }
                    div { class: "flex h-[44px] shrink-0 items-center justify-between gap-[8px]",
                        if heading.is_some() {
                            button {
                                r#type: "button",
                                aria_label: t.modal_back(),
                                class: "-ml-[12px] inline-flex size-[44px] shrink-0 items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                                onmounted: move |e| focus(Some(e.data())),
                                onclick: move |_| member_page.set(members::Page::List),
                                crate::IconChevronLeft { size: 20 }
                            }
                        }
                        h2 { id: "{DIALOG}-title", class: "min-w-0 flex-1 truncate font-display text-[20px] leading-[28px] font-bold", "{heading.unwrap_or_else(|| t.player_devices_title())}" }
                        button {
                            r#type: "button",
                            "data-devices-close": "",
                            aria_label: t.modal_close(),
                            class: "group/close -mr-[12px] size-[44px] shrink-0 inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:shadow-none transition-colors cursor-pointer",
                            onclick: move |_| on_close.call(()),
                            span { class: "size-[32px] inline-flex items-center justify-center rounded-full group-hover/close:bg-beet-surface-highest group-focus-visible/close:shadow-[var(--beet-focus-ring)] transition-colors",
                                IconX { size: 20 }
                            }
                        }
                    }
                    div { class: "group/devices mt-[4px] -mx-[4px] -mb-[4px] p-[4px] flex min-h-0 flex-col overflow-y-auto studio-scrollbar",
                        if heading.is_none() {
                        p { class: "sr-only", role: "status", aria_live: "polite", "{place.line}" }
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
                                can_say: every_place(t, this, &own_name, on_rename.is_some(), &called, time),
                                own_name: own_name.clone(),
                                // Its own name stands there only while the music is here.
                                can_rename: on_rename.is_some() && place.alone.is_none(),
                                renames: (renaming.open)() && elsewhere.is_none(),
                                renaming,
                                on_rename: rename,
                            }
                        }
                        div { class: "relative h-[52px] shrink-0 {empty_hint}",
                            h3 {
                                id: "{DIALOG}-list",
                                class: if unanswered || above.is_some() { "sr-only" } else { "absolute inset-x-[15px] sm:inset-x-[17px] bottom-[8px] truncate text-[14px] leading-[20px] font-semibold text-beet-text-secondary" },
                                "{label}"
                            }
                            if let Some(waits) = waits {
                                WaitsForListener { can_try, from: waits.from.as_ref().map(|from| names.short(from)), on_act: act }
                            }
                            if let Some(none) = above {
                                NotConnected { none, beside: unanswered, on_open_status, on_go_online }
                            }
                        }
                        div { class: "relative min-h-[128px] overflow-hidden {empty_hint}",
                            // Only gives the list its height.
                            div { class: "invisible min-h-[128px]", aria_hidden: "true",
                                for index in 0..at_first.0 {
                                    div { key: "{index}", class: "h-[64px]" }
                                }
                                if let Some(none) = at_first.1 {
                                    NoDevicesRow { none, music_stays, on_open_status, on_go_online }
                                }
                                div { class: "grid",
                                    for (row, held, words) in at_first.2.iter() {
                                        div { key: "{row.id}", class: "col-start-1 row-start-1",
                                            WhichMusic {
                                                id: row.id.clone(),
                                                name: row.name.clone(),
                                                own: row.own,
                                                held: held.clone(),
                                                words: words.clone(),
                                                can_move: true,
                                                can_stay: true,
                                                press,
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
                                            can_move: if asked_here && row.own { comes.is_some() } else { has_music && row.is_there() },
                                            question: question.clone().filter(|open| open.device.device_id == row.id),
                                            words: words_of(row),
                                            press,
                                            arrives: goes_to.as_deref() == Some(row.id.as_str()),
                                            disabled: goes_to.is_some(),
                                            can_rename: on_rename.is_some(),
                                            renames: (renaming.open)() && row.own && elsewhere.is_some(),
                                            renaming,
                                            on_rename: rename,
                                            on_act: act,
                                            on_take_back: take_back,
                                        }
                                    }
                                }
                                if let Some(none) = below {
                                    NoDevicesRow { none, music_stays, on_open_status, on_go_online }
                                }
                            }
                        }
                        }
                        if let Some(account) = account {
                            members::Section {
                                key: "{account}",
                                account: account.clone(),
                                page: member_page,
                                devices: members::choices(&names, &devices),
                                connected,
                                on_open: move |_| renaming.stop(),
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

/// Everything the card can say about this device and all others that this app knows, so that it has
/// its height from the start.
fn every_place(
    t: Translator,
    this: ThisDevice,
    own_name: &str,
    can_rename: bool,
    names: &[String],
    time: &str,
) -> Vec<Said> {
    let here = [this.plays(t, true), this.plays(t, false), t.player_devices_nothing_here()].map(|line| Said {
        line: line.to_string(),
        detail: own_name.trim().to_string(),
        narrow: can_rename,
    });
    let longest = names.iter().max_by_key(|name| name.chars().count()).cloned().unwrap_or_default();
    let there = names.iter().flat_map(|name| {
        let controls = t.player_devices_control_from_here().to_string();
        let no_answer = t.player_devices_no_answer(name);
        [
            (plays_on(t, name, true), controls.clone()),
            (plays_on(t, name, false), controls.clone()),
            (t.player_devices_nothing_on(name), controls),
            (looks_for(t, name), t.player_devices_tries_again().to_string()),
            (moves_to(t, name), t.player_devices_paused_moment().to_string()),
            (moves_to(t, name), t.player_devices_stays_paused().to_string()),
            (moves_to(t, name), t.player_devices_paused_moment_on(&longest)),
            (t.player_devices_moving_here().to_string(), t.player_devices_paused_moment_on(name)),
            (no_answer.clone(), this.paused_at(t, time)),
            (no_answer.clone(), t.player_devices_paused_on_at(&longest, time)),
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
    can_rename: bool,
    renames: bool,
    renaming: Renaming,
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
    let is_said = |say: &Said| !renames && (&say.line, &say.detail) == (&place.line, &place.detail);
    let can_say: Vec<Said> = can_say.into_iter().filter(|say| !is_said(say)).collect();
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
            div { class: "grid min-w-0 flex-1 items-center",
                if renames {
                    RenameField { name: own_name, on_done: on_rename }
                } else {
                    PlaceWords { line: place.line, detail: place.detail, tone: line, bars: !quiet, playing, narrow: can_rename }
                }
                for (index, say) in can_say.into_iter().enumerate() {
                    PlaceWords { key: "{index}", hidden: true, line: say.line, detail: say.detail, bars: true, narrow: say.narrow }
                }
            }
            if can_rename && !renames {
                RenameButton { renaming, label: t.player_connect_rename_aria() }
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
fn RenameButton(label: String, renaming: Renaming) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_label: "{label}",
            title: "{label}",
            class: "absolute right-0 sm:right-[2px] top-1/2 -mt-[22px] size-[44px] inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary focus-visible:ring-inset transition-colors cursor-pointer",
            onmounted: move |event| renaming.is_back(&event),
            onclick: move |_| renaming.start(),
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
        div { class: "col-start-1 row-start-1 flex min-w-0 flex-1 items-center -mr-[14px]",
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
fn WaitsForListener(from: Option<String>, can_try: bool, on_act: Callback<DeviceAct>) -> Element {
    let t = use_i18n();
    let stay = match &from {
        Some(from) => t.player_devices_play_on(from),
        None => t.player_play_here().to_string(),
    };
    rsx! {
        div { class: "absolute inset-x-0 top-[8px] grid h-[44px] grid-cols-2 gap-[8px]",
            Button {
                size: ButtonSize::Lg,
                shape: ButtonShape::Pill,
                class: "min-w-0 !px-[8px]",
                title: stay.clone(),
                onclick: move |_| on_act.call(DeviceAct::Stay),
                // The triangle is the first to go when the words need the room: it wraps out of sight.
                span { class: "flex min-w-0 flex-wrap items-end justify-center gap-x-[8px] overflow-hidden",
                    span { class: "relative h-0 w-[16px]",
                        span { class: "absolute left-0 bottom-[1px]", IconPlay { size: 16, filled: true } }
                    }
                    span {
                        class: "max-w-full line-clamp-2 [overflow-wrap:anywhere] leading-[18px]",
                        class: if from.is_some() { "text-[13px]" },
                        "{stay}"
                    }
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

/// This app itself has no connection. The reason takes the line of the label, or the half beside
/// Play here.
#[component]
fn NotConnected(
    none: NoDevices,
    beside: bool,
    on_open_status: Option<EventHandler<()>>,
    on_go_online: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let action = none.action(t, on_open_status, on_go_online).filter(|_| !beside);
    rsx! {
        div {
            "data-no-connection": "",
            class: "absolute flex",
            class: if beside {
                "right-0 top-[8px] h-[44px] w-[calc(50%-4px)] items-center px-[8px] text-[13px] leading-[18px]"
            } else {
                "inset-x-[15px] sm:inset-x-[17px] inset-y-0 items-end gap-[8px] text-[14px] leading-[20px]"
            },
            p {
                role: "status",
                class: "min-w-0 flex-1 line-clamp-2 font-semibold",
                class: if !beside { "mb-[8px]" },
                class: if none == NoDevices::Unreachable { "text-beet-gold" } else { "text-beet-text-secondary" },
                "{none.title(t)}"
            }
            if let Some((words, act)) = action {
                button {
                    r#type: "button",
                    class: "-mr-[8px] flex h-[44px] shrink-0 items-end px-[8px] pb-[8px] rounded-[8px] text-[13px] font-semibold text-beet-leaf-text hover:underline focus-visible:ring-inset cursor-pointer",
                    onclick: move |_| act.call(()),
                    "{words}"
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
    can_move: bool,
    question: Option<MoveQuestion>,
    words: QuestionWords,
    press: PressPlace,
    /// The music is on its way to it.
    arrives: bool,
    disabled: bool,
    can_rename: bool,
    renames: bool,
    renaming: Renaming,
    on_rename: Callback<Option<String>>,
    on_act: Callback<DeviceAct>,
    on_take_back: Callback<()>,
) -> Element {
    let t = use_i18n();
    let mut button = use_signal(|| None::<Rc<MountedData>>);
    let gone = !row.is_there();
    let asks = has_music && row.own_music().is_some();
    // Only the listener closes it, also when its device leaves.
    let open = question.is_some();
    let off = !open && (disabled || gone);
    // Without a connection the list does not know the music of this device.
    let asked = row.snapshot.clone().or_else(|| question.as_ref().map(|open| open.held.clone()));
    let name = if row.own { this.name(t).to_string() } else { row.name.clone() };
    let (words_of_name, number) = name_and_number(&name);
    let state = match open && row.presence != Presence::Gone {
        true if row.own => t.player_devices_what_here().to_string(),
        true => t.player_devices_what_there().to_string(),
        false => row.state(t, this, &own_name),
    };
    let target = row.id.clone();
    let tap = {
        let target = target.clone();
        move |_| {
            if !press.press() || off {
                return;
            }
            if open {
                on_take_back.call(());
            } else {
                // Opens the question if the device has music of its own by now.
                on_act.call(DeviceAct::move_to(target.clone()));
            }
        }
    };
    let choose = use_callback(move |act: DeviceAct| {
        focus(button.peek().clone());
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
                if renames {
                    div { class: "flex h-[64px] items-center gap-[12px] {INSIDE}",
                        span { class: "{TILE} bg-beet-surface-highest text-beet-text-primary",
                            DevicePlatformIcon { platform: row.platform, size: 20 }
                        }
                        RenameField { name: own_name.clone(), on_done: on_rename }
                    }
                } else {
                    button {
                        r#type: "button",
                        aria_disabled: off.then_some("true"),
                        aria_expanded: (asks || open).then_some(if open { "true" } else { "false" }),
                        aria_busy: arrives.then_some("true"),
                        class: "w-full min-h-[64px] flex items-center gap-[12px] py-[4px] {INSIDE} !pr-[48px] rounded-[12px] text-left focus-visible:ring-inset transition-colors",
                        class: if off { "cursor-default" } else { "cursor-pointer hover:bg-beet-surface-highest/50" },
                        class: if off && !arrives { "opacity-45" },
                        onmounted: move |event| {
                            if row.own {
                                renaming.is_back(&event);
                            }
                            button.set(Some(event.data()));
                        },
                        onclick: tap,
                        span { class: "{TILE} bg-beet-surface-highest text-beet-text-primary",
                            DevicePlatformIcon { platform: row.platform, size: 20 }
                        }
                        span { class: "min-w-0 flex-1",
                            // The name gives way, never the number behind it.
                            span { class: "flex {NAME}", title: "{name}",
                                span { class: "min-w-0 truncate", "{words_of_name}" }
                                if !number.is_empty() {
                                    span { class: "shrink-0 whitespace-pre", "{number}" }
                                }
                            }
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
                            class: if off { "opacity-45" },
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
                                    if can_rename {
                                        StudioMenuItem {
                                            icon: rsx! { IconPencil { size: 18 } },
                                            label: this.rename(t),
                                            on_pick: move |()| renaming.start(),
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
                    onmounted: move |_| async move {
                        let _ = document::eval(&format!(
                            r#"document.getElementById("{DIALOG}-question")?.closest("li").scrollIntoView({{ block: "nearest" }});"#
                        ))
                        .await;
                        press.changed();
                    },
                    if let Some(held) = asked {
                        WhichMusic {
                            id: row.id.clone(),
                            name: row.name.clone(),
                            own: row.own,
                            held,
                            words,
                            can_move,
                            can_stay: !gone,
                            press,
                            on_act: choose,
                        }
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
    can_move: bool,
    can_stay: bool,
    press: PressPlace,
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
    let lost = words.elsewhere.as_ref().filter(|there| own && !can_move && there.away);
    let moves = match lost {
        Some(there) => format!("{} · {}", short_name(&there.name), t.player_devices_gone()),
        None => format!("{moves} {replaces}"),
    };
    let agreed = gives_way(&held);
    let to = id.clone();
    rsx! {
        div { class: "flex flex-col gap-[8px] px-[14px] pb-[14px] sm:px-[16px] sm:pb-[16px]",
            Choice {
                cover: words.cover.clone(),
                title: words.song.clone().unwrap_or_else(|| t.player_devices_own_queue().to_string()),
                text: moves,
                off: !can_move,
                press,
                on_pick: move |()| on_act.call(DeviceAct::MoveTo { device_id: to.clone(), replaces: Some(agreed.clone()) }),
            }
            Choice {
                cover: this.covers().url_for(held.cover_art_id.as_deref(), 96),
                title: title.unwrap_or_else(|| t.player_devices_own_queue().to_string()),
                text: stays.join(" "),
                off: !can_stay,
                press,
                on_pick: move |()| on_act.call(DeviceAct::Control((!own).then(|| id.clone()))),
            }
        }
    }
}

#[component]
fn Choice(
    cover: Option<String>,
    title: String,
    text: String,
    off: bool,
    press: PressPlace,
    on_pick: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            r#type: "button",
            aria_disabled: off.then_some("true"),
            class: "w-full flex items-center gap-[12px] px-[12px] py-[10px] rounded-[12px] bg-beet-surface-highest/70 text-left focus-visible:ring-inset transition-colors",
            class: if off { "opacity-45 cursor-default" } else { "hover:bg-beet-surface-highest cursor-pointer" },
            onclick: move |_| {
                if press.press() && !off {
                    on_pick.call(());
                }
            },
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
    let action = none.action(t, on_open_status, on_go_online);
    let title = none.title(t);
    let text = match none {
        NoDevices::Looking => None,
        NoDevices::Offline => Some(t.player_devices_offline_hint()),
        NoDevices::Unreachable if music_stays => Some(t.player_devices_music_stays()),
        NoDevices::Unreachable => Some(t.player_devices_tries_again()),
        NoDevices::None => Some(t.player_devices_none_hint()),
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
