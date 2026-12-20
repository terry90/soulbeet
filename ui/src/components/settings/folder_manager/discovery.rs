use super::mixes::{Mix, PlaylistRetry};
use super::*;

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
    on_open_mixes: EventHandler<Option<String>>,
    on_open_history: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let saver = use_context::<SettingSaver>();
    let mut drafts = use_context::<Signal<MixDrafts>>();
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
    let active_mixes = mixes.iter().filter(|mix| active(mix)).collect::<Vec<_>>();
    let active_names = active_mixes
        .iter()
        .map(|mix| mix.title())
        .collect::<Vec<_>>()
        .join(", ");
    let history = if confirmed.scrobble_discovery_previews {
        t.settings_discovery_history_on()
    } else {
        t.settings_status_off()
    };
    let warning = t.settings_discovery_remove_warning();
    let description = if enabled {
        format!(
            "{} {} {}",
            t.settings_discovery_weekly_desc(),
            warning,
            active_names
        )
    } else {
        t.settings_discovery_weekly_desc().to_string()
    };
    let seasonal_description = if seasonal && !enabled {
        format!("{} {}", t.settings_discovery_seasonal_desc(), warning)
    } else {
        t.settings_discovery_seasonal_desc().to_string()
    };
    let on_saved = move |saved: UserSettings| {
        drafts.write().record_failures(saved);
        if let Some(callback) = on_discovery_settings_changed {
            callback.call(());
        }
    };
    let save = move |change| saver.save_with_callback(change, on_saved);
    let blurbs = [
        t.settings_discovery_profile_safe_blurb(),
        t.settings_discovery_profile_mix_blurb(),
        t.settings_discovery_profile_wild_blurb(),
    ];

    rsx! {
        SettingsSection {
            title: t.settings_discovery_playlists_title(),
            header_right: Some(rsx! {
                button { r#type: "button", class: LINK, onclick: move |_| on_open_mixes.call(None),
                    "{t.settings_discovery_edit_mixes()}"
                }
            }),
            {saver.messages()}
            PlaylistRetry { on_updated: on_discovery_settings_changed }
            if !confirmed.supports_settings_preconditions {
                p { class: DETAIL, "{t.settings_history_unsupported()}" }
            }
            SettingList {
                SwitchRow {
                    id: "discovery-mixes-description",
                    title: t.settings_discovery_weekly_title(),
                    detail: description,
                    on: enabled, disabled: busy,
                    onclick: move |_| save(UpdateUserSettings {
                        discovery_enabled: Some(!enabled),
                        ..Default::default()
                    }),
                    if !enabled {
                        for mix in active_mixes.iter() {
                            p { class: DETAIL, "{mix.title()} · {mix.summary()}" }
                        }
                    }
                }
                if enabled {
                    for (mix, blurb) in mixes.iter().zip(blurbs) {
                        {
                            let key = mix.profile;
                            let title = mix.title();
                            let is_active = active(mix);
                            let last = is_active && active_mixes.len() == 1;
                            let change = toggle_profile(&confirmed.discovery_profiles, key);
                            rsx! {
                                SettingRow { key: "{key}", stack: true,
                                    div { class: "flex items-center justify-between gap-4",
                                        div { class: "min-w-0",
                                            button {
                                                r#type: "button", class: "{LINK} text-[14px]",
                                                onclick: move |_| on_open_mixes.call(Some(key.to_string())),
                                                "{title}"
                                            }
                                            p { id: "mix-{key}-description", class: DETAIL,
                                                "{blurb} {mix.summary()}"
                                                if last { " {t.settings_discovery_last_mix()}" }
                                            }
                                        }
                                        Toggle {
                                            on: is_active,
                                            on_class: "bg-beet-leaf-solid",
                                            aria_label: t.settings_discovery_enable_playlist_aria(&title),
                                            aria_describedby: format!("mix-{key}-description discovery-mixes-description"),
                                            disabled: busy || last,
                                            onclick: move |_| {
                                                if let Some(change) = change.clone() { save(change); }
                                            }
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
                    detail: seasonal_description,
                    on: seasonal, disabled: busy,
                    onclick: move |_| save(UpdateUserSettings {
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
                            r#type: "button", class: "{LINK} justify-between",
                            onclick: move |_| on_open_history.call(()),
                            span { "{t.settings_history_previews()}" }
                            span { class: "text-beet-text-secondary", "{history}" }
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
                        r#type: "button", class: "flex min-h-11 items-center justify-between gap-3 cursor-pointer text-left",
                        aria_expanded: expanded(), aria_controls: "listenbrainz-account",
                        onclick: move |_| expanded.toggle(),
                        span { class: TITLE, "ListenBrainz" }
                        span { class: "text-[13px] text-beet-leaf-text",
                            if expanded() { "{t.settings_common_hide_details()}" }
                            else if linked { "{t.settings_status_linked()} · {t.vibe_studio_edit()}" }
                            else { "{t.settings_status_off()} · {t.settings_common_show_details()}" }
                        }
                    }
                    if expanded() {
                        div { id: "listenbrainz-account", class: "space-y-3",
                            p { class: DETAIL, "{t.settings_discovery_lb_desc()}" }
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3",
                                div {
                                    label { r#for: "listenbrainz-username", class: LABEL_CLASS, "{t.settings_discovery_lb_username_label()}" }
                                    input {
                                        id: "listenbrainz-username", r#type: "text",
                                        class: "{SETTINGS_INPUT_CLASS} min-h-11",
                                        value: shown_username, disabled: busy,
                                        oninput: move |e| username.set(Some(e.value())),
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
                                        r#type: "button", disabled: busy, class: "{PRIMARY_BUTTON_CLASS} min-h-11",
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
                                        r#type: "button", disabled: busy, class: "{FORM_SECONDARY_BUTTON_CLASS} min-h-11",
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
                    SettingRow {
                        span { class: TITLE, "{t.settings_discovery_taste_dna_row_title()}" }
                        button { r#type: "button", class: LINK, onclick: move |_| open_discover.call(()),
                            "{t.settings_discovery_tune_in_discover()}"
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
