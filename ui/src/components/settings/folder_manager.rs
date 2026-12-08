use std::future::Future;
use std::ops::RangeInclusive;

use api::models::folder::Folder;
use api::models::user_settings::{LossyFallback, LIFETIME_DAYS, PROMOTE_THRESHOLDS, TRACK_COUNTS};
use api::{create_user_folder, get_user_folder, update_folder, UserSettings};
use dioxus::prelude::*;
use serde_json::Value;
use shared::library_import::{LibraryImportBatch, LibraryImportMode};
use shared::recommendation::DiscoveryProfile;

use super::library_import_modal::LibraryImportModal;
use super::panel::{
    LoadError, Loading, Messages, Panel, SectionTitle, COMPACT_PRIMARY_BUTTON_CLASS, LABEL_CLASS,
    PRIMARY_BUTTON_CLASS, SECONDARY_BUTTON_CLASS,
};
use super::save_setting::{typed_number, SettingSaver};
use super::toggle::{save_switch, Toggle};
use crate::auth::use_auth;
use crate::{friendly_error, IconLibrary, IconSparkles, SelectOption, StudioSelect};

const FOCUS_RING: &str = "focus:border-beet-leaf-solid";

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
            saved_notice.set("Saved".to_string());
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
    let read =
        |label: &str, text: &str| typed_number(text, &format!("The {label} {what}"), range.clone());
    Ok(serde_json::json!({
        "Conservative": read("Safe", &safe)?,
        "Balanced": read("Mix", &mix)?,
        "Adventurous": read("Wild", &wild)?,
    })
    .to_string())
}

/// Puts in `field` the value `read` finds for `profile` in the stored JSON object `json`, of
/// profile to value. A value it cannot find leaves the field as it is.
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
    discovery_enabled: bool,
    discovery_seasonal_enabled: bool,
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
            discovery_enabled: s.discovery_enabled,
            discovery_seasonal_enabled: s.discovery_seasonal_enabled,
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
    (!names.is_empty()).then(|| names.join(" or "))
}

fn lossy_label(choice: LossyFallback) -> &'static str {
    match choice {
        LossyFallback::Never => "Never use it",
        LossyFallback::Ask => "Ask me",
        LossyFallback::Auto => "Download automatically (lossy)",
    }
}

