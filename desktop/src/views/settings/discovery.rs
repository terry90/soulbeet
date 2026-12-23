use client_core::{error::CoreError, DiscoveryMix, DiscoveryMixSettings};
use dioxus::prelude::*;
use ui::{i18n::format_mix_title_by_key_localized, Translator};
use uuid::Uuid;

use super::{
    focus_setting, use_desktop_studio, DisclosureCaret, ACTION, ALERT, CARD, DETAIL, INPUT, LABEL,
    ROW, SECONDARY,
};

fn title(mix: &DiscoveryMix, t: Translator) -> String {
    format_mix_title_by_key_localized(
        &mix.profile,
        None,
        (!mix.is_default_name()).then_some(mix.name.as_str()),
        t,
    )
}

// Untouched fields always come from the last confirmed settings, including legacy values.
#[derive(Clone, Default)]
struct Draft {
    name: Option<String>,
    count: Option<String>,
    days: Option<String>,
}

fn number(value: &Option<String>, saved: u32, max: u32) -> Option<u32> {
    match value {
        None => Some(saved),
        Some(text) => text.parse().ok().filter(|v| (1..=max).contains(v)),
    }
}

impl Draft {
    fn valid_name(&self) -> bool {
        self.name
            .as_ref()
            .is_none_or(|s| (1..=255).contains(&s.trim().chars().count()))
    }

    fn apply(&self, saved: &DiscoveryMix) -> Option<DiscoveryMix> {
        if !self.valid_name() {
            return None;
        }
        let mut next = saved.clone();
        if let Some(name) = &self.name {
            next.name = name.trim().to_owned();
        }
        next.track_count = number(&self.count, saved.track_count, 50)?;
        next.days = number(&self.days, saved.days, 90)?;
        (next != *saved).then_some(next)
    }

