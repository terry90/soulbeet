use super::*;
use api::UserSettings;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum EditArea {
    Language,
    Continuation,
    Variety,
    History,
    BatchSize,
    Refill,
    Previews,
}

impl EditArea {
    fn for_update(edit: &UpdateUserSettings) -> Self {
        if edit.locale.is_some() {
            Self::Language
        } else if edit.scrobble_discovery_previews.is_some() {
            Self::History
        } else if edit.endless_enabled.is_some() {
            Self::Continuation
        } else if edit.endless_feel.is_some() {
            Self::Variety
        } else if edit.endless_batch_size.is_some() {
            Self::BatchSize
        } else if edit.endless_trigger_remaining.is_some() {
            Self::Refill
        } else {
            Self::Previews
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct PlaybackEdits {
    pub saving: Signal<Option<EditArea>>,
    pub save: Callback<UpdateUserSettings>,
    settings: ui::Settings,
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
        settings,
        errors,
    });
}

impl PlaybackEdits {
    /// What became of the last change of a row, for the place of its sentence. A failed one says
    /// so until the next, or until the server turns out to have it.
    fn status(self, area: EditArea, t: ui::Translator) -> Option<Element> {
        if (self.saving)() == Some(area) {
            return Some(rsx! { SettingStatus { saving: true } });
        }
        let (edit, reason) =
            (self.errors.read().iter()).find(|(edit, _)| EditArea::for_update(edit) == area).cloned()?;
        if !self.settings.get().is_some_and(|now| edit.clone().retain_changes(&now)) {
            return None;
        }
        Some(rsx! {
            SettingStatus {
                problem: t.settings_common_not_saved(),
                // There is no sentence whose room the reason could take.
                reason: if area == EditArea::Variety { String::new() } else { reason },
                on_retry: move |()| self.save.call(edit.clone()),
            }
        })
    }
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

/// Why the choices of the account cannot be changed now, in the place of the first one's sentence.
fn account_note(settings: ui::Settings, t: ui::Translator) -> Option<&'static str> {
    match settings.get() {
        Some(current) if current.supports_settings_preconditions => None,
        Some(_) => Some(t.settings_history_unsupported()),
        None if settings.is_loading() => Some(t.settings_loading()),
        None => Some(t.settings_load_failed()),
    }
}

#[component]
pub(super) fn GeneralPlayback() -> Element {
    let t = ui::use_i18n();
    let nav = use_navigator();
    let settings = use_settings();
    let player = use_player();
    let mode = player.replay_gain_mode();
    let enabled = mode != ReplayGainMode::Off;
    let method = if enabled { mode } else { audio::previous_mode() };
    let edits = use_context::<PlaybackEdits>();
    let saving = (edits.saving)().is_some();
    let note = account_note(settings, t);
    let known = settings.get().filter(|_| note.is_none());
    let continues = known.as_ref().is_some_and(|s| s.endless_enabled);
    let status = match note {
        Some(note) => Some(rsx! { p { role: "status", class: "text-[13px] leading-normal text-beet-text-secondary", "{note}" } }),
        None => edits.status(EditArea::Continuation, t),
    };
    let open = move |group: SettingsFocus| {
        nav.push(crate::Route::settings("advanced", Some(group.id())));
    };

    rsx! {
        div { id: "settings-focus-playback", tabindex: "-1", class: "scroll-mt-5",
            SettingsSection {
                title: t.palette_cat_playback(),
                SettingList {
                    SettingScope { label: t.settings_this_browser(),
                        SettingSwitchRow {
                            title: t.settings_volume_consistent(),
                            link: rsx! {
                                SettingLink {
                                    aria_label: t.settings_advanced_volume(),
                                    showing: audio::replaygain_mode_label(mode, t),
                                    or: audio::replaygain_mode_label(if enabled { ReplayGainMode::Off } else { method }, t),
                                    onclick: move |()| open(SettingsFocus::Volume),
                                }
                            },
                            Toggle {
                                on: enabled,
                                on_class: "bg-beet-leaf-solid",
                                aria_label: t.settings_volume_consistent(),
                                onclick: move |_| audio::set_mode(player, if enabled { ReplayGainMode::Off } else { audio::previous_mode() }),
                            }
                        }
                    }
                    SettingScope { label: t.settings_scope_account(),
                        SettingSwitchRow {
                            title: t.settings_endless_continuation_label(),
                            detail: rsx! {
                                InPlaceOf {
                                    sentence: t.settings_endless_continuation_description(),
                                    status,
                                    late: saving || settings.is_loading(),
                                }
                            },
                            link: rsx! {
                                SettingLink {
                                    aria_label: t.settings_advanced_queue(),
                                    showing: t.settings_advanced_queue(),
                                    onclick: move |()| open(SettingsFocus::Queue),
                                }
                            },
                            Toggle {
                                on: continues,
                                unknown: known.is_none(),
                                held: saving || known.is_none(),
                                on_class: "bg-beet-leaf-solid",
                                aria_label: t.settings_endless_continuation_label(),
                                onclick: move |_| edits.save.call(UpdateUserSettings {
                                    endless_enabled: Some(!continues),
                                    ..Default::default()
                                }),
                            }
                        }
                        SettingChoiceRow {
                            title: t.settings_endless_feel_label(),
                            held: !continues,
                            status: edits.status(EditArea::Variety, t),
                            late: saving,
                            SegmentedControl {
                                aria_label: t.settings_endless_feel_label(),
                                held: saving || !continues,
                                value: known.map(|s| s.endless_feel).unwrap_or_default(),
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
        ScopeLabel { label: t.settings_scope_account() }
        div { class: "-mx-4 sm:-mx-5 divide-y divide-beet-border-subtle border-t border-beet-border-subtle",
            SettingRow {
                div {
                    p { class: "text-[14px] font-medium", "{t.settings_endless_batch_size()}" }
                    InPlaceOf { sentence: t.settings_endless_batch_size_hint(), status: edits.status(EditArea::BatchSize, t), late: saving }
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
                    InPlaceOf { sentence: t.settings_endless_refill_trigger_hint(), status: edits.status(EditArea::Refill, t), late: saving }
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
                        InPlaceOf { sentence: t.settings_endless_include_discovery_description(), status: edits.status(EditArea::Previews, t), late: saving }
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
        if !values.is_empty() {
            Restore {
                key: "{current.endless_batch_size}-{current.endless_trigger_remaining}-{current.endless_include_discovery}",
                question: t.settings_advanced_reset_account(),
                values,
                disabled: saving,
                on_restore: move |_| edits.save.call(reset.clone()),
            }
        }
    }
}

#[component]
pub(super) fn Restore(
    question: &'static str,
    values: Vec<String>,
    #[props(default)] disabled: bool,
    on_restore: EventHandler<()>,
) -> Element {
    let t = ui::use_i18n();
    let mut review = use_signal(|| false);
    rsx! {
        if review() {
            div { class: "p-4 space-y-2 text-[14px] rounded-[12px] border border-beet-border-default",
                p { class: "font-medium", "{question}" }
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
            summary: t.settings_queue_summary(s.endless_batch_size, s.endless_trigger_remaining),
            changed: s.endless_include_discovery || queue_reset(s) != UpdateUserSettings::default(),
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
pub(super) fn AdvancedPanel(#[props(default)] focus: Option<SettingsFocus>) -> Element {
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
    rsx! {
        section { class: "min-w-0 space-y-3",
            div { class: "flex flex-wrap items-center justify-between gap-2",
                h2 { class: "max-lg:sr-only text-[16px] font-semibold tracking-[-0.015em] font-display", "{t.settings_tab_advanced()}" }
                label { class: "flex items-center justify-between gap-3 max-lg:w-full text-[14px] lg:text-[13px] lg:text-beet-text-secondary cursor-pointer",
                    "{t.settings_advanced_changed()}"
                    Toggle {
                        on: changed_only(),
                        aria_label: t.settings_advanced_changed(),
                        on_class: "bg-beet-leaf-solid",
                        onclick: move |_| {
                            if !changed_only() && hide_open {
                                nav.replace(crate::Route::settings("advanced", None));
                            }
                            changed_only.toggle();
                        },
                    }
                }
            }
            if visible.is_empty() && current.is_some() {
                p { role: "status", class: "py-4 text-sm text-beet-text-secondary", "{t.settings_advanced_empty()}" }
            } else {
                SettingList {
                    for group in visible {
                        {
                            let key = group.key;
                            let id = key.id();
                            let expanded = group.open(focus);
                            rsx! {
                                section { key: "{id}", class: "min-w-0",
                                    h3 {
                                        button {
                                            id: "settings-focus-{id}",
                                            r#type: "button",
                                            aria_expanded: if expanded { "true" } else { "false" },
                                            aria_controls: "settings-editor-{id}",
                                            class: "w-full flex items-center gap-3 min-h-[64px] px-4 py-3 sm:px-5 text-left hover:bg-beet-surface focus-visible:outline-offset-[-2px] cursor-pointer scroll-mt-5",
                                            onclick: move |_| {
                                                nav.replace(crate::Route::settings("advanced", (!expanded).then_some(id)));
                                            },
                                            span { class: "text-beet-text-secondary shrink-0", aria_hidden: "true",
                                                match key {
                                                    History => rsx! { ui::IconClock { size: 18 } },
                                                    Volume => rsx! { ui::IconVolume2 { size: 18 } },
                                                    Queue => rsx! { ui::IconListMusic { size: 18 } },
                                                    Ratings => rsx! { ui::IconStar { size: 18 } },
                                                    _ => rsx! {},
                                                }
                                            }
                                            span { class: "flex flex-col sm:flex-row sm:items-center justify-between min-w-0 flex-1 gap-y-1 gap-x-4",
                                                span { class: "text-[14px] font-medium text-beet-text-primary", "{group.title}" }
                                                if !expanded && !group.summary.is_empty() {
                                                    span { class: "text-[13px] text-beet-text-secondary sm:text-right", "{group.summary}" }
                                                }
                                            }
                                            span { class: "shrink-0 text-beet-text-tertiary",
                                                if expanded { ui::IconChevronUp { size: 16 } } else { ui::IconChevronDown { size: 16 } }
                                            }
                                        }
                                    }
                                    div {
                                        id: "settings-editor-{id}",
                                        hidden: !expanded,
                                        class: "px-4 sm:px-5 space-y-3 [&>:last-child:not(:only-child)]:mb-4",
                                        class: if matches!(key, History | Ratings) { "pb-5" },
                                        if expanded {
                                            match key {
                                                History => rsx! { HistoryEditor {} },
                                                Volume => rsx! { audio::PlaybackAudioPanel {} },
                                                Queue => rsx! { QueueEditor {} },
                                                Ratings => rsx! { ui::settings::RatingsEditor {} },
                                                Playback | Status | Mixes(_) | OneStar => rsx! {},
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
            vec![History, Volume, Queue, Ratings]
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