#[component]
pub fn FolderManager(
    #[props(default)] on_import_started: Option<EventHandler<LibraryImportBatch>>,
    #[props(default)] on_discovery_settings_changed: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();

    // Single personal library folder state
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

    // The backends an admin turned on whose files are lossy only; the choice shows while one is.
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

    let handle_save_folder = move |_| async move {
        error.set(String::new());
        success_msg.set(String::new());

        let name = folder_name().trim().to_string();
        let path = folder_path().trim().to_string();
        if name.is_empty() || path.is_empty() {
            error.set("Folder name and path are required.".to_string());
            return;
        }

        saving_folder.set(true);
        let existing_id = folder.peek().as_ref().map(|f| f.id.clone());
        let result = if let Some(id) = existing_id {
            auth.call(update_folder(id, name, path)).await
        } else {
            auth.call(create_user_folder(name, path))
                .await
                .map(|_| ())
        };

        match result {
            Ok(()) => {
                success_msg.set("Music library folder saved.".to_string());
                editing.set(false);
                fetch_folder().await;
            }
            Err(e) => error.set(friendly_error(&e)),
        }
        saving_folder.set(false);
    };

    let current_folder = folder.read().clone();
    let show_form = editing() || (!folder_loading() && current_folder.is_none());

    rsx! {
        div { class: "space-y-6 md:space-y-8",
            // My Music Library (Single Folder per User)
            Panel { title: "My Music Library",
                Messages { error: error(), success: success_msg() }

                if folder_loading() {
                    Loading {}
                } else if show_form {
                    div { class: "space-y-4",
                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                            "Each user has one personal music library folder. Downloads, Discovery tracks, and music shared with you are organized here."
                        }
                        div { class: "grid grid-cols-1 md:grid-cols-2 gap-4",
                            div {
                                label { r#for: "library-folder-name", class: LABEL_CLASS, "Library Name" }
                                input {
                                    id: "library-folder-name",
                                    r#type: "text",
                                    class: "w-full min-h-[40px] h-10 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default {FOCUS_RING} text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary transition-colors",
                                    value: "{folder_name}",
                                    oninput: move |e| folder_name.set(e.value()),
                                    placeholder: "My Music",
                                }
                            }
                            div {
                                label { r#for: "library-folder-path", class: LABEL_CLASS, "Folder Path" }
                                input {
                                    id: "library-folder-path",
                                    r#type: "text",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                    class: "w-full min-h-[40px] h-10 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default {FOCUS_RING} text-[13px] tabular-nums-mono text-beet-text-primary placeholder:text-beet-text-tertiary transition-colors",
                                    value: "{folder_path}",
                                    oninput: move |e| folder_path.set(e.value()),
                                    placeholder: "/music/alice",
                                }
                            }
                        }
                        div { class: "flex flex-wrap items-center gap-3",
                            button {
                                r#type: "button",
                                disabled: saving_folder(),
                                class: PRIMARY_BUTTON_CLASS,
                                onclick: handle_save_folder,
                                if saving_folder() {
                                    "Saving..."
                                } else if current_folder.is_some() {
                                    "Save Changes"
                                } else {
                                    "Set Library Folder"
                                }
                            }
                            if let Some(existing) = current_folder.clone() {
                                button {
                                    r#type: "button",
                                    disabled: saving_folder(),
                                    class: SECONDARY_BUTTON_CLASS,
                                    onclick: move |_| {
                                        folder_name.set(existing.name.clone());
                                        folder_path.set(existing.path.clone());
                                        error.set(String::new());
                                        editing.set(false);
                                    },
                                    "Cancel"
                                }
                            }
                        }
                        if current_folder.is_none() {
                            div { class: "pt-4 border-t border-beet-border-subtle flex flex-wrap items-center justify-between gap-3",
                                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary max-w-xl",
                                    "Already have MP3 or FLAC files under your music directory? Save your music library folder above first, then you can scan and register or tag them with beets."
                                }
                                button {
                                    r#type: "button",
                                    disabled: true,
                                    class: SECONDARY_BUTTON_CLASS,
                                    IconLibrary { size: 15 }
                                    span { "Import Existing Library" }
                                }
                            }
                        }
                    }
                } else if let Some(existing) = current_folder.clone() {
                    div { class: "p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle flex flex-wrap justify-between items-center gap-4",
                        div { class: "min-w-0 space-y-1",
                            span { class: "font-semibold text-beet-text-primary block font-display text-[15px] leading-[1.35]",
                                "{existing.name}"
                            }
                            span { class: "text-beet-text-tertiary text-[12px] tabular-nums-mono break-all block",
                                "{existing.path}"
                            }
                            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary pt-1",
                                "Used automatically for downloads, Discovery playlists, and shared tracks."
                            }
                        }
                        div { class: "flex flex-wrap items-center gap-2 shrink-0",
                            button {
                                r#type: "button",
                                class: COMPACT_PRIMARY_BUTTON_CLASS,
                                onclick: move |_| {
                                    error.set(String::new());
                                    import_modal_mode.set(None);
                                    import_modal_open.set(true);
                                },
                                IconLibrary { size: 15 }
                                span { "Import Existing Library" }
                            }
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                onclick: move |_| {
                                    error.set(String::new());
                                    import_modal_mode.set(Some(LibraryImportMode::EnrichInPlace));
                                    import_modal_open.set(true);
                                },
                                IconSparkles { size: 15 }
                                span { "Enrich Library" }
                            }
                            button {
                                r#type: "button",
                                class: SECONDARY_BUTTON_CLASS,
                                onclick: move |_| {
                                    folder_name.set(existing.name.clone());
                                    folder_path.set(existing.path.clone());
                                    error.set(String::new());
                                    success_msg.set(String::new());
                                    editing.set(true);
                                },
                                "Edit Folder"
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
                            let unit_word = if batch.total_units == 1 { "unit" } else { "units" };
                            let action_label = if batch.mode == LibraryImportMode::EnrichInPlace {
                                "library enrichment"
                            } else {
                                "library import"
                            };
                            success_msg.set(format!(
                                "Started {action_label} ({} {unit_word}). Track live progress on the Activity page.",
                                batch.total_units
                            ));
                            error.set(String::new());
                        }
                    },
                }
            }

            match &*settings_resource.read() {
                None => rsx! {
                    Panel { title: "Discovery & Recommendations",
                        Loading {}
                    }
                    Panel { title: "Library Behavior & External Clients",
                        Loading {}
                    }
                },
                Some(Err(e)) => rsx! {
                    Panel { title: "Discovery & Recommendations",
                        LoadError { message: friendly_error(e), on_retry: move |_| settings_resource.restart() }
                    }
                },
                Some(Ok(settings)) => rsx! {
                    FolderSettingsForm {
                        initial: FolderSettingsSnapshot::from_settings(settings),
                        settings_resource,
                        lossy_backend_names: lossy_backends.read().as_ref().and_then(|v| v.clone()),
                        show_missing_folder_warning: current_folder.is_none() && !folder_loading(),
                        on_discovery_settings_changed,
                    }
                },
            }
        }
    }
}

