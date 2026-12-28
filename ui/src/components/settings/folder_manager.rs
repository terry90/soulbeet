use api::models::folder::Folder;
use api::models::user_settings::{
    ArchivalUpgradeMode, LossyFallback, LIFETIME_DAYS, PROMOTE_THRESHOLDS, TRACK_COUNTS,
};
use api::{create_user_folder, get_user_folder, update_folder, UpdateUserSettings, UserSettings};
use dioxus::prelude::*;
use shared::library_import::{LibraryImportBatch, LibraryImportMode};
use shared::recommendation::DiscoveryProfile;

use super::library_import_modal::LibraryImportModal;
use super::one_star::OneStarRow;
use super::panel::{
    LoadError, Loading, Messages, SecretInput, SegmentOption, SegmentedControl, SettingList,
    SettingRow, SettingsSection, FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS, PRIMARY_BUTTON_CLASS,
    SETTINGS_INPUT_CLASS,
};
use super::save_setting::{use_setting_saver, SettingSaver};
use super::setting_scope::ScopeLabel;
use super::setting_status::InPlaceOf;
use crate::auth::use_auth;
use crate::components::error_display::current_translator;
use crate::{friendly_error, use_i18n, use_settings, IconLibrary, IconSparkles, Toggle};

mod discovery;
mod mixes;

pub use discovery::DiscoverySettingsPanel;
use mixes::MixDrafts;

/// Own mix saves and drafts for the lifetime of the signed-in settings screen.
pub fn use_mix_drafts() {
    let saver = use_setting_saver();
    use_context_provider(|| saver);
    use_context_provider(|| Signal::new(MixDrafts::default()));
}

pub(super) const TITLE: &str =
    "text-[14px] font-medium leading-snug text-beet-text-primary [overflow-wrap:anywhere]";
pub(super) const DETAIL: &str =
    "text-[13px] leading-normal text-beet-text-secondary max-w-[64ch] [overflow-wrap:anywhere]";
const LINK: &str = "inline-flex min-h-[44px] items-center gap-2 text-[13px] font-medium text-beet-leaf-text hover:underline underline-offset-4 cursor-pointer text-left [overflow-wrap:anywhere]";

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

