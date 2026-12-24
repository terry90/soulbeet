use super::mixes::{Mix, MixEditor, PlaylistRetry};
use super::*;
use crate::{ConfirmModal, IconChevronDown, IconChevronRight, IconChevronUp};

fn toggle_profile(current: &str, profile: &'static str) -> Option<UpdateUserSettings> {
    let mut profiles: Vec<_> = current
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if profiles.contains(&profile) {
        profiles.retain(|p| *p != profile);
    } else {
        profiles.push(profile);
    }
    (!profiles.is_empty()).then(|| UpdateUserSettings {
        discovery_profiles: Some(profiles.join(",")),
        expected_discovery_profiles: Some(current.to_string()),
        ..Default::default()
    })
}

#[component]
pub fn DiscoverySettingsPanel(
    #[props(default)] on_discovery_settings_changed: Option<EventHandler<()>>,
    #[props(default)] on_open_discover: Option<EventHandler<()>>,
    #[props(default)] selected_mix: Option<String>,
    on_open_mixes: EventHandler<Option<String>>,
    on_open_library: EventHandler<()>,
    on_open_history: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let settings = use_settings();
    let mut folder = use_resource(move || async move { auth.call(get_user_folder()).await });
    let Some(confirmed) = settings.get() else {
        return rsx! { Loading {} };
    };
    rsx! {
        div { class: "space-y-6",
            match &*folder.read() {
                Some(Ok(None)) => rsx! {
                    div { class: "flex flex-wrap gap-x-3 items-center text-[13px] text-beet-gold",
                        "{t.settings_discovery_missing_folder_warning()}"
                        button { r#type: "button", class: LINK, onclick: move |_| on_open_library.call(()),
                            "{t.settings_library_set_folder()}"
                        }
                    }
                },
                Some(Err(e)) => rsx! {
                    LoadError { message: friendly_error(e), on_retry: move |_| folder.restart() }
                },
                _ => rsx! {},
            }
            DiscoverySettingsForm {
                confirmed: confirmed.clone(),
                on_discovery_settings_changed,
                selected_mix,
                on_open_mixes,
                on_open_history,
            }
            ConnectedServices { confirmed, on_open_discover }
        }
    }
}

