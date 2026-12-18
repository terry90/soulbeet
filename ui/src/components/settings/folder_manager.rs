use std::future::Future;
use std::ops::RangeInclusive;

use api::models::folder::Folder;
use api::models::user_settings::{
    ArchivalUpgradeMode, LossyFallback, LIFETIME_DAYS, PROMOTE_THRESHOLDS, TRACK_COUNTS,
};
use api::{create_user_folder, get_user_folder, update_folder, UserSettings};
use dioxus::prelude::*;
use serde_json::Value;
use shared::library_import::{LibraryImportBatch, LibraryImportMode};
use shared::recommendation::DiscoveryProfile;

use super::library_import_modal::LibraryImportModal;
use super::panel::{
    BadgeTone, LoadError, Loading, Messages, NumberStepper, SecretInput, SegmentOption,
    SegmentedControl, SettingBadge, SettingList, SettingRow, SettingsSection,
    FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS, PRIMARY_BUTTON_CLASS, SECONDARY_BUTTON_CLASS,
    SETTINGS_INPUT_CLASS,
};
use super::save_setting::{typed_number, SettingSaver};
use super::toggle::{save_switch, Toggle};
use crate::auth::use_auth;
use crate::components::error_display::current_translator;
use crate::{friendly_error, use_i18n, IconLibrary, IconSparkles};

fn save_toggle_with_feedback<F>(
    on: Signal<bool>,
    error: Signal<String>,
    saved_notice: Signal<String>,
    busy: Signal<bool>,
    settings_ctx: Option<crate::Settings>,
    save: impl FnOnce(bool) -> F + 'static,
) where
    F: Future<Output = Result<UserSettings, ServerFnError>> + 'static,
{
    save_toggle_with_callback(on, error, saved_notice, busy, settings_ctx, None, save);
}

fn save_toggle_with_callback<F>(
    on: Signal<bool>,
    error: Signal<String>,
    mut saved_notice: Signal<String>,
    mut busy: Signal<bool>,
    settings_ctx: Option<crate::Settings>,
    on_saved: Option<EventHandler<()>>,
    save: impl FnOnce(bool) -> F + 'static,
) where
    F: Future<Output = Result<UserSettings, ServerFnError>> + 'static,
{
    if *busy.peek() {
        return;
    }
    busy.set(true);
    saved_notice.set(String::new());
    spawn(async move {
        let ok = save_switch(on, error, move |val| async move {
            let res = save(val).await;
            if let (Ok(ref s), Some(mut ctx)) = (&res, settings_ctx) {
                ctx.set(s.clone());
            }
            res
        })
        .await;
        if ok {
            saved_notice.set(current_translator().settings_saved().to_string());
            if let Some(cb) = on_saved {
                cb.call(());
            }
        }
        busy.set(false);
    });
}

/// The numbers typed for the Safe, Mix and Wild profiles as the JSON object the server stores, or
/// why one of them cannot be saved. `what` names the number in that reason.
fn typed_per_profile(
    what: &str,
    range: RangeInclusive<i64>,
    [safe, mix, wild]: [String; 3],
) -> Result<String, String> {
    let t = current_translator();
    let mix_label = if t.locale() == soulbeet_i18n::Locale::En {
        "Mix"
    } else {
        t.settings_discovery_profile_mix_title()
    };
    let read = |label: &str, text: &str| {
        typed_number(
            text,
            &t.settings_discovery_profile_metric_subject(label, what),
            range.clone(),
        )
    };
    Ok(serde_json::json!({
        "Conservative": read(t.settings_discovery_profile_safe_title(), &safe)?,
        "Balanced": read(mix_label, &mix)?,
        "Adventurous": read(t.settings_discovery_profile_wild_title(), &wild)?,
    })
    .to_string())
}

fn show_profile(
    json: &str,
    profile: &str,
    mut field: Signal<String>,
    read: fn(&Value) -> Option<String>,
) {
    let map = serde_json::from_str::<Value>(json).ok();
    if let Some(text) = map.as_ref().and_then(|m| m.get(profile)).and_then(read) {
        field.set(text);
    }
}

fn name_text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn number_text(value: &Value) -> Option<String> {
    value.as_i64().map(|n| n.to_string())
}

fn profile_value(
    json: &str,
    profile: &str,
    read: fn(&Value) -> Option<String>,
    fallback: &str,
) -> String {
    serde_json::from_str::<Value>(json)
        .ok()
        .and_then(|m| m.get(profile).and_then(read))
        .unwrap_or_else(|| fallback.to_string())
}

#[derive(Clone, PartialEq)]
struct FolderSettingsSnapshot {
    accept_shares: bool,
    auto_delete_enabled: bool,
    external_rating_sync_enabled: bool,
    discovery_promote_threshold: String,
    listenbrainz_username: String,
    listenbrainz_token: String,
    listenbrainz_publish_feedback: bool,
    deezer_recommendations: bool,
    lossy_fallback: LossyFallback,
    archival_upgrade_mode: ArchivalUpgradeMode,
    discovery_enabled: bool,
    discovery_seasonal_enabled: bool,
    discovery_skip_live_recordings: bool,
    discovery_profiles: String,
    pl_name_safe: String,
    pl_name_mix: String,
    pl_name_wild: String,
    tc_safe: String,
    tc_mix: String,
    tc_wild: String,
    lt_safe: String,
    lt_mix: String,
    lt_wild: String,
}

impl FolderSettingsSnapshot {
    fn from_settings(s: &UserSettings) -> Self {
        let [safe, mix, wild] = DiscoveryProfile::NAMES;
        Self {
            accept_shares: s.accept_shares,
            auto_delete_enabled: s.auto_delete_enabled,
            external_rating_sync_enabled: s.external_rating_sync_enabled,
            discovery_promote_threshold: s.discovery_promote_threshold.to_string(),
            listenbrainz_username: s.listenbrainz_username.clone().unwrap_or_default(),
            listenbrainz_token: s.listenbrainz_token.clone().unwrap_or_default(),
            listenbrainz_publish_feedback: s.listenbrainz_publish_feedback,
            deezer_recommendations: s.deezer_recommendations,
            lossy_fallback: s.lossy_fallback,
            archival_upgrade_mode: s.archival_upgrade_mode,
            discovery_enabled: s.discovery_enabled,
            discovery_seasonal_enabled: s.discovery_seasonal_enabled,
            discovery_skip_live_recordings: s.discovery_skip_live_recordings,
            discovery_profiles: s.discovery_profiles.clone(),
            pl_name_safe: profile_value(&s.discovery_playlist_name, safe, name_text, "Comfort Zone"),
            pl_name_mix: profile_value(&s.discovery_playlist_name, mix, name_text, "Fresh Picks"),
            pl_name_wild: profile_value(&s.discovery_playlist_name, wild, name_text, "Deep Cuts"),
            tc_safe: profile_value(&s.discovery_track_count, safe, number_text, "10"),
            tc_mix: profile_value(&s.discovery_track_count, mix, number_text, "10"),
            tc_wild: profile_value(&s.discovery_track_count, wild, number_text, "10"),
            lt_safe: profile_value(&s.discovery_lifetime_days, safe, number_text, "7"),
            lt_mix: profile_value(&s.discovery_lifetime_days, mix, number_text, "7"),
            lt_wild: profile_value(&s.discovery_lifetime_days, wild, number_text, "7"),
        }
    }
}