#[component]
pub fn LibrarySettingsPanel(
    #[props(default)] on_import_started: Option<EventHandler<LibraryImportBatch>>,
    #[props(default)] on_open_upgrades: Option<EventHandler<()>>,
    on_open_ratings: EventHandler<()>,
    /// Marks the switch for one-star deletion until the focus leaves it.
    #[props(default)]
    highlight_one_star: bool,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();

    let mut folder = use_signal(|| None::<Folder>);
    let mut folder_error = use_signal(String::new);
    let mut folder_loading = use_signal(|| true);
    let mut editing = use_signal(|| false);
    let mut saving_folder = use_signal(|| false);
    let mut folder_name = use_signal(String::new);
    let mut folder_path = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut success_msg = use_signal(String::new);
    let mut import_modal_open = use_signal(|| false);
    let mut import_modal_mode = use_signal(|| None::<LibraryImportMode>);

    let settings = use_settings();
    let mut lossy_backends = use_resource(move || async move {
        auth.call(api::get_backends())
            .await
            .map(|b| lossy_names(b.download.iter().map(|b| b.id.as_str())))
    });

    let fetch_folder = move || async move {
        folder_loading.set(true);
        folder_error.set(String::new());
        match auth.call(get_user_folder()).await {
            Ok(fetched) => {
                if let Some(ref f) = fetched {
                    folder_name.set(f.name.clone());
                    folder_path.set(f.path.clone());
                }
                folder.set(fetched);
            }
            Err(e) => folder_error.set(friendly_error(&e)),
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

        let Some(user_id) = auth.peek_user_id() else {
            error.set(t.settings_save_conflict().to_owned());
            return;
        };
        saving_folder.set(true);
        let existing_id = folder.peek().as_ref().map(|f| f.id.clone());
        spawn(async move {
            let result = if let Some(id) = existing_id {
                auth.call(update_folder(id, name, path)).await
            } else {
                auth.call(create_user_folder(name, path, Some(user_id)))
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
    rsx! {
        div { class: "space-y-6",
            SettingsSection {
                title: t.settings_library_title(),
                Messages { error: error(), success: success_msg() }
                SettingList {
                    if folder_loading() {
                        SettingRow { Loading {} }
                    } else if !folder_error().is_empty() {
                        SettingRow { stack: true,
                            LoadError { message: folder_error(), on_retry: move |_| fetch_folder() }
                        }
                    } else if editing() || current_folder.is_none() {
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
                                        crate::KeptInput {
                                            id: "library-folder-name",
                                            r#type: "text",
                                            class: SETTINGS_INPUT_CLASS,
                                            value: "{folder_name}",
                                            oninput: move |e: FormEvent| folder_name.set(e.value()),
                                            placeholder: t.settings_library_name_placeholder(),
                                        }
                                    }
                                    div {
                                        label { r#for: "library-folder-path", class: LABEL_CLASS, "{t.settings_library_path_label()}" }
                                        crate::KeptInput {
                                            id: "library-folder-path",
                                            r#type: "text",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            class: "{SETTINGS_INPUT_CLASS} tabular-nums-mono",
                                            value: "{folder_path}",
                                            oninput: move |e: FormEvent| folder_path.set(e.value()),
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
                            div { class: "flex flex-wrap items-center gap-x-4 gap-y-3",
                                div { class: "flex min-w-0 flex-[1_1_12rem] items-center justify-between sm:justify-start gap-3",
                                    div { class: "min-w-0 space-y-1",
                                        p { class: TITLE, "{existing.name}" }
                                        p { class: "text-[13px] tabular-nums-mono text-beet-text-secondary [overflow-wrap:anywhere]",
                                            "{existing.path}"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "{LINK} min-w-[44px] shrink-0 justify-end sm:justify-center",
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
                                div { class: "flex w-full sm:w-auto flex-wrap gap-2",
                                    button {
                                        r#type: "button",
                                        class: "{FORM_SECONDARY_BUTTON_CLASS} flex-[1_1_9rem] sm:flex-initial",
                                        onclick: move |_| {
                                            error.set(String::new());
                                            import_modal_mode.set(None);
                                            import_modal_open.set(true);
                                        },
                                        IconLibrary { size: 15 }
                                        span { "{t.activity_new_import()}" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "{FORM_SECONDARY_BUTTON_CLASS} flex-[1_1_9.5rem] sm:flex-initial",
                                        onclick: move |_| {
                                            error.set(String::new());
                                            import_modal_mode.set(Some(LibraryImportMode::EnrichInPlace));
                                            import_modal_open.set(true);
                                        },
                                        IconSparkles { size: 15 }
                                        span { "{t.settings_library_enrich_btn()}" }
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

            if let Some(Err(error)) = &*lossy_backends.read() {
                LoadError { message: friendly_error(error), on_retry: move |_| lossy_backends.restart() }
            }
            if let Some(confirmed) = settings.get() {
                LibraryBehaviorForm {
                    confirmed,
                    lossy_backend_names: lossy_backends.read().as_ref().and_then(|v| v.as_ref().ok()).cloned().flatten(),
                    on_open_upgrades,
                    on_open_ratings,
                    highlight_one_star,
                }
            }
        }
    }
}

#[component]
fn SwitchRow(
    id: &'static str,
    title: String,
    detail: String,
    on: bool,
    #[props(default)] unknown: bool,
    disabled: bool,
    #[props(default)] held: bool,
    onclick: EventHandler<MouseEvent>,
    /// Lies in the place of `detail`.
    #[props(default)]
    status: Option<Element>,
    children: Element,
) -> Element {
    rsx! {
        SettingRow { stack: true,
            div { class: "flex items-center justify-between gap-4",
                div { class: "min-w-0 space-y-1",
                    p { class: TITLE, "{title}" }
                    InPlaceOf { id, sentence: detail, status }
                    {children}
                }
                Toggle {
                    on, unknown, disabled, held, onclick,
                    on_class: "bg-beet-leaf-solid",
                    aria_label: title,
                    aria_describedby: id,
                }
            }
        }
    }
}

/// A switch that saves by itself and says what became of it in its own row. A press on another
/// one meanwhile is sent after it.
#[component]
fn SavedSwitch(
    id: &'static str,
    title: String,
    detail: String,
    on: bool,
    disabled: bool,
    change: Callback<bool, UpdateUserSettings>,
    children: Element,
) -> Element {
    let saver = use_setting_saver();
    rsx! {
        {saver.said()}
        SwitchRow {
            id, title, detail, on, disabled,
            onclick: move |_| saver.save(change.call(!on)),
            status: saver.status(),
            {children}
        }
    }
}

#[component]
pub fn LyricTimingSetting(
    on: Option<bool>,
    disabled: bool,
    #[props(default)] held: bool,
    #[props(default)] status: Option<Element>,
    on_change: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    rsx! {
        SettingsSection {
            title: t.player_lyrics(),
            header_right: rsx! { ScopeLabel { label: t.settings_scope_account() } },
            SettingList {
                SwitchRow {
                    id: "word-timing-description",
                    title: t.settings_lyrics_word_timing(),
                    detail: t.settings_lyrics_word_timing_desc(),
                    on: on == Some(true),
                    unknown: on.is_none(),
                    disabled: disabled || on.is_none(),
                    held,
                    status,
                    onclick: move |_| {
                        if let Some(on) = on {
                            on_change.call(!on);
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn LibraryBehaviorForm(
    confirmed: UserSettings,
    lossy_backend_names: Option<String>,
    on_open_upgrades: Option<EventHandler<()>>,
    on_open_ratings: EventHandler<()>,
    #[props(default)] highlight_one_star: bool,
) -> Element {
    let t = use_i18n();
    let settings = use_settings();
    let quality = use_setting_saver();
    let lyrics = use_setting_saver();
    use_effect(move || settings.check_one_star());
    let one_star = use_setting_saver();
    let (deletion, one_star_status) = one_star.one_star();
    let unavailable = !confirmed.supports_settings_preconditions;
    let accept = confirmed.accept_shares;
    let ratings = confirmed.external_rating_sync_enabled;
    rsx! {
        SettingsSection {
            title: t.settings_quality_title(),
            {quality.messages()}
            if unavailable { p { class: DETAIL, "{t.settings_history_unsupported()}" } }
            SettingList {
                if let Some(names) = lossy_backend_names {
                    SettingRow { stack: true,
                        div { class: "space-y-1",
                            p { class: TITLE, "{t.settings_quality_lossy_title()}" }
                            p { id: "standard-quality-description", class: DETAIL,
                                "{t.settings_quality_lossy_desc(&names)} "
                                "{t.settings_quality_quick_play()}"
                            }
                        }
                        SegmentedControl {
                            aria_label: t.settings_quality_lossy_aria(&names),
                            aria_describedby: "standard-quality-description",
                            value: confirmed.lossy_fallback.as_str(),
                            disabled: (quality.busy)() || unavailable,
                            full_width_mobile: true,
                            options: LossyFallback::ALL.into_iter()
                                .map(|choice| SegmentOption::new(choice.as_str(), lossy_label(choice)))
                                .collect(),
                            on_change: move |val: String| {
                                if let Some(choice) = LossyFallback::parse(&val) {
                                    quality.save(UpdateUserSettings {
                                        lossy_fallback: Some(choice),
                                        ..Default::default()
                                    });
                                }
                            },
                        }
                    }
                }
                SettingRow { stack: true,
                    div { class: "space-y-1",
                        p { class: TITLE, "{t.settings_quality_flac_title()}" }
                        p { id: "audio-upgrade-description", class: DETAIL, "{t.settings_quality_flac_desc()}" }
                    }
                    div { class: "flex flex-wrap items-center justify-between gap-x-4",
                        SegmentedControl {
                            aria_label: t.settings_quality_flac_title(),
                            aria_describedby: "audio-upgrade-description",
                            value: confirmed.archival_upgrade_mode.as_str(),
                            disabled: (quality.busy)() || unavailable,
                            full_width_mobile: true,
                            options: ArchivalUpgradeMode::ALL.into_iter()
                                .map(|mode| SegmentOption::new(mode.as_str(), archival_mode_label(mode)))
                                .collect(),
                            on_change: move |val: String| {
                                if let Some(mode) = ArchivalUpgradeMode::parse(&val) {
                                    quality.save(UpdateUserSettings {
                                        archival_upgrade_mode: Some(mode),
                                        ..Default::default()
                                    });
                                }
                            },
                        }
                        if let Some(open_upgrades) = on_open_upgrades {
                            button { r#type: "button", class: LINK, onclick: move |_| open_upgrades.call(()),
                                "{t.settings_quality_view_queue()}"
                            }
                        }
                    }
                }
            }
        }
        SettingsSection {
            title: t.settings_sharing_title(),
            {one_star.said()}
            SettingList { allow_popover: true,
                SavedSwitch {
                    id: "accept-shares-description",
                    title: t.settings_sharing_accept_title(),
                    detail: t.settings_sharing_accept_desc(),
                    on: accept, disabled: unavailable,
                    change: |on| UpdateUserSettings {
                        accept_shares: Some(on),
                        ..Default::default()
                    },
                }
                SavedSwitch {
                    id: "external-ratings-description",
                    title: t.settings_sharing_ext_ratings_title(),
                    detail: rating_rule(confirmed.discovery_promote_threshold),
                    on: ratings, disabled: unavailable,
                    change: |on| UpdateUserSettings {
                        external_rating_sync_enabled: Some(on),
                        ..Default::default()
                    },
                    button { r#type: "button", class: LINK, onclick: move |_| on_open_ratings.call(()),
                        "{t.settings_sharing_change_rule()}"
                    }
                }
                OneStarRow {
                    deletion,
                    disabled: unavailable || settings.is_offline(),
                    status: one_star_status,
                    highlight: highlight_one_star,
                    class: "rounded-b-[11px]",
                    on_change: move |on| one_star.save(UpdateUserSettings {
                        auto_delete_enabled: Some(on),
                        ..Default::default()
                    }),
                }
            }
        }
        {lyrics.said()}
        LyricTimingSetting {
            on: confirmed.lrclib_word_timing,
            disabled: unavailable || settings.is_offline(),
            held: (lyrics.busy)(),
            status: lyrics.status(),
            on_change: move |on| lyrics.save(UpdateUserSettings {
                lrclib_word_timing: Some(on),
                ..Default::default()
            }),
        }
    }
}

fn rating_label(stars: u8) -> String {
    if stars == 5 {
        "5★".to_string()
    } else {
        format!("{stars}★+")
    }
}

fn rating_rule(stars: u8) -> String {
    let t = current_translator();
    if stars == 1 {
        t.settings_sharing_rule_all().to_string()
    } else {
        format!(
            "{} · {}",
            rating_label(stars),
            t.settings_sharing_rule_keep()
        )
    }
}

pub fn ratings_summary(settings: &UserSettings) -> String {
    if settings.external_rating_sync_enabled {
        rating_label(settings.discovery_promote_threshold)
    } else {
        current_translator().settings_status_off().to_string()
    }
}

#[component]
pub fn RatingsEditor() -> Element {
    let t = use_i18n();
    let settings = use_settings();
    let saver = use_setting_saver();
    let Some(confirmed) = settings.get() else {
        return rsx! { Loading {} };
    };
    rsx! {
        div { class: "space-y-3",
            {saver.messages()}
            if !confirmed.supports_settings_preconditions { p { class: DETAIL, "{t.settings_history_unsupported()}" } }
            p { id: "discovery-promote-threshold", class: TITLE, "{t.settings_sharing_promote_threshold_title()}" }
            SegmentedControl {
                aria_label: t.settings_sharing_promote_threshold_title(),
                aria_describedby: "rating-rule-description",
                value: confirmed.discovery_promote_threshold.to_string(),
                disabled: (saver.busy)() || !confirmed.supports_settings_preconditions,
                full_width_mobile: true,
                options: PROMOTE_THRESHOLDS.map(|n| SegmentOption::new(n.to_string(), rating_label(n))).collect(),
                on_change: move |val: String| {
                    if let Ok(n) = val.parse::<u8>() {
                        saver.save(UpdateUserSettings {
                            discovery_promote_threshold: Some(n),
                            ..Default::default()
                        });
                    }
                },
            }
            p { id: "rating-rule-description", class: DETAIL, "{rating_rule(confirmed.discovery_promote_threshold)}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use discovery::{ConnectedServices, DiscoverySettingsForm};

    fn render(confirmed: UserSettings) -> String {
        let mut dom = VirtualDom::new_with_props(
            |confirmed: UserSettings| {
                let state = use_signal(|| Some(confirmed.clone()));
                let loaded = use_signal(|| true);
                let auth = use_signal(|| None);
                use_context_provider(|| crate::Auth::new(auth));
                use_context_provider(|| crate::Settings::new(state, loaded).with_open_line());
                use_mix_drafts();
                rsx! {
                    DiscoverySettingsForm {
                        confirmed: confirmed.clone(),
                        on_discovery_settings_changed: None,
                        on_open_mixes: |_| {},
                        on_open_history: |_| {},
                    }
                    ConnectedServices { confirmed: confirmed.clone(), on_open_discover: None }
                    LibraryBehaviorForm {
                        confirmed,
                        lossy_backend_names: Some("YouTube Music".to_string()),
                        on_open_upgrades: None,
                        on_open_ratings: |_| {},
                    }
                }
            },
            confirmed,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn assert_switch(html: &str, name: &str, on: bool) {
        assert!(
            html.split("<button").any(|button| {
                let attrs = button.split('>').next().unwrap_or_default();
                attrs.contains(&format!("aria-label=\"{name}\""))
                    && attrs.contains(&format!("aria-checked=\"{on}\""))
            }),
            "missing switch {name} with state {on}"
        );
    }

    #[test]
    fn library_deletion_remains_independent_in_all_four_states() {
        for ratings in [false, true] {
            for delete in [false, true] {
                let html = render(UserSettings {
                    auto_delete_enabled: delete,
                    external_rating_sync_enabled: ratings,
                    discovery_promote_threshold: 4,
                    ..UserSettings::defaults("alice")
                });
                assert_switch(&html, "Delete library songs I rate one star", delete);
                assert_switch(&html, "Use ratings from other apps", ratings);
                assert!(html.contains("4★+"));
                assert!(!html.contains("discovery-promote-threshold"));
            }
        }
        assert!(rating_rule(1).contains("Even one star keeps"));
        assert!(!rating_rule(5).contains("5★+"));
    }

    #[test]
    fn word_timing_requires_opt_in_and_discloses_the_lookup() {
        let settings = UserSettings::defaults("alice");
        assert!(!settings.lrclib_word_timing);
        for on in [false, true] {
            let html = render(UserSettings {
                lrclib_word_timing: on,
                ..settings.clone()
            });
            assert_switch(&html, "Look up word timing", on);
            let tag = crate::opening_tag(&html, r#"aria-label="Look up word timing""#);
            assert!(tag.contains(r#"aria-describedby="word-timing-description""#));
            let detail = html.split_once(r#"id="word-timing-description""#).unwrap().1;
            let sentence = detail.split_once("</p>").unwrap().0;
            assert!(sentence.contains("artist, title and song length to LRCLIB"));
        }
    }

    #[test]
    fn word_timing_can_keep_keyboard_focus_while_saving() {
        let mut dom = VirtualDom::new(|| {
            rsx! { LyricTimingSetting { on: false, disabled: false, held: true, on_change: |_| {} } }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let tag = crate::opening_tag(&html, r#"aria-label="Look up word timing""#);
        assert!(tag.contains(r#"aria-disabled="true""#) && !tag.contains(" disabled="), "{tag}");
    }

    #[test]
    fn quality_groups_describe_quick_play_and_file_replacement() {
        let html = render(UserSettings::defaults("alice"));
        for (id, warning) in [
            ("standard-quality-description", "quick play"),
            ("audio-upgrade-description", "replaces the old files"),
        ] {
            let detail = html.split_once(&format!("id=\"{id}\"")).unwrap().1;
            assert!(detail.split_once("</p>").unwrap().0.contains(warning));
            let group = detail
                .split("<div")
                .find(|tag| tag.contains(r#"role="radiogroup""#))
                .unwrap();
            let (attrs, controls) = group.split_once('>').unwrap();
            assert!(attrs.contains(&format!("aria-describedby=\"{id}\"")));
            let radios = controls.split_once("</div>").unwrap().0;
            assert_eq!(radios.matches("role=\"radio\"").count(), 3);
            assert_eq!(radios.matches("aria-checked=\"true\"").count(), 1);
        }
    }

    #[test]
    fn collapsed_ratings_show_the_active_threshold_or_off() {
        let mut settings = UserSettings {
            external_rating_sync_enabled: true,
            discovery_promote_threshold: 4,
            ..UserSettings::defaults("alice")
        };
        assert_eq!(ratings_summary(&settings), "4★+");
        settings.external_rating_sync_enabled = false;
        assert_eq!(ratings_summary(&settings), "Off");
    }

    #[test]
    fn discovery_shows_saved_names_and_periods_without_editors_or_tokens() {
        let html = render(UserSettings {
            discovery_enabled: true,
            discovery_skip_live_recordings: true,
            listenbrainz_username: Some("alice_lb".into()),
            listenbrainz_token: Some("private-token".into()),
            discovery_profiles: "Conservative,Adventurous".into(),
            discovery_playlist_name:
                r#"{"Conservative":"My Safe","Balanced":"My Mix","Adventurous":"My Wild"}"#.into(),
            discovery_track_count: "32".into(),
            discovery_lifetime_days: "14".into(),
            ..UserSettings::defaults("alice")
        });
        assert_switch(&html, "Skip live recordings", true);
        assert_switch(&html, "Enable My Mix playlist", false);
        assert_switch(&html, "Enable My Wild playlist", true);
        assert!(html.contains("My Safe") && html.contains("12 songs · 14 days to decide"));
        assert!(!html.contains("<input"));
        assert!(!html.contains("alice_lb") && !html.contains("private-token"));
        assert!(html.contains("Improve audio quality automatically"));
        assert!(html.contains("All eligible songs"));
    }

    #[test]
    fn history_and_seasonal_stay_reachable_with_mixes_off() {
        let html = render(UserSettings {
            discovery_enabled: false,
            discovery_seasonal_enabled: true,
            ..UserSettings::defaults("alice")
        });
        assert_switch(&html, "Discovery mixes", false);
        assert_switch(&html, "Seasonal mixes", true);
        assert!(html.contains("Include Discovery previews in listening history"));
        assert!(html.contains("Fresh Picks"));
    }

    #[test]
    fn only_enabled_standard_quality_sources_get_a_choice() {
        assert_eq!(lossy_names(["slskd", "archive"].into_iter()), None);
        assert_eq!(
            lossy_names(["slskd", "ytdlp"].into_iter()).as_deref(),
            Some("YouTube Music")
        );
        assert_eq!(
            LossyFallback::ALL.map(lossy_label),
            ["Never", "Ask", "Automatically"]
        );
        assert_eq!(
            ArchivalUpgradeMode::ALL.map(archival_mode_label),
            ["Off", "Favorites and kept songs", "All eligible songs"]
        );
    }
}
