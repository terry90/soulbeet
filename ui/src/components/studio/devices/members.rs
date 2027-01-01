//! Shared players have their own controls. They never enter the listener's player or device list.

use std::rc::Rc;

use dioxus::prelude::*;
use futures::future::{select, Either, LocalBoxFuture};
use shared::client::{ConnectDevice, DevicePlatform};
use shared::member_remote::{MemberAccess, MemberAction, MemberPlayer};

use super::{ConnectEqBars, DeviceNames, INSIDE, NAME, SMALL, TILE};
use crate::components::play::DiscSign;
use crate::{
    format_duration, monotonic_ms, sleep_ms, use_i18n, use_one_task, Autofill, Button, ButtonShape,
    ButtonSize, ButtonVariant, DiscSize, DiscState, FieldLook, IconChevronRight, IconLoader,
    IconSkipBack, IconSkipForward, IconUser, IconVolume2, IconX, TextInput, Translator,
};

type Request<T> = LocalBoxFuture<'static, Result<T, ()>>;
type Grant = dyn Fn(String, String, String, String) -> Request<MemberAccess>;
type Control = dyn Fn(String, String, String, MemberAction) -> Request<()>;

/// Platform adapters capture the current account and verify it again for every call.
#[derive(Clone)]
pub struct MemberRemote {
    pub account: Rc<dyn Fn() -> Option<String>>,
    pub access: Rc<dyn Fn(String) -> Request<MemberAccess>>,
    pub grant: Rc<Grant>,
    pub revoke: Rc<dyn Fn(String, String, String) -> Request<MemberAccess>>,
    pub players: Rc<dyn Fn(String) -> Request<Vec<MemberPlayer>>>,
    pub control: Rc<Control>,
}

#[derive(Clone, PartialEq)]
pub(super) enum Page {
    List,
    Share,
    Player(String),
    Unavailable,
}

impl Page {
    pub(super) fn heading(&self, t: Translator) -> Option<&'static str> {
        match self {
            Self::List => None,
            Self::Share => Some(t.member_share()),
            Self::Player(_) | Self::Unavailable => Some(t.member_remote()),
        }
    }
}

#[derive(Clone, PartialEq)]
pub(super) struct Choice {
    id: String,
    name: String,
    browser: bool,
}

pub(super) fn choices(names: &DeviceNames, devices: &[ConnectDevice]) -> Vec<Choice> {
    devices
        .iter()
        .map(|device| Choice {
            id: device.device_id.clone(),
            name: names.of(&device.device_id, &device.name),
            browser: device.platform == DevicePlatform::Web,
        })
        .collect()
}

#[component]
pub(super) fn Section(
    account: String,
    mut page: Signal<Page>,
    devices: Vec<Choice>,
    connected: bool,
    on_open: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let open = use_callback(move |next: Page| {
        on_open.call(());
        page.set(next);
    });
    let current = page();
    let supported = use_signal(|| None);
    rsx! {
        if current == Page::Share {
            Access { account, devices }
        } else {
            if connected && current != Page::Unavailable {
                Players { account, page, open, supported }
            } else if current == Page::List && supported().is_none() {
                // A member's access can still be removed while Connect is unavailable.
                CheckAccess { account, supported }
            } else if current != Page::List {
                p { role: "status", class: "py-[16px] {SMALL}", "{t.member_unavailable()}" }
            }
            if current == Page::List && supported() != Some(false) {
                div {
                    class: "mt-[8px] shrink-0 border-t border-beet-border-subtle pt-[8px]",
                    class: if supported().is_none() { "invisible" },
                    button {
                        r#type: "button",
                        class: "flex w-full min-h-[44px] items-center justify-center gap-[8px] rounded-[8px] text-[14px] font-semibold text-beet-text-secondary hover:bg-beet-surface-highest hover:text-beet-text-primary cursor-pointer",
                        disabled: supported() != Some(true),
                        onclick: move |_| open.call(Page::Share),
                        IconUser { size: 18 }
                        "{t.member_share()}"
                    }
                }
            }
        }
    }
}