/// The names of the backends among `enabled` whose files are lossy only, as one text; None when
/// there is none.
fn lossy_names<'a>(enabled: impl Iterator<Item = &'a str>) -> Option<String> {
    let names: Vec<&str> = enabled
        .filter_map(shared::backends::meta)
        .filter(|m| m.delivery == shared::backends::Delivery::LossyOnly)
        .map(|m| m.name)
        .collect();
    (!names.is_empty()).then(|| names.join(current_translator().settings_common_list_or()))
}

fn lossy_label(choice: LossyFallback) -> &'static str {
    let t = current_translator();
    match choice {
        LossyFallback::Never => t.settings_quality_lossy_never(),
        LossyFallback::Ask => t.settings_quality_lossy_ask(),
        LossyFallback::Auto => t.settings_quality_lossy_auto(),
    }
}

fn archival_mode_label(mode: ArchivalUpgradeMode) -> &'static str {
    let t = current_translator();
    match mode {
        ArchivalUpgradeMode::Off => t.settings_quality_flac_off(),
        ArchivalUpgradeMode::KeptOnly => t.settings_quality_flac_kept(),
        ArchivalUpgradeMode::AllLossy => t.settings_quality_flac_all(),
    }
}

fn archival_mode_hint(mode: ArchivalUpgradeMode) -> &'static str {
    let t = current_translator();
    match mode {
        ArchivalUpgradeMode::Off => t.settings_quality_flac_hint_off(),
        ArchivalUpgradeMode::KeptOnly => t.settings_quality_flac_hint_kept(),
        ArchivalUpgradeMode::AllLossy => t.settings_quality_flac_hint_all(),
    }
}