#[component]
pub(super) fn DiscoverySettingsForm(
    confirmed: UserSettings,
    on_discovery_settings_changed: Option<EventHandler<()>>,
    #[props(default)] selected_mix: Option<String>,
    on_open_mixes: EventHandler<Option<String>>,
    on_open_history: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let saver = use_context::<SettingSaver>();
    let mut drafts = use_context::<Signal<MixDrafts>>();
    let mut pending = use_signal(|| None::<(String, UpdateUserSettings)>);
    let busy = (saver.busy)() || !confirmed.supports_settings_preconditions;
    let enabled = confirmed.discovery_enabled;
    let seasonal = confirmed.discovery_seasonal_enabled;
    let skip_live = confirmed.discovery_skip_live_recordings;
    let mixes = Mix::all(&confirmed);
    let active = |mix: &Mix| {
        confirmed
            .discovery_profiles
            .split(',')
            .any(|p| p.trim() == mix.profile)
    };
    let active_mixes = mixes
        .iter()
        .filter(|mix| active(mix))
        .map(Mix::title)
        .collect::<Vec<_>>();
    let only_one = active_mixes.len() == 1;
    let active_names = active_mixes.join(", ");
    let expected_profiles = confirmed.discovery_profiles.clone();
    let history = if confirmed.scrobble_discovery_previews {
        t.settings_discovery_history_on()
    } else {
        t.settings_status_off()
    };
    let on_saved = move |saved: UserSettings| {
        drafts.write().record_failures(saved);
        if let Some(callback) = on_discovery_settings_changed {
            callback.call(());
        }
    };
    let save = move |change| saver.save_with_callback(change, on_saved);
    let mut request = move |turning_off: bool, names: String, change: UpdateUserSettings| {
        if turning_off {
            pending.set(Some((names, change)));
        } else {
            save(change);
        }
    };
    let blurbs = [
        t.settings_discovery_profile_safe_blurb(),
        t.settings_discovery_profile_mix_blurb(),
        t.settings_discovery_profile_wild_blurb(),
    ];

    rsx! {
        SettingsSection {
            title: t.settings_discovery_playlists_title(),
            if let Some((names, change)) = pending() {
                ConfirmModal {
                    message: format!("{names} · {}", t.settings_discovery_remove_warning()),
                    confirm_label: t.settings_discovery_turn_off(),
                    on_cancel: move |_| pending.set(None),
                    on_confirm: move |_| {
                        pending.set(None);
                        if !busy { save(change.clone()); }
                    },
                }
            }
            {saver.messages()}
            PlaylistRetry { on_updated: on_discovery_settings_changed }
            if !confirmed.supports_settings_preconditions {
                p { class: DETAIL, "{t.settings_history_unsupported()}" }
            }
            SettingList {
                div { id: "settings-focus-mixes", tabindex: "-1", class: "scroll-mt-5",
                    SwitchRow {
                        id: "discovery-mixes-description",
                        title: t.settings_discovery_weekly_title(),
                        detail: t.settings_discovery_weekly_desc(),
                        on: enabled, disabled: busy,
                        onclick: move |_| request(enabled, active_names.clone(), UpdateUserSettings {
                            discovery_enabled: Some(!enabled),
                            expected_discovery_profiles: Some(expected_profiles.clone()),
                            ..Default::default()
                        }),
                    }
                }
                for (mix, blurb) in mixes.iter().zip(blurbs) {
                    {
                        let key = mix.profile;
                        let title = mix.title();
                        let switch_title = title.clone();
                        let is_active = active(mix);
                        let last = is_active && only_one;
                        let expanded = selected_mix.as_deref() == Some(key);
                        let change = toggle_profile(&confirmed.discovery_profiles, key);
                        rsx! {
                            SettingRow { key: "{key}", stack: true,
                                div { class: "flex items-center justify-between gap-4",
                                    button {
                                        id: "settings-focus-mix-{key}",
                                        r#type: "button",
                                        class: "group flex flex-1 items-center gap-3 min-w-0 min-h-[44px] rounded-lg cursor-pointer text-left scroll-mt-5",
                                        aria_label: "{title}",
                                        aria_expanded: if expanded { "true" } else { "false" },
                                        aria_controls: "mix-editor-{key}",
                                        aria_describedby: "mix-{key}-description",
                                        onclick: move |_| on_open_mixes.call((!expanded).then(|| key.to_string())),
                                        span { class: "min-w-0 flex-1 space-y-0.5",
                                            span { class: "block {TITLE}", "{title}" }
                                            span { id: "mix-{key}-description", class: "block {DETAIL}",
                                                span { class: "inline-block", "{mix.summary()}" }
                                                span { class: "hidden sm:inline", " · {blurb}" }
                                                if last && enabled {
                                                    span { class: "block", "{t.settings_discovery_last_mix()}" }
                                                }
                                            }
                                        }
                                        span { class: "shrink-0 text-beet-text-secondary group-hover:text-beet-text-primary",
                                            if expanded { IconChevronUp { size: 17 } } else { IconChevronDown { size: 17 } }
                                        }
                                    }
                                    Toggle {
                                        on: is_active,
                                        on_class: "bg-beet-leaf-solid",
                                        aria_label: t.settings_discovery_enable_playlist_aria(&title),
                                        aria_describedby: format!("mix-{key}-description discovery-mixes-description"),
                                        disabled: busy || last || !enabled,
                                        onclick: move |_| {
                                            if let Some(change) = change.clone() { request(is_active, switch_title.clone(), change); }
                                        }
                                    }
                                }
                                div { id: "mix-editor-{key}", class: "min-w-0 space-y-3", hidden: !expanded,
                                    if expanded {
                                        p { class: "sm:hidden {DETAIL}", "{blurb}" }
                                        MixEditor {
                                            mix: mix.clone(),
                                            on_cancel: move |_| on_open_mixes.call(None),
                                            on_discovery_settings_changed,
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                SwitchRow {
                    id: "discovery-seasonal-description",
                    title: t.settings_discovery_seasonal_title(),
                    detail: t.settings_discovery_seasonal_desc(),
                    on: seasonal, disabled: busy,
                    onclick: move |_| request(seasonal, t.settings_discovery_seasonal_title().to_string(), UpdateUserSettings {
                        discovery_seasonal_enabled: Some(!seasonal),
                        ..Default::default()
                    }),
                }
                SwitchRow {
                    id: "discovery-live-description",
                    title: t.settings_discovery_skip_live_title(),
                    detail: t.settings_discovery_skip_live_desc(),
                    on: skip_live, disabled: busy,
                    onclick: move |_| save(UpdateUserSettings {
                        discovery_skip_live_recordings: Some(!skip_live),
                        ..Default::default()
                    }),
                }
                if confirmed.supports_settings_preconditions {
                    SettingRow { stack: true,
                        button {
                            r#type: "button", class: "flex min-h-[44px] items-center justify-between gap-3 cursor-pointer text-left",
                            onclick: move |_| on_open_history.call(()),
                            span { class: TITLE, "{t.settings_history_previews()}" }
                            span { class: "inline-flex shrink-0 items-center gap-2 text-[13px] text-beet-text-secondary",
                                "{history}"
                                IconChevronRight { size: 17 }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub(super) fn ConnectedServices(
    confirmed: UserSettings,
    on_open_discover: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let saver = use_setting_saver();
    let mut expanded = use_signal(|| false);
    let mut username = use_signal(|| None::<String>);
    let mut token = use_signal(|| None::<String>);
    let busy = (saver.busy)() || !confirmed.supports_settings_preconditions;
    let linked = confirmed
        .listenbrainz_username
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let has_token = confirmed
        .listenbrainz_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let publish = confirmed.listenbrainz_publish_feedback;
    let deezer = confirmed.deezer_recommendations;
    let saved_username = confirmed.listenbrainz_username.unwrap_or_default();
    let saved_token = confirmed.listenbrainz_token.unwrap_or_default();
    let shown_username = username().unwrap_or_else(|| saved_username.clone());
    let shown_token = token().unwrap_or_else(|| saved_token.clone());
    let changed_name = shown_username.trim() != saved_username;
    let changed_token = shown_token.trim() != saved_token;
    let publish_detail = if has_token {
        t.settings_discovery_lb_publish_desc_active()
    } else {
        t.settings_discovery_lb_publish_desc_locked()
    };
    rsx! {
        SettingsSection {
            title: t.settings_discovery_sources_title(),
            {saver.messages()}
            SettingList {
                SettingRow { stack: true,
                    button {
                        r#type: "button", class: "flex min-h-[44px] items-center justify-between gap-3 cursor-pointer text-left",
                        aria_expanded: expanded(), aria_controls: "listenbrainz-account",
                        onclick: move |_| expanded.toggle(),
                        span { class: TITLE, "ListenBrainz" }
                        span { class: "inline-flex items-center gap-2 text-[13px] text-beet-text-secondary",
                            if linked { "{t.settings_status_linked()}" } else { "{t.settings_status_off()}" }
                            if expanded() { IconChevronUp { size: 17 } } else { IconChevronDown { size: 17 } }
                        }
                    }
                    if expanded() {
                        div { id: "listenbrainz-account", class: "space-y-3",
                            p { class: DETAIL, "{t.settings_discovery_lb_desc()}" }
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3",
                                div {
                                    label { r#for: "listenbrainz-username", class: LABEL_CLASS, "{t.settings_discovery_lb_username_label()}" }
                                    crate::KeptInput {
                                        id: "listenbrainz-username", r#type: "text",
                                        class: SETTINGS_INPUT_CLASS,
                                        value: shown_username, disabled: busy,
                                        oninput: move |e: FormEvent| username.set(Some(e.value())),
                                        placeholder: t.settings_discovery_lb_username_placeholder(),
                                        autocapitalize: "none", "autocorrect": "off", spellcheck: "false",
                                    }
                                }
                                div {
                                    label { r#for: "listenbrainz-token", class: LABEL_CLASS, "{t.settings_discovery_lb_token_label()}" }
                                    SecretInput {
                                        id: "listenbrainz-token", value: shown_token,
                                        placeholder: t.settings_discovery_lb_token_placeholder(),
                                        autocomplete: "off", mono: true, disabled: busy,
                                        oninput: move |v| token.set(Some(v)),
                                    }
                                }
                            }
                            if changed_name || changed_token {
                                div { class: "flex flex-wrap gap-2",
                                    button {
                                        r#type: "button", disabled: busy, class: PRIMARY_BUTTON_CLASS,
                                        onclick: move |_| {
                                            let change = UpdateUserSettings {
                                                listenbrainz_username: username().filter(|_| changed_name).map(|s| s.trim().to_string()),
                                                listenbrainz_token: token().filter(|_| changed_token).map(|s| s.trim().to_string()),
                                                ..Default::default()
                                            };
                                            saver.save_with_callback(change, move |_| {
                                                username.set(None);
                                                token.set(None);
                                            });
                                        },
                                        "{t.settings_save()}"
                                    }
                                    button {
                                        r#type: "button", disabled: busy, class: FORM_SECONDARY_BUTTON_CLASS,
                                        onclick: move |_| {
                                            username.set(None);
                                            token.set(None);
                                            saver.clear();
                                        },
                                        "{t.settings_cancel()}"
                                    }
                                }
                            }
                        }
                    }
                }
                SwitchRow {
                    id: "listenbrainz-publish-feedback-desc",
                    title: t.settings_discovery_lb_publish_title(),
                    detail: publish_detail,
                    on: publish, disabled: busy || (!publish && (!has_token || changed_token)),
                    onclick: move |_| saver.save(UpdateUserSettings {
                        listenbrainz_publish_feedback: Some(!publish),
                        ..Default::default()
                    }),
                }
                SwitchRow {
                    id: "deezer-recommendations-description",
                    title: t.settings_discovery_deezer_title(),
                    detail: t.settings_discovery_deezer_desc(),
                    on: deezer, disabled: busy,
                    onclick: move |_| saver.save(UpdateUserSettings {
                        deezer_recommendations: Some(!deezer),
                        ..Default::default()
                    }),
                }
                if let Some(open_discover) = on_open_discover {
                    SettingRow { stack: true,
                        button {
                            r#type: "button", class: "flex flex-wrap min-h-[44px] items-center justify-between gap-x-3 gap-y-1 cursor-pointer text-left",
                            onclick: move |_| open_discover.call(()),
                            span { class: TITLE, "{t.settings_discovery_taste_dna_row_title()}" }
                            span { class: "inline-flex items-center gap-2 text-[13px] text-beet-text-secondary",
                                "{t.settings_discovery_tune_in_discover()}"
                                IconChevronRight { size: 17 }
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

    fn discovery(confirmed: UserSettings, selected: Option<String>) -> VirtualDom {
        VirtualDom::new_with_props(
            |(confirmed, selected): (UserSettings, Option<String>)| {
                let state = use_signal(|| Some(confirmed.clone()));
                let loaded = use_signal(|| true);
                let auth = use_signal(|| None);
                let mut selected = use_signal(|| selected);
                use_context_provider(|| crate::Auth::new(auth));
                use_context_provider(|| crate::Settings::new(state, loaded));
                use_mix_drafts();
                rsx! {
                    DiscoverySettingsForm {
                        confirmed,
                        selected_mix: selected(),
                        on_discovery_settings_changed: None,
                        on_open_mixes: move |profile| selected.set(profile),
                        on_open_history: |_| {},
                    }
                }
            },
            (confirmed, selected),
        )
    }

    #[test]
    fn the_selected_mix_has_one_inline_editor_even_when_it_is_off() {
        for enabled in [false, true] {
            let mut dom = discovery(
                UserSettings {
                    discovery_enabled: enabled,
                    discovery_profiles: "Conservative".into(),
                    discovery_track_count: r#"{"Conservative":3,"Balanced":17,"Adventurous":9}"#
                        .into(),
                    ..UserSettings::defaults("alice")
                },
                Some("Balanced".into()),
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert!(!html.contains("<select"));
            assert!(!html.contains("Edit mixes"));
            assert_eq!(html.matches("<input").count(), 3);
            assert!(html.contains("17 songs · 7 days to decide"));
            let count = crate::opening_tag(&html, "id=\"discovery-tracks\"");
            assert!(count.contains("value=\"17\"") && !count.contains("disabled=\"true\""));
            assert!(
                html.find("discovery-tracks").unwrap()
                    < html.find("discovery-playlist-name").unwrap()
            );
            assert!(
                html.find("discovery-playlist-name").unwrap()
                    < html.find("discovery-days").unwrap()
            );
            assert!(
                html.find("settings-focus-mix-Balanced").unwrap()
                    < html.find("discovery-tracks").unwrap()
            );
            assert!(
                html.find("discovery-days").unwrap()
                    < html.find("settings-focus-mix-Adventurous").unwrap()
            );
        }
    }

    #[test]
    fn turning_off_discovery_names_only_active_playlists_before_saving() {
        let mut dom = discovery(
            UserSettings {
                discovery_enabled: true,
                discovery_profiles: "Balanced,Adventurous".into(),
                discovery_playlist_name:
                    r#"{"Conservative":"Daytime","Balanced":"Bedtime","Adventurous":"Sunday"}"#
                        .into(),
                ..UserSettings::defaults("alice")
            },
            None,
        );
        let switches = crate::listeners(&mut dom, "click");
        let before = dioxus_ssr::render(&dom);
        assert!(!before.contains("Turning off a mix"));
        assert!(!before.contains("<input"));
        crate::click(&mut dom, switches[0]);
        let after = dioxus_ssr::render(&dom);
        let dialog = after
            .split_once("<dialog")
            .unwrap()
            .1
            .split_once("</dialog>")
            .unwrap()
            .0;
        assert!(dialog.contains("Turning off a mix"));
        assert!(dialog.contains("Bedtime") && dialog.contains("Sunday"));
        assert!(!dialog.contains("Daytime"));
        assert!(dialog.contains("Cancel") && dialog.contains("Turn off"));
    }

    #[test]
    fn only_the_main_switch_can_disable_the_final_mix() {
        assert!(toggle_profile("Balanced", "Balanced").is_none());
        let change = toggle_profile("Conservative,Balanced", "Balanced").unwrap();
        assert_eq!(change.discovery_profiles.as_deref(), Some("Conservative"));
        assert_eq!(
            change.expected_discovery_profiles.as_deref(),
            Some("Conservative,Balanced")
        );
        assert!(change.discovery_enabled.is_none());
        assert!(change.discovery_playlist_name.is_none());
    }
}
