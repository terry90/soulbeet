use super::*;
use api::UserSettings;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum EditArea {
    Language,
    Playback,
    History,
    Queue,
}

impl EditArea {
    fn for_update(edit: &UpdateUserSettings) -> Self {
        if edit.locale.is_some() {
            Self::Language
        } else if edit.scrobble_discovery_previews.is_some() {
            Self::History
        } else if edit.endless_enabled.is_some() || edit.endless_feel.is_some() {
            Self::Playback
        } else {
            Self::Queue
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PlaybackEdits {
    pub saving: Signal<Option<EditArea>>,
    pub save: Callback<UpdateUserSettings>,
    errors: Signal<Vec<(UpdateUserSettings, String)>>,
}

pub(super) fn use_playback_edits() {
    let mut settings = use_settings();
    let mut locale = ui::use_locale_context();
    let mut saving = use_signal(|| None);
    let mut errors = use_signal(Vec::<(UpdateUserSettings, String)>::new);
    let save = use_callback(move |update: UpdateUserSettings| {
        if saving.peek().is_some() {
            return;
        }
        let area = EditArea::for_update(&update);
        saving.set(Some(area));
        errors
            .write()
            .retain(|(edit, _)| EditArea::for_update(edit) != area);
        spawn(async move {
            if let Err(err) = settings.update(update.clone()).await {
                if area == EditArea::Language {
                    let confirmed = settings
                        .get()
                        .and_then(|s| s.locale.as_deref().and_then(ui::Locale::from_bcp47));
                    locale.set_preference(confirmed);
                }
                errors.write().push((update, friendly_error(&err)));
            }
            saving.set(None);
        });
    });
    use_context_provider(|| PlaybackEdits {
        saving,
        save,
        errors,
    });
}

#[component]
pub(super) fn SettingsFeedback(area: EditArea) -> Element {
    let t = ui::use_i18n();
    let edits = use_context::<PlaybackEdits>();
    let settings = use_settings();
    if (edits.saving)() == Some(area) {
        return rsx! { p { role: "status", class: "text-[13px] text-beet-text-secondary", "{t.settings_endless_saving()}" } };
    }
    let error = edits
        .errors
        .read()
        .iter()
        .find(|(edit, _)| EditArea::for_update(edit) == area)
        .cloned();
    let Some((edit, message)) = error else {
        return rsx! {};
    };
    if let Some(expected) = edit.expected_scrobble_discovery_generation {
        if settings
            .get()
            .is_none_or(|s| s.scrobble_discovery_generation != expected)
        {
            return rsx! {};
        }
    }
    rsx! {
        div { role: "alert", class: "flex flex-wrap gap-x-3 items-center text-[13px] text-beet-crimson-text",
            span { "{message}" }
            if edit.scrobble_discovery_previews == Some(false) {
                span { "{t.settings_history_retry()}" }
            }
            button {
                r#type: "button",
                class: "min-h-[44px] font-semibold text-beet-leaf-text cursor-pointer",
                disabled: (edits.saving)().is_some(),
                onclick: move |_| edits.save.call(edit.clone()),
                "{t.errors_retry()}"
            }
        }
    }
}

#[component]
fn AdvancedLink(group: SettingsFocus, label: &'static str) -> Element {
    let nav = use_navigator();
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center gap-1 min-h-[44px] text-[13px] text-beet-leaf-text font-medium cursor-pointer hover:underline",
            onclick: move |_| { nav.push(crate::Route::settings("advanced", Some(group.id()))); },
            "{label}"
            ui::IconArrowRight { size: 15 }
        }
    }
}

#[component]
pub(super) fn GeneralPlayback() -> Element {
    let t = ui::use_i18n();
    let settings = use_settings();
    let player = use_player();
    let enabled = player.replay_gain_mode() != ReplayGainMode::Off;
    let edits = use_context::<PlaybackEdits>();
    let saving = (edits.saving)().is_some();

    rsx! {
        div { id: "settings-focus-playback", tabindex: "-1", class: "scroll-mt-5",
            SettingsSection {
                title: t.palette_cat_playback(),
                SettingList {
                    SettingRow { stack: true,
                        div { class: "flex items-center justify-between gap-3",
                            div { class: "min-w-0",
                                p { class: "text-[14px] font-medium", "{t.settings_volume_consistent()}" }
                                div { class: "flex flex-wrap gap-x-3 items-center",
                                    Scope { label: t.settings_this_browser() }
                                    AdvancedLink { group: SettingsFocus::Volume, label: t.settings_advanced_volume() }
                                }
                            }
                            Toggle {
                                on: enabled,
                                on_class: "bg-beet-leaf-solid",
                                aria_label: t.settings_volume_consistent(),
                                onclick: move |_| audio::set_mode(player, if enabled { ReplayGainMode::Off } else { audio::previous_mode() }),
                            }
                        }
                    }
                    if let Some(current) = settings.get().filter(|s| s.supports_settings_preconditions) {
                        SettingRow { stack: true,
                            div { class: "flex items-center justify-between gap-3",
                                div { class: "min-w-0 space-y-1",
                                    p { class: "text-[14px] font-medium", "{t.settings_endless_continuation_label()}" }
                                    p { class: "text-[13px] text-beet-text-secondary", "{t.settings_endless_continuation_description()}" }
                                    div { class: "flex flex-wrap items-center gap-x-3",
                                        Scope { label: t.settings_scope_account() }
                                        AdvancedLink { group: SettingsFocus::Queue, label: t.settings_advanced_queue() }
                                    }
                                }
                                Toggle {
                                    on: current.endless_enabled,
                                    disabled: saving,
                                    on_class: "bg-beet-leaf-solid",
                                    aria_label: t.settings_endless_continuation_label(),
                                    onclick: move |_| edits.save.call(UpdateUserSettings {
                                        endless_enabled: Some(!current.endless_enabled),
                                        ..Default::default()
                                    }),
                                }
                            }
                        }
                        if current.endless_enabled {
                            SettingRow { stack: true,
                                div { class: "flex flex-wrap gap-x-3 items-center justify-between",
                                    p { class: "text-[14px] font-medium", "{t.settings_endless_feel_label()}" }
                                    Scope { label: t.settings_scope_account() }
                                }
                                SegmentedControl {
                                    aria_label: t.settings_endless_feel_label(),
                                    disabled: saving,
                                    value: current.endless_feel,
                                    full_width_mobile: true,
                                    options: EndlessFeel::ALL.into_iter()
                                        .map(|feel| SegmentOption::new(feel.as_str(), audio::endless_feel_label(feel, t))).collect(),
                                    on_change: move |val| edits.save.call(UpdateUserSettings {
                                        endless_feel: Some(val),
                                        ..Default::default()
                                    }),
                                }
                            }
                        }
                    }
                }
                SettingsFeedback { area: EditArea::Playback }
            }
        }
    }
}

fn history_edit(current: &UserSettings) -> UpdateUserSettings {
    UpdateUserSettings {
        expected_user_id: Some(current.user_id.clone()),
        expected_scrobble_discovery_generation: Some(current.scrobble_discovery_generation),
        scrobble_discovery_previews: Some(!current.scrobble_discovery_previews),
        ..Default::default()
    }
}

#[component]
fn HistoryEditor() -> Element {
    let t = ui::use_i18n();
    let edits = use_context::<PlaybackEdits>();
    let Some(current) = use_settings().get() else {
        return rsx! {};
    };
    if !current.supports_settings_preconditions {
        return rsx! { p { class: "text-sm text-beet-text-secondary", "{t.settings_history_unsupported()}" } };
    }
    let update = history_edit(&current);
    rsx! {
        div { class: "flex gap-4 items-start",
            div { class: "min-w-0 flex-1 text-[13px] text-beet-text-secondary space-y-2",
                p { class: "text-[14px] text-beet-text-primary font-medium", "{t.settings_history_previews()}" }
                div { id: "settings-history-description", class: "space-y-2",
                    p { "{t.settings_history_detail()} {t.settings_history_sharing()}" }
                    p { "{t.settings_history_stop()}" }
                }
            }
            Toggle {
                on: current.scrobble_discovery_previews,
                disabled: (edits.saving)().is_some(),
                on_class: "bg-beet-leaf-solid",
                aria_label: t.settings_history_previews(),
                aria_describedby: "settings-history-description",
                onclick: move |_| edits.save.call(update.clone()),
            }
        }
        SettingsFeedback { area: EditArea::History }
    }
}

fn queue_reset(current: &UserSettings) -> UpdateUserSettings {
    let defaults = UserSettings::default();
    let mut update = UpdateUserSettings::default();
    if current.endless_batch_size != defaults.endless_batch_size {
        update.endless_batch_size = Some(defaults.endless_batch_size);
        update.expected_endless_batch_size = Some(current.endless_batch_size);
    }
    if current.endless_trigger_remaining != defaults.endless_trigger_remaining {
        update.endless_trigger_remaining = Some(defaults.endless_trigger_remaining);
        update.expected_endless_trigger_remaining = Some(current.endless_trigger_remaining);
    }
    update
}

fn on_off(t: ui::Translator, enabled: bool) -> &'static str {
    if enabled {
        t.settings_endless_toggle_on()
    } else {
        t.settings_endless_toggle_off()
    }
}