/// Library & Quality settings: personal music library folder, download quality & FLAC upgrades,
/// household sharing, and external Subsonic client rating compatibility.
#[component]
pub fn LibrarySettingsPanel(
    #[props(default)] on_import_started: Option<EventHandler<LibraryImportBatch>>,
    #[props(default)] on_open_upgrades: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();

    let mut folder = use_signal(|| None::<Folder>);
    let mut folder_loading = use_signal(|| true);
    let mut editing = use_signal(|| false);
    let mut saving_folder = use_signal(|| false);
    let mut folder_name = use_signal(String::new);
    let mut folder_path = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut success_msg = use_signal(String::new);
    let mut import_modal_open = use_signal(|| false);
    let mut import_modal_mode = use_signal(|| None::<LibraryImportMode>);

    let lossy_backends = use_resource(move || async move {
        let backends = auth
            .call(api::get_backends())
            .await
            .map(|b| b.download)
            .unwrap_or_default();
        lossy_names(backends.iter().map(|b| b.id.as_str()))
    });

    let mut settings_resource =
        use_resource(move || async move { auth.call(api::get_user_settings()).await });

    let fetch_folder = move || async move {
        match auth.call(get_user_folder()).await {
            Ok(fetched) => {
                if let Some(ref f) = fetched {
                    folder_name.set(f.name.clone());
                    folder_path.set(f.path.clone());
                }
                folder.set(fetched);
            }
            Err(e) => error.set(friendly_error(&e)),
        }
        folder_loading.set(false);
    };

    use_future(move || async move {
        fetch_folder().await;
    });

    let handle_save_folder = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving_folder.peek() {
            return;
        }
        error.set(String::new());
        success_msg.set(String::new());

        let name = folder_name().trim().to_string();
        let path = folder_path().trim().to_string();
        if name.is_empty() || path.is_empty() {
            error.set(t.settings_library_folder_required().to_string());
            return;
        }

        saving_folder.set(true);
        let existing_id = folder.peek().as_ref().map(|f| f.id.clone());
        spawn(async move {
            let result = if let Some(id) = existing_id {
                auth.call(update_folder(id, name, path)).await
            } else {
                auth.call(create_user_folder(name, path))
                    .await
                    .map(|_| ())
            };
            match result {
                Ok(()) => {
                    success_msg.set(t.settings_library_folder_saved().to_string());
                    editing.set(false);
                    fetch_folder().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving_folder.set(false);
        });
    };

    let current_folder = folder.read().clone();
    let show_form = editing() || (!folder_loading() && current_folder.is_none());

    let folder_badge = if folder_loading() {
        rsx! { SettingBadge { label: t.settings_common_loading(), tone: BadgeTone::Muted } }
    } else if current_folder.is_some() {
        rsx! { SettingBadge { label: t.settings_status_ready(), tone: BadgeTone::Leaf, dot: true } }
    } else {
        rsx! { SettingBadge { label: t.settings_status_setup_needed(), tone: BadgeTone::Gold, dot: true } }
    };

    rsx! {
        div { class: "space-y-8",
            SettingsSection {
                title: t.settings_library_title(),
                header_right: Some(folder_badge),
                Messages { error: error(), success: success_msg() }
                SettingList {
                    if folder_loading() {
                        SettingRow { Loading {} }
                    } else if show_form {
                        SettingRow { stack: true,
                            p { class: "text-[13px] leading-[1.45] text-beet-text-secondary",
                                "{t.settings_library_folder_intro()}"
                            }
                            form {
                                method: "post",
                                class: "space-y-4",
                                onsubmit: handle_save_folder,
                                div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                                    div {
                                        label { r#for: "library-folder-name", class: LABEL_CLASS, "{t.settings_library_name_label()}" }
                                        input {
                                            id: "library-folder-name",
                                            r#type: "text",
                                            class: SETTINGS_INPUT_CLASS,
                                            value: "{folder_name}",
                                            oninput: move |e| folder_name.set(e.value()),
                                            placeholder: t.settings_library_name_placeholder(),
                                        }
                                    }
                                    div {
                                        label { r#for: "library-folder-path", class: LABEL_CLASS, "{t.settings_library_path_label()}" }
                                        input {
                                            id: "library-folder-path",
                                            r#type: "text",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            class: "{SETTINGS_INPUT_CLASS} tabular-nums-mono",
                                            value: "{folder_path}",
                                            oninput: move |e| folder_path.set(e.value()),
                                            placeholder: "/music/alice",
                                        }
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2.5",
                                    button {
                                        r#type: "submit",
                                        disabled: saving_folder(),
                                        class: PRIMARY_BUTTON_CLASS,
                                        if saving_folder() {
                                            "{t.settings_common_saving()}"
                                        } else if current_folder.is_some() {
                                            "{t.settings_library_save_changes()}"
                                        } else {
                                            "{t.settings_library_set_folder()}"
                                        }
                                    }
                                    if let Some(existing) = current_folder.clone() {
                                        button {
                                            r#type: "button",
                                            disabled: saving_folder(),
                                            class: FORM_SECONDARY_BUTTON_CLASS,
                                            onclick: move |_| {
                                                folder_name.set(existing.name.clone());
                                                folder_path.set(existing.path.clone());
                                                error.set(String::new());
                                                editing.set(false);
                                            },
                                            "{t.settings_cancel()}"
                                        }
                                    }
                                }
                            }
                            if current_folder.is_none() {
                                p { class: "text-[12.5px] leading-[1.45] text-beet-text-tertiary pt-1",
                                    "{t.settings_library_existing_files_hint()}"
                                }
                            }
                        }
                    } else if let Some(existing) = current_folder.clone() {
                        SettingRow { stack: true,
                            div { class: "flex flex-col gap-4",
                                div { class: "min-w-0 space-y-2",
                                    div { class: "text-[15px] font-semibold text-beet-text-primary font-display leading-snug",
                                        "{existing.name}"
                                    }
                                    div { class: "inline-flex items-center gap-2 h-8 px-2.5 rounded-[8px] bg-beet-sunken border border-beet-border-subtle text-[12px] tabular-nums-mono text-beet-text-secondary max-w-full",
                                        IconLibrary { size: 13 }
                                        span { class: "truncate", "{existing.path}" }
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2",
                                    button {
                                        r#type: "button",
                                        class: PRIMARY_BUTTON_CLASS,
                                        onclick: move |_| {
                                            error.set(String::new());
                                            import_modal_mode.set(None);
                                            import_modal_open.set(true);
                                        },
                                        IconLibrary { size: 15 }
                                        span { "{t.settings_import_title()}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: FORM_SECONDARY_BUTTON_CLASS,
                                        onclick: move |_| {
                                            error.set(String::new());
                                            import_modal_mode.set(Some(LibraryImportMode::EnrichInPlace));
                                            import_modal_open.set(true);
                                        },
                                        IconSparkles { size: 15 }
                                        span { "{t.settings_library_enrich_btn()}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: FORM_SECONDARY_BUTTON_CLASS,
                                        onclick: move |_| {
                                            folder_name.set(existing.name.clone());
                                            folder_path.set(existing.path.clone());
                                            error.set(String::new());
                                            success_msg.set(String::new());
                                            editing.set(true);
                                        },
                                        "{t.settings_library_edit_folder_btn()}"
                                    }
                                }
                            }
                        }
                    }
                }
                LibraryImportModal {
                    open: import_modal_open,
                    initial_mode: import_modal_mode(),
                    on_started: move |batch: LibraryImportBatch| {
                        if let Some(handler) = on_import_started {
                            handler.call(batch);
                        } else {
                            let units = t.settings_import_units(batch.total_units);
                            let msg = if batch.mode == LibraryImportMode::EnrichInPlace {
                                t.settings_library_started_enrichment(units)
                            } else {
                                t.settings_library_started_import(units)
                            };
                            success_msg.set(msg);
                            error.set(String::new());
                        }
                    },
                }
            }

            match &*settings_resource.read() {
                None => rsx! {
                    SettingsSection { title: t.settings_quality_title(),
                        SettingList { SettingRow { Loading {} } }
                    }
                },
                Some(Err(e)) => rsx! {
                    SettingsSection { title: t.settings_quality_title(),
                        SettingList {
                            SettingRow { stack: true,
                                LoadError { message: friendly_error(e), on_retry: move |_| settings_resource.restart() }
                            }
                        }
                    }
                },
                Some(Ok(settings)) => rsx! {
                    LibraryBehaviorForm {
                        initial: FolderSettingsSnapshot::from_settings(settings),
                        settings_resource,
                        lossy_backend_names: lossy_backends.read().as_ref().and_then(|v| v.clone()),
                        on_open_upgrades,
                    }
                },
            }
        }
    }
}

#[component]
fn LibraryBehaviorForm(
    initial: FolderSettingsSnapshot,
    settings_resource: Resource<Result<UserSettings, ServerFnError>>,
    lossy_backend_names: Option<String>,
    on_open_upgrades: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let settings_ctx = try_use_context::<crate::Settings>();

    let mut accept_shares = use_signal(|| initial.accept_shares);
    let accept_shares_busy = use_signal(|| false);
    let mut auto_delete_enabled = use_signal(|| initial.auto_delete_enabled);
    let auto_delete_busy = use_signal(|| false);
    let mut external_rating_sync_enabled = use_signal(|| initial.external_rating_sync_enabled);
    let external_rating_sync_busy = use_signal(|| false);
    let mut discovery_promote_threshold =
        use_signal(|| initial.discovery_promote_threshold.clone());
    let mut lossy_fallback = use_signal(|| initial.lossy_fallback);
    let mut archival_upgrade_mode = use_signal(|| initial.archival_upgrade_mode);
    let behavior_error = use_signal(String::new);
    let behavior_saved = use_signal(String::new);

    let mut last_synced = use_signal(|| initial.clone());
    use_effect(use_reactive(&initial, move |next| {
        if *last_synced.peek() != next {
            last_synced.set(next.clone());
            accept_shares.set(next.accept_shares);
            auto_delete_enabled.set(next.auto_delete_enabled);
            external_rating_sync_enabled.set(next.external_rating_sync_enabled);
            discovery_promote_threshold.set(next.discovery_promote_threshold);
            lossy_fallback.set(next.lossy_fallback);
            archival_upgrade_mode.set(next.archival_upgrade_mode);
        }
    }));

    let behavior_saver = SettingSaver {
        stored: settings_resource,
        error: behavior_error,
        saved: None,
        auth: None,
    }
    .with_saved(behavior_saved)
    .with_auth(auth);

    let sync_ctx = move |s: &UserSettings| {
        if let Some(mut ctx) = settings_ctx {
            ctx.set(s.clone());
        }
    };
    let show_threshold = move |s: &UserSettings| {
        discovery_promote_threshold.set(s.discovery_promote_threshold.to_string());
        sync_ctx(s);
    };
    let show_lossy = move |s: &UserSettings| {
        lossy_fallback.set(s.lossy_fallback);
        sync_ctx(s);
    };
    let show_archival = move |s: &UserSettings| {
        archival_upgrade_mode.set(s.archival_upgrade_mode);
        sync_ctx(s);
    };

    let current_mode = archival_upgrade_mode();
    let hint_strip_cls = if current_mode == ArchivalUpgradeMode::AllLossy {
        "bg-beet-leaf-surface/60 border-beet-leaf-solid/25 text-beet-text-primary"
    } else {
        "bg-beet-surface border-beet-border-subtle text-beet-text-secondary"
    };

    let header_badge = if !behavior_saved().is_empty() {
        rsx! { SettingBadge { label: t.settings_saved(), tone: BadgeTone::Leaf, dot: true } }
    } else {
        rsx! { SettingBadge { label: t.settings_endless_synced(), tone: BadgeTone::Leaf } }
    };

    rsx! {
        // Downloads & Audio Quality
        SettingsSection {
            title: t.settings_quality_title(),
            header_right: Some(header_badge),
            Messages { error: behavior_error() }
            SettingList {
                if let Some(names) = lossy_backend_names.as_deref() {
                    SettingRow { stack: true,
                        div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                            div { class: "min-w-0 flex-1 space-y-1",
                                p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                    "{t.settings_quality_lossy_title()}"
                                }
                                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                    "{t.settings_quality_lossy_desc(names)}"
                                }
                            }
                            SegmentedControl {
                                aria_label: t.settings_quality_lossy_aria(names),
                                value: lossy_fallback().as_str().to_string(),
                                full_width_mobile: true,
                                options: LossyFallback::ALL
                                    .into_iter()
                                    .map(|c| SegmentOption::new(c.as_str(), lossy_label(c)))
                                    .collect(),
                                on_change: move |val: String| {
                                    let parsed = LossyFallback::parse(&val);
                                    if let Some(choice) = parsed {
                                        lossy_fallback.set(choice);
                                    }
                                    let change = parsed
                                        .map(|choice| api::UpdateUserSettings {
                                            lossy_fallback: Some(choice),
                                            ..Default::default()
                                        })
                                        .ok_or_else(|| t.settings_quality_lossy_invalid().to_string());
                                    behavior_saver.save(change, show_lossy)
                                },
                            }
                        }
                    }
                }

                // Automatic FLAC Upgrades (3-mode selector)
                SettingRow { stack: true,
                    div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                        div { class: "min-w-0 flex-1 space-y-1",
                            div { class: "flex items-center gap-2 flex-wrap",
                                p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                    "{t.settings_quality_flac_title()}"
                                }
                                SettingBadge { label: t.settings_quality_flac_badge(), tone: BadgeTone::Leaf, mono: true }
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_quality_flac_desc()}"
                            }
                        }
                        SegmentedControl {
                            aria_label: t.settings_quality_flac_title(),
                            value: current_mode.as_str().to_string(),
                            full_width_mobile: true,
                            options: ArchivalUpgradeMode::ALL
                                .into_iter()
                                .map(|m| SegmentOption::new(m.as_str(), archival_mode_label(m)))
                                .collect(),
                            on_change: move |val: String| {
                                let parsed = ArchivalUpgradeMode::parse(&val);
                                if let Some(mode) = parsed {
                                    archival_upgrade_mode.set(mode);
                                }
                                let change = parsed
                                    .map(|mode| api::UpdateUserSettings {
                                        archival_upgrade_mode: Some(mode),
                                        ..Default::default()
                                    })
                                    .ok_or_else(|| t.settings_quality_flac_invalid().to_string());
                                behavior_saver.save(change, show_archival)
                            },
                        }
                    }
                    div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-2.5 px-3.5 py-2.5 rounded-[8px] border text-[12.5px] leading-[1.45] {hint_strip_cls}",
                        span { "{archival_mode_hint(current_mode)}" }
                        if let Some(open_upgrades) = on_open_upgrades {
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 text-[12.5px] font-medium text-beet-leaf-text hover:underline underline-offset-4 cursor-pointer shrink-0 self-start sm:self-center",
                                onclick: move |_| open_upgrades.call(()),
                                span { "{t.settings_quality_view_queue()}" }
                                svg { width: "13", height: "13", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                                    path { d: "M5 12h14" }
                                    path { d: "m12 5 7 7-7 7" }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Sharing & External Clients
        SettingsSection {
            title: t.settings_sharing_title(),
            SettingList {
                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.settings_sharing_accept_title()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{t.settings_sharing_accept_desc()}"
                        }
                    }
                    Toggle {
                        on: accept_shares(),
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_sharing_accept_aria(),
                        disabled: accept_shares_busy(),
                        onclick: move |_| save_toggle_with_feedback(
                            accept_shares,
                            behavior_error,
                            behavior_saved,
                            accept_shares_busy,
                            settings_ctx,
                            move |on| {
                                auth.call(api::update_user_settings(api::UpdateUserSettings {
                                    accept_shares: Some(on),
                                    ..Default::default()
                                }))
                            },
                        ),
                    }
                }

                SettingRow {
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                            "{t.settings_sharing_ext_ratings_title()}"
                        }
                        p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                            "{t.settings_sharing_ext_ratings_desc()}"
                        }
                    }
                    Toggle {
                        on: external_rating_sync_enabled(),
                        on_class: "bg-beet-leaf-solid",
                        aria_label: t.settings_sharing_ext_ratings_aria(),
                        disabled: external_rating_sync_busy(),
                        onclick: move |_| save_toggle_with_feedback(
                            external_rating_sync_enabled,
                            behavior_error,
                            behavior_saved,
                            external_rating_sync_busy,
                            settings_ctx,
                            move |on| {
                                auth.call(api::update_user_settings(api::UpdateUserSettings {
                                    external_rating_sync_enabled: Some(on),
                                    ..Default::default()
                                }))
                            },
                        ),
                    }
                }

                if external_rating_sync_enabled() {
                    SettingRow { stack: true,
                        div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3 xl:gap-5",
                            div { class: "min-w-0 flex-1 space-y-1",
                                p {
                                    id: "discovery-promote-threshold",
                                    class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                    "{t.settings_sharing_promote_threshold_title()}"
                                }
                                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                    "{t.settings_sharing_promote_threshold_desc()}"
                                }
                            }
                            SegmentedControl {
                                aria_label: t.settings_sharing_promote_threshold_aria(),
                                value: discovery_promote_threshold(),
                                full_width_mobile: true,
                                options: (*PROMOTE_THRESHOLDS.start()..=*PROMOTE_THRESHOLDS.end())
                                    .map(|n| {
                                        let label = if n == 5 {
                                            "5★".to_string()
                                        } else {
                                            format!("{n}★+")
                                        };
                                        SegmentOption::new(n.to_string(), label)
                                    })
                                    .collect(),
                                on_change: move |val: String| {
                                    discovery_promote_threshold.set(val.clone());
                                    let change = val
                                        .parse::<u8>()
                                        .ok()
                                        .filter(|n| PROMOTE_THRESHOLDS.contains(n))
                                        .map(|n| api::UpdateUserSettings {
                                            discovery_promote_threshold: Some(n),
                                            ..Default::default()
                                        })
                                        .ok_or_else(|| t.settings_sharing_promote_threshold_invalid().to_string());
                                    behavior_saver.save(change, show_threshold)
                                },
                            }
                        }
                    }

                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_sharing_auto_delete_title()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_sharing_auto_delete_desc()}"
                            }
                        }
                        Toggle {
                            on: auto_delete_enabled(),
                            on_class: "bg-beet-crimson-solid",
                            aria_label: t.settings_sharing_auto_delete_aria(),
                            disabled: auto_delete_busy(),
                            onclick: move |_| save_toggle_with_feedback(
                                auto_delete_enabled,
                                behavior_error,
                                behavior_saved,
                                auto_delete_busy,
                                settings_ctx,
                                move |on| {
                                    auth.call(api::update_user_settings(api::UpdateUserSettings {
                                        auto_delete_enabled: Some(on),
                                        ..Default::default()
                                    }))
                                },
                            ),
                        }
                    }
                }
            }
        }
    }
}

