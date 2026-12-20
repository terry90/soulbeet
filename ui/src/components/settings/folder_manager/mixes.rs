use std::collections::BTreeMap;
use std::ops::RangeInclusive;

use super::*;
use crate::components::studio::i18n::format_mix_title_by_key_localized;
use api::models::user_settings::PlaylistRepair;
use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Mix {
    pub profile: &'static str,
    pub name: String,
    pub count: u32,
    pub days: u32,
}

impl Mix {
    pub fn all(settings: &UserSettings) -> [Self; 3] {
        let counts = settings.parse_track_counts();
        let days = settings.parse_lifetime_days();
        DiscoveryProfile::NAMES.map(|profile| Self {
            profile,
            name: UserSettings::get_playlist_name_for_profile(
                &settings.discovery_playlist_name,
                profile,
            ),
            count: counts.get(profile).copied().unwrap_or(10),
            days: days.get(profile).copied().unwrap_or(7),
        })
    }

    pub fn title(&self) -> String {
        let built_in = UserSettings::get_playlist_name_for_profile("{}", self.profile);
        format_mix_title_by_key_localized(
            self.profile,
            None,
            (self.name != built_in).then_some(self.name.as_str()),
            current_translator(),
        )
    }

    pub fn summary(&self) -> String {
        current_translator().discover_profile_chip_meta(u64::from(self.count), self.days)
    }
}

pub fn mixes_changed(settings: &UserSettings) -> bool {
    Mix::all(settings) != Mix::all(&UserSettings::defaults(&settings.user_id))
}

#[derive(Clone, Default)]
pub(super) struct MixDrafts {
    by_mix: BTreeMap<&'static str, Draft>,
    repairs: Vec<PlaylistRepair>,
}

impl MixDrafts {
    pub(super) fn record_failures(&mut self, saved: UserSettings) {
        for failure in saved.playlist_repairs {
            if !self.repairs.contains(&failure) {
                self.repairs.push(failure);
            }
        }
    }
}

// Each changed field keeps its own original map so a later save cannot overwrite a concurrent edit.
#[derive(Clone)]
struct Edit {
    base: String,
    text: String,
}

impl Edit {
    fn number(&self, range: RangeInclusive<i64>) -> Option<i64> {
        self.text.parse().ok().filter(|n| range.contains(n))
    }

    fn updated_map(&self, profile: &str, value: Value, fallback: impl Fn(&str) -> Value) -> String {
        let mut original =
            serde_json::from_str::<serde_json::Map<String, Value>>(&self.base).unwrap_or_default();
        let mut updated = serde_json::Map::new();
        for key in DiscoveryProfile::NAMES {
            let item = if key == profile {
                value.clone()
            } else {
                original.remove(key).unwrap_or_else(|| fallback(key))
            };
            updated.insert(key.into(), item);
        }
        Value::Object(updated).to_string()
    }
}

#[derive(Clone, Default)]
struct Draft {
    name: Option<Edit>,
    count: Option<Edit>,
    days: Option<Edit>,
}

fn edit(field: &mut Option<Edit>, base: &str, value: &str, text: String) {
    if text == value {
        *field = None;
    } else if let Some(field) = field {
        field.text = text;
    } else {
        *field = Some(Edit {
            base: base.to_string(),
            text,
        });
    }
}

impl Draft {
    fn dirty(&self) -> bool {
        self.name.is_some() || self.count.is_some() || self.days.is_some()
    }