#[component]
fn QueueEditor() -> Element {
    let t = ui::use_i18n();
    let edits = use_context::<PlaybackEdits>();
    let Some(current) = use_settings().get() else {
        return rsx! {};
    };
    let saving = (edits.saving)().is_some();
    let reset = queue_reset(&current);
    let values: Vec<String> = [
        reset
            .endless_batch_size
            .map(|n| format!("{} · {n}", t.settings_endless_batch_size())),
        reset
            .endless_trigger_remaining
            .map(|n| format!("{} · {n}", t.settings_endless_refill_trigger())),
    ]
    .into_iter()
    .flatten()
    .collect();
    rsx! {
        SettingList {
            SettingRow {
                div {
                    p { class: "text-[14px] font-medium", "{t.settings_endless_batch_size()}" }
                    p { class: "text-[13px] text-beet-text-secondary", "{t.settings_endless_batch_size_hint()}" }
                }
                NumberStepper {
                    aria_label: t.settings_endless_batch_size_aria(),
                    value: current.endless_batch_size,
                    min: 1,
                    max: 20,
                    disabled: saving,
                    on_change: move |next| edits.save.call(UpdateUserSettings {
                        endless_batch_size: Some(next),
                        ..Default::default()
                    }),
                }
            }
            SettingRow {
                div {
                    p { class: "text-[14px] font-medium", "{t.settings_endless_refill_trigger()}" }
                    p { class: "text-[13px] text-beet-text-secondary", "{t.settings_endless_refill_trigger_hint()}" }
                }
                NumberStepper {
                    aria_label: t.settings_endless_refill_trigger_aria(),
                    value: current.endless_trigger_remaining,
                    min: 1,
                    max: 10,
                    disabled: saving,
                    on_change: move |next| edits.save.call(UpdateUserSettings {
                        endless_trigger_remaining: Some(next),
                        ..Default::default()
                    }),
                }
            }
            SettingRow { stack: true,
                div { class: "flex items-center justify-between gap-3",
                    div {
                        p { class: "text-[14px] font-medium", "{t.settings_endless_include_discovery_label()}" }
                        p { class: "text-[13px] text-beet-text-secondary", "{t.settings_endless_include_discovery_description()}" }
                    }
                    Toggle {
                        on: current.endless_include_discovery,
                        disabled: saving,
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_endless_include_discovery_aria(),
                        onclick: move |_| edits.save.call(UpdateUserSettings {
                            endless_include_discovery: Some(!current.endless_include_discovery),
                            ..Default::default()
                        }),
                    }
                }
            }
        }
        SettingsFeedback { area: EditArea::Queue }
        if !values.is_empty() {
            Restore {
                key: "{current.endless_batch_size}-{current.endless_trigger_remaining}-{current.endless_include_discovery}",
                scope: t.settings_scope_account(),
                values,
                disabled: saving,
                on_restore: move |_| edits.save.call(reset.clone()),
            }
        }
    }
}

