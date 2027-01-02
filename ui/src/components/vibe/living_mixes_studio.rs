//! Living Mixes Studio panel shared across Web and Desktop.
//!
//! Displays Personal and Built-in Living Mixes with procedural Mix Sleeve artwork,
//! per-user mute/enable toggles, Edit / Tune / Delete (for personal mixes or admin),
//! and "Duplicate & Customize" for built-in mixes.

use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixKind, HourWindow, MixSelectionRules,
    UpsertContextualMixRequest, WeatherCondition,
};
use shared::vibe::VibeFilter;
use soulbeet_i18n::{use_i18n, RichSegment, Translator};

use crate::i18n::format_mix_title_by_key_localized;
use crate::{
    mix_sleeve_theme, render_mix_sleeve_stage, try_use_player, IconCheck, IconChevronDown,
    IconChevronUp, IconClock, IconCloudLightning, IconCloudRain, IconCopy, IconLoader, IconPencil,
    IconPlus, IconRefreshCw, IconSlidersHorizontal, IconSnowflake, IconSun, IconTrash2,
    MixPlay, MixSleeveLayout, Modal, OfflineMessage,
};

use super::{
    custom_mix_accent_gradient, format_day_short_localized, format_days_of_week_localized,
    format_hour_window_localized, format_weather_label_localized, living_mix_accent_label,
    LIVING_MIX_ACCENTS,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MixesFilterTab {
    All,
    Personal,
    BuiltIn,
}

#[derive(Debug, Clone, PartialEq)]
struct EditModalState {
    source_def: ContextualMixDefinition,
    is_duplicate: bool,
    target_slug: String,
}

fn mix_display_title(def: &ContextualMixDefinition, t: Translator) -> String {
    format_mix_title_by_key_localized(
        &def.slug,
        Some(&def.i18n_key),
        def.custom_name.as_deref(),
        t,
    )
}

fn mix_display_description(def: &ContextualMixDefinition, t: Translator) -> String {
    if let Some(desc) = def
        .custom_description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return desc.to_string();
    }
    if let Some(vibe) = def.selection_rules.as_ref().and_then(|r| r.vibe.as_ref()) {
        let tags = vibe.summary_tags();
        if !tags.is_empty() {
            return t.vibe_studio_desc_auto_tags(tags.join(", "));
        }
    }
    match def.kind {
        ContextualMixKind::Seasonal => t.vibe_studio_desc_seasonal().to_string(),
        ContextualMixKind::Rolling => t.vibe_studio_desc_rolling().to_string(),
        ContextualMixKind::Moment => t.vibe_studio_desc_moment().to_string(),
    }
}