    fn change(&self, user: &str, profile: &str) -> Option<UpdateUserSettings> {
        if !self.dirty() {
            return None;
        }
        let mut change = UpdateUserSettings {
            expected_user_id: Some(user.into()),
            ..Default::default()
        };
        if let Some(edit) = &self.name {
            let name = edit.text.trim();
            if name.is_empty() || name.chars().count() > 255 {
                return None;
            }
            change.discovery_playlist_name = Some(edit.updated_map(profile, name.into(), |key| {
                UserSettings::get_playlist_name_for_profile(&edit.base, key).into()
            }));
            change.expected_discovery_playlist_name = Some(edit.base.clone());
        }
        if let Some(edit) = &self.count {
            let n = edit.number(TRACK_COUNTS)?;
            let map = UserSettings::track_counts(&edit.base);
            change.discovery_track_count = Some(edit.updated_map(profile, n.into(), |key| {
                map.get(key).copied().unwrap_or(10).into()
            }));
            change.expected_discovery_track_count = Some(edit.base.clone());
        }
        if let Some(edit) = &self.days {
            let n = edit.number(LIFETIME_DAYS)?;
            let map = UserSettings::lifetime_days(&edit.base);
            change.discovery_lifetime_days = Some(edit.updated_map(profile, n.into(), |key| {
                map.get(key).copied().unwrap_or(7).into()
            }));
            change.expected_discovery_lifetime_days = Some(edit.base.clone());
        }
        Some(change)
    }
}

#[component]
pub(super) fn PlaylistRetry(on_updated: Option<EventHandler<()>>) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let settings = use_settings();
    let mut drafts = use_context::<Signal<MixDrafts>>();
    let mut busy = use_signal(|| false);
    let mut error = use_signal(String::new);
    if drafts.read().repairs.is_empty() {
        return rsx! {};
    }
    let Some(confirmed) = settings.get() else {
        return rsx! {};
    };
    let mixes = Mix::all(&confirmed);
    let mut names = Vec::new();
    for repair in &drafts.read().repairs {
        let title = match repair {
            PlaylistRepair::Rename(key)
            | PlaylistRepair::Remove(key)
            | PlaylistRepair::Restore(key) => {
                mixes.iter().find(|mix| mix.profile == key).map(Mix::title)
            }
            PlaylistRepair::RemoveSeasonal | PlaylistRepair::RestoreSeasonal => {
                Some(t.settings_discovery_seasonal_title().to_string())
            }
        };
        if let Some(title) = title.filter(|title| !names.contains(title)) {
            names.push(title);
        }
    }
    let names = names.join(", ");
    rsx! {
        div { role: "alert", class: "flex flex-wrap gap-x-3 items-center text-[13px] text-beet-crimson-text",
            span { "{t.settings_discovery_playlist_failed()} {names}" }
            if !error().is_empty() { span { "{error}" } }
            button {
                r#type: "button", class: LINK, disabled: busy(),
                onclick: move |_| {
                    let Some(user) = auth.peek_user_id() else { return };
                    if *busy.peek() { return; }
                    busy.set(true);
                    error.set(String::new());
                    let pending = drafts.peek().repairs.clone();
                    spawn(async move {
                        let result = auth.call(api::retry_settings_playlists(user.clone(), pending.clone())).await;
                        busy.set(false);
                        if auth.peek_user_id().as_deref() != Some(&user) { return; }
                        match result {
                            Ok(remaining) => {
                                drafts.write().repairs.retain(|r| !pending.contains(r) || remaining.contains(r));
                                if let Some(callback) = on_updated { callback.call(()); }
                            }
                            Err(e) => error.set(friendly_error(&e)),
                        }
                    });
                },
                "{t.settings_common_try_again()}"
            }
        }
    }
}