#[component]
pub(super) fn Restore(
    scope: &'static str,
    values: Vec<String>,
    #[props(default)] disabled: bool,
    on_restore: EventHandler<()>,
) -> Element {
    let t = ui::use_i18n();
    let mut review = use_signal(|| false);
    rsx! {
        if review() {
            div { class: "p-4 space-y-2 text-[14px] rounded-[12px] border border-beet-border-default",
                p { class: "font-medium", "{t.settings_advanced_reset()} · {scope}" }
                ul { class: "list-disc pl-5 text-beet-text-secondary",
                    for value in values {
                        li { "{value}" }
                    }
                }
                div { class: "flex flex-wrap gap-2",
                    button {
                        r#type: "button",
                        disabled,
                        class: "min-h-[44px] px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink font-semibold cursor-pointer",
                        onclick: move |_| {
                            review.set(false);
                            on_restore.call(());
                        },
                        "{t.settings_advanced_reset()}"
                    }
                    button {
                        r#type: "button",
                        class: "min-h-[44px] px-4 cursor-pointer",
                        onclick: move |_| review.set(false),
                        "{t.settings_cancel()}"
                    }
                }
            }
        } else {
            button {
                r#type: "button",
                class: "min-h-[44px] text-[13px] text-beet-leaf-text font-medium cursor-pointer hover:underline",
                disabled,
                onclick: move |_| review.set(true),
                "{t.settings_advanced_reset()}"
            }
        }
    }
}