/// Discovery & Taste settings: master toggles, redesigned single-layer Discovery Playlist cards
/// with aligned 40px name inputs and numeric steppers, recommendation sources, and Taste DNA link.
#[component]
pub fn DiscoverySettingsPanel(
    #[props(default)] on_discovery_settings_changed: Option<EventHandler<()>>,
    #[props(default)] on_open_discover: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut settings_resource =
        use_resource(move || async move { auth.call(api::get_user_settings()).await });
    let folder_resource = use_resource(move || async move { auth.call(get_user_folder()).await });

    let missing_folder = matches!(&*folder_resource.read(), Some(Ok(None)));

    let body = match &*settings_resource.read() {
        None => rsx! {
            SettingsSection { title: t.settings_discovery_title(),
                SettingList { SettingRow { Loading {} } }
            }
        },
        Some(Err(e)) => rsx! {
            SettingsSection { title: t.settings_discovery_title(),
                SettingList {
                    SettingRow { stack: true,
                        LoadError { message: friendly_error(e), on_retry: move |_| settings_resource.restart() }
                    }
                }
            }
        },
        Some(Ok(settings)) => rsx! {
            DiscoverySettingsForm {
                initial: FolderSettingsSnapshot::from_settings(settings),
                settings_resource,
                show_missing_folder_warning: missing_folder,
                on_discovery_settings_changed,
                on_open_discover,
            }
        },
    };
    body
}