#[component]
pub fn MixEditor(
    #[props(default)] profile: Option<String>,
    #[props(default)] on_discovery_settings_changed: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let settings = use_settings();
    let saver = use_context::<SettingSaver>();
    let mut drafts = use_context::<Signal<MixDrafts>>();
    let mut selected = use_signal(|| profile.clone());
    use_effect(use_reactive(&profile, move |next| selected.set(next)));
    let Some(confirmed) = settings.get() else {
        return rsx! { Loading {} };
    };
    let mixes = Mix::all(&confirmed);
    let chosen = mixes
        .iter()
        .find(|mix| Some(mix.profile) == selected().as_deref())
        .unwrap_or(&mixes[0]);
    let key = chosen.profile;
    let draft = drafts.read().by_mix.get(key).cloned().unwrap_or_default();
    let title = chosen.title();
    let saved_count = chosen.count.to_string();
    let saved_days = chosen.days.to_string();
    let name = draft
        .name
        .as_ref()
        .map_or_else(|| title.clone(), |v| v.text.clone());
    let count = draft
        .count
        .as_ref()
        .map_or_else(|| saved_count.clone(), |v| v.text.clone());
    let days = draft
        .days
        .as_ref()
        .map_or_else(|| saved_days.clone(), |v| v.text.clone());
    let change = draft.change(&confirmed.user_id, key);
    let shorten = days.parse::<u32>().is_ok_and(|n| n > 0 && n < chosen.days);
    let busy = (saver.busy)();
    let enabled = confirmed.supports_settings_preconditions;
    let invalid_name =
        draft.name.is_some() && (name.trim().is_empty() || name.trim().chars().count() > 255);
    let invalid_count = draft
        .count
        .as_ref()
        .is_some_and(|v| v.number(TRACK_COUNTS).is_none());
    let invalid_days = draft
        .days
        .as_ref()
        .is_some_and(|v| v.number(LIFETIME_DAYS).is_none());
    let valid_change = change.is_some();
    rsx! {
        div { class: "space-y-4",
            {saver.messages()}
            PlaylistRetry { on_updated: on_discovery_settings_changed }
            div {
                label { r#for: "discovery-mix", class: LABEL_CLASS, "{t.settings_discovery_choose_mix()}" }
                select {
                    id: "discovery-mix", class: "{SETTINGS_INPUT_CLASS} min-h-11",
                    value: key, disabled: busy,
                    onchange: move |e| { selected.set(Some(e.value())); saver.clear(); },
                    for mix in &mixes {
                        option { value: mix.profile, selected: mix.profile == key, "{mix.title()}" }
                    }
                }
            }
            if !enabled {
                p { class: DETAIL, "{t.settings_history_unsupported()}" }
            }
            form {
                method: "post", novalidate: true, class: "space-y-3",
                onsubmit: move |e| {
                    e.prevent_default();
                    if !enabled { return; }
                    if let Some(change) = change.clone() {
                        saver.save_with_callback(change, move |saved| {
                            drafts.write().by_mix.remove(key);
                            drafts.write().record_failures(saved);
                            if let Some(callback) = on_discovery_settings_changed { callback.call(()); }
                        });
                    }
                },
                div { key: "{key}", class: "grid grid-cols-1 gap-3 sm:grid-cols-2",
                    div { class: "min-w-0 sm:col-span-2",
                        label { r#for: "discovery-playlist-name", class: LABEL_CLASS, "{t.settings_discovery_playlist_name_label()}" }
                        input {
                            id: "discovery-playlist-name", r#type: "text", required: true,
                            disabled: busy || !enabled,
                            class: "{SETTINGS_INPUT_CLASS} min-h-11",
                            value: name, aria_invalid: invalid_name,
                            oninput: move |e| {
                                saver.clear();
                                edit(&mut drafts.write().by_mix.entry(key).or_default().name,
                                    &confirmed.discovery_playlist_name, &title, e.value());
                            },
                        }
                        if invalid_name {
                            p { role: "alert", class: "mt-1 text-[13px] text-beet-crimson-text",
                                "{t.settings_discovery_invalid_name()}"
                            }
                        }
                    }
                    div { class: "min-w-0",
                        label { r#for: "discovery-tracks", class: LABEL_CLASS, "{t.settings_discovery_track_count_label()}" }
                        input {
                            id: "discovery-tracks", r#type: "number", inputmode: "numeric", required: true,
                            min: draft.count.is_some().then_some(*TRACK_COUNTS.start()),
                            max: draft.count.is_some().then_some(*TRACK_COUNTS.end()),
                            aria_invalid: invalid_count,
                            class: "{SETTINGS_INPUT_CLASS} min-h-11", value: count,
                            disabled: busy || !enabled,
                            oninput: move |e| {
                                saver.clear();
                                edit(&mut drafts.write().by_mix.entry(key).or_default().count,
                                    &confirmed.discovery_track_count, &saved_count, e.value());
                            },
                        }
                        if invalid_count {
                            p { role: "alert", class: "mt-1 text-[13px] text-beet-crimson-text",
                                "{t.settings_validation_whole_number_range(t.settings_discovery_track_count_label(), TRACK_COUNTS.start(), TRACK_COUNTS.end())}"
                            }
                        }
                    }
                    div { class: "min-w-0",
                        label { r#for: "discovery-days", class: LABEL_CLASS, "{t.settings_discovery_expires_after_label()}" }
                        input {
                            id: "discovery-days", r#type: "number", inputmode: "numeric", required: true,
                            min: draft.days.is_some().then_some(*LIFETIME_DAYS.start()),
                            max: draft.days.is_some().then_some(*LIFETIME_DAYS.end()),
                            aria_invalid: invalid_days,
                            class: "{SETTINGS_INPUT_CLASS} min-h-11", value: days,
                            disabled: busy || !enabled,
                            oninput: move |e| {
                                saver.clear();
                                edit(&mut drafts.write().by_mix.entry(key).or_default().days,
                                    &confirmed.discovery_lifetime_days, &saved_days, e.value());
                            },
                        }
                        if invalid_days {
                            p { role: "alert", class: "mt-1 text-[13px] text-beet-crimson-text",
                                "{t.settings_validation_whole_number_range(t.settings_discovery_expires_after_label(), LIFETIME_DAYS.start(), LIFETIME_DAYS.end())}"
                            }
                        }
                    }
                }
                if shorten {
                    p { role: "alert", class: "text-[13px] leading-normal text-beet-gold", "{t.settings_discovery_shorten()}" }
                }
                div { class: "flex flex-wrap gap-2",
                    button {
                        r#type: "submit", class: "{PRIMARY_BUTTON_CLASS} min-h-11",
                        disabled: busy || !enabled || !valid_change,
                        if busy { "{t.settings_common_saving()}" } else { "{t.settings_save()}" }
                    }
                    if draft.dirty() {
                        button {
                            r#type: "button", class: "{FORM_SECONDARY_BUTTON_CLASS} min-h-11",
                            disabled: busy,
                            onclick: move |_| {
                                drafts.write().by_mix.remove(key);
                                saver.clear();
                            },
                            "{t.settings_cancel()}"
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
    fn editing_one_mix_preserves_legacy_totals_and_other_drafts() {
        let mut drafts = MixDrafts::default();
        let other = drafts.by_mix.entry("Adventurous").or_default();
        edit(&mut other.days, "14", "14", "3".into());
        let draft = drafts.by_mix.entry("Balanced").or_default();
        edit(&mut draft.count, "32", "10", "15".into());
        let change = draft.change("alice", "Balanced").unwrap();
        assert_eq!(change.expected_user_id.as_deref(), Some("alice"));
        assert_eq!(change.expected_discovery_track_count.as_deref(), Some("32"));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&change.discovery_track_count.unwrap())
                .unwrap(),
            serde_json::json!({"Conservative":10,"Balanced":15,"Adventurous":12})
        );
        assert!(
            change.discovery_lifetime_days.is_none() && change.discovery_playlist_name.is_none()
        );
        drafts.by_mix.remove("Balanced");
        let later = drafts.by_mix["Adventurous"]
            .change("alice", "Adventurous")
            .unwrap();
        assert_eq!(
            later.expected_discovery_lifetime_days.as_deref(),
            Some("14")
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&later.discovery_lifetime_days.unwrap())
                .unwrap(),
            serde_json::json!({"Conservative":14,"Balanced":14,"Adventurous":3})
        );
        assert!(later.discovery_track_count.is_none());
    }

    #[test]
    fn legacy_review_periods_outside_the_editor_range_do_not_block_other_edits() {
        let confirmed = UserSettings {
            discovery_lifetime_days: r#"{"Conservative":30,"Balanced":112,"Adventurous":9}"#.into(),
            ..UserSettings::defaults("alice")
        };
        let mut dom = VirtualDom::new_with_props(
            |confirmed: UserSettings| {
                let state = use_signal(|| Some(confirmed));
                let loaded = use_signal(|| true);
                let auth = use_signal(|| None);
                use_context_provider(|| crate::Auth::new(auth));
                use_context_provider(|| crate::Settings::new(state, loaded));
                use_mix_drafts();
                rsx! { MixEditor { profile: Some("Balanced".to_string()) } }
            },
            confirmed,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let days = html
            .split("<input")
            .map(|part| part.split('>').next().unwrap())
            .find(|attrs| attrs.contains("id=\"discovery-days\""))
            .unwrap();
        assert!(days.contains("value=\"112\""));
        assert!(!days.contains("max=\"90\""));
        assert!(!days.contains("aria-invalid=\"true\""));
    }

    #[test]
    fn incomplete_maps_expand_without_sending_unknown_profiles() {
        let mut draft = Draft::default();
        let counts = r#"{"Conservative":9,"Future":11}"#;
        let days = r#"{"Adventurous":29}"#;
        edit(&mut draft.count, counts, "10", "15".into());
        edit(&mut draft.days, days, "7", "12".into());
        let change = draft.change("alice", "Balanced").unwrap();
        assert_eq!(
            change.expected_discovery_track_count.as_deref(),
            Some(counts)
        );
        assert_eq!(
            change.expected_discovery_lifetime_days.as_deref(),
            Some(days)
        );
        assert_eq!(
            serde_json::from_str::<Value>(&change.discovery_track_count.unwrap()).unwrap(),
            serde_json::json!({"Conservative":9,"Balanced":15,"Adventurous":10})
        );
        assert_eq!(
            serde_json::from_str::<Value>(&change.discovery_lifetime_days.unwrap()).unwrap(),
            serde_json::json!({"Conservative":7,"Balanced":12,"Adventurous":29})
        );
    }

    #[test]
    fn a_name_edit_keeps_its_initial_version_and_inactive_names() {
        let mut draft = Draft::default();
        let names = r#"{"Conservative":"My mix","Balanced":"Fresh Picks","Adventurous":"Outside"}"#;
        edit(&mut draft.name, names, "Fresh Picks", " ".into());
        assert!(draft.change("alice", "Balanced").is_none());
        edit(&mut draft.name, "{}", "Fresh Picks", "New picks".into());
        let changed = draft.change("alice", "Balanced").unwrap();
        assert_eq!(
            changed.expected_discovery_playlist_name.as_deref(),
            Some(names)
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&changed.discovery_playlist_name.unwrap())
                .unwrap(),
            serde_json::json!({"Conservative":"My mix","Balanced":"New picks","Adventurous":"Outside"})
        );
        assert!(
            changed.discovery_track_count.is_none() && changed.discovery_lifetime_days.is_none()
        );
    }

    #[test]
    fn empty_unchanged_or_invalid_edits_are_never_sent() {
        let mut draft = Draft::default();
        for invalid in ["", "10", "0", "51", "bad"] {
            edit(&mut draft.count, "30", "10", invalid.into());
            assert!(draft.change("alice", "Balanced").is_none());
        }
        let mut settings = UserSettings::defaults("alice");
        settings.discovery_track_count = "30".into();
        settings.discovery_lifetime_days = "7".into();
        assert!(!mixes_changed(&settings));
        settings.discovery_track_count = "32".into();
        assert!(mixes_changed(&settings));
    }
}