#[component]
fn FolderSettingsForm(
    initial: FolderSettingsSnapshot,
    settings_resource: Resource<Result<UserSettings, ServerFnError>>,
    lossy_backend_names: Option<String>,
    show_missing_folder_warning: bool,
    on_discovery_settings_changed: Option<EventHandler<()>>,
) -> Element {
    let auth = use_auth();
    let settings_ctx = try_use_context::<crate::Settings>();

    // Library settings state, initialized directly from server settings on mount
    let mut accept_shares = use_signal(|| initial.accept_shares);
    let mut accept_shares_busy = use_signal(|| false);
    let mut auto_delete_enabled = use_signal(|| initial.auto_delete_enabled);
    let auto_delete_busy = use_signal(|| false);
    let mut external_rating_sync_enabled = use_signal(|| initial.external_rating_sync_enabled);
    let external_rating_sync_busy = use_signal(|| false);
    let mut discovery_promote_threshold =
        use_signal(|| initial.discovery_promote_threshold.clone());
    let mut lb_username = use_signal(|| initial.listenbrainz_username.clone());
    let mut lb_token = use_signal(|| initial.listenbrainz_token.clone());
    let mut lb_publish_feedback = use_signal(|| initial.listenbrainz_publish_feedback);
    let lb_publish_feedback_busy = use_signal(|| false);
    let mut deezer_recommendations = use_signal(|| initial.deezer_recommendations);
    let deezer_recommendations_busy = use_signal(|| false);
    let mut lossy_fallback = use_signal(|| initial.lossy_fallback);
    let discovery_error = use_signal(String::new);
    let discovery_saved = use_signal(String::new);
    let behavior_error = use_signal(String::new);
    let behavior_saved = use_signal(String::new);

    // Discovery settings state, initialized directly from server settings on mount
    let mut discovery_enabled = use_signal(|| initial.discovery_enabled);
    let discovery_enabled_busy = use_signal(|| false);
    let mut discovery_seasonal_enabled = use_signal(|| initial.discovery_seasonal_enabled);
    let discovery_seasonal_enabled_busy = use_signal(|| false);
    let mut discovery_profiles = use_signal(|| initial.discovery_profiles.clone());
    let mut pl_name_safe = use_signal(|| initial.pl_name_safe.clone());
    let mut pl_name_mix = use_signal(|| initial.pl_name_mix.clone());
    let mut pl_name_wild = use_signal(|| initial.pl_name_wild.clone());
    // Per-profile track counts and lifetimes
    let mut tc_safe = use_signal(|| initial.tc_safe.clone());
    let mut tc_mix = use_signal(|| initial.tc_mix.clone());
    let mut tc_wild = use_signal(|| initial.tc_wild.clone());
    let mut lt_safe = use_signal(|| initial.lt_safe.clone());
    let mut lt_mix = use_signal(|| initial.lt_mix.clone());
    let mut lt_wild = use_signal(|| initial.lt_wild.clone());

    // Keep form in sync if settings_resource reloads a different server snapshot
    // without overwriting in-progress edits on unrelated re-renders.
    let mut last_synced = use_signal(|| initial.clone());
    use_effect(use_reactive(&initial, move |next| {
        if *last_synced.peek() != next {
            last_synced.set(next.clone());
            accept_shares.set(next.accept_shares);
            auto_delete_enabled.set(next.auto_delete_enabled);
            external_rating_sync_enabled.set(next.external_rating_sync_enabled);
            discovery_promote_threshold.set(next.discovery_promote_threshold);
            lb_username.set(next.listenbrainz_username);
            lb_token.set(next.listenbrainz_token);
            lb_publish_feedback.set(next.listenbrainz_publish_feedback);
            deezer_recommendations.set(next.deezer_recommendations);
            lossy_fallback.set(next.lossy_fallback);
            discovery_enabled.set(next.discovery_enabled);
            discovery_seasonal_enabled.set(next.discovery_seasonal_enabled);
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
    let behavior_saver = SettingSaver {
        stored: settings_resource,
        error: behavior_error,
        saved: None,
        auth: None,
    }
    .with_saved(behavior_saved)
    .with_auth(auth);

    // Each puts one input's stored value in place: after a save only the saved input is
    // refilled, so the reply never overwrites another field being typed in.
    let show_accept_shares = move |s: &UserSettings| accept_shares.set(s.accept_shares);
    let show_threshold = move |s: &UserSettings| {
        discovery_promote_threshold.set(s.discovery_promote_threshold.to_string())
    };
    let show_lb_username = move |s: &UserSettings| {
        lb_username.set(s.listenbrainz_username.clone().unwrap_or_default())
    };
    let show_lb_token = move |s: &UserSettings| {
        lb_token.set(s.listenbrainz_token.clone().unwrap_or_default());
        if let Some(mut ctx) = settings_ctx {
            ctx.set(s.clone());
        }
        // Only clear the toggle when the server saved an empty token and no toggle save is
        // currently in flight, avoiding a race when pasting a token and immediately toggling.
        let token_cleared = s
            .listenbrainz_token
            .as_deref()
            .map(str::trim)
            .is_none_or(str::is_empty);
        if token_cleared && !*lb_publish_feedback_busy.peek() {
            lb_publish_feedback.set(false);
        }
    };
    let show_profiles =
        move |s: &UserSettings| discovery_profiles.set(s.discovery_profiles.clone());
    let show_lossy = move |s: &UserSettings| lossy_fallback.set(s.lossy_fallback);

    rsx! {
                    // Panel 1: Discovery & Recommendations
                    Panel { title: "Discovery & Recommendations",
                        Messages { error: discovery_error(), success: discovery_saved() }
                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary mb-4",
                            "Automatically download new tracks based on what you play and star in Navidrome, plus your ListenBrainz listens when a username is saved."
                        }
                        div { class: "space-y-4",
                            // Enable/disable seasonal mixes toggle
                            div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                div { class: "space-y-1",
                                    p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                        "Enable Seasonal Mixes"
                                    }
                                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                        "Show seasonal mixes in the sidebar, Home, and Discover, and generate seasonal playlists during Discovery runs."
                                    }
                                }
                                Toggle {
                                    on: discovery_seasonal_enabled(),
                                    on_class: "bg-beet-leaf-solid",
                                    aria_label: "Enable Seasonal Mixes",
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

                            // Enable/disable discovery toggle (directly above Discovery Playlists config)
                            div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                div { class: "space-y-1",
                                    p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                        "Enable Discovery"
                                    }
                                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                        "Periodically generate playlists of new tracks inside your music library folder."
                                    }
                                }
                                Toggle {
                                    on: discovery_enabled(),
                                    on_class: "bg-beet-leaf-solid",
                                    aria_label: "Enable Discovery",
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

                            if discovery_enabled() {
                                if show_missing_folder_warning {
                                    div { class: "px-4 py-3 rounded-[8px] bg-beet-gold-surface border border-beet-gold/30 text-[13px] leading-[1.4] text-beet-gold",
                                        "Set your music library folder above before running Discovery."
                                    }
                                }

                                // Playlists: toggle + name + track count + lifetime per profile
                                div { class: "p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle space-y-3",
                                    div { class: "space-y-1",
                                        p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "Discovery Playlists"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Toggle which profiles to generate and customize each playlist name, track count, and lifetime."
                                        }
                                    }
                                    div { class: "space-y-3",
                                        for (label, slug, value, color, active_pill, name_signal, tc_signal, lt_signal) in [
                                            ("Safe", "safe", "Conservative", "border-beet-gold/30 bg-beet-gold-surface", "bg-beet-gold/20 text-beet-gold border border-beet-gold/30", &pl_name_safe, &tc_safe, &lt_safe),
                                            ("Mix", "mix", "Balanced", "border-beet-leaf-solid/30 bg-beet-leaf-surface", "bg-beet-leaf-solid/20 text-beet-leaf-text border border-beet-leaf-solid/30", &pl_name_mix, &tc_mix, &lt_mix),
                                            ("Wild", "wild", "Adventurous", "border-beet-accent-solid/40 bg-beet-accent-surface", "bg-beet-accent-solid/25 text-beet-accent-text border border-beet-accent-solid/40", &pl_name_wild, &tc_wild, &lt_wild),
                                        ] {
                                            {
                                                let active = discovery_profiles().split(',').any(|p| p.trim() == value);
                                                rsx! {
                                                    div {
                                                        class: format!(
                                                            "p-3 rounded-[8px] border transition-colors space-y-3 {}",
                                                            if active { color } else { "border-beet-border-subtle bg-beet-surface-low/60 opacity-55" }
                                                        ),
                                                        div { class: "flex flex-wrap sm:flex-nowrap items-center gap-3",
                                                            // Profile toggle pill
                                                            button {
                                                                r#type: "button",
                                                                aria_pressed: if active { "true" } else { "false" },
                                                                class: format!(
                                                                    "shrink-0 min-h-[36px] h-9 min-w-[72px] px-3 text-[12px] tabular-nums-mono font-semibold rounded-[8px] cursor-pointer transition-colors text-center {}",
                                                                    if active { active_pill } else { "bg-beet-surface border border-beet-border-default text-beet-text-tertiary hover:text-beet-text-primary" }
                                                                ),
                                                                onclick: move |_| {
                                                                    let current: Vec<String> = discovery_profiles().split(',')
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
                                                                "{label}"
                                                            }
                                                            // Name input
                                                            input {
                                                                id: "discovery-playlist-name-{slug}",
                                                                aria_label: "{label} playlist name",
                                                                class: "flex-1 min-w-0 min-h-[36px] h-9 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary text-[13px] placeholder:text-beet-text-tertiary transition-colors disabled:opacity-50",
                                                                value: "{name_signal}",
                                                                disabled: !active,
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
                                                                placeholder: value,
                                                            }
                                                        }
                                                        // Per-profile track count and lifetime
                                                        if active {
                                                            div { class: "flex flex-wrap items-center gap-4",
                                                                div { class: "flex items-center gap-2",
                                                                    label {
                                                                        r#for: "discovery-tracks-{slug}",
                                                                        class: "text-[13px] text-beet-text-secondary",
                                                                        "Tracks"
                                                                    }
                                                                    input {
                                                                        id: "discovery-tracks-{slug}",
                                                                        class: "w-20 min-h-[36px] h-9 px-2 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary tabular-nums-mono text-[13px] text-center transition-colors",
                                                                        r#type: "number",
                                                                        min: TRACK_COUNTS.start().to_string(),
                                                                        max: TRACK_COUNTS.end().to_string(),
                                                                        value: "{tc_signal}",
                                                                        oninput: {
                                                                            let sig = *tc_signal;
                                                                            move |e: Event<FormData>| sig.clone().set(e.value())
                                                                        },
                                                                        onchange: {
                                                                            let field = *tc_signal;
                                                                            move |_: Event<FormData>| {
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
                                                                div { class: "flex items-center gap-2",
                                                                    label {
                                                                        r#for: "discovery-days-{slug}",
                                                                        class: "text-[13px] text-beet-text-secondary",
                                                                        "Days"
                                                                    }
                                                                    input {
                                                                        id: "discovery-days-{slug}",
                                                                        class: "w-20 min-h-[36px] h-9 px-2 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary tabular-nums-mono text-[13px] text-center transition-colors",
                                                                        r#type: "number",
                                                                        min: LIFETIME_DAYS.start().to_string(),
                                                                        max: LIFETIME_DAYS.end().to_string(),
                                                                        value: "{lt_signal}",
                                                                        oninput: {
                                                                            let sig = *lt_signal;
                                                                            move |e: Event<FormData>| sig.clone().set(e.value())
                                                                        },
                                                                        onchange: {
                                                                            let field = *lt_signal;
                                                                            move |_: Event<FormData>| {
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

                            div { class: "pt-2 space-y-4",
                                SectionTitle { title: "Recommendation Sources" }

                                // ListenBrainz credentials
                                div { class: "p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle space-y-4",
                                    div { class: "space-y-2",
                                        label {
                                            r#for: "listenbrainz-username",
                                            class: "block text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "ListenBrainz Username"
                                        }
                                        input {
                                            id: "listenbrainz-username",
                                            class: "w-full min-h-[40px] h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary text-[13px] placeholder:text-beet-text-tertiary transition-colors",
                                            value: "{lb_username}",
                                            oninput: move |e| lb_username.set(e.value()),
                                            onchange: move |_| {
                                                let change = api::UpdateUserSettings {
                                                    listenbrainz_username: Some(lb_username().trim().to_string()),
                                                    ..Default::default()
                                                };
                                                discovery_saver.save(Ok(change), show_lb_username)
                                            },
                                            placeholder: "Enter ListenBrainz username",
                                            r#type: "text",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Your ListenBrainz history joins your Navidrome plays for recommendations."
                                        }
                                    }
                                    div { class: "space-y-2",
                                        label {
                                            r#for: "listenbrainz-token",
                                            class: "block text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "ListenBrainz Token (optional)"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Optional for recommendations (unlocks ListenBrainz artist rankings and higher rate limits). Required to publish likes and dislikes."
                                        }
                                        input {
                                            id: "listenbrainz-token",
                                            class: "w-full min-h-[40px] h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary tabular-nums-mono text-[13px] placeholder:text-beet-text-tertiary transition-colors",
                                            value: "{lb_token}",
                                            oninput: move |e| lb_token.set(e.value()),
                                            onchange: move |_| {
                                                let change = api::UpdateUserSettings {
                                                    listenbrainz_token: Some(lb_token().trim().to_string()),
                                                    ..Default::default()
                                                };
                                                discovery_saver.save(Ok(change), show_lb_token)
                                            },
                                            placeholder: "Enter ListenBrainz token",
                                            r#type: "password",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                        }
                                    }
                                    {
                                        let has_lb_token = !lb_token().trim().is_empty();
                                        let toggle_locked = !has_lb_token && !lb_publish_feedback();
                                        let title_class = if toggle_locked {
                                            "text-[15px] font-medium leading-[1.35] text-beet-text-secondary"
                                        } else {
                                            "text-[15px] font-medium leading-[1.35] text-beet-text-primary"
                                        };
                                        rsx! {
                                            div { class: "pt-4 border-t border-beet-border-subtle flex items-start sm:items-center justify-between gap-4",
                                                div { class: "min-w-0 space-y-1",
                                                    p { class: "{title_class}",
                                                        "Publish likes and dislikes to ListenBrainz"
                                                    }
                                                    p {
                                                        id: "listenbrainz-publish-feedback-desc",
                                                        class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                                        if has_lb_token {
                                                            "Publicly sends new stars and 4-5★ ratings as Loved, 1-2★ or dropped tracks as Hated, and clears feedback when removed (when a MusicBrainz ID is available)."
                                                        } else {
                                                            "Enter a ListenBrainz token above to publicly publish new likes and dislikes to ListenBrainz."
                                                        }
                                                    }
                                                }
                                                Toggle {
                                                    on: lb_publish_feedback(),
                                                    on_class: "bg-beet-leaf-solid",
                                                    aria_label: "Publish likes and dislikes to ListenBrainz",
                                                    aria_describedby: "listenbrainz-publish-feedback-desc",
                                                    disabled: lb_publish_feedback_busy() || toggle_locked,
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
                                        }
                                    }
                                }

                                // Deezer recommendations
                                div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                    div { class: "space-y-1",
                                        p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "Also use Deezer for recommendations"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Sends the names of artists you play to Deezer. Deezer has not approved this use."
                                        }
                                    }
                                    Toggle {
                                        on: deezer_recommendations(),
                                        on_class: "bg-beet-leaf-solid",
                                        aria_label: "Also use Deezer for recommendations",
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
                    }

                    // Panel 2: Library Behavior & External Clients
                    Panel { title: "Library Behavior & External Clients",
                        Messages { error: behavior_error(), success: behavior_saved() }
                        div { class: "space-y-4",
                            // Track Sharing
                            div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                div { class: "space-y-1",
                                    p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                        "Allow other users to share music to my library"
                                    }
                                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                        "Let other household members share tracks and albums directly into your personal library via zero-copy hardlinks."
                                    }
                                }
                                Toggle {
                                    on: accept_shares(),
                                    on_class: "bg-beet-leaf-solid",
                                    aria_label: "Allow other users to share music to my library",
                                    disabled: accept_shares_busy(),
                                    onclick: move |_| {
                                        if *accept_shares_busy.peek() {
                                            return;
                                        }
                                        accept_shares_busy.set(true);
                                        let next = !accept_shares();
                                        accept_shares.set(next);
                                        let change = api::UpdateUserSettings {
                                            accept_shares: Some(next),
                                            ..Default::default()
                                        };
                                        spawn(async move {
                                            behavior_saver.save(Ok(change), show_accept_shares).await;
                                            accept_shares_busy.set(false);
                                        });
                                    },
                                }
                            }

                            if let Some(names) = lossy_backend_names.as_deref() {
                                div { class: "p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle space-y-3",
                                    div { class: "space-y-1",
                                        label {
                                            r#for: "lossy-fallback-select",
                                            class: "block text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "When only {names} has it"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Its files are lossy. Auto-download looks there only when no other source has a match it would take, and never replaces a copy already in your library."
                                        }
                                    }
                                    StudioSelect {
                                        id: "lossy-fallback-select",
                                        name: "lossy_fallback",
                                        aria_label: format!("When only {names} has it"),
                                        value: lossy_fallback().as_str().to_string(),
                                        options: LossyFallback::ALL
                                            .into_iter()
                                            .map(|choice| SelectOption::new(choice.as_str(), lossy_label(choice)))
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
                                                .ok_or_else(|| "Choose one of the three".to_string());
                                            behavior_saver.save(change, show_lossy)
                                        },
                                    }
                                }
                            }

                            // External Subsonic Client Compatibility
                            div { class: "pt-2 space-y-4",
                                SectionTitle { title: "External Subsonic Client Compatibility" }
                                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "Soulbeet uses Keep and Drop directly and keeps stars as pure 1 to 5 ratings. Enable compatibility sync if you curate Discovery tracks using star ratings in third-party Subsonic clients such as Symfonium or Navidrome Web."
                                }

                                // External star rating sync toggle
                                div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                    div { class: "space-y-1",
                                        p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "Sync star ratings from external clients for Discovery"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Treat 1-star ratings as Drop and threshold-or-higher ratings as Keep when syncing ratings made outside Soulbeet."
                                        }
                                    }
                                    Toggle {
                                        on: external_rating_sync_enabled(),
                                        on_class: "bg-beet-leaf-solid",
                                        aria_label: "Sync star ratings from external clients for Discovery",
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

                                // Discovery promote threshold (gated under external compat toggle)
                                if external_rating_sync_enabled() {
                                    div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                        div { class: "space-y-1",
                                            label {
                                                r#for: "discovery-promote-threshold",
                                                class: "block text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                                "External client promote threshold"
                                            }
                                            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                                "Promote pending discovery tracks during sync when rated at or above this in an external Subsonic client."
                                            }
                                        }
                                        input {
                                            id: "discovery-promote-threshold",
                                            class: "w-20 min-h-[36px] h-9 px-2 rounded-[8px] bg-beet-surface-low border border-beet-border-default {FOCUS_RING} text-beet-text-primary tabular-nums-mono text-[13px] text-center shrink-0 transition-colors",
                                            value: "{discovery_promote_threshold}",
                                            oninput: move |e| discovery_promote_threshold.set(e.value()),
                                            onchange: move |_| {
                                                let change = typed_number(
                                                    &discovery_promote_threshold(),
                                                    "The discovery promote threshold",
                                                    PROMOTE_THRESHOLDS,
                                                )
                                                .map(|n| api::UpdateUserSettings {
                                                    discovery_promote_threshold: Some(n),
                                                    ..Default::default()
                                                });
                                                behavior_saver.save(change, show_threshold)
                                            },
                                            r#type: "number",
                                            min: PROMOTE_THRESHOLDS.start().to_string(),
                                            max: PROMOTE_THRESHOLDS.end().to_string(),
                                        }
                                    }
                                }

                                // Auto-delete 1-star toggle
                                div { class: "flex items-center justify-between gap-4 p-4 bg-beet-surface rounded-[12px] border border-beet-border-subtle",
                                    div { class: "space-y-1",
                                        p { class: "text-[15px] font-medium leading-[1.35] text-beet-text-primary",
                                            "Auto-delete 1-star tracks"
                                        }
                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                            "Automatically delete files rated 1 star in Navidrome or external Subsonic clients during sync."
                                        }
                                    }
                                    Toggle {
                                        on: auto_delete_enabled(),
                                        on_class: "bg-beet-crimson-solid",
                                        aria_label: "Auto-delete 1-star tracks",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_settings_form_initializes_from_loaded_settings_on_first_render() {
        let loaded = UserSettings {
            accept_shares: false,
            auto_delete_enabled: true,
            external_rating_sync_enabled: false,
            discovery_promote_threshold: 4,
            listenbrainz_username: Some("alice_lb".to_string()),
            listenbrainz_token: Some("secret-tok".to_string()),
            deezer_recommendations: true,
            lossy_fallback: LossyFallback::Auto,
            discovery_enabled: true,
            discovery_seasonal_enabled: false,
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
                let stored = use_resource(|| async { Ok::<_, ServerFnError>(UserSettings::default()) });
                rsx! {
                    FolderSettingsForm {
                        initial,
                        settings_resource: stored,
                        lossy_backend_names: None,
                        show_missing_folder_warning: false,
                        on_discovery_settings_changed: None,
                    }
                }
            },
            snapshot,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        // Discovery is enabled on first paint (no flash of collapsed discovery section)
        assert!(html.contains("Discovery Playlists"), "{html}");
        assert!(html.contains("value=\"My Safe\""), "{html}");
        assert!(html.contains("value=\"My Wild\""), "{html}");
        assert!(html.contains("value=\"alice_lb\""), "{html}");
        // External rating sync is false, so promote threshold input is hidden immediately
        assert!(!html.contains("discovery-promote-threshold"), "{html}");
    }

    #[test]
    fn the_lossy_choice_names_only_backends_whose_files_are_lossy() {
        assert_eq!(lossy_names(["slskd", "archive"].into_iter()), None);
        assert_eq!(
            lossy_names(["slskd", "ytdlp"].into_iter()).as_deref(),
            Some("YouTube Music")
        );
        assert_eq!(
            LossyFallback::ALL.map(lossy_label),
            ["Never use it", "Ask me", "Download automatically (lossy)"]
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