#[component]
fn DiscoverySettingsForm(
    initial: FolderSettingsSnapshot,
    settings_resource: Resource<Result<UserSettings, ServerFnError>>,
    show_missing_folder_warning: bool,
    on_discovery_settings_changed: Option<EventHandler<()>>,
    on_open_discover: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let settings_ctx = try_use_context::<crate::Settings>();

    let mut lb_username = use_signal(|| initial.listenbrainz_username.clone());
    let mut lb_token = use_signal(|| initial.listenbrainz_token.clone());
    let mut lb_publish_feedback = use_signal(|| initial.listenbrainz_publish_feedback);
    let lb_publish_feedback_busy = use_signal(|| false);
    let mut deezer_recommendations = use_signal(|| initial.deezer_recommendations);
    let deezer_recommendations_busy = use_signal(|| false);
    let discovery_error = use_signal(String::new);
    let discovery_saved = use_signal(String::new);

    let mut discovery_enabled = use_signal(|| initial.discovery_enabled);
    let discovery_enabled_busy = use_signal(|| false);
    let mut discovery_seasonal_enabled = use_signal(|| initial.discovery_seasonal_enabled);
    let discovery_seasonal_enabled_busy = use_signal(|| false);
    let mut skip_live = use_signal(|| initial.discovery_skip_live_recordings);
    let skip_live_busy = use_signal(|| false);
    let mut discovery_profiles = use_signal(|| initial.discovery_profiles.clone());
    let mut pl_name_safe = use_signal(|| initial.pl_name_safe.clone());
    let mut pl_name_mix = use_signal(|| initial.pl_name_mix.clone());
    let mut pl_name_wild = use_signal(|| initial.pl_name_wild.clone());
    let mut tc_safe = use_signal(|| initial.tc_safe.clone());
    let mut tc_mix = use_signal(|| initial.tc_mix.clone());
    let mut tc_wild = use_signal(|| initial.tc_wild.clone());
    let mut lt_safe = use_signal(|| initial.lt_safe.clone());
    let mut lt_mix = use_signal(|| initial.lt_mix.clone());
    let mut lt_wild = use_signal(|| initial.lt_wild.clone());

    let mut last_synced = use_signal(|| initial.clone());
    use_effect(use_reactive(&initial, move |next| {
        if *last_synced.peek() != next {
            last_synced.set(next.clone());
            lb_username.set(next.listenbrainz_username);
            lb_token.set(next.listenbrainz_token);
            lb_publish_feedback.set(next.listenbrainz_publish_feedback);
            deezer_recommendations.set(next.deezer_recommendations);
            discovery_enabled.set(next.discovery_enabled);
            discovery_seasonal_enabled.set(next.discovery_seasonal_enabled);
            skip_live.set(next.discovery_skip_live_recordings);
            discovery_profiles.set(next.discovery_profiles);
            pl_name_safe.set(next.pl_name_safe);
            pl_name_mix.set(next.pl_name_mix);
            pl_name_wild.set(next.pl_name_wild);
            tc_safe.set(next.tc_safe);
            tc_mix.set(next.tc_mix);
            tc_wild.set(next.tc_wild);
            lt_safe.set(next.lt_safe);
            lt_mix.set(next.lt_mix);
            lt_wild.set(next.lt_wild);
        }
    }));

    let discovery_saver = SettingSaver {
        stored: settings_resource,
        error: discovery_error,
        saved: None,
        auth: None,
    }
    .with_saved(discovery_saved)
    .with_auth(auth);

    let show_lb_username = move |s: &UserSettings| {
        lb_username.set(s.listenbrainz_username.clone().unwrap_or_default());
        if let Some(mut ctx) = settings_ctx {
            ctx.set(s.clone());
        }
    };
    let show_lb_token = move |s: &UserSettings| {
        lb_token.set(s.listenbrainz_token.clone().unwrap_or_default());
        if let Some(mut ctx) = settings_ctx {
            ctx.set(s.clone());
        }
        let token_cleared = s
            .listenbrainz_token
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty);
        if token_cleared && !*lb_publish_feedback_busy.peek() {
            lb_publish_feedback.set(false);
        }
    };
    let show_profiles = move |s: &UserSettings| {
        discovery_profiles.set(s.discovery_profiles.clone());
        if let Some(mut ctx) = settings_ctx {
            ctx.set(s.clone());
        }
    };

    let enabled_profile_count = DiscoveryProfile::NAMES
        .iter()
        .filter(|name| discovery_profiles().split(',').any(|p| p.trim() == **name))
        .count();

    let engine_badge = if !discovery_saved().is_empty() {
        rsx! { SettingBadge { label: t.settings_saved(), tone: BadgeTone::Leaf, dot: true } }
    } else if discovery_enabled() {
        rsx! { SettingBadge { label: t.settings_status_active(), tone: BadgeTone::Leaf, dot: true } }
    } else {
        rsx! { SettingBadge { label: t.settings_status_off(), tone: BadgeTone::Muted } }
    };

    let lb_linked = !lb_username().trim().is_empty();
    let has_lb_token = !lb_token().trim().is_empty();
    let publish_locked = !has_lb_token && !lb_publish_feedback();

    rsx! {
        div { class: "space-y-8",
            // 1. Music Discovery
            SettingsSection {
                title: t.settings_discovery_title(),
                header_right: Some(engine_badge),
                Messages { error: discovery_error() }
                SettingList {
                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_discovery_weekly_title()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_discovery_weekly_desc()}"
                            }
                        }
                        Toggle {
                            on: discovery_enabled(),
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_discovery_weekly_aria(),
                            disabled: discovery_enabled_busy(),
                            onclick: move |_| save_toggle_with_callback(
                                discovery_enabled,
                                discovery_error,
                                discovery_saved,
                                discovery_enabled_busy,
                                settings_ctx,
                                on_discovery_settings_changed,
                                move |on| {
                                    auth.call(api::update_user_settings(api::UpdateUserSettings {
                                        discovery_enabled: Some(on),
                                        ..Default::default()
                                    }))
                                },
                            ),
                        }
                    }

                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_discovery_seasonal_title()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_discovery_seasonal_desc()}"
                            }
                        }
                        Toggle {
                            on: discovery_seasonal_enabled(),
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_discovery_seasonal_aria(),
                            disabled: discovery_seasonal_enabled_busy(),
                            onclick: move |_| save_toggle_with_callback(
                                discovery_seasonal_enabled,
                                discovery_error,
                                discovery_saved,
                                discovery_seasonal_enabled_busy,
                                settings_ctx,
                                on_discovery_settings_changed,
                                move |on| {
                                    auth.call(api::update_user_settings(api::UpdateUserSettings {
                                        discovery_seasonal_enabled: Some(on),
                                        ..Default::default()
                                    }))
                                },
                            ),
                        }
                    }
                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_discovery_skip_live_title()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_discovery_skip_live_desc()}"
                            }
                        }
                        Toggle {
                            on: skip_live(),
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_discovery_skip_live_title(),
                            disabled: skip_live_busy(),
                            onclick: move |_| save_toggle_with_callback(
                                skip_live,
                                discovery_error,
                                discovery_saved,
                                skip_live_busy,
                                settings_ctx,
                                on_discovery_settings_changed,
                                move |on| {
                                    auth.call(api::update_user_settings(api::UpdateUserSettings {
                                        discovery_skip_live_recordings: Some(on),
                                        ..Default::default()
                                    }))
                                },
                            ),
                        }
                    }
                }
                if discovery_enabled() && show_missing_folder_warning {
                    div { class: "px-4 py-3 rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 text-[13px] leading-[1.4] text-beet-gold",
                        "{t.settings_discovery_missing_folder_warning()}"
                    }
                }
            }

            // 2. Discovery Playlists (single-layer cards directly on canvas, uniform h-10 controls)
            if discovery_enabled() {
                SettingsSection {
                    title: t.settings_discovery_playlists_title(),
                    subtitle: Some(t.settings_discovery_playlists_subtitle().to_string()),
                    header_right: Some(rsx! {
                        SettingBadge {
                            label: t.settings_discovery_profiles_enabled(enabled_profile_count, 3),
                            tone: BadgeTone::Muted,
                            mono: true,
                        }
                    }),
                    div { class: "space-y-3",
                        for (title, slug, value, tag_label, tag_tone, icon_cls, blurb, name_signal, tc_signal, lt_signal) in [
                            (
                                t.settings_discovery_profile_safe_title(),
                                "safe",
                                "Conservative",
                                t.settings_discovery_profile_safe_tag(),
                                BadgeTone::Gold,
                                "bg-beet-gold-surface text-beet-gold",
                                t.settings_discovery_profile_safe_blurb(),
                                &pl_name_safe,
                                &tc_safe,
                                &lt_safe,
                            ),
                            (
                                t.settings_discovery_profile_mix_title(),
                                "mix",
                                "Balanced",
                                t.settings_import_badge_recommended(),
                                BadgeTone::Leaf,
                                "bg-beet-leaf-surface text-beet-leaf-text",
                                t.settings_discovery_profile_mix_blurb(),
                                &pl_name_mix,
                                &tc_mix,
                                &lt_mix,
                            ),
                            (
                                t.settings_discovery_profile_wild_title(),
                                "wild",
                                "Adventurous",
                                t.settings_discovery_profile_wild_tag(),
                                BadgeTone::Accent,
                                "bg-beet-accent-surface text-beet-accent-text",
                                t.settings_discovery_profile_wild_blurb(),
                                &pl_name_wild,
                                &tc_wild,
                                &lt_wild,
                            ),
                        ] {
                            {
                                let active = discovery_profiles().split(',').any(|p| p.trim() == value);
                                let card_opacity = if active { "" } else { "opacity-60" };
                                let tc_num = tc_signal().trim().parse::<i64>().unwrap_or(10).clamp(*TRACK_COUNTS.start(), *TRACK_COUNTS.end());
                                let lt_num = lt_signal().trim().parse::<i64>().unwrap_or(7).clamp(*LIFETIME_DAYS.start(), *LIFETIME_DAYS.end());
                                let is_last_active = active && enabled_profile_count <= 1;

                                rsx! {
                                    div {
                                        key: "{slug}",
                                        class: "bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-default rounded-[12px] p-4 sm:p-5 space-y-4 transition-colors {card_opacity}",
                                        div { class: "flex items-center justify-between gap-4",
                                            div { class: "flex items-center gap-3 min-w-0",
                                                div { class: "w-9 h-9 rounded-[10px] inline-flex items-center justify-center shrink-0 {icon_cls}",
                                                    match slug {
                                                        "safe" => rsx! {
                                                            svg { width: "17", height: "17", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round",
                                                                path { d: "M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z" }
                                                            }
                                                        },
                                                        "mix" => rsx! {
                                                            svg { width: "17", height: "17", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "1.75", stroke_linecap: "round", stroke_linejoin: "round",
                                                                circle { cx: "12", cy: "12", r: "10" }
                                                                polygon { points: "16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76" }
                                                            }
                                                        },
                                                        _ => rsx! { IconSparkles { size: 17 } },
                                                    }
                                                }
                                                div { class: "min-w-0 space-y-0.5",
                                                    div { class: "flex items-center gap-2 flex-wrap",
                                                        span { class: "text-[14px] font-semibold text-beet-text-primary leading-snug", "{title}" }
                                                        SettingBadge { label: tag_label, tone: tag_tone, mono: true }
                                                    }
                                                    p { class: "text-[12.5px] leading-[1.4] text-beet-text-secondary", "{blurb}" }
                                                }
                                            }
                                            Toggle {
                                                on: active,
                                                on_class: "bg-beet-leaf-solid",
                                                aria_label: t.settings_discovery_enable_playlist_aria(title),
                                                disabled: is_last_active,
                                                onclick: move |_| {
                                                    let current: Vec<String> = discovery_profiles()
                                                        .split(',')
                                                        .map(|s| s.trim().to_string())
                                                        .filter(|s| !s.is_empty())
                                                        .collect();
                                                    let new_profiles = if current.iter().any(|p| p == value) {
                                                        let filtered: Vec<_> = current.into_iter().filter(|p| p != value).collect();
                                                        if filtered.is_empty() { value.to_string() } else { filtered.join(",") }
                                                    } else {
                                                        let mut updated = current;
                                                        updated.push(value.to_string());
                                                        updated.join(",")
                                                    };
                                                    discovery_profiles.set(new_profiles.clone());
                                                    let change = api::UpdateUserSettings {
                                                        discovery_profiles: Some(new_profiles),
                                                        ..Default::default()
                                                    };
                                                    discovery_saver.save_with_callback(
                                                        Ok(change),
                                                        show_profiles,
                                                        on_discovery_settings_changed,
                                                    )
                                                },
                                            }
                                        }

                                        if active {
                                            div { class: "pt-3.5 border-t border-beet-border-subtle grid grid-cols-2 xl:grid-cols-[minmax(0,1fr)_auto_auto] gap-3 items-end",
                                                div { class: "col-span-2 xl:col-span-1 min-w-0",
                                                    label {
                                                        r#for: "discovery-playlist-name-{slug}",
                                                        class: LABEL_CLASS,
                                                        "{t.settings_discovery_playlist_name_label()}"
                                                    }
                                                    input {
                                                        id: "discovery-playlist-name-{slug}",
                                                        aria_label: t.settings_discovery_playlist_name_aria(title),
                                                        class: SETTINGS_INPUT_CLASS,
                                                        value: "{name_signal}",
                                                        placeholder: value,
                                                        oninput: {
                                                            let signal = *name_signal;
                                                            move |e: Event<FormData>| signal.clone().set(e.value())
                                                        },
                                                        onchange: {
                                                            let field = *name_signal;
                                                            move |_: Event<FormData>| {
                                                                let names = serde_json::json!({
                                                                    "Conservative": pl_name_safe(),
                                                                    "Balanced": pl_name_mix(),
                                                                    "Adventurous": pl_name_wild(),
                                                                });
                                                                let change = api::UpdateUserSettings {
                                                                    discovery_playlist_name: Some(names.to_string()),
                                                                    ..Default::default()
                                                                };
                                                                discovery_saver.save_with_callback(
                                                                    Ok(change),
                                                                    move |s: &UserSettings| {
                                                                        show_profile(&s.discovery_playlist_name, value, field, name_text)
                                                                    },
                                                                    on_discovery_settings_changed,
                                                                )
                                                            }
                                                        },
                                                    }
                                                }
                                                div { class: "min-w-0",
                                                    span {
                                                        id: "discovery-tracks-label-{slug}",
                                                        class: LABEL_CLASS,
                                                        "{t.settings_discovery_track_count_label()}"
                                                    }
                                                    NumberStepper {
                                                        id: format!("discovery-tracks-{slug}"),
                                                        aria_label: t.settings_discovery_track_count_aria(title),
                                                        aria_labelledby: format!("discovery-tracks-label-{slug}"),
                                                        value: tc_num,
                                                        min: *TRACK_COUNTS.start(),
                                                        max: *TRACK_COUNTS.end(),
                                                        full_width_mobile: true,
                                                        on_change: {
                                                            let field = *tc_signal;
                                                            move |next_val: i64| {
                                                                field.clone().set(next_val.to_string());
                                                                let counts = [tc_safe(), tc_mix(), tc_wild()];
                                                                let change = typed_per_profile("track count", TRACK_COUNTS, counts)
                                                                    .map(|counts| api::UpdateUserSettings {
                                                                        discovery_track_count: Some(counts),
                                                                        ..Default::default()
                                                                    });
                                                                discovery_saver.save(change, move |s: &UserSettings| {
                                                                    show_profile(&s.discovery_track_count, value, field, number_text)
                                                                })
                                                            }
                                                        },
                                                    }
                                                }
                                                div { class: "min-w-0",
                                                    span {
                                                        id: "discovery-days-label-{slug}",
                                                        class: LABEL_CLASS,
                                                        "{t.settings_discovery_expires_after_label()}"
                                                    }
                                                    NumberStepper {
                                                        id: format!("discovery-days-{slug}"),
                                                        aria_label: t.settings_discovery_expiry_days_aria(title),
                                                        aria_labelledby: format!("discovery-days-label-{slug}"),
                                                        value: lt_num,
                                                        min: *LIFETIME_DAYS.start(),
                                                        max: *LIFETIME_DAYS.end(),
                                                        unit: t.settings_discovery_days_unit(),
                                                        full_width_mobile: true,
                                                        on_change: {
                                                            let field = *lt_signal;
                                                            move |next_val: i64| {
                                                                field.clone().set(next_val.to_string());
                                                                let days = [lt_safe(), lt_mix(), lt_wild()];
                                                                let change = typed_per_profile("lifetime in days", LIFETIME_DAYS, days)
                                                                    .map(|days| api::UpdateUserSettings {
                                                                        discovery_lifetime_days: Some(days),
                                                                        ..Default::default()
                                                                    });
                                                                discovery_saver.save(change, move |s: &UserSettings| {
                                                                    show_profile(&s.discovery_lifetime_days, value, field, number_text)
                                                                })
                                                            }
                                                        },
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

            // 3. Recommendation Sources
            SettingsSection {
                title: t.settings_discovery_sources_title(),
                SettingList {
                    SettingRow { stack: true,
                        div { class: "flex items-center justify-between gap-3",
                            div { class: "min-w-0 space-y-0.5",
                                p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                    "ListenBrainz"
                                }
                                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary",
                                    "{t.settings_discovery_lb_desc()}"
                                }
                            }
                            if lb_linked {
                                SettingBadge { label: t.settings_status_linked(), tone: BadgeTone::Leaf, dot: true }
                            } else {
                                SettingBadge { label: t.settings_status_optional(), tone: BadgeTone::Muted }
                            }
                        }
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                            div {
                                label { r#for: "listenbrainz-username", class: LABEL_CLASS, "{t.settings_discovery_lb_username_label()}" }
                                input {
                                    id: "listenbrainz-username",
                                    class: SETTINGS_INPUT_CLASS,
                                    value: "{lb_username}",
                                    oninput: move |e| lb_username.set(e.value()),
                                    onchange: move |_| {
                                        let change = api::UpdateUserSettings {
                                            listenbrainz_username: Some(lb_username().trim().to_string()),
                                            ..Default::default()
                                        };
                                        discovery_saver.save(Ok(change), show_lb_username)
                                    },
                                    placeholder: t.settings_discovery_lb_username_placeholder(),
                                    r#type: "text",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                }
                            }
                            div {
                                label { r#for: "listenbrainz-token", class: LABEL_CLASS, "{t.settings_discovery_lb_token_label()}" }
                                SecretInput {
                                    id: "listenbrainz-token",
                                    value: lb_token(),
                                    placeholder: t.settings_discovery_lb_token_placeholder(),
                                    mono: true,
                                    oninput: move |v: String| lb_token.set(v),
                                    onchange: move |_| {
                                        let change = api::UpdateUserSettings {
                                            listenbrainz_token: Some(lb_token().trim().to_string()),
                                            ..Default::default()
                                        };
                                        discovery_saver.save(Ok(change), show_lb_token)
                                    },
                                }
                            }
                        }
                    }

                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p {
                                class: if publish_locked {
                                    "text-[14px] font-medium leading-[1.35] text-beet-text-secondary"
                                } else {
                                    "text-[14px] font-medium leading-[1.35] text-beet-text-primary"
                                },
                                "{t.settings_discovery_lb_publish_title()}"
                            }
                            p {
                                id: "listenbrainz-publish-feedback-desc",
                                class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                if has_lb_token {
                                    "{t.settings_discovery_lb_publish_desc_active()}"
                                } else {
                                    "{t.settings_discovery_lb_publish_desc_locked()}"
                                }
                            }
                        }
                        Toggle {
                            on: lb_publish_feedback(),
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_discovery_lb_publish_aria(),
                            aria_describedby: "listenbrainz-publish-feedback-desc",
                            disabled: lb_publish_feedback_busy() || publish_locked,
                            onclick: move |_| {
                                let token_val = lb_token().trim().to_string();
                                save_toggle_with_feedback(
                                    lb_publish_feedback,
                                    discovery_error,
                                    discovery_saved,
                                    lb_publish_feedback_busy,
                                    settings_ctx,
                                    move |on| async move {
                                        let update = api::UpdateUserSettings {
                                            listenbrainz_token: (on && !token_val.is_empty()).then_some(token_val),
                                            listenbrainz_publish_feedback: Some(on),
                                            ..Default::default()
                                        };
                                        let res = auth.call(api::update_user_settings(update)).await;
                                        if let Ok(ref saved) = res {
                                            lb_publish_feedback.set(saved.listenbrainz_publish_feedback);
                                        }
                                        res
                                    },
                                )
                            },
                        }
                    }

                    SettingRow {
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                "{t.settings_discovery_deezer_title()}"
                            }
                            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                "{t.settings_discovery_deezer_desc()}"
                            }
                        }
                        Toggle {
                            on: deezer_recommendations(),
                            on_class: "bg-beet-leaf-solid",
                            aria_label: t.settings_discovery_deezer_aria(),
                            disabled: deezer_recommendations_busy(),
                            onclick: move |_| save_toggle_with_feedback(
                                deezer_recommendations,
                                discovery_error,
                                discovery_saved,
                                deezer_recommendations_busy,
                                settings_ctx,
                                move |on| {
                                    auth.call(api::update_user_settings(api::UpdateUserSettings {
                                        deezer_recommendations: Some(on),
                                        ..Default::default()
                                    }))
                                },
                            ),
                        }
                    }
                }
            }

            // 4. Taste DNA bridge
            if let Some(open_discover) = on_open_discover {
                SettingsSection {
                    title: t.settings_discovery_taste_dna_title(),
                    SettingList {
                        SettingRow {
                            div { class: "min-w-0 flex-1 space-y-1",
                                p { class: "text-[14px] font-medium leading-[1.35] text-beet-text-primary",
                                    "{t.settings_discovery_taste_dna_row_title()}"
                                }
                                p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary max-w-[58ch]",
                                    "{t.settings_discovery_taste_dna_row_desc()}"
                                }
                            }
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                onclick: move |_| open_discover.call(()),
                                span { "{t.settings_discovery_tune_in_discover()}" }
                                svg { width: "13", height: "13", view_box: "0 0 24 24", fill: "none", stroke: "currentColor", stroke_width: "2", stroke_linecap: "round", stroke_linejoin: "round", "aria-hidden": "true",
                                    path { d: "M5 12h14" }
                                    path { d: "m12 5 7 7-7 7" }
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
    fn discovery_settings_form_initializes_from_loaded_settings_on_first_render() {
        let loaded = UserSettings {
            accept_shares: false,
            auto_delete_enabled: true,
            external_rating_sync_enabled: false,
            discovery_promote_threshold: 4,
            listenbrainz_username: Some("alice_lb".to_string()),
            listenbrainz_token: Some("secret-tok".to_string()),
            deezer_recommendations: true,
            lossy_fallback: LossyFallback::Auto,
            archival_upgrade_mode: ArchivalUpgradeMode::AllLossy,
            discovery_enabled: true,
            discovery_seasonal_enabled: false,
            discovery_skip_live_recordings: true,
            discovery_profiles: "Conservative,Adventurous".to_string(),
            discovery_playlist_name: r#"{"Conservative":"My Safe","Balanced":"My Mix","Adventurous":"My Wild"}"#.to_string(),
            discovery_track_count: r#"{"Conservative":15,"Balanced":20,"Adventurous":25}"#.to_string(),
            discovery_lifetime_days: r#"{"Conservative":14,"Balanced":10,"Adventurous":30}"#.to_string(),
            ..Default::default()
        };
        let snapshot = FolderSettingsSnapshot::from_settings(&loaded);

        let mut dom = VirtualDom::new_with_props(
            |initial: FolderSettingsSnapshot| {
                let signed_out = use_signal(|| None);
                use_context_provider(|| crate::auth::Auth::new(signed_out));
                let stored =
                    use_resource(|| async { Ok::<_, ServerFnError>(UserSettings::default()) });
                rsx! {
                    DiscoverySettingsForm {
                        initial: initial.clone(),
                        settings_resource: stored,
                        show_missing_folder_warning: false,
                        on_discovery_settings_changed: None,
                        on_open_discover: None,
                    }
                    LibraryBehaviorForm {
                        initial,
                        settings_resource: stored,
                        lossy_backend_names: Some("YouTube Music".to_string()),
                        on_open_upgrades: None,
                    }
                }
            },
            snapshot,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        assert!(html.contains("Discovery Playlists"), "{html}");
        assert!(html.contains("Skip Live Recordings"), "{html}");
        assert!(
            html.split("<button").any(|button| {
                let attrs = button.split('>').next().unwrap_or_default();
                attrs.contains("aria-label=\"Skip Live Recordings\"")
                    && attrs.contains("aria-checked=\"true\"")
            }),
            "{html}"
        );
        assert!(html.contains("value=\"My Safe\""), "{html}");
        assert!(html.contains("value=\"My Wild\""), "{html}");
        assert!(html.contains("value=\"alice_lb\""), "{html}");
        assert!(html.contains("Automatic FLAC Upgrades"), "{html}");
        assert!(html.contains("All Tracks"), "{html}");
        assert!(!html.contains("discovery-promote-threshold"), "{html}");
    }

    #[test]
    fn the_lossy_and_archival_choices_have_expected_labels() {
        assert_eq!(lossy_names(["slskd", "archive"].into_iter()), None);
        assert_eq!(
            lossy_names(["slskd", "ytdlp"].into_iter()).as_deref(),
            Some("YouTube Music")
        );
        assert_eq!(LossyFallback::ALL.map(lossy_label), ["Never", "Ask", "Auto"]);
        assert_eq!(
            ArchivalUpgradeMode::ALL.map(archival_mode_label),
            ["Off", "Starred & Kept", "All Tracks"]
        );
    }

    #[test]
    fn per_profile_numbers_are_sent_only_when_each_one_reads() {
        let counts = typed_per_profile(
            "track count",
            TRACK_COUNTS,
            ["10".into(), "50".into(), " 1 ".into()],
        )
        .unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&counts).unwrap(),
            serde_json::json!({"Conservative": 10, "Balanced": 50, "Adventurous": 1})
        );
        assert_eq!(
            typed_per_profile(
                "track count",
                TRACK_COUNTS,
                ["10".into(), "".into(), "10".into()]
            ),
            Err("The Mix track count must be a whole number from 1 to 50".to_string())
        );
        assert_eq!(
            typed_per_profile(
                "lifetime in days",
                LIFETIME_DAYS,
                ["7".into(), "7".into(), "91".into()]
            ),
            Err("The Wild lifetime in days must be a whole number from 1 to 90".to_string())
        );
    }
}