/// Personal & Built-in Living Mixes Studio manager.
#[component]
pub fn LivingMixesStudio(
    definitions: Vec<ContextualMixDefinition>,
    loading: bool,
    error: Option<String>,
    is_admin: bool,
    #[props(default)] current_user_id: Option<String>,
    #[props(default)] offline_mode: bool,
    #[props(default)] on_go_online: EventHandler<()>,
    #[props(default)] toggling_slug: Option<String>,
    #[props(default)] mutating: bool,
    #[props(default)] mutation_error: Option<String>,
    #[props(default)] mutation_success_tick: u64,
    on_toggle_enabled: EventHandler<(String, bool)>,
    on_play_mix: EventHandler<String>,
    on_tune_in_mixer: EventHandler<(ContextualMixDefinition, VibeFilter)>,
    on_upsert_definition: EventHandler<UpsertContextualMixRequest>,
    on_delete_definition: EventHandler<String>,
    on_new_in_mixer: EventHandler<()>,
    on_retry: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut filter_tab = use_signal(|| MixesFilterTab::All);
    let mut edit_modal = use_signal(|| None::<EditModalState>);
    let mut delete_target = use_signal(|| None::<ContextualMixDefinition>);
    let mut last_seen_tick = use_signal(|| mutation_success_tick);

    use_effect(use_reactive(&mutation_success_tick, move |tick| {
        if tick != *last_seen_tick.peek() {
            last_seen_tick.set(tick);
            edit_modal.set(None);
            delete_target.set(None);
        }
    }));

    if offline_mode {
        return rsx! {
            OfflineMessage { line: t.vibe_studio_offline_body(), on_go_online }
        };
    }

    if loading && definitions.is_empty() {
        return rsx! {
            div {
                role: "status",
                aria_label: "{t.vibe_studio_loading_aria()}",
                class: "grid grid-cols-1 md:grid-cols-2 gap-3.5 animate-pulse motion-reduce:animate-none",
                for idx in 0..4 {
                    div {
                        key: "lm-skel-{idx}",
                        class: "h-[164px] rounded-[14px] bg-beet-surface border border-beet-border-subtle",
                    }
                }
            }
        };
    }

    if let Some(ref err_msg) = error {
        if definitions.is_empty() {
            return rsx! {
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 flex flex-wrap items-center justify-between gap-4",
                    div { class: "space-y-1 min-w-0",
                        h2 { class: "text-[16px] font-bold text-beet-text-primary",
                            "{t.vibe_studio_load_error_title()}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary", "{err_msg}" }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors shrink-0",
                        onclick: move |_| on_retry.call(()),
                        IconRefreshCw { size: 14 }
                        span { "{t.vibe_mood_try_again()}" }
                    }
                }
            };
        }
    }

    let personal_mixes: Vec<ContextualMixDefinition> = definitions
        .iter()
        .filter(|d| d.owner_user_id.is_some())
        .cloned()
        .collect();
    let built_in_mixes: Vec<ContextualMixDefinition> = definitions
        .iter()
        .filter(|d| d.owner_user_id.is_none())
        .cloned()
        .collect();

    let personal_active = personal_mixes.iter().filter(|m| m.enabled).count();
    let builtin_active = built_in_mixes.iter().filter(|m| m.enabled).count();

    let show_personal = matches!(filter_tab(), MixesFilterTab::All | MixesFilterTab::Personal);
    let show_builtin = matches!(filter_tab(), MixesFilterTab::All | MixesFilterTab::BuiltIn);

    rsx! {
        div { class: "space-y-5 min-w-0",
            // Studio Header Row
            div { class: "flex flex-wrap items-end justify-between gap-3 min-w-0",
                div { class: "min-w-0",
                    h2 { class: "text-[18px] font-bold tracking-[-0.015em] text-beet-text-primary",
                        "{t.vibe_studio_heading()}"
                    }
                    p { class: "text-[12.5px] text-beet-text-secondary mt-0.5",
                        "{t.vibe_studio_subtitle()}"
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12.5px] font-bold hover:brightness-105 cursor-pointer transition-[filter] shrink-0",
                    onclick: move |_| on_new_in_mixer.call(()),
                    IconPlus { size: 14 }
                    span { "{t.vibe_studio_new_mix()}" }
                }
            }

            // Filter Strip + Calm Helper Copy
            div { class: "flex flex-wrap items-center justify-between gap-2.5",
                div { class: "flex flex-wrap items-center gap-1.5",
                    for (tab, tab_key, label, count) in [
                        (MixesFilterTab::All, "all", t.vibe_studio_tab_all(), definitions.len()),
                        (MixesFilterTab::Personal, "personal", t.vibe_studio_tab_personal(), personal_mixes.len()),
                        (MixesFilterTab::BuiltIn, "builtin", t.vibe_studio_tab_builtin(), built_in_mixes.len()),
                    ] {
                        {
                            let active = filter_tab() == tab;
                            let cls = if active {
                                "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer transition-colors"
                            } else {
                                "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default cursor-pointer transition-colors"
                            };
                            rsx! {
                                button {
                                    key: "lmtab-{tab_key}",
                                    r#type: "button",
                                    class: "{cls}",
                                    onclick: move |_| filter_tab.set(tab),
                                    span { "{label}" }
                                    span { class: "tabular-nums-mono text-[10.5px] opacity-80", "{count}" }
                                }
                            }
                        }
                    }
                }
                p { class: "text-[12px] text-beet-text-tertiary",
                    "{t.vibe_studio_helper_copy()}"
                }
            }

            if let Some(ref err_msg) = mutation_error {
                if edit_modal().is_none() && delete_target().is_none() {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12.5px] text-beet-crimson-text",
                        "{err_msg}"
                    }
                }
            }

            // Personal Mixes Section
            if show_personal {
                section { class: "space-y-3 min-w-0",
                    div { class: "flex items-center justify-between gap-2",
                        h3 { class: "text-[13px] font-bold uppercase tracking-wider text-beet-text-secondary",
                            "{t.vibe_studio_personal_heading()}"
                        }
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                            "{t.vibe_studio_active_count(personal_active, personal_mixes.len())}"
                        }
                    }

                    if personal_mixes.is_empty() {
                        div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-2.5",
                            p { class: "text-[14px] font-semibold text-beet-text-primary",
                                "{t.vibe_studio_empty_personal_title()}"
                            }
                            p { class: "text-[12.5px] text-beet-text-secondary max-w-md mx-auto",
                                "{t.vibe_studio_empty_personal_body()}"
                            }
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                                onclick: move |_| on_new_in_mixer.call(()),
                                IconSlidersHorizontal { size: 13 }
                                span { "{t.vibe_studio_open_play_a_mood()}" }
                            }
                        }
                    } else {
                        div { class: "grid grid-cols-1 lg:grid-cols-2 gap-3.5 min-w-0",
                            for def in personal_mixes.iter() {
                                {
                                    let def_c = def.clone();
                                    let is_owner = def.owner_user_id.is_some()
                                        && current_user_id
                                            .as_deref()
                                            .is_none_or(|uid| def.owner_user_id.as_deref() == Some(uid));
                                    let can_edit = is_owner || is_admin;
                                    let can_delete = !def.built_in && (is_owner || is_admin);
                                    let is_toggling = toggling_slug.as_deref() == Some(def.slug.as_str());
                                    rsx! {
                                        LivingMixCard {
                                            key: "pmix-{def.slug}",
                                            def: def_c,
                                            can_edit,
                                            can_delete,
                                            is_toggling,
                                            on_toggle: move |(slug, next)| on_toggle_enabled.call((slug, next)),
                                            on_play: move |slug| on_play_mix.call(slug),
                                            on_edit: move |d: ContextualMixDefinition| {
                                                let slug = d.slug.clone();
                                                edit_modal.set(Some(EditModalState {
                                                    source_def: d,
                                                    is_duplicate: false,
                                                    target_slug: slug,
                                                }));
                                            },
                                            on_duplicate: move |d: ContextualMixDefinition| {
                                                edit_modal.set(Some(EditModalState {
                                                    source_def: d,
                                                    is_duplicate: true,
                                                    target_slug: String::new(),
                                                }));
                                            },
                                            on_tune: move |(def, filter)| {
                                                on_tune_in_mixer.call((def, filter));
                                            },
                                            on_request_delete: move |d| delete_target.set(Some(d)),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Built-in Mixes Section
            if show_builtin && !built_in_mixes.is_empty() {
                section { class: "space-y-3 min-w-0",
                    div { class: "flex items-center justify-between gap-2",
                        h3 { class: "text-[13px] font-bold uppercase tracking-wider text-beet-text-secondary",
                            "{t.vibe_studio_builtin_heading()}"
                        }
                        span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                            "{t.vibe_studio_active_count(builtin_active, built_in_mixes.len())}"
                        }
                    }
                    div { class: "grid grid-cols-1 lg:grid-cols-2 gap-3.5 min-w-0",
                        for def in built_in_mixes.iter() {
                            {
                                let def_c = def.clone();
                                let is_toggling = toggling_slug.as_deref() == Some(def.slug.as_str());
                                let can_delete = !def.built_in && is_admin;
                                rsx! {
                                    LivingMixCard {
                                        key: "bmix-{def.slug}",
                                        def: def_c,
                                        can_edit: is_admin,
                                        can_delete,
                                        is_toggling,
                                        on_toggle: move |(slug, next)| on_toggle_enabled.call((slug, next)),
                                        on_play: move |slug| on_play_mix.call(slug),
                                        on_edit: move |d: ContextualMixDefinition| {
                                            let slug = d.slug.clone();
                                            edit_modal.set(Some(EditModalState {
                                                source_def: d,
                                                is_duplicate: false,
                                                target_slug: slug,
                                            }));
                                        },
                                        on_duplicate: move |d: ContextualMixDefinition| {
                                            edit_modal.set(Some(EditModalState {
                                                source_def: d,
                                                is_duplicate: true,
                                                target_slug: String::new(),
                                            }));
                                        },
                                        on_tune: move |(def, filter)| {
                                            on_tune_in_mixer.call((def, filter));
                                        },
                                        on_request_delete: move |d| delete_target.set(Some(d)),
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Edit / Duplicate Modal
            if let Some(state) = edit_modal() {
                EditLivingMixModal {
                    state,
                    saving: mutating,
                    error: mutation_error.clone(),
                    on_close: move |_| edit_modal.set(None),
                    on_submit: move |req| on_upsert_definition.call(req),
                }
            }

            // Delete Confirmation Modal
            if let Some(target) = delete_target() {
                {
                    let target_title = mix_display_title(&target, t);
                    let target_slug = target.slug.clone();
                    rsx! {
                        Modal {
                            on_close: move |_| delete_target.set(None),
                            max_width_class: "max-w-md".to_string(),
                            header: rsx! {
                                h2 { class: "text-[17px] font-bold text-beet-text-primary",
                                    "{t.vibe_studio_delete_modal_title()}"
                                }
                            },
                            footer: rsx! {
                                div { class: "flex items-center justify-end gap-2.5",
                                    button {
                                        r#type: "button",
                                        class: "h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                        onclick: move |_| delete_target.set(None),
                                        "{t.settings_cancel()}"
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: mutating,
                                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-crimson-solid text-beet-text-primary text-[12.5px] font-bold hover:brightness-110 disabled:opacity-45 cursor-pointer transition-[filter]",
                                        onclick: move |_| on_delete_definition.call(target_slug.clone()),
                                        if mutating {
                                            IconLoader { size: 13, class: "animate-spin motion-reduce:animate-none".to_string() }
                                            span { "{t.vibe_studio_deleting()}" }
                                        } else {
                                            IconTrash2 { size: 13 }
                                            span { "{t.vibe_studio_delete_mix_btn()}" }
                                        }
                                    }
                                }
                            },
                            div { class: "space-y-2.5",
                                if let Some(ref err_msg) = mutation_error {
                                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                                        "{err_msg}"
                                    }
                                }
                                p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                                    for seg in t.vibe_studio_delete_confirm_body(&target_title) {
                                        match seg {
                                            RichSegment::Strong(text) => rsx! {
                                                strong { class: "text-beet-text-primary font-semibold", "{text}" }
                                            },
                                            RichSegment::Code(text) => rsx! { code { "{text}" } },
                                            RichSegment::Link(text) | RichSegment::Text(text) => rsx! { "{text}" },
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

/// The buttons beside Play on the card of a mix, as high as Play.
const SIDE: &str = "inline-flex items-center gap-[6px] h-[44px] md:h-[40px] px-[12px] rounded-full text-[13px] cursor-pointer transition-colors";

#[component]
fn LivingMixCard(
    def: ContextualMixDefinition,
    can_edit: bool,
    can_delete: bool,
    is_toggling: bool,
    on_toggle: EventHandler<(String, bool)>,
    on_play: EventHandler<String>,
    on_edit: EventHandler<ContextualMixDefinition>,
    on_duplicate: EventHandler<ContextualMixDefinition>,
    on_tune: EventHandler<(ContextualMixDefinition, VibeFilter)>,
    on_request_delete: EventHandler<ContextualMixDefinition>,
) -> Element {
    let t = use_i18n();
    let title = mix_display_title(&def, t);
    let desc = mix_display_description(&def, t);
    let playing = try_use_player().is_some_and(|player| player.mix_in_player(&def.slug).pauses());
    let sleeve = if def.built_in { def.slug.as_str() } else { "curated_mix" };
    let custom_accent = def
        .selection_rules
        .as_ref()
        .and_then(|r| r.accent.as_deref());
    let sleeve_bg = if !def.built_in && custom_accent.is_some() {
        custom_mix_accent_gradient(custom_accent)
    } else {
        mix_sleeve_theme(sleeve).background
    };

    let schedule_label = if let Some(ref hw) = def.hour_window {
        format!(
            "{} · {}",
            format_hour_window_localized(hw, t),
            format_days_of_week_localized(&def.days_of_week, t)
        )
    } else if !def.days_of_week.is_empty() {
        format_days_of_week_localized(&def.days_of_week, t)
    } else if def.kind == ContextualMixKind::Seasonal {
        t.vibe_studio_schedule_seasonal().to_string()
    } else if def.always_surfaced {
        t.vibe_studio_schedule_always().to_string()
    } else {
        t.vibe_studio_schedule_contextual().to_string()
    };

    let vibe_filter = def
        .selection_rules
        .as_ref()
        .and_then(|r| r.vibe.clone());
    let rule_pills: Vec<String> = vibe_filter
        .as_ref()
        .map(VibeFilter::summary_tags)
        .unwrap_or_default()
        .into_iter()
        .take(4)
        .collect();

    let card_opacity = if def.enabled { "" } else { "opacity-65" };
    let slug_toggle = def.slug.clone();
    let next_enabled = !def.enabled;
    let def_edit = def.clone();
    let def_dup = def.clone();
    let def_del = def.clone();
    let def_tune = def.clone();
    let tune_filter = vibe_filter.clone();

    rsx! {
        article { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-4 flex flex-col justify-between gap-3.5 transition-opacity min-w-0 {card_opacity}",
            // Top row: Mix Sleeve + Info + Switch
            div { class: "flex items-start gap-3.5 min-w-0",
                div {
                    class: "size-[64px] rounded-[10px] overflow-hidden shrink-0 border border-beet-border-default relative grid place-items-center",
                    style: "background: {sleeve_bg};",
                    "data-mix-sleeve-host": "true",
                    {render_mix_sleeve_stage(
                        sleeve,
                        &format!("lm-{}", def.slug),
                        MixSleeveLayout::Square,
                        playing,
                        true,
                    )}
                    MixPlay {
                        slug: def.slug.clone(),
                        name: title.clone(),
                        class: "relative",
                        on_play,
                    }
                }

                div { class: "flex-1 min-w-0 space-y-1",
                    div { class: "flex items-start justify-between gap-2 min-w-0",
                        h4 {
                            title: "{title}",
                            class: "text-[14.5px] font-bold text-beet-text-primary truncate leading-snug",
                            "{title}"
                        }
                        button {
                            r#type: "button",
                            role: "switch",
                            disabled: is_toggling,
                            aria_checked: if def.enabled { "true" } else { "false" },
                            aria_label: if def.enabled { t.vibe_studio_mute_aria(&title) } else { t.vibe_studio_enable_aria(&title) },
                            class: if def.enabled {
                                "relative inline-flex items-center w-10 h-6 rounded-full bg-beet-leaf-solid transition-colors cursor-pointer shrink-0 disabled:opacity-50"
                            } else {
                                "relative inline-flex items-center w-10 h-6 rounded-full bg-beet-surface-highest border border-beet-border-default transition-colors cursor-pointer shrink-0 disabled:opacity-50"
                            },
                            onclick: move |_| on_toggle.call((slug_toggle.clone(), next_enabled)),
                            span {
                                class: if def.enabled {
                                    "inline-block w-4 h-4 rounded-full bg-beet-leaf-ink translate-x-5 transition-transform"
                                } else {
                                    "inline-block w-4 h-4 rounded-full bg-beet-text-secondary translate-x-1 transition-transform"
                                },
                            }
                        }
                    }

                    p { class: "text-[12px] text-beet-text-secondary line-clamp-2 leading-relaxed",
                        "{desc}"
                    }

                    div { class: "flex items-center gap-2 pt-0.5 flex-wrap",
                        span {
                            class: if def.enabled {
                                "tabular-nums-mono text-[10.5px] font-semibold uppercase tracking-wider text-beet-leaf-text"
                            } else {
                                "tabular-nums-mono text-[10.5px] font-semibold uppercase tracking-wider text-beet-text-tertiary"
                            },
                            if def.enabled { "{t.vibe_studio_status_active()}" } else { "{t.vibe_studio_status_muted()}" }
                        }
                        span { class: "tabular-nums-mono text-[10.5px] text-beet-text-tertiary",
                            "· {t.vibe_modal_song_count(u64::from(def.target_tracks))}"
                        }
                    }
                }
            }

            // Schedule, weather, and mood rule pills
            div { class: "flex flex-wrap gap-1.5",
                span { class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-surface-low border border-beet-border-subtle text-[11px] text-beet-text-secondary",
                    IconClock { size: 11, class: "shrink-0 text-beet-text-tertiary".to_string() }
                    span { "{schedule_label}" }
                }
                for cond in def.weather_conditions.iter().copied() {
                    span {
                        key: "cw-{cond.badge_label()}",
                        class: "inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-[11px] font-medium text-beet-accent-text",
                        match cond {
                            WeatherCondition::Rainy => rsx! { IconCloudRain { size: 11 } },
                            WeatherCondition::Sunny => rsx! { IconSun { size: 11 } },
                            WeatherCondition::Snowy => rsx! { IconSnowflake { size: 11 } },
                            WeatherCondition::Stormy => rsx! { IconCloudLightning { size: 11 } },
                        }
                        span { "{format_weather_label_localized(cond, t)}" }
                    }
                }
                for pill in rule_pills.iter() {
                    span {
                        key: "rp-{pill}",
                        class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] text-beet-text-secondary",
                        "{pill}"
                    }
                }
            }

            // Footer actions
            div { class: "flex flex-wrap items-center justify-between gap-2 pt-2.5 border-t border-beet-border-subtle",
                div { class: "flex flex-wrap items-center gap-[8px]",
                    if can_edit {
                        button {
                            r#type: "button",
                            class: "{SIDE} bg-beet-surface-high border border-beet-border-default font-semibold text-beet-text-primary hover:bg-beet-surface-highest",
                            onclick: move |_| on_edit.call(def_edit.clone()),
                            IconPencil { size: 14 }
                            span { "{t.vibe_studio_edit()}" }
                        }
                    }

                    if can_edit {
                        if let Some(vf) = tune_filter {
                            button {
                                r#type: "button",
                                class: "{SIDE} font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high",
                                onclick: move |_| on_tune.call((def_tune.clone(), vf.clone())),
                                IconSlidersHorizontal { size: 14 }
                                span { "{t.vibe_studio_tune()}" }
                            }
                        }
                    }

                    if def.built_in || def.owner_user_id.is_none() {
                        button {
                            r#type: "button",
                            class: "{SIDE} bg-beet-surface-high border border-beet-border-default font-semibold text-beet-text-primary hover:bg-beet-surface-highest",
                            onclick: move |_| on_duplicate.call(def_dup.clone()),
                            IconCopy { size: 14 }
                            span { "{t.vibe_studio_duplicate_customize()}" }
                        }
                    }
                }

                if can_delete {
                    button {
                        r#type: "button",
                        aria_label: "{t.vibe_studio_delete_aria(&title)}",
                        class: "{SIDE} font-medium text-beet-crimson-text hover:bg-beet-crimson-surface",
                        onclick: move |_| on_request_delete.call(def_del.clone()),
                        IconTrash2 { size: 14 }
                        span { "{t.vibe_studio_delete()}" }
                    }
                } else if def.built_in {
                    span { class: "text-[11px] text-beet-text-tertiary shrink-0",
                        "{t.vibe_studio_builtin_badge()}"
                    }
                } else if def.owner_user_id.is_none() {
                    span { class: "text-[11px] text-beet-text-tertiary shrink-0",
                        "{t.vibe_studio_shared_badge()}"
                    }
                }
            }
        }
    }
}

#[component]
fn EditLivingMixModal(
    state: EditModalState,
    saving: bool,
    #[props(default)] error: Option<String>,
    on_close: EventHandler<()>,
    on_submit: EventHandler<UpsertContextualMixRequest>,
) -> Element {
    let t = use_i18n();
    let initial_title = if state.is_duplicate {
        t.vibe_modal_custom_copy_name(mix_display_title(&state.source_def, t))
    } else {
        mix_display_title(&state.source_def, t)
    };
    let initial_desc = state
        .source_def
        .custom_description
        .clone()
        .unwrap_or_default();
    let initial_accent = state
        .source_def
        .selection_rules
        .as_ref()
        .and_then(|r| r.accent.clone())
        .unwrap_or_else(|| "leaf".to_string());
    let initial_time_preset = match state.source_def.hour_window.as_ref() {
        None => "anytime".to_string(),
        Some(hw) if hw.start_hour == 6 && hw.end_hour == 11 => "morning".to_string(),
        Some(hw) if hw.start_hour == 11 && hw.end_hour == 17 => "midday".to_string(),
        Some(hw) if hw.start_hour == 17 && hw.end_hour == 21 => "evening".to_string(),
        Some(hw) if hw.start_hour == 21 && hw.end_hour == 3 => "late_night".to_string(),
        Some(_) => "custom".to_string(),
    };
    let initial_start = state
        .source_def
        .hour_window
        .as_ref()
        .map(|h| h.start_hour)
        .unwrap_or(21);
    let initial_end = state
        .source_def
        .hour_window
        .as_ref()
        .map(|h| h.end_hour)
        .unwrap_or(2);
    let initial_days = state.source_def.days_of_week.clone();
    let initial_weather = state.source_def.weather_conditions.clone();
    let initial_target = state.source_def.target_tracks.clamp(5, 100);
    let has_initial_schedule = state.source_def.hour_window.is_some()
        || !state.source_def.days_of_week.is_empty()
        || !state.source_def.weather_conditions.is_empty();

    let mut title = use_signal(move || initial_title);
    let mut subtitle = use_signal(move || initial_desc);
    let mut accent = use_signal(move || initial_accent);
    let mut schedule_open = use_signal(move || has_initial_schedule);
    let mut time_preset = use_signal(move || initial_time_preset);
    let mut custom_start = use_signal(move || initial_start);
    let mut custom_end = use_signal(move || initial_end);
    let mut days_of_week = use_signal(move || initial_days);
    let mut weather_conditions = use_signal(move || initial_weather);
    let mut target_tracks = use_signal(move || initial_target);

    let resolved_hour_window = move || -> Option<HourWindow> {
        match time_preset().as_str() {
            "morning" => Some(HourWindow::new(6, 11)),
            "midday" => Some(HourWindow::new(11, 17)),
            "evening" => Some(HourWindow::new(17, 21)),
            "late_night" => Some(HourWindow::new(21, 3)),
            "custom" => Some(HourWindow::new(custom_start(), custom_end())),
            _ => None,
        }
    };

    let title_trimmed = title().trim().to_string();
    let can_save = !title_trimmed.is_empty() && title_trimmed.len() <= 80 && !saving;
    let can_choose_accent = !state.source_def.built_in || state.is_duplicate;
    let (sleeve, sleeve_bg) = if can_choose_accent {
        ("curated_mix", custom_mix_accent_gradient(Some(&accent())))
    } else {
        let slug = state.source_def.slug.as_str();
        (slug, mix_sleeve_theme(slug).background)
    };
    let days_now = days_of_week();
    let weather_now = weather_conditions();

    let submit_state = state.clone();

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            max_width_class: "max-w-lg".to_string(),
            header: rsx! {
                div {
                    h2 { class: "text-[17px] font-bold text-beet-text-primary",
                        if state.is_duplicate { "{t.vibe_modal_duplicate_title()}" } else { "{t.vibe_modal_edit_title()}" }
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        if state.is_duplicate {
                            "{t.vibe_modal_duplicate_subtitle()}"
                        } else {
                            "{t.vibe_modal_edit_subtitle()}"
                        }
                    }
                }
            },
            footer: rsx! {
                div { class: "flex items-center justify-end gap-2.5",
                    button {
                        r#type: "button",
                        class: "h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                        onclick: move |_| on_close.call(()),
                        "{t.settings_cancel()}"
                    }
                    button {
                        r#type: "button",
                        disabled: !can_save,
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12.5px] font-bold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed cursor-pointer transition-[filter]",
                        onclick: move |_| {
                            let src = &submit_state.source_def;
                            let hw = resolved_hour_window();
                            let days = days_of_week();
                            let weather = weather_conditions();
                            let has_trigger = hw.is_some() || !days.is_empty() || !weather.is_empty();
                            let sub = subtitle().trim().to_string();
                            let next_kind = if submit_state.is_duplicate {
                                match src.kind {
                                    ContextualMixKind::Rolling => ContextualMixKind::Moment,
                                    other => other,
                                }
                            } else {
                                src.kind
                            };
                            let has_filters = src
                                .selection_rules
                                .as_ref()
                                .is_some_and(MixSelectionRules::has_selection_filters);
                            let selected_accent = accent();
                            let selection_rules = if has_filters {
                                let mut rules = src.selection_rules.clone().unwrap_or_default();
                                rules.accent = Some(selected_accent);
                                Some(rules)
                            } else if submit_state.is_duplicate || src.owner_user_id.is_some() {
                                // Visual-only accent keeps `has_selection_filters() == false` so Moment mixes stay on the adaptive vibe path.
                                Some(MixSelectionRules {
                                    accent: Some(selected_accent),
                                    ..Default::default()
                                })
                            } else {
                                src.selection_rules.clone()
                            };

                            on_submit.call(UpsertContextualMixRequest {
                                slug: if submit_state.is_duplicate {
                                    String::new()
                                } else {
                                    submit_state.target_slug.clone()
                                },
                                kind: next_kind,
                                custom_name: Some(title().trim().to_string()),
                                custom_description: (!sub.is_empty()).then_some(sub),
                                global: !submit_state.is_duplicate && src.owner_user_id.is_none(),
                                enabled: if submit_state.is_duplicate { Some(true) } else { Some(src.enabled) },
                                theme_tags: src.theme_tags.clone(),
                                international_queries: src.international_queries.clone(),
                                calendar_window: src.calendar_window.clone(),
                                hour_window: hw,
                                days_of_week: days,
                                weather_conditions: weather,
                                always_surfaced: !has_trigger,
                                countries: if submit_state.is_duplicate { Vec::new() } else { src.countries.clone() },
                                owned_ratio: if submit_state.is_duplicate
                                    && next_kind != ContextualMixKind::Seasonal
                                {
                                    src.owned_ratio.max(0.75)
                                } else {
                                    src.owned_ratio
                                },
                                default_local_ratio: src.default_local_ratio,
                                exclude_from_core_taste: src.exclude_from_core_taste,
                                offline_priority: src.offline_priority,
                                target_tracks: target_tracks().clamp(5, 100),
                                sync_to_navidrome: if submit_state.is_duplicate { false } else { src.sync_to_navidrome },
                                selection_rules,
                            });
                        },
                        if saving {
                            IconLoader { size: 13, class: "animate-spin motion-reduce:animate-none".to_string() }
                            span { "{t.vibe_modal_saving()}" }
                        } else {
                            IconCheck { size: 14 }
                            span { if state.is_duplicate { "{t.vibe_modal_create_copy()}" } else { "{t.vibe_modal_save_changes()}" } }
                        }
                    }
                }
            },

            div { class: "space-y-4",
                // Preview strip
                div { class: "flex items-center gap-3.5 p-3 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                    div {
                        class: "w-14 h-14 rounded-[10px] overflow-hidden shrink-0 border border-beet-border-default relative",
                        style: "background: {sleeve_bg};",
                        {render_mix_sleeve_stage(
                            sleeve,
                            "edit-mix-preview",
                            MixSleeveLayout::Square,
                            false,
                            false,
                        )}
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-bold text-beet-text-primary truncate",
                            if title_trimmed.is_empty() { "{t.vibe_modal_untitled_mix()}" } else { "{title_trimmed}" }
                        }
                        p { class: "text-[11.5px] text-beet-text-secondary truncate",
                            "{t.vibe_modal_song_count(u64::from(target_tracks()))}"
                        }
                    }
                }

                if let Some(ref err_msg) = error {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                        "{err_msg}"
                    }
                }

                div { class: "space-y-1.5",
                    label {
                        r#for: "edit-living-mix-name",
                        class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_mix_name()}"
                    }
                    crate::KeptInput {
                        id: "edit-living-mix-name",
                        r#type: "text",
                        maxlength: "80",
                        value: "{title}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary",
                        oninput: move |evt: FormEvent| title.set(evt.value()),
                    }
                }

                div { class: "space-y-1.5",
                    label {
                        r#for: "edit-living-mix-note",
                        class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_short_note()}"
                    }
                    crate::KeptInput {
                        id: "edit-living-mix-note",
                        r#type: "text",
                        maxlength: "160",
                        value: "{subtitle}",
                        placeholder: "{t.vibe_modal_short_note_placeholder()}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                        oninput: move |evt: FormEvent| subtitle.set(evt.value()),
                    }
                }

                // Shared built-ins retain their cover. Copies can take a personal accent.
                if can_choose_accent {
                    div { class: "space-y-1.5",
                        span { class: "block text-[12px] font-semibold text-beet-text-primary", "{t.vibe_modal_sleeve_accent()}" }
                        div { class: "flex flex-wrap gap-2",
                            for (token, _label, hex) in LIVING_MIX_ACCENTS.iter().copied() {
                                {
                                    let selected = accent() == token;
                                    let accent_label = living_mix_accent_label(token, t);
                                    let cls = if selected {
                                        "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-surface-highest border border-beet-leaf-solid/50 text-beet-text-primary cursor-pointer"
                                    } else {
                                        "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer"
                                    };
                                    rsx! {
                                        button {
                                            key: "eacc-{token}",
                                            r#type: "button",
                                            class: "{cls}",
                                            onclick: move |_| accent.set(token.to_string()),
                                            span {
                                                class: "w-2.5 h-2.5 rounded-full shrink-0",
                                                style: "background-color: {hex};",
                                            }
                                            span { "{accent_label}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Schedule & Weather section
                div { class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle overflow-hidden",
                    button {
                        r#type: "button",
                        aria_expanded: if schedule_open() { "true" } else { "false" },
                        class: "w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-beet-surface-high/40 cursor-pointer",
                        onclick: move |_| schedule_open.toggle(),
                        span { class: "text-[12.5px] font-semibold text-beet-text-primary",
                            "{t.vibe_modal_schedule_weather()}"
                        }
                        if schedule_open() {
                            IconChevronUp { size: 15, class: "text-beet-text-tertiary".to_string() }
                        } else {
                            IconChevronDown { size: 15, class: "text-beet-text-tertiary".to_string() }
                        }
                    }

                    if schedule_open() {
                        div { class: "px-3.5 pb-3.5 pt-2 border-t border-beet-border-subtle space-y-3",
                            div { class: "space-y-1.5",
                                label { r#for: "edit-mix-time", class: "block text-[11.5px] font-semibold text-beet-text-secondary", "{t.vibe_modal_time_of_day()}" }
                                select {
                                    id: "edit-mix-time",
                                    value: "{time_preset}",
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12.5px] text-beet-text-primary",
                                    onchange: move |evt| time_preset.set(evt.value()),
                                    option { value: "anytime", "{t.vibe_modal_time_anytime()}" }
                                    option { value: "morning", "{t.vibe_modal_time_morning()}" }
                                    option { value: "midday", "{t.vibe_modal_time_midday()}" }
                                    option { value: "evening", "{t.vibe_modal_time_evening()}" }
                                    option { value: "late_night", "{t.vibe_modal_time_late_night()}" }
                                    option { value: "custom", "{t.vibe_modal_time_custom()}" }
                                }
                                if time_preset() == "custom" {
                                    div { class: "grid grid-cols-2 gap-2 pt-1",
                                        div {
                                            label {
                                                r#for: "edit-mix-start-hour",
                                                class: "block text-[11px] text-beet-text-tertiary mb-1",
                                                "{t.vibe_modal_start_hour()}"
                                            }
                                            crate::KeptInput {
                                                id: "edit-mix-start-hour",
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_start}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt: FormEvent| {
                                                    if let Ok(v) = evt.value().parse::<u8>() {
                                                        custom_start.set(v.min(23));
                                                    }
                                                },
                                            }
                                        }
                                        div {
                                            label {
                                                r#for: "edit-mix-end-hour",
                                                class: "block text-[11px] text-beet-text-tertiary mb-1",
                                                "{t.vibe_modal_end_hour()}"
                                            }
                                            crate::KeptInput {
                                                id: "edit-mix-end-hour",
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_end}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt: FormEvent| {
                                                    if let Ok(v) = evt.value().parse::<u8>() {
                                                        custom_end.set(v.min(23));
                                                    }
                                                },
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary", "{t.vibe_modal_days_of_week()}" }
                                div { class: "flex flex-wrap gap-1.5",
                                    for day_num in 1u8..=7u8 {
                                        {
                                            let day_lbl = format_day_short_localized(day_num, t);
                                            let selected = days_now.contains(&day_num);
                                            let cls = if selected {
                                                "h-7 px-2.5 rounded-full text-[11.5px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer"
                                            } else {
                                                "h-7 px-2.5 rounded-full text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "eday-{day_num}",
                                                    r#type: "button",
                                                    class: "{cls}",
                                                    onclick: move |_| {
                                                        let mut next = days_of_week.read().clone();
                                                        if let Some(pos) = next.iter().position(|d| *d == day_num) {
                                                            next.remove(pos);
                                                        } else {
                                                            next.push(day_num);
                                                            next.sort_unstable();
                                                        }
                                                        days_of_week.set(next);
                                                    },
                                                    "{day_lbl}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary", "{t.vibe_modal_weather_trigger()}" }
                                div { class: "flex flex-wrap gap-1.5",
                                    for cond in [WeatherCondition::Rainy, WeatherCondition::Sunny, WeatherCondition::Snowy, WeatherCondition::Stormy] {
                                        {
                                            let selected = weather_now.contains(&cond);
                                            let cls = if selected {
                                                "inline-flex items-center gap-1 h-7 px-2.5 rounded-full text-[11.5px] font-semibold bg-beet-accent-surface border border-beet-accent/45 text-beet-accent-text cursor-pointer"
                                            } else {
                                                "inline-flex items-center gap-1 h-7 px-2.5 rounded-full text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "ew-{cond.badge_label()}",
                                                    r#type: "button",
                                                    class: "{cls}",
                                                    onclick: move |_| {
                                                        let mut next = weather_conditions.read().clone();
                                                        if let Some(pos) = next.iter().position(|c| *c == cond) {
                                                            next.remove(pos);
                                                        } else {
                                                            next.push(cond);
                                                        }
                                                        weather_conditions.set(next);
                                                    },
                                                    "{format_weather_label_localized(cond, t)}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary", "{t.vibe_modal_mix_size()}" }
                                div { class: "flex flex-wrap gap-1.5",
                                    for count in [15u32, 25, 40, 50] {
                                        {
                                            let selected = target_tracks() == count;
                                            let cls = if selected {
                                                "h-7 px-3 rounded-full tabular-nums-mono text-[11.5px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer"
                                            } else {
                                                "h-7 px-3 rounded-full tabular-nums-mono text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "ecnt-{count}",
                                                    r#type: "button",
                                                    class: "{cls}",
                                                    onclick: move |_| target_tracks.set(count),
                                                    "{t.vibe_modal_song_count(u64::from(count))}"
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_def(slug: &str, built_in: bool, owner: Option<&str>) -> ContextualMixDefinition {
        ContextualMixDefinition {
            slug: slug.into(),
            owner_user_id: owner.map(str::to_string),
            kind: ContextualMixKind::Moment,
            i18n_key: format!("mix.moment.{slug}"),
            custom_name: (!built_in).then(|| "Midnight Vinyl".into()),
            custom_description: None,
            built_in,
            enabled: true,
            theme_tags: Vec::new(),
            international_queries: Vec::new(),
            calendar_window: None,
            hour_window: Some(HourWindow::new(21, 2)),
            days_of_week: vec![1, 2, 3, 4, 5],
            weather_conditions: Vec::new(),
            always_surfaced: false,
            countries: Vec::new(),
            owned_ratio: 1.0,
            default_local_ratio: None,
            exclude_from_core_taste: false,
            offline_priority: false,
            target_tracks: 25,
            sync_to_navidrome: false,
            selection_rules: None,
        }
    }

    #[test]
    fn only_a_personal_copy_can_change_the_cover_of_a_builtin() {
        for (slug, copy) in [("drive", false), ("snow_day", false), ("drive", true)] {
            let mut dom = VirtualDom::new_with_props(
                |(slug, copy): (&'static str, bool)| rsx! {
                    EditLivingMixModal {
                        state: EditModalState {
                            source_def: sample_def(slug, true, None),
                            target_slug: slug.into(),
                            is_duplicate: copy,
                        },
                        saving: false,
                        on_close: |_| {},
                        on_submit: |_| {},
                    }
                },
                (slug, copy),
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.contains("<img"), slug == "drive" && !copy);
            assert_eq!(html.contains("Sleeve Accent"), copy, "offer only editable colors");
            if slug == "snow_day" {
                assert!(html.contains(mix_sleeve_theme(slug).background), "keep the built-in gradient");
            }
        }
    }

    #[test]
    fn non_admin_sees_duplicate_for_builtin_and_edit_delete_for_personal() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                LivingMixesStudio {
                    definitions: vec![
                        sample_def("custom_midnight", false, Some("u1")),
                        sample_def("late_night", true, None),
                    ],
                    loading: false,
                    error: None,
                    is_admin: false,
                    current_user_id: Some("u1".into()),
                    on_toggle_enabled: |_| {},
                    on_play_mix: |_| {},
                    on_tune_in_mixer: |_| {},
                    on_upsert_definition: |_| {},
                    on_delete_definition: |_| {},
                    on_new_in_mixer: |_| {},
                    on_retry: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Midnight Vinyl"));
        assert!(html.contains("Duplicate") && html.contains("Customize"));
        assert!(html.contains("Delete"));
        assert!(html.contains("21:00 to 02:00"));
        assert!(html.contains("Weekdays"));
    }
}