struct Group {
    key: SettingsFocus,
    title: &'static str,
    summary: String,
    changed: bool,
}

impl Group {
    fn open(&self, focus: Option<SettingsFocus>) -> bool {
        focus.is_some_and(|target| target.id() == self.key.id())
    }
}

fn groups(
    t: ui::Translator,
    current: Option<&UserSettings>,
    mode: ReplayGainMode,
    preamp: f32,
    focus: Option<SettingsFocus>,
) -> Vec<Group> {
    use SettingsFocus::*;
    let mut groups = Vec::new();
    if let Some(s) = current.filter(|s| s.supports_settings_preconditions || focus == Some(History))
    {
        groups.push(Group {
            key: History,
            title: t.settings_history_title(),
            summary: if s.supports_settings_preconditions {
                format!(
                    "{} · {}",
                    t.settings_history_summary(),
                    on_off(t, s.scrobble_discovery_previews)
                )
            } else {
                String::new()
            },
            changed: s.scrobble_discovery_previews,
        });
    }
    groups.push(Group {
        key: Volume,
        title: t.settings_advanced_volume(),
        summary: audio::replaygain_mode_label(mode, t).to_string(),
        changed: mode != ReplayGainMode::default() || preamp != 0.0,
    });
    if let Some(s) = current.filter(|s| s.supports_settings_preconditions) {
        groups.push(Group {
            key: Queue,
            title: t.settings_advanced_queue(),
            summary: format!(
                "{} ({}) · {} ({})",
                t.settings_endless_batch_size(),
                s.endless_batch_size,
                t.settings_endless_refill_trigger(),
                s.endless_trigger_remaining
            ),
            changed: s.endless_include_discovery || queue_reset(s) != UpdateUserSettings::default(),
        });
        groups.push(Group {
            key: Mixes(None),
            title: t.settings_advanced_mixes(),
            summary: t.settings_advanced_mix_details().to_string(),
            changed: ui::settings::mixes_changed(s),
        });
        groups.push(Group {
            key: Ratings,
            title: t.settings_advanced_ratings(),
            summary: ui::settings::ratings_summary(s),
            changed: s.discovery_promote_threshold
                != UserSettings::default().discovery_promote_threshold,
        });
    }
    groups
}