async fn bounded<T>(request: Request<T>) -> Result<T, ()> {
    match select(request, Box::pin(sleep_ms(5_000))).await {
        Either::Left((result, _)) => result,
        Either::Right(_) => Err(()),
    }
}

#[component]
fn CheckAccess(account: String, mut supported: Signal<Option<bool>>) -> Element {
    let client = use_context::<MemberRemote>();
    use_future(move || {
        let request = (client.access)(account.clone());
        async move { supported.set(Some(bounded(request).await.is_ok())) }
    });
    rsx! {}
}

#[component]
fn Access(account: String, devices: Vec<Choice>) -> Element {
    let t = use_i18n();
    let client = use_context::<MemberRemote>();
    let mut access = use_signal(|| None);
    let mut username = use_signal(String::new);
    let mut device = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let mut failure = use_signal(|| None);
    let mut load = use_future({
        let account = account.clone();
        let read = client.access;
        move || {
            let request = read(account.clone());
            async move {
                access.set(None);
                access.set(Some(bounded(request).await));
            }
        }
    });

    let selected = devices.iter().find(|item| item.id == device());
    let can_add = selected.is_some() && !username.read().trim().is_empty();
    let change = use_callback(move |remove: Option<String>| {
        if busy() || (remove.is_none() && !can_add) {
            return;
        }
        let Some(Ok(current)) = access() else { return };
        let request = match remove.as_ref() {
            Some(id) => (client.revoke)(account.clone(), current.revision, id.clone()),
            None => (client.grant)(
                account.clone(),
                current.revision,
                device(),
                username().trim().into(),
            ),
        };
        busy.set(true);
        failure.set(None);
        spawn(async move {
            match bounded(request).await {
                Ok(updated) => {
                    access.set(Some(Ok(updated)));
                    if remove.is_none() {
                        username.set(String::new());
                    }
                }
                Err(()) => {
                    failure.set(Some(if remove.is_some() {
                        t.member_access_error()
                    } else {
                        t.member_failed()
                    }));
                    // A concurrent edit can invalidate our revision. Never replay a write.
                    load.restart();
                }
            }
            busy.set(false);
        });
    });

    let Some(Ok(current)) = access() else {
        return rsx! {
            if access.read().is_none() {
                p { role: "status", class: "flex items-center justify-center gap-[8px] py-[16px] {SMALL}",
                    IconLoader { size: 16 }
                    "{t.modal_loading()}"
                }
            } else {
                p { role: "alert", class: "mb-[12px] {SMALL}", "{t.member_access_error()}" }
                Button { variant: ButtonVariant::Secondary, size: ButtonSize::Lg, onclick: move |_| load.restart(),
                    "{t.player_devices_try_again()}"
                }
            }
        };
    };
    rsx! {
        div { class: "shrink-0 space-y-[16px]",
            if !devices.is_empty() {
                form {
                    class: "grid grid-cols-1 gap-[12px]",
                    onsubmit: move |event| {
                        event.prevent_default();
                        change.call(None);
                    },
                    select {
                        class: "h-[44px] min-w-0 w-full truncate rounded-[8px] border border-beet-border-default bg-beet-sunken px-[12px] text-[15px] text-beet-text-primary focus:border-beet-leaf-solid/60 disabled:text-beet-text-secondary",
                        aria_label: t.member_device(),
                        value: selected.map_or("", |item| item.id.as_str()),
                        disabled: busy(),
                        oninput: move |event| {
                            device.set(event.value());
                            failure.set(None);
                        },
                        option { value: "", disabled: true, "{t.member_device()}" }
                        for item in &devices {
                            option { key: "{item.id}", value: "{item.id}", "{item.name}" }
                        }
                    }
                    if selected.is_some_and(|item| item.browser) {
                        p { class: "{SMALL}", "{t.member_web()}" }
                    }
                    TextInput {
                        value: username(),
                        look: FieldLook::Tall,
                        placeholder: t.member_username(),
                        aria_label: t.member_username(),
                        autofill: Autofill::Off,
                        readonly: busy(),
                        oninput: move |name| {
                            failure.set(None);
                            username.set(name);
                        },
                    }
                    p { class: "text-[13px] leading-snug text-beet-text-secondary", "{t.member_help()}" }
                    Button {
                        size: ButtonSize::Lg,
                        submit: true,
                        busy: busy(),
                        disabled: !can_add,
                        "{t.member_allow()}"
                    }
                }
            } else {
                p { class: "{SMALL}", "{t.player_devices_unreachable()}" }
            }
            if let Some(reason) = failure() {
                p { role: "alert", class: "text-[13px] leading-[18px] text-beet-crimson-text", "{reason}" }
            }
            if !current.grants.is_empty() {
                section {
                    h3 { class: "mb-[4px] text-[14px] font-semibold text-beet-text-secondary", "{t.member_manage()}" }
                    ul { role: "list", class: "divide-y divide-beet-border-subtle",
                        for grant in current.grants {
                            {
                                let name = devices.iter().find(|item| item.id == grant.device_id)
                                    .map(|item| item.name.clone())
                                    .unwrap_or_else(|| format!("{} · {}", grant.device_name, t.player_devices_gone()));
                                rsx! {
                                    li {
                                        key: "{grant.grant_id}",
                                        class: "flex min-h-[64px] items-center gap-[12px] py-[8px]",
                                        div { class: "flex-1 min-w-0 [overflow-wrap:anywhere]",
                                            p { class: "{NAME}", "{grant.username}" }
                                            p { class: "{SMALL}", "{name}" }
                                        }
                                        Button {
                                            variant: ButtonVariant::Ghost,
                                            size: ButtonSize::IconLg,
                                            aria_label: "{t.member_remove()} · {grant.username} · {name}",
                                            title: t.member_remove(),
                                            disabled: busy(),
                                            onclick: move |_| change.call(Some(grant.grant_id.clone())),
                                            IconX { size: 18 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Players(
    account: String,
    mut page: Signal<Page>,
    open: Callback<Page>,
    mut supported: Signal<Option<bool>>,
) -> Element {
    let t = use_i18n();
    let client = use_context::<MemberRemote>();
    let mut players = use_signal(Vec::<MemberPlayer>::new);
    let mut visit = use_hook(|| CopyValue::new(0_u64));
    let mut missing_since = use_hook(|| CopyValue::new(None::<u64>));
    let choose = use_callback(move |id| {
        *visit.write() += 1;
        missing_since.set(None);
        open.call(Page::Player(id));
    });
    let mut sending = use_signal(|| false);
    let mut failed = use_signal(|| false);
    let poll = use_one_task();
    let watch = use_callback({
        let account = account.clone();
        let read = client.players;
        let access = client.access;
        move |()| {
            let read = read.clone();
            let access = access.clone();
            let account = account.clone();
            poll.run(async move {
                failed.set(false);
                loop {
                    let result = bounded(read(account.clone())).await;
                    let current = page.peek().clone();
                    let Ok(next) = result else {
                        players.set(Vec::new());
                        sending.set(false);
                        if matches!(current, Page::Player(_)) {
                            page.set(Page::Unavailable);
                        } else {
                            // Older servers have neither endpoint. A temporary list failure
                            // must still let the owner see and remove existing grants.
                            if *supported.peek() != Some(true) {
                                let ok = bounded(access(account.clone())).await.is_ok();
                                supported.set(Some(ok));
                            }
                            failed.set(true);
                        }
                        return;
                    };
                    if *supported.peek() != Some(true) {
                        supported.set(Some(true));
                    }
                    if let Page::Player(id) = current {
                        // A track can disappear while the next file loads. Hide the old
                        // player immediately and wait two polls for this exact grant.
                        let gone = !next.iter().any(|player| player.grant_id == id);
                        let now = monotonic_ms();
                        if let Some(start) = *missing_since.peek() {
                            let elapsed = now.saturating_sub(start);
                            // Allow one second for the last response, never a suspended tab.
                            if elapsed > 5_000 || (gone && elapsed >= 4_000) {
                                page.set(Page::Unavailable);
                                return;
                            }
                        }
                        if gone {
                            missing_since.write().get_or_insert(now);
                        } else {
                            missing_since.set(None);
                        }
                    }
                    players.set(next);
                    sending.set(false);
                    sleep_ms(2_000).await;
                }
            });
        }
    });
    use_hook(|| watch.call(()));
    let send = use_callback(move |(session, action): (String, MemberAction)| {
        let Page::Player(id) = page() else { return };
        let valid = players.peek().iter().any(|p| {
            p.grant_id == id
                && p.session == session
                && action.allowed(p.playing, p.duration_ms, p.volume.is_some())
        });
        if !valid || sending() {
            return;
        }
        // Discard any read that began before the action. Only a new report confirms it.
        poll.stop();
        sending.set(true);
        let when_sent = *visit.peek();
        let request = (client.control)(account.clone(), id, session, action);
        spawn(async move {
            if bounded(request).await.is_err() {
                if when_sent == *visit.peek() && matches!(page(), Page::Player(_)) {
                    page.set(Page::Unavailable);
                    return;
                }
            } else {
                sleep_ms(350).await;
            }
            watch.call(());
        });
    });

    let list = players.read();
    match page() {
        Page::List if failed() && supported() == Some(true) => rsx! {
            p { role: "status", class: "py-[16px] {SMALL}", "{t.member_unavailable()}" }
            Button { variant: ButtonVariant::Secondary, size: ButtonSize::Lg, onclick: move |_| watch.call(()),
                "{t.player_devices_try_again()}"
            }
        },
        Page::List if !list.is_empty() => rsx! {
            section { class: "shrink-0",
                h3 { class: "px-[15px] sm:px-[17px] mt-[16px] mb-[8px] text-[14px] font-semibold text-beet-text-secondary",
                    "{t.member_shared()}"
                }
                for player in list.iter() {
                    {
                        let id = player.grant_id.clone();
                        rsx! {
                            button {
                                key: "{player.grant_id}",
                                r#type: "button",
                                "data-member-player": "",
                                class: "w-full min-h-[64px] flex items-center gap-[12px] py-[4px] {INSIDE} rounded-[12px] text-left focus-visible:ring-inset transition-colors cursor-pointer hover:bg-beet-surface-highest/50",
                                onclick: move |_| choose.call(id.clone()),
                                span { class: "{TILE} bg-beet-leaf-surface text-beet-leaf-text",
                                    ConnectEqBars { still: !player.playing, height: "h-[16px]" }
                                }
                                span { class: "min-w-0 flex-1",
                                    span { class: "block truncate {NAME}", title: "{player.device_name}", "{player.device_name}" }
                                    span { class: "block truncate {SMALL}", title: "{player.owner}", "{player.owner}" }
                                }
                                IconChevronRight { size: 18, class: "text-beet-text-secondary" }
                            }
                        }
                    }
                }
            }
        },
        Page::Player(id) => rsx! {
            if let Some(player) = list.iter().find(|p| p.grant_id == id) {
                Controls {
                    key: "{player.session}",
                    player: player.clone(),
                    busy: sending(),
                    send,
                }
            } else {
                p { role: "status", class: "flex min-h-[266px] items-center justify-center gap-[8px] {SMALL}",
                    IconLoader { size: 16 }
                    "{t.modal_loading()}"
                }
            }
        },
        _ => rsx! {},
    }
}

fn stamp(ms: u64) -> String {
    format_duration((ms / 1000).min(u32::MAX as u64) as u32)
}

#[component]
fn Controls(player: MemberPlayer, busy: bool, send: Callback<(String, MemberAction)>) -> Element {
    let t = use_i18n();
    let mut seeking = use_signal(|| None);
    let mut volume = use_signal(|| None);
    let duration = player.duration_ms;
    let position = seeking().unwrap_or(player.position_ms).min(duration);
    let playing = player.playing;
    let press = use_callback(move |action| send.call((player.session.clone(), action)));
    let toggle = if playing {
        t.player_pause()
    } else {
        t.player_play()
    };
    let range =
        "min-w-0 flex-1 h-[44px] cursor-pointer accent-beet-leaf-solid disabled:cursor-default";
    rsx! {
        section {
            "data-member-remote": "",
            class: "shrink-0 rounded-[12px] border border-beet-border-subtle bg-beet-surface p-[16px] text-center",
            aria_busy: busy,
            p { class: "mb-[16px] [overflow-wrap:anywhere] {SMALL}", "{player.owner} · {player.device_name}" }
            div { aria_live: "polite",
                h3 { class: "line-clamp-2 [overflow-wrap:anywhere] text-[17px] leading-[24px] font-semibold", title: "{player.title}", "{player.title}" }
                p { class: "truncate {SMALL}", title: "{player.artist}", "{player.artist}" }
            }
            if duration > 0 {
                div { class: "flex items-center gap-[12px] mt-[8px] text-[12px] tabular-nums-mono text-beet-text-secondary",
                    span { "{stamp(position)}" }
                    input {
                        r#type: "range",
                        class: "{range}",
                        aria_label: t.player_seek_aria(),
                        aria_valuetext: stamp(position),
                        min: "0", max: "{duration}", step: "1000", value: "{position}",
                        disabled: busy,
                        oninput: move |e| seeking.set(e.value().parse::<u64>().ok()),
                        onchange: move |e| {
                            seeking.set(None);
                            if let Ok(position_ms) = e.value().parse::<u64>() {
                                press.call(MemberAction::Seek { position_ms });
                            }
                        },
                        onpointercancel: move |_| seeking.set(None),
                        onblur: move |_| seeking.set(None),
                    }
                    span { "{stamp(duration)}" }
                }
            }
            div { class: "mt-[8px] flex items-center justify-center gap-[16px]",
                Button {
                    size: ButtonSize::IconLg, shape: ButtonShape::Pill, variant: ButtonVariant::Ghost,
                    aria_label: t.player_previous_track(), disabled: !playing || busy,
                    onclick: move |_| press.call(MemberAction::Previous),
                    IconSkipBack { size: 20 }
                }
                Button {
                    size: ButtonSize::IconLg, shape: ButtonShape::Pill,
                    aria_label: toggle, busy, class: "play-disc",
                    onclick: move |_| press.call(if playing { MemberAction::Pause } else { MemberAction::Play }),
                    DiscSign {
                        state: if playing { DiscState::Pause } else { DiscState::Play },
                        size: DiscSize::Finger.sign(),
                    }
                }
                Button {
                    size: ButtonSize::IconLg, shape: ButtonShape::Pill, variant: ButtonVariant::Ghost,
                    aria_label: t.player_next_track(), disabled: !playing || busy,
                    onclick: move |_| press.call(MemberAction::Next),
                    IconSkipForward { size: 20 }
                }
            }
            if let Some(level) = player.volume.filter(|_| playing) {
                {
                    let percent = volume().unwrap_or_else(|| (level * 100.0).round() as u32);
                    rsx! {
                        div { class: "mt-[8px] flex items-center gap-[12px] text-beet-text-secondary",
                            IconVolume2 { size: 18 }
                            input {
                                r#type: "range", class: "{range}",
                                aria_label: t.player_volume_aria(),
                                aria_valuetext: "{percent}%",
                                min: "0", max: "100", step: "1", value: "{percent}",
                                disabled: busy,
                                oninput: move |e| volume.set(e.value().parse::<u32>().ok()),
                                onchange: move |e| {
                                    volume.set(None);
                                    if let Ok(value) = e.value().parse::<u32>() {
                                        press.call(MemberAction::Volume { volume: value as f32 / 100.0 });
                                    }
                                },
                                onpointercancel: move |_| volume.set(None),
                                onblur: move |_| volume.set(None),
                            }
                            span { class: "min-w-[40px] shrink-0 text-right text-[12px] tabular-nums-mono", "{percent}%" }
                        }
                    }
                }
            } else {
                p { class: "mt-[8px] flex min-h-[44px] items-center justify-center {SMALL}",
                    if playing { "{t.player_connect_playing()}" } else { "{t.player_connect_paused()}" }
                }
            }
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