    fn conflicted(&self, old: &DiscoveryMix, fresh: &DiscoveryMix) -> bool {
        self.name.is_some() && old.name != fresh.name
            || self.count.is_some() && old.track_count != fresh.track_count
            || self.days.is_some() && old.days != fresh.days
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Switch {
    Master,
    Mix(usize),
    Seasonal,
    SkipLive,
}

impl Switch {
    fn value(self, saved: &DiscoveryMixSettings) -> bool {
        match self {
            Self::Master => saved.enabled,
            Self::Mix(i) => saved.mixes[i].enabled,
            Self::Seasonal => saved.seasonal,
            Self::SkipLive => saved.skip_live,
        }
    }

    fn last(self, saved: &DiscoveryMixSettings) -> bool {
        matches!(self, Self::Mix(i) if saved.mixes[i].enabled && saved.mixes.iter().filter(|m| m.enabled).count() == 1)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    Load,
    Toggle(Switch),
    Edit(usize),
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Status {
    #[default]
    Initial,
    Loading,
    Unsupported,
    LoadFailed,
    Ready,
    Saving,
    SaveFailed,
    Conflict,
}

#[derive(Default)]
struct Screen {
    session: Uuid,
    status: Status,
    saved: Option<DiscoveryMixSettings>,
    expanded: Option<usize>,
    drafts: [Draft; 3],
    confirm: Option<Switch>,
    repair_needed: bool,
}

impl Screen {
    fn change(&self, request: Request) -> Option<DiscoveryMixSettings> {
        if self.status != Status::Ready {
            return None;
        }
        let mut next = self.saved.clone()?;
        match request {
            Request::Load => return None,
            Request::Edit(i) => {
                next.mixes[i] = self.drafts[i].apply(&next.mixes[i])?;
            }
            Request::Toggle(switch) => {
                let on = switch.value(&next);
                if switch.last(&next)
                    || on && switch != Switch::SkipLive && self.confirm != Some(switch)
                {
                    return None;
                }
                match switch {
                    Switch::Master => next.enabled = !on,
                    Switch::Mix(i) if next.enabled => next.mixes[i].enabled = !on,
                    Switch::Mix(_) => return None,
                    Switch::Seasonal => next.seasonal = !on,
                    Switch::SkipLive => next.skip_live = !on,
                }
            }
        }
        Some(next)
    }

    fn accept(&mut self, fresh: DiscoveryMixSettings, request: Request) {
        if self.saved.as_ref().is_some_and(|saved| {
            saved.user_id != fresh.user_id || saved.session_id != fresh.session_id
        }) {
            *self = Self {
                session: self.session,
                ..Default::default()
            };
        }
        if let Request::Edit(i) = request {
            self.drafts[i] = Draft::default();
            if self.expanded == Some(i) {
                self.expanded = None;
            }
        }
        // A save can also return changes from another device to a different open draft.
        let conflict = request != Request::Load
            && self.saved.as_ref().is_some_and(|saved| {
                self.drafts
                    .iter()
                    .zip(saved.mixes.iter().zip(&fresh.mixes))
                    .any(|(draft, (old, new))| draft.conflicted(old, new))
            });
        self.status = if conflict {
            Status::Conflict
        } else {
            Status::Ready
        };
        self.repair_needed |= fresh.playlist_repair_needed;
        self.saved = Some(fresh);
    }
}

#[component]
pub(super) fn DiscoverySettings(active: bool) -> Element {
    let t = ui::use_i18n();
    let studio = use_desktop_studio();
    let offline = ui::use_player().offline_only();
    let identity = use_memo(move || {
        let server = studio.server.read();
        (
            server.base_url.clone(),
            server.auth.clone(),
            studio.current_user_id(),
        )
    });
    let session = use_memo(move || {
        let _ = identity.read();
        let _ = studio.core.read();
        Uuid::new_v4()
    });
    let mut screen = use_signal(Screen::default);
    let send = use_callback(move |request: Request| {
        let owner = session();
        if !active || offline {
            return;
        }
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        if core.is_offline_only()
            || studio.server.peek().offline_only
            || screen.peek().session != owner
        {
            return;
        }
        let update = if request == Request::Load {
            if matches!(screen.peek().status, Status::Loading | Status::Saving) {
                return;
            }
            screen.write().status = Status::Loading;
            None
        } else {
            let change = screen.peek().change(request);
            let Some(change) = change else { return };
            let Some(expected) = screen.peek().saved.clone() else {
                return;
            };
            screen.write().status = Status::Saving;
            Some((expected, change))
        };
        screen.write().confirm = None;
        spawn(async move {
            let result = if let Some((expected, change)) = update {
                core.set_discovery_mix_settings(expected, change)
                    .await
                    .map(Some)
            } else {
                core.discovery_mix_settings().await
            };
            if session() != owner || screen.peek().session != owner {
                return;
            }
            match result {
                Ok(Some(fresh))
                    if identity
                        .peek()
                        .2
                        .as_ref()
                        .is_none_or(|id| id == &fresh.user_id) =>
                {
                    let return_focus = if let Request::Edit(i) = request {
                        (screen.peek().expanded == Some(i))
                            .then(|| format!("discovery-mix-{}", fresh.mixes[i].profile))
                    } else {
                        None
                    };
                    screen.write().accept(fresh, request);
                    if let Some(id) = return_focus {
                        focus_setting(&id);
                    }
                }
                Ok(None) => screen.write().status = Status::Unsupported,
                Err(CoreError::ServerHttp { status: 409, .. }) if request != Request::Load => {
                    screen.write().status = Status::Conflict;
                }
                Err(_) if request != Request::Load => screen.write().status = Status::SaveFailed,
                _ => screen.write().status = Status::LoadFailed,
            }
        });
    });

    use_effect(use_reactive(
        &(active, offline),
        move |(visible, disconnected)| {
            let owner = session();
            if screen.peek().session != owner {
                screen.set(Screen {
                    session: owner,
                    ..Default::default()
                });
            }
            let initial = screen.peek().status == Status::Initial;
            if visible && !disconnected && initial && studio.core.peek().is_some() {
                send.call(Request::Load);
            }
        },
    ));

    if !active {
        return rsx! {};
    }
    let view = screen.read();
    if offline {
        return rsx! { p { class: "{CARD} {DETAIL}", "{t.settings_desktop_shares_offline_hint()}" } };
    }
    if view.session != session() || matches!(view.status, Status::Initial | Status::Loading) {
        return rsx! { p { role: "status", class: "{CARD} {DETAIL}", "{t.settings_loading()}" } };
    }
    if view.status == Status::Unsupported {
        return rsx! { p { class: "{CARD} {DETAIL}", "{t.settings_history_unsupported()}" } };
    }
    let error = match view.status {
        Status::LoadFailed => Some(t.settings_load_failed()),
        Status::SaveFailed => Some(t.settings_history_save_failed()),
        Status::Conflict => Some(t.settings_save_conflict()),
        _ => None,
    };
    let controls = Controls { screen, send, t };
    rsx! {
        if let Some(error) = error {
            div { role: "alert", class: ROW,
                p { class: ALERT, "{error}" }
                button { r#type: "button", class: ACTION, onclick: move |_| send.call(Request::Load),
                    if view.status == Status::LoadFailed { "{t.errors_retry()}" } else { "{t.settings_common_refresh()}" }
                }
            }
        }
        if view.repair_needed {
            p { role: "alert", class: ALERT, "{t.settings_discovery_playlist_failed()}" }
        }
        if let Some(saved) = &view.saved {
            ui::SettingList {
                {controls.setting(Switch::Master, saved, t.settings_discovery_weekly_title(), t.settings_discovery_weekly_desc())}
                for (i, mix) in saved.mixes.iter().enumerate() {
                    div { key: "{mix.profile}", class: "px-4 @3xl:px-5 py-2",
                        {controls.mix(i, saved)}
                    }
                }
                {controls.setting(Switch::Seasonal, saved, t.settings_discovery_seasonal_title(), t.settings_discovery_seasonal_desc())}
                {controls.setting(Switch::SkipLive, saved, t.settings_discovery_skip_live_title(), t.settings_discovery_skip_live_desc())}
            }
        }
        if view.status == Status::Saving {
            span { role: "status", class: "sr-only", "{t.settings_common_saving()}" }
        }
    }
}

#[derive(Clone, Copy)]
struct Controls {
    screen: Signal<Screen>,
    send: Callback<Request>,
    t: Translator,
}

impl Controls {
    fn toggle(self, switch: Switch, saved: &DiscoveryMixSettings, label: String) -> Element {
        let Self {
            mut screen, send, ..
        } = self;
        let on = switch.value(saved);
        let disabled = screen.read().status != Status::Ready
            || switch.last(saved)
            || matches!(switch, Switch::Mix(_)) && !saved.enabled;
        rsx! {
            ui::Toggle {
                on, disabled, aria_label: label, on_class: "bg-beet-leaf-solid",
                onclick: move |_| {
                    if on && switch != Switch::SkipLive {
                        screen.write().confirm = Some(switch);
                        focus_setting("mix-stop-cancel");
                    } else {
                        send.call(Request::Toggle(switch));
                    }
                }
            }
        }
    }

    fn warning(self, switch: Switch, saved: &DiscoveryMixSettings) -> Element {
        let Self {
            mut screen,
            send,
            t,
        } = self;
        if screen.read().confirm != Some(switch) {
            return rsx! {};
        }
        let names = match switch {
            Switch::Master => saved
                .mixes
                .iter()
                .filter(|m| m.enabled)
                .map(|m| title(m, t))
                .collect::<Vec<_>>()
                .join(", "),
            Switch::Mix(i) => title(&saved.mixes[i], t),
            Switch::Seasonal => t.settings_discovery_seasonal_title().to_string(),
            Switch::SkipLive => return rsx! {},
        };
        rsx! {
            div { class: "w-full space-y-1",
                p { class: "{DETAIL} [overflow-wrap:anywhere]", role: "alert",
                    strong { "{names} · " }
                    "{t.settings_discovery_remove_warning()}"
                }
                div { class: "flex flex-wrap gap-2",
                    button {
                        r#type: "button", class: "min-h-11 px-3 text-[13px] font-semibold text-beet-crimson-text rounded-lg hover:bg-beet-crimson-surface cursor-pointer",
                        onclick: move |_| send.call(Request::Toggle(switch)),
                        "{t.settings_discovery_turn_off()}"
                    }
                    button {
                        id: "mix-stop-cancel", r#type: "button", class: SECONDARY,
                        onclick: move |_| screen.write().confirm = None,
                        "{t.settings_cancel()}"
                    }
                }
            }
        }
    }

    fn setting(
        self,
        switch: Switch,
        saved: &DiscoveryMixSettings,
        label: &'static str,
        detail: &'static str,
    ) -> Element {
        rsx! {
            div { class: ROW,
                div { class: "min-w-0 flex-1 basis-52",
                    p { class: LABEL, "{label}" }
                    p { class: DETAIL, "{detail}" }
                }
                {self.toggle(switch, saved, label.into())}
                {self.warning(switch, saved)}
            }
        }
    }

    fn mix(self, i: usize, saved: &DiscoveryMixSettings) -> Element {
        let Self { mut screen, t, .. } = self;
        let mix = &saved.mixes[i];
        let key = &mix.profile;
        let label = title(mix, t);
        let switch = Switch::Mix(i);
        let open = screen.read().expanded == Some(i);
        rsx! {
            div { class: "flex items-center gap-3",
                button {
                    id: "discovery-mix-{key}", r#type: "button", aria_expanded: open,
                    class: "flex items-center justify-between gap-3 min-w-0 flex-1 min-h-11 py-1 px-2 -ml-2 text-left rounded-lg cursor-pointer hover:bg-beet-surface-high transition-colors",
                    onclick: move |_| {
                        let mut view = screen.write();
                        view.confirm = None;
                        view.expanded = (!open).then_some(i);
                    },
                    span { class: "min-w-0 [overflow-wrap:anywhere]",
                        span { class: "block {LABEL}", "{label}" }
                        span { class: "block {DETAIL}",
                            "{t.vibe_modal_song_count(u64::from(mix.track_count))} · {t.settings_discovery_review_days(u64::from(mix.days))}"
                            if saved.enabled && switch.last(saved) { " {t.settings_discovery_last_mix()}" }
                        }
                    }
                    span { class: "shrink-0 text-beet-text-secondary",
                        DisclosureCaret { expanded: open }
                    }
                }
                {self.toggle(switch, saved, t.settings_discovery_enable_playlist_aria(&label))}
            }
            {self.warning(switch, saved)}
            if open {
                {self.form(i, mix)}
            }
        }
    }

    fn form(self, i: usize, mix: &DiscoveryMix) -> Element {
        let Self {
            mut screen,
            send,
            t,
        } = self;
        let view = screen.read();
        let draft = &view.drafts[i];
        let key = &mix.profile;
        let return_to = format!("discovery-mix-{key}");
        let saved_name = title(mix, t);
        let saved_count = mix.track_count.to_string();
        let saved_days = mix.days.to_string();
        let name = draft.name.clone().unwrap_or_else(|| saved_name.clone());
        let count = draft.count.clone().unwrap_or_else(|| saved_count.clone());
        let days = draft.days.clone().unwrap_or_else(|| saved_days.clone());
        let invalid_count = number(&draft.count, mix.track_count, 50).is_none();
        let review_days = number(&draft.days, mix.days, 90);
        let shorter = review_days.is_some_and(|days| days < mix.days);
        let busy = view.status == Status::Saving;
        let can_save = view.status == Status::Ready && draft.apply(mix).is_some();
        rsx! {
            form {
                method: "post", novalidate: true, class: "pt-2 pb-1 space-y-3",
                onsubmit: move |e| {
                    e.prevent_default();
                    send.call(Request::Edit(i));
                },
                div { class: "grid grid-cols-1 @2xl:grid-cols-[minmax(0,1fr)_minmax(0,2fr)_minmax(0,1fr)] items-end gap-3",
                    div { class: "min-w-0 space-y-1",
                        label { r#for: "mix-count-{key}", class: DETAIL, "{t.settings_discovery_track_count_label()}" }
                        ui::KeptInput {
                            id: "mix-count-{key}", class: INPUT, r#type: "number", inputmode: "numeric",
                            required: true, min: draft.count.is_some().then_some(1), max: draft.count.is_some().then_some(50), value: count, disabled: busy, aria_invalid: invalid_count,
                            oninput: move |e: FormEvent| {
                                let value = e.value();
                                screen.write().drafts[i].count = (value != saved_count).then_some(value);
                            },
                        }
                    }
                    div { class: "min-w-0 space-y-1",
                        label { r#for: "mix-name-{key}", class: DETAIL, "{t.settings_discovery_playlist_name_label()}" }
                        ui::KeptInput {
                            id: "mix-name-{key}", class: INPUT, r#type: "text", required: true,
                            value: name, disabled: busy, aria_invalid: !draft.valid_name(),
                            oninput: move |e: FormEvent| {
                                let value = e.value();
                                screen.write().drafts[i].name = (value != saved_name).then_some(value);
                            },
                        }
                    }
                    div { class: "min-w-0 space-y-1",
                        label { r#for: "mix-days-{key}", class: DETAIL, "{t.settings_discovery_expires_after_label()}" }
                        ui::KeptInput {
                            id: "mix-days-{key}", class: INPUT, r#type: "number", inputmode: "numeric",
                            required: true, min: draft.days.is_some().then_some(1), max: draft.days.is_some().then_some(90), value: days, disabled: busy, aria_invalid: review_days.is_none(),
                            oninput: move |e: FormEvent| {
                                let value = e.value();
                                screen.write().drafts[i].days = (value != saved_days).then_some(value);
                            },
                        }
                    }
                }
                if invalid_count {
                    p { class: ALERT, role: "alert", "{t.settings_validation_whole_number_range(t.settings_discovery_track_count_label(), 1, 50)}" }
                }
                if !draft.valid_name() {
                    p { class: ALERT, role: "alert", "{t.settings_discovery_invalid_name()}" }
                }
                if review_days.is_none() {
                    p { class: ALERT, role: "alert", "{t.settings_validation_whole_number_range(t.settings_discovery_expires_after_label(), 1, 90)}" }
                } else if shorter {
                    p { class: "text-[13px] leading-normal text-beet-gold", role: "alert", "{t.settings_discovery_shorten()}" }
                }
                div { class: "flex flex-wrap gap-2",
                    button {
                        r#type: "submit", class: "min-h-11 px-4 rounded-lg bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer",
                        disabled: !can_save,
                        if busy { "{t.settings_common_saving()}" } else { "{t.settings_save()}" }
                    }
                    button {
                        r#type: "button", class: SECONDARY, disabled: busy,
                        onclick: move |_| {
                            let mut view = screen.write();
                            view.drafts[i] = Draft::default();
                            view.expanded = None;
                            drop(view);
                            focus_setting(&return_to);
                        },
                        "{t.settings_cancel()}"
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::recommendation::DiscoveryProfile;

    fn settings() -> DiscoveryMixSettings {
        DiscoveryMixSettings {
            enabled: true,
            seasonal: true,
            skip_live: false,
            mixes: DiscoveryProfile::NAMES
                .into_iter()
                .map(|profile| DiscoveryMix {
                    profile: profile.to_owned(),
                    enabled: true,
                    name: DiscoveryProfile::default_playlist_name(profile).to_owned(),
                    track_count: 10,
                    days: 7,
                })
                .collect(),
            user_id: "alice".into(),
            session_id: "first".into(),
            playlist_repair_needed: false,
        }
    }

    #[test]
    fn one_edit_preserves_other_drafts_and_legacy_values() {
        let mut screen = Screen::default();
        let mut saved = settings();
        saved.mixes[0].enabled = false;
        saved.mixes[1].days = 112;
        saved.mixes[2].name = "After dark".into();
        screen.accept(saved.clone(), Request::Load);
        screen.drafts[0].days = Some("3".into());
        screen.drafts[1].count = Some("18".into());
        let edit = Request::Edit(1);
        let changed = screen.change(edit).unwrap();
        saved.mixes[1].track_count = 18;
        assert_eq!(changed, saved);
        screen.accept(changed, edit);
        assert!(screen.change(edit).is_none());
        assert_eq!(screen.change(Request::Edit(0)).unwrap().mixes[0].days, 3);
    }

    #[test]
    fn partial_inputs_and_repeated_actions_never_save() {
        let mut screen = Screen::default();
        screen.accept(settings(), Request::Load);
        let edit = Request::Edit(1);
        for text in ["", "0", "51", "1.5", "10"] {
            screen.drafts[1].count = Some(text.into());
            assert!(screen.change(edit).is_none());
        }
        screen.drafts[1].count = Some("35".into());
        screen.drafts[1].name = Some("  ".into());
        assert!(screen.change(edit).is_none());
        screen.drafts[1].name = Some("  Late summer ".into());
        assert_eq!(screen.change(edit).unwrap().mixes[1].name, "Late summer");
        for status in [Status::Saving, Status::LoadFailed, Status::Conflict] {
            screen.status = status;
            assert!(screen.change(edit).is_none());
        }
    }

    #[test]
    fn removing_playlists_needs_confirmation_and_one_mix_must_remain() {
        let mut screen = Screen::default();
        let mut saved = settings();
        saved.mixes[0].enabled = false;
        screen.accept(saved, Request::Load);
        for switch in [Switch::Master, Switch::Seasonal, Switch::Mix(1)] {
            let toggle = Request::Toggle(switch);
            assert!(screen.change(toggle).is_none());
            screen.confirm = Some(switch);
            assert!(!switch.value(&screen.change(toggle).unwrap()));
        }
        let toggle = Request::Toggle(Switch::Mix(1));
        screen.accept(screen.change(toggle).unwrap(), toggle);
        screen.confirm = Some(Switch::Mix(2));
        assert!(screen.change(Request::Toggle(Switch::Mix(2))).is_none());
    }

    #[test]
    fn changing_sessions_clears_drafts_and_removal_prompts() {
        let mut screen = Screen::default();
        screen.accept(settings(), Request::Load);
        screen.drafts[0].name = Some("Private".into());
        screen.confirm = Some(Switch::Master);
        screen.expanded = Some(0);
        let mut other = settings();
        other.session_id = "second".into();
        screen.accept(other, Request::Load);
        assert!(screen.change(Request::Edit(0)).is_none());
        assert!(screen.confirm.is_none() && screen.expanded.is_none());
    }

    #[test]
    fn the_expanded_row_has_one_switch_and_a_separate_editor() {
        let mut dom = VirtualDom::new(|| {
            let screen = use_signal(|| {
                let mut view = Screen::default();
                let mut saved = settings();
                saved.mixes[1].name = "After dark".into();
                view.accept(saved, Request::Load);
                view.expanded = Some(1);
                view.drafts[1].days = Some("3".into());
                view
            });
            let send = use_callback(|_: Request| {});
            let t = Translator(ui::Locale::En);
            let controls = Controls { screen, send, t };
            let state = screen.read();
            controls.mix(1, state.saved.as_ref().unwrap())
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(html.matches("role=\"switch\"").count(), 1);
        assert!(html.contains("After dark") && html.contains("text-beet-text-primary"));
        assert!(html.contains("mix-count-Balanced") && html.contains("mix-name-Balanced"));
        assert!(html.contains("mix-days-Balanced") && html.contains("A shorter review period"));
    }

    #[test]
    fn switching_a_mix_cannot_silently_overwrite_a_remote_edit() {
        let mut screen = Screen::default();
        let mut saved = settings();
        screen.accept(saved.clone(), Request::Load);
        screen.drafts[0].count = Some("20".into());
        saved.mixes[0].track_count = 14;
        saved.mixes[1].enabled = false;
        screen.accept(saved.clone(), Request::Toggle(Switch::Mix(1)));
        assert!(screen.change(Request::Edit(0)).is_none());
        screen.accept(saved, Request::Load);
        assert_eq!(
            screen.change(Request::Edit(0)).unwrap().mixes[0].track_count,
            20
        );
    }
}