#[component]
pub(super) fn AdvancedPanel(
    #[props(default)] focus: Option<SettingsFocus>,
    discovery_changed: EventHandler<()>,
) -> Element {
    use SettingsFocus::*;
    let t = ui::use_i18n();
    let nav = use_navigator();
    let settings = use_settings();
    let player = use_player();
    let mut changed_only = use_signal(|| false);
    let current = settings.get();
    let groups = groups(
        t,
        current.as_ref(),
        player.replay_gain_mode(),
        player.replay_gain_preamp_db(),
        focus,
    );
    let hide_open = groups.iter().any(|g| g.open(focus) && !g.changed);
    let visible: Vec<_> = groups
        .into_iter()
        .filter(|g| !changed_only() || g.changed || g.open(focus))
        .collect();
    let profile = match focus {
        Some(Mixes(Some(profile))) => Some(profile.name().to_string()),
        _ => None,
    };

    rsx! {
        SettingsSection {
            title: t.settings_tab_advanced(),
            label { class: "flex items-center gap-3 min-h-[44px] text-[14px] cursor-pointer",
                input {
                    r#type: "checkbox",
                    checked: changed_only(),
                    class: "size-4 accent-beet-leaf-solid",
                    onchange: move |_| {
                        if !changed_only() && hide_open {
                            nav.replace(crate::Route::settings("advanced", None));
                        }
                        changed_only.toggle();
                    },
                }
                "{t.settings_advanced_changed()}"
            }
            if visible.is_empty() && current.is_some() {
                p { role: "status", class: "text-sm text-beet-text-secondary", "{t.settings_advanced_empty()}" }
            }
            for group in visible {
                {
                    let key = group.key;
                    let id = key.id();
                    let expanded = group.open(focus);
                    let scope = if key == Volume { t.settings_this_browser() } else { t.settings_scope_account() };
                    rsx! {
                        section { key: "{id}", class: "min-w-0 rounded-[12px] border border-beet-border-subtle bg-beet-surface-low",
                            h3 {
                                button {
                                    id: "settings-focus-{id}",
                                    r#type: "button",
                                    aria_expanded: if expanded { "true" } else { "false" },
                                    aria_controls: "settings-editor-{id}",
                                    class: "w-full flex items-center justify-between gap-3 min-h-[44px] p-4 sm:px-5 rounded-[12px] text-left hover:bg-beet-surface cursor-pointer scroll-mt-5",
                                    onclick: move |_| {
                                        nav.replace(crate::Route::settings("advanced", (!expanded).then_some(id)));
                                    },
                                    span { class: "flex-1 min-w-0 space-y-1",
                                        span { class: "flex flex-wrap gap-x-3 items-center justify-between",
                                            span { class: "font-semibold text-[15px]", "{group.title}" }
                                            Scope { label: scope }
                                        }
                                        span { class: "block text-[13px] text-beet-text-secondary whitespace-pre-wrap", "{group.summary}" }
                                    }
                                    if expanded { ui::IconChevronUp { size: 18 } } else { ui::IconChevronDown { size: 18 } }
                                }
                            }
                            div {
                                id: "settings-editor-{id}",
                                hidden: !expanded,
                                class: "px-4 pb-4 sm:px-5 space-y-3",
                                if expanded {
                                    match key {
                                        History => rsx! { HistoryEditor {} },
                                        Volume => rsx! { audio::PlaybackAudioPanel {} },
                                        Queue => rsx! { QueueEditor {} },
                                        Mixes(_) => rsx! {
                                            ui::settings::MixEditor {
                                                profile: profile.clone(),
                                                on_discovery_settings_changed: discovery_changed,
                                            }
                                        },
                                        Ratings => rsx! { ui::settings::RatingsEditor {} },
                                        Playback | Status => rsx! {},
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

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn account_groups_require_a_confirmed_snapshot_and_supported_server() {
        let local = |current: Option<&UserSettings>, focus| {
            groups(
                ui::Translator::default(),
                current,
                ReplayGainMode::Album,
                0.0,
                focus,
            )
            .into_iter()
            .map(|g| g.key)
            .collect::<Vec<_>>()
        };
        use SettingsFocus::*;
        let legacy = UserSettings::default();
        assert_eq!(local(None, None), vec![Volume]);
        assert_eq!(local(Some(&legacy), None), vec![Volume]);
        assert_eq!(local(Some(&legacy), Some(History)), vec![History, Volume]);
        let current = UserSettings::defaults("listener");
        assert_eq!(
            local(Some(&current), None),
            vec![History, Volume, Queue, Mixes(None), Ratings]
        );
    }

    #[test]
    fn changed_groups_compare_saved_values_by_scope() {
        let current = UserSettings {
            endless_batch_size: 12,
            scrobble_discovery_previews: true,
            ..UserSettings::defaults("listener")
        };
        let groups = groups(
            ui::Translator::default(),
            Some(&current),
            ReplayGainMode::Track,
            0.0,
            None,
        );
        let changed: Vec<_> = groups.iter().filter(|g| g.changed).map(|g| g.key).collect();
        assert_eq!(changed, vec![SettingsFocus::History, SettingsFocus::Queue]);
        assert!(groups
            .iter()
            .any(|g| !g.changed && g.open(Some(SettingsFocus::Volume))));
    }

    #[test]
    fn resetting_the_queue_only_writes_changed_safe_adjustments() {
        let saved = UserSettings {
            endless_enabled: false,
            endless_feel: "adventurous".into(),
            scrobble_discovery_previews: true,
            auto_delete_enabled: true,
            endless_batch_size: 12,
            endless_include_discovery: true,
            ..UserSettings::default()
        };
        assert_eq!(
            queue_reset(&saved),
            UpdateUserSettings {
                endless_batch_size: Some(5),
                expected_endless_batch_size: Some(12),
                ..Default::default()
            }
        );
        assert_eq!(
            queue_reset(&UserSettings::default()),
            UpdateUserSettings::default()
        );
    }

    #[test]
    fn preview_toggles_are_bound_to_the_confirmed_account_and_generation() {
        let saved = UserSettings {
            user_id: "listener".into(),
            scrobble_discovery_generation: 8,
            ..UserSettings::default()
        };
        assert_eq!(
            history_edit(&saved),
            UpdateUserSettings {
                expected_user_id: Some("listener".into()),
                expected_scrobble_discovery_generation: Some(8),
                scrobble_discovery_previews: Some(true),
                ..Default::default()
            }
        );
    }
}
