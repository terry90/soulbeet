//! "Play a Mood" Vibe Mixer panel and "Save as Living Mix" modal shared across Web and Desktop.
//!
//! Puts 4 curated 1-tap mood presets right at the top for effortless instant listening,
//! followed by tier-adapted Energy/Pace sliders, Feel/Style/Era/Rotation filters, a live
//! debounced preview panel, 1-tap Play Now, and Save as Living Mix.

use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixTrack, HourWindow, WeatherCondition,
};
use shared::vibe::{
    AudioAnalysisTier, SaveVibeMixRequest, VibeCapabilities, VibeFeel, VibeFilter, VibePreset,
    VibePreviewResponse, VibeRotation,
};
use soulbeet_i18n::{use_i18n, RichSegment, Translator};

use crate::i18n::format_mix_title_by_key_localized;
use crate::{
    format_duration, render_mix_sleeve_stage, ArtFallbackKind, CoverImage, IconCheck,
    IconChevronDown, IconChevronUp, IconCloudLightning, IconCloudRain, IconInfo, IconLoader,
    IconPlay, IconRefreshCw, IconSnowflake, IconSparkles, IconSun, IconWifiOff, MixSleeveLayout,
    Modal,
};

use super::{
    custom_mix_accent_gradient, energy_word_localized, format_day_short_localized,
    format_days_of_week_localized, format_hour_window_localized, format_vibe_feel_localized,
    format_vibe_rotation_localized, format_weather_label_localized, living_mix_accent_label,
    CoverArtMode, LIVING_MIX_ACCENTS,
};

const ENERGY_MIN_BOUND: u8 = 0;
const ENERGY_MAX_BOUND: u8 = 100;
const BPM_MIN_BOUND: u16 = 60;
const BPM_MAX_BOUND: u16 = 180;

fn fallback_curated_presets() -> Vec<VibePreset> {
    vec![
        VibePreset {
            id: "late_night_calm".into(),
            title: "Late Night Calm".into(),
            subtitle: "Quiet, mellow tracks to wind down with".into(),
            filter: VibeFilter {
                energy_max: Some(42),
                bpm_max: Some(108),
                feels: vec![VibeFeel::Chill, VibeFeel::LateNight],
                ..Default::default()
            },
        },
        VibePreset {
            id: "upbeat_sunny".into(),
            title: "Upbeat & Sunny".into(),
            subtitle: "Bright, lively grooves with forward momentum".into(),
            filter: VibeFilter {
                energy_min: Some(58),
                bpm_min: Some(104),
                feels: vec![VibeFeel::Upbeat, VibeFeel::Danceable],
                ..Default::default()
            },
        },
        VibePreset {
            id: "focus_instrumental".into(),
            title: "Focus Instrumental".into(),
            subtitle: "Steady, distraction-free soundscapes".into(),
            filter: VibeFilter {
                energy_min: Some(20),
                energy_max: Some(65),
                feels: vec![VibeFeel::Instrumental],
                ..Default::default()
            },
        },
        VibePreset {
            id: "deep_cuts".into(),
            title: "Deep Cuts".into(),
            subtitle: "Beloved tracks you have not played in a while".into(),
            filter: VibeFilter {
                rotation: VibeRotation::Rediscover,
                ..Default::default()
            },
        },
    ]
}

fn clamp_bpm_min(raw: u16, current_max: u16) -> u16 {
    let upper = current_max.saturating_sub(6).max(BPM_MIN_BOUND);
    raw.clamp(BPM_MIN_BOUND, upper)
}

fn clamp_bpm_max(raw: u16, current_min: u16) -> u16 {
    let lower = current_min.saturating_add(6).min(BPM_MAX_BOUND);
    raw.clamp(lower, BPM_MAX_BOUND)
}

fn localize_preset_copy(preset: &VibePreset, t: Translator) -> (&str, &str) {
    match preset.id.as_str() {
        "late_night_calm" => (
            t.vibe_preset_late_night_calm_title(),
            t.vibe_preset_late_night_calm_subtitle(),
        ),
        "upbeat_sunny" => (
            t.vibe_preset_upbeat_sunny_title(),
            t.vibe_preset_upbeat_sunny_subtitle(),
        ),
        "focus_instrumental" => (
            t.vibe_preset_focus_instrumental_title(),
            t.vibe_preset_focus_instrumental_subtitle(),
        ),
        "deep_cuts" => (
            t.vibe_preset_deep_cuts_title(),
            t.vibe_preset_deep_cuts_subtitle(),
        ),
        _ => (preset.title.as_str(), preset.subtitle.as_str()),
    }
}

fn format_energy_range_label_localized(
    min: Option<u8>,
    max: Option<u8>,
    t: Translator,
) -> String {
    match (min, max) {
        (None, None) => t.vibe_energy_any().to_string(),
        (Some(lo), Some(hi)) => {
            let lo_word = energy_word_localized(lo, t);
            let hi_word = energy_word_localized(hi, t);
            if lo_word == hi_word {
                lo_word.to_string()
            } else {
                t.vibe_energy_range(lo_word, hi_word)
            }
        }
        (Some(lo), None) => t.vibe_energy_and_up(energy_word_localized(lo, t)),
        (None, Some(hi)) => t.vibe_energy_up_to(energy_word_localized(hi, t)),
    }
}

#[cfg(test)]
fn format_energy_range_label(min: Option<u8>, max: Option<u8>) -> String {
    format_energy_range_label_localized(min, max, crate::i18n::active_translator())
}

fn format_bpm_range_label_localized(
    min: Option<u16>,
    max: Option<u16>,
    t: Translator,
) -> String {
    match (min, max) {
        (None, None) => t.vibe_pace_any().to_string(),
        (Some(lo), Some(hi)) => t.vibe_pace_range(lo, hi),
        (Some(lo), None) => t.vibe_pace_min_plus(lo),
        (None, Some(hi)) => t.vibe_pace_up_to(hi),
    }
}

/// Interactive "Play a Mood" panel with 1-tap curated presets, tier-aware audio controls,
/// live match preview, Play Now, and Save as Living Mix modal.
#[component]
pub fn PlayAMoodPanel(
    capabilities: Option<VibeCapabilities>,
    capabilities_loading: bool,
    capabilities_error: Option<String>,
    filter: VibeFilter,
    #[props(default)] editing_mix: Option<ContextualMixDefinition>,
    preview: Option<VibePreviewResponse>,
    preview_loading: bool,
    preview_error: Option<String>,
    playing_now: bool,
    saving_mix: bool,
    save_error: Option<String>,
    #[props(default)] save_success_tick: u64,
    #[props(default)] offline_mode: bool,
    #[props(default)] cover_mode: CoverArtMode,
    on_filter_change: EventHandler<VibeFilter>,
    on_play_now: EventHandler<VibeFilter>,
    on_play_preview_track: EventHandler<ContextualMixTrack>,
    on_save_living_mix: EventHandler<SaveVibeMixRequest>,
    on_retry_capabilities: EventHandler<()>,
    #[props(default)] on_clear_editing_mix: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let mut show_save_modal = use_signal(|| false);
    let mut last_seen_save_tick = use_signal(|| save_success_tick);

    use_effect(use_reactive(&save_success_tick, move |tick| {
        if tick != *last_seen_save_tick.peek() {
            last_seen_save_tick.set(tick);
            show_save_modal.set(false);
        }
    }));

    if offline_mode {
        return rsx! {
            div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 flex items-start gap-3.5",
                IconWifiOff { size: 20, class: "text-beet-gold shrink-0 mt-0.5".to_string() }
                div { class: "space-y-1 min-w-0",
                    h2 { class: "text-[16px] font-bold text-beet-text-primary",
                        "{t.vibe_mood_offline_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary leading-relaxed",
                        "{t.vibe_mood_offline_body()}"
                    }
                }
            }
        };
    }

    if capabilities_loading && capabilities.is_none() {
        return rsx! {
            div {
                role: "status",
                aria_label: "{t.vibe_mood_loading_aria()}",
                class: "space-y-4 animate-pulse motion-reduce:animate-none",
                div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3",
                    for idx in 0..4 {
                        div {
                            key: "mood-skel-p-{idx}",
                            class: "h-[78px] rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                        }
                    }
                }
                div { class: "grid grid-cols-1 lg:grid-cols-12 gap-4",
                    div { class: "lg:col-span-7 space-y-3",
                        div { class: "h-36 rounded-[12px] bg-beet-surface border border-beet-border-subtle" }
                        div { class: "h-28 rounded-[12px] bg-beet-surface border border-beet-border-subtle" }
                    }
                    div { class: "lg:col-span-5 h-72 rounded-[12px] bg-beet-surface border border-beet-border-subtle" }
                }
            }
        };
    }

    if let Some(ref err) = capabilities_error {
        if capabilities.is_none() {
            return rsx! {
                div { class: "rounded-[14px] bg-beet-surface border border-beet-border-subtle p-6 flex flex-wrap items-center justify-between gap-4",
                    div { class: "space-y-1 min-w-0",
                        h2 { class: "text-[16px] font-bold text-beet-text-primary",
                            "{t.vibe_mood_load_error_title()}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[12.5px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors shrink-0",
                        onclick: move |_| on_retry_capabilities.call(()),
                        IconRefreshCw { size: 14 }
                        span { "{t.vibe_mood_try_again()}" }
                    }
                }
            };
        }
    }

    let caps = capabilities.as_ref();
    let tier = caps
        .map(|c| c.tier)
        .unwrap_or(AudioAnalysisTier::LibraryOnly);
    let presets: Vec<VibePreset> = caps
        .map(|c| c.presets.clone())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(fallback_curated_presets);
    let available_styles = caps
        .map(|c| c.available_styles.as_slice())
        .unwrap_or(&[]);
    let available_decades = caps
        .map(|c| c.available_decades.as_slice())
        .unwrap_or(&[]);
    let status_note = caps.and_then(|c| c.status_note.as_deref());

    let e_min = filter.energy_min.unwrap_or(ENERGY_MIN_BOUND);
    let e_max = filter.energy_max.unwrap_or(ENERGY_MAX_BOUND);
    let e_left_pct = f32::from(e_min);
    let e_width_pct = f32::from(e_max.saturating_sub(e_min)).max(2.0);

    let b_min = filter.bpm_min.unwrap_or(BPM_MIN_BOUND).clamp(BPM_MIN_BOUND, BPM_MAX_BOUND);
    let b_max = filter.bpm_max.unwrap_or(BPM_MAX_BOUND).clamp(BPM_MIN_BOUND, BPM_MAX_BOUND);
    let bpm_span = f32::from(BPM_MAX_BOUND - BPM_MIN_BOUND);
    let b_left_pct = (f32::from(b_min - BPM_MIN_BOUND) / bpm_span) * 100.0;
    let b_width_pct = ((f32::from(b_max.saturating_sub(b_min)) / bpm_span) * 100.0).max(2.0);

    let energy_band_label =
        format_energy_range_label_localized(filter.energy_min, filter.energy_max, t);
    let pace_band_label = format_bpm_range_label_localized(filter.bpm_min, filter.bpm_max, t);

    let matching_count = preview.as_ref().map(|p| p.matching_count).unwrap_or(0);
    let eligible_total = preview
        .as_ref()
        .map(|p| p.eligible_total)
        .or_else(|| caps.map(|c| u32::try_from(c.total_tracks).unwrap_or(u32::MAX)))
        .unwrap_or(0);
    let share_pct = if eligible_total > 0 {
        ((u64::from(matching_count) * 100) / u64::from(eligible_total)).min(100)
    } else {
        0
    };
    let preview_tracks = preview
        .as_ref()
        .map(|p| p.tracks.as_slice())
        .unwrap_or(&[]);
    let summary_tags = preview
        .as_ref()
        .map(|p| p.summary_tags.clone())
        .unwrap_or_else(|| filter.summary_tags());

    let filter_for_emin = filter.clone();
    let filter_for_emax = filter.clone();
    let filter_for_bmin = filter.clone();
    let filter_for_bmax = filter.clone();
    let filter_for_play = filter.clone();
    let filter_for_modal = filter.clone();
    let has_active_filters = !filter.is_empty();

    let editing_mix_title = editing_mix.as_ref().map(|def| {
        format_mix_title_by_key_localized(
            &def.slug,
            Some(&def.i18n_key),
            def.custom_name.as_deref(),
            t,
        )
    });

    rsx! {
        div { class: "space-y-5 min-w-0",
            // Editing banner when tuning an existing Living Mix
            if let Some(ref edit_title) = editing_mix_title {
                div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-leaf-surface border border-beet-leaf-solid/30 px-3.5 py-2.5 text-[12.5px] text-beet-leaf-text",
                    span { class: "min-w-0 truncate",
                        for seg in t.vibe_mood_tuning_banner(edit_title) {
                            match seg {
                                RichSegment::Strong(text) => rsx! {
                                    strong { class: "font-semibold text-beet-text-primary", "{text}" }
                                },
                                RichSegment::Code(text) => rsx! { code { "{text}" } },
                                RichSegment::Link(text) | RichSegment::Text(text) => rsx! { "{text}" },
                            }
                        }
                    }
                    if let Some(clear_cb) = on_clear_editing_mix {
                        button {
                            r#type: "button",
                            class: "text-[12px] font-semibold text-beet-text-secondary hover:text-beet-text-primary underline underline-offset-2 cursor-pointer shrink-0",
                            onclick: move |_| clear_cb.call(()),
                            "{t.vibe_mood_save_as_new_instead()}"
                        }
                    }
                }
            }

            // 1. Curated 1-tap Quick Mood Presets right at the top
            section { class: "space-y-2.5",
                div { class: "flex flex-wrap items-center justify-between gap-2",
                    div { class: "min-w-0",
                        h2 { class: "text-[14px] font-bold text-beet-text-primary",
                            "{t.vibe_mood_quick_moods()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary",
                            "{t.vibe_mood_quick_moods_hint()}"
                        }
                    }
                    if has_active_filters {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-strong cursor-pointer transition-colors shrink-0",
                            onclick: move |_| on_filter_change.call(VibeFilter::default()),
                            IconRefreshCw { size: 12 }
                            span { "{t.vibe_mood_reset()}" }
                        }
                    }
                }

                div { class: "grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-4 gap-2.5",
                    for preset in presets.iter() {
                        {
                            let is_selected = preset.filter == filter;
                            let preset_apply = preset.filter.clone();
                            let preset_play = preset.filter.clone();
                            let (preset_title, preset_subtitle) = localize_preset_copy(preset, t);
                            let play_preset_label = t.vibe_mood_play_preset_now(preset_title);
                            let card_cls = if is_selected {
                                "rounded-[12px] bg-beet-leaf-surface border border-beet-leaf-solid/40 p-3 flex items-center justify-between gap-2.5 text-left transition-colors min-w-0"
                            } else {
                                "rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:border-beet-border-strong hover:bg-beet-surface-high/60 p-3 flex items-center justify-between gap-2.5 text-left transition-colors min-w-0"
                            };
                            rsx! {
                                div {
                                    key: "preset-{preset.id}",
                                    class: "{card_cls}",
                                    button {
                                        r#type: "button",
                                        aria_pressed: if is_selected { "true" } else { "false" },
                                        class: "min-w-0 flex-1 text-left cursor-pointer",
                                        onclick: move |_| on_filter_change.call(preset_apply.clone()),
                                        div { class: "flex items-center gap-1.5 min-w-0",
                                            IconSparkles {
                                                size: 13,
                                                class: if is_selected {
                                                    "text-beet-leaf-text shrink-0".to_string()
                                                } else {
                                                    "text-beet-accent-text shrink-0".to_string()
                                                },
                                            }
                                            span { class: "text-[13px] font-bold text-beet-text-primary truncate",
                                                "{preset_title}"
                                            }
                                        }
                                        p { class: "text-[11.5px] text-beet-text-secondary line-clamp-2 mt-0.5 leading-snug",
                                            "{preset_subtitle}"
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: playing_now,
                                        title: "{play_preset_label}",
                                        aria_label: "{play_preset_label}",
                                        class: "w-9 h-9 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 disabled:opacity-50 cursor-pointer transition-[filter] shrink-0",
                                        onclick: move |_| {
                                            on_filter_change.call(preset_play.clone());
                                            on_play_now.call(preset_play.clone());
                                        },
                                        IconPlay { size: 13, filled: true }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Main 2-column Mixer Workspace (Controls + Live Preview)
            div { class: "grid grid-cols-1 lg:grid-cols-12 gap-4 items-start min-w-0",
                // Left Column: Tactile Controls (Tier-Adapted)
                div { class: "lg:col-span-7 space-y-3.5 min-w-0",
                    // Honest capability notice when scanning or LibraryOnly
                    if tier == AudioAnalysisTier::BasicAudio {
                        div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-3.5 py-2.5 flex items-start gap-2.5 text-[12px]",
                            IconInfo { size: 15, class: "text-beet-gold shrink-0 mt-0.5".to_string() }
                            div { class: "space-y-0.5 min-w-0",
                                p { class: "font-semibold text-beet-text-primary",
                                    {status_note.unwrap_or_else(|| t.vibe_mood_basic_audio_fallback())}
                                }
                                p { class: "text-beet-text-secondary",
                                    "{t.vibe_mood_basic_audio_detail()}"
                                }
                            }
                        }
                    } else if tier == AudioAnalysisTier::LibraryOnly {
                        div { class: "rounded-[12px] bg-beet-accent-surface border border-beet-accent/30 px-3.5 py-2.5 flex items-start gap-2.5 text-[12px]",
                            IconSparkles { size: 15, class: "text-beet-accent-text shrink-0 mt-0.5".to_string() }
                            div { class: "space-y-0.5 min-w-0",
                                p { class: "font-semibold text-beet-text-primary",
                                    "{t.vibe_mood_library_only_title()}"
                                }
                                p { class: "text-beet-text-secondary",
                                    {status_note.unwrap_or_else(|| t.vibe_mood_library_only_fallback())}
                                }
                            }
                        }
                    }

                    // Energy & Pace Range Sliders (hidden cleanly on LibraryOnly)
                    if tier != AudioAnalysisTier::LibraryOnly {
                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-4 min-w-0",
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                                div { class: "min-w-0",
                                    div { class: "flex items-center justify-between gap-2 mb-1.5",
                                        span { class: "text-[12.5px] font-semibold text-beet-text-primary", "{t.vibe_mood_energy()}" }
                                        span { class: "text-[12px] font-semibold text-beet-leaf-text truncate", "{energy_band_label}" }
                                    }
                                    div { class: "beet-dual-slider",
                                        div { class: "beet-dual-slider-track" }
                                        div {
                                            class: "beet-dual-slider-fill",
                                            style: "left: {e_left_pct}%; width: {e_width_pct}%;",
                                        }
                                        input {
                                            r#type: "range",
                                            min: "{ENERGY_MIN_BOUND}",
                                            max: "{ENERGY_MAX_BOUND}",
                                            step: "2",
                                            value: "{e_min}",
                                            style: if e_min > 85 { "z-index: 2;" } else { "z-index: 1;" },
                                            aria_label: "{t.vibe_mood_min_energy_aria()}",
                                            oninput: move |evt: FormEvent| {
                                                if let Ok(raw) = evt.value().parse::<u8>() {
                                                    let clamped = raw.min(e_max.saturating_sub(4));
                                                    let mut next = filter_for_emin.clone();
                                                    next.energy_min = (clamped > ENERGY_MIN_BOUND).then_some(clamped);
                                                    on_filter_change.call(next);
                                                }
                                            },
                                        }
                                        input {
                                            r#type: "range",
                                            min: "{ENERGY_MIN_BOUND}",
                                            max: "{ENERGY_MAX_BOUND}",
                                            step: "2",
                                            value: "{e_max}",
                                            style: "z-index: 1;",
                                            aria_label: "{t.vibe_mood_max_energy_aria()}",
                                            oninput: move |evt: FormEvent| {
                                                if let Ok(raw) = evt.value().parse::<u8>() {
                                                    let clamped = raw.max(e_min.saturating_add(4)).min(ENERGY_MAX_BOUND);
                                                    let mut next = filter_for_emax.clone();
                                                    next.energy_max = (clamped < ENERGY_MAX_BOUND).then_some(clamped);
                                                    on_filter_change.call(next);
                                                }
                                            },
                                        }
                                    }
                                    div { class: "flex justify-between text-[11px] text-beet-text-tertiary mt-0.5",
                                        span { "{t.vibe_energy_quiet()}" }
                                        span { "{t.vibe_energy_warm()}" }
                                        span { "{t.vibe_energy_electric()}" }
                                    }
                                }

                                div { class: "min-w-0",
                                    div { class: "flex items-center justify-between gap-2 mb-1.5",
                                        span { class: "text-[12.5px] font-semibold text-beet-text-primary",
                                            "{t.vibe_mood_pace()}"
                                        }
                                        span { class: "tabular-nums-mono text-[12px] font-semibold text-beet-leaf-text shrink-0",
                                            "{pace_band_label}"
                                        }
                                    }
                                    div { class: "beet-dual-slider",
                                        div { class: "beet-dual-slider-track" }
                                        div {
                                            class: "beet-dual-slider-fill",
                                            style: "left: {b_left_pct}%; width: {b_width_pct}%;",
                                        }
                                        input {
                                            r#type: "range",
                                            min: "{BPM_MIN_BOUND}",
                                            max: "{BPM_MAX_BOUND}",
                                            step: "2",
                                            value: "{b_min}",
                                            style: if b_min > 160 { "z-index: 2;" } else { "z-index: 1;" },
                                            aria_label: "{t.vibe_mood_min_pace_aria()}",
                                            oninput: move |evt: FormEvent| {
                                                if let Ok(raw) = evt.value().parse::<u16>() {
                                                    let clamped = clamp_bpm_min(raw, b_max);
                                                    let mut next = filter_for_bmin.clone();
                                                    next.bpm_min = (clamped > BPM_MIN_BOUND).then_some(clamped);
                                                    on_filter_change.call(next);
                                                }
                                            },
                                        }
                                        input {
                                            r#type: "range",
                                            min: "{BPM_MIN_BOUND}",
                                            max: "{BPM_MAX_BOUND}",
                                            step: "2",
                                            value: "{b_max}",
                                            style: "z-index: 1;",
                                            aria_label: "{t.vibe_mood_max_pace_aria()}",
                                            oninput: move |evt: FormEvent| {
                                                if let Ok(raw) = evt.value().parse::<u16>() {
                                                    let clamped = clamp_bpm_max(raw, b_min);
                                                    let mut next = filter_for_bmax.clone();
                                                    next.bpm_max = (clamped < BPM_MAX_BOUND).then_some(clamped);
                                                    on_filter_change.call(next);
                                                }
                                            },
                                        }
                                    }
                                    div { class: "flex justify-between text-[11px] text-beet-text-tertiary mt-0.5",
                                        span { "{t.vibe_pace_slow()}" }
                                        span { "{t.vibe_pace_mid_tempo()}" }
                                        span { "{t.vibe_pace_fast()}" }
                                    }
                                }
                            }
                        }
                    }

                    // Feel Chips (FullAudio only, so zero broken/0-match controls on BasicAudio or LibraryOnly)
                    if tier == AudioAnalysisTier::FullAudio {
                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-2.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2",
                                span { class: "text-[12.5px] font-semibold text-beet-text-primary", "{t.vibe_mood_feel()}" }
                                span { class: "text-[11.5px] text-beet-text-tertiary",
                                    if filter.feels.is_empty() {
                                        "{t.vibe_mood_any_feel()}"
                                    } else {
                                        "{t.vibe_mood_selected_max(filter.feels.len(), 6)}"
                                    }
                                }
                            }
                            div { class: "flex flex-wrap gap-2",
                                for feel in VibeFeel::PRIMARY.iter().copied() {
                                    {
                                        let selected = filter.feels.contains(&feel);
                                        let at_cap = !selected && filter.feels.len() >= 6;
                                        let f_next = filter.clone();
                                        let feel_lbl = format_vibe_feel_localized(feel, t);
                                        let chip_cls = if selected {
                                            "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-accent-surface border border-beet-accent/45 text-beet-accent-text cursor-pointer transition-colors"
                                        } else {
                                            "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer transition-colors"
                                        };
                                        rsx! {
                                            button {
                                                key: "feel-{feel.label()}",
                                                r#type: "button",
                                                disabled: at_cap,
                                                aria_pressed: if selected { "true" } else { "false" },
                                                class: "{chip_cls}",
                                                onclick: move |_| {
                                                    let mut next = f_next.clone();
                                                    if let Some(pos) = next.feels.iter().position(|x| *x == feel) {
                                                        next.feels.remove(pos);
                                                    } else if next.feels.len() < 6 {
                                                        next.feels.push(feel);
                                                    }
                                                    on_filter_change.call(next);
                                                },
                                                "{feel_lbl}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Style Chips (derived from user's real library facets)
                    if !available_styles.is_empty() {
                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-2.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2",
                                span { class: "text-[12.5px] font-semibold text-beet-text-primary", "{t.vibe_mood_style()}" }
                                span { class: "text-[11.5px] text-beet-text-tertiary",
                                    if filter.styles.is_empty() {
                                        "{t.vibe_mood_all_library_styles()}"
                                    } else {
                                        "{t.vibe_mood_selected_max(filter.styles.len(), 12)}"
                                    }
                                }
                            }
                            div { class: "flex flex-wrap gap-2",
                                for facet in available_styles.iter().take(18) {
                                    {
                                        let label = facet.label.clone();
                                        let selected = filter
                                            .styles
                                            .iter()
                                            .any(|s| s.eq_ignore_ascii_case(&label));
                                        let at_cap = !selected && filter.styles.len() >= 12;
                                        let f_next = filter.clone();
                                        let chip_cls = if selected {
                                            "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer transition-colors"
                                        } else {
                                            "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default disabled:opacity-40 disabled:cursor-not-allowed cursor-pointer transition-colors"
                                        };
                                        rsx! {
                                            button {
                                                key: "style-{facet.label}",
                                                r#type: "button",
                                                disabled: at_cap,
                                                aria_pressed: if selected { "true" } else { "false" },
                                                class: "{chip_cls}",
                                                onclick: move |_| {
                                                    let mut next = f_next.clone();
                                                    if let Some(pos) = next
                                                        .styles
                                                        .iter()
                                                        .position(|s| s.eq_ignore_ascii_case(&label))
                                                    {
                                                        next.styles.remove(pos);
                                                    } else if next.styles.len() < 12 {
                                                        next.styles.push(label.clone());
                                                    }
                                                    on_filter_change.call(next);
                                                },
                                                span { "{facet.label}" }
                                                span { class: "tabular-nums-mono text-[10px] opacity-75", "{facet.track_count}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Era & Rotation Card
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-4 min-w-0",
                        div { class: "grid grid-cols-1 sm:grid-cols-2 gap-4",
                            // Era Selector
                            div { class: "space-y-2 min-w-0",
                                span { class: "block text-[12.5px] font-semibold text-beet-text-primary", "{t.vibe_mood_era()}" }
                                div { class: "flex flex-wrap gap-1.5",
                                    {
                                        let any_selected = filter.year_range.is_none();
                                        let f_any = filter.clone();
                                        let any_cls = if any_selected {
                                            "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer transition-colors"
                                        } else {
                                            "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors"
                                        };
                                        rsx! {
                                            button {
                                                r#type: "button",
                                                aria_pressed: if any_selected { "true" } else { "false" },
                                                class: "{any_cls}",
                                                onclick: move |_| {
                                                    let mut next = f_any.clone();
                                                    next.year_range = None;
                                                    on_filter_change.call(next);
                                                },
                                                "{t.vibe_mood_any_era()}"
                                            }
                                        }
                                    }
                                    for dec in available_decades.iter() {
                                        {
                                            let range = (dec.start_year, dec.end_year);
                                            let selected = filter.year_range == Some(range);
                                            let f_dec = filter.clone();
                                            let cls = if selected {
                                                "inline-flex items-center gap-1 h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer transition-colors"
                                            } else {
                                                "inline-flex items-center gap-1 h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors"
                                            };
                                            rsx! {
                                                button {
                                                    key: "dec-{dec.decade}",
                                                    r#type: "button",
                                                    aria_pressed: if selected { "true" } else { "false" },
                                                    class: "{cls}",
                                                    onclick: move |_| {
                                                        let mut next = f_dec.clone();
                                                        next.year_range = if selected { None } else { Some(range) };
                                                        on_filter_change.call(next);
                                                    },
                                                    span { "{dec.label}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Rotation Selector
                            div { class: "space-y-2 min-w-0",
                                span { class: "block text-[12.5px] font-semibold text-beet-text-primary", "{t.vibe_mood_rotation()}" }
                                div { class: "flex flex-wrap gap-1.5",
                                    for rot in VibeRotation::ALL.iter().copied() {
                                        {
                                            let selected = filter.rotation == rot;
                                            let f_rot = filter.clone();
                                            let label = format_vibe_rotation_localized(rot, t);
                                            let cls = if selected {
                                                "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-accent-surface border border-beet-accent/45 text-beet-accent-text cursor-pointer transition-colors"
                                            } else {
                                                "inline-flex items-center h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors"
                                            };
                                            rsx! {
                                                button {
                                                    key: "rot-{rot.label()}",
                                                    r#type: "button",
                                                    aria_pressed: if selected { "true" } else { "false" },
                                                    class: "{cls}",
                                                    onclick: move |_| {
                                                        let mut next = f_rot.clone();
                                                        next.rotation = rot;
                                                        on_filter_change.call(next);
                                                    },
                                                    "{label}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // Right Column: Live Match Count & Preview Tracklist
                div { class: "lg:col-span-5 lg:sticky lg:top-0 rounded-[14px] bg-beet-surface border border-beet-border-default p-4 space-y-4 min-w-0",
                    div { class: "space-y-1 min-w-0",
                        div { class: "flex items-start justify-between gap-2 min-w-0",
                            div { class: "flex items-center gap-2 min-w-0",
                                p { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary leading-tight",
                                    "{t.vibe_mood_songs_match(u64::from(matching_count))}"
                                }
                                if preview_loading {
                                    IconLoader {
                                        size: 14,
                                        class: "animate-spin motion-reduce:animate-none text-beet-leaf-text shrink-0".to_string(),
                                    }
                                }
                            }
                            if eligible_total > 0 {
                                span { class: "inline-flex items-center px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 tabular-nums-mono text-[10.5px] font-semibold text-beet-leaf-text shrink-0",
                                    "{t.vibe_mood_pct_of_library(share_pct)}"
                                }
                            }
                        }
                        p { class: "text-[12px] text-beet-text-secondary leading-snug",
                            if matching_count > 0 {
                                "{t.vibe_mood_ready_instant()}"
                            } else if preview_loading {
                                "{t.vibe_mood_checking_library()}"
                            } else {
                                "{t.vibe_mood_widen_hint()}"
                            }
                        }
                    }

                    if !summary_tags.is_empty() {
                        div { class: "flex flex-wrap gap-1.5",
                            for tag in summary_tags.iter().take(6) {
                                span {
                                    key: "stag-{tag}",
                                    class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] text-beet-text-secondary",
                                    "{tag}"
                                }
                            }
                        }
                    }

                    if let Some(ref err) = preview_error {
                        div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                            "{err}"
                        }
                    }

                    // Live preview track rows
                    if !preview_tracks.is_empty() {
                        div { class: "space-y-1.5 min-w-0",
                            for track in preview_tracks.iter().take(6) {
                                {
                                    let t_play = track.clone();
                                    let art_url = cover_mode.url_for(Some(track.song_id.as_str()), 128);
                                    rsx! {
                                        button {
                                            key: "prev-{track.song_id}",
                                            r#type: "button",
                                            class: "w-full flex items-center gap-2.5 p-2 rounded-[10px] bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-strong hover:bg-beet-surface-high/60 text-left transition-colors cursor-pointer min-w-0",
                                            onclick: move |_| on_play_preview_track.call(t_play.clone()),
                                            div { class: "w-9 h-9 rounded-[6px] overflow-hidden shrink-0",
                                                CoverImage {
                                                    src: art_url,
                                                    alt: t.vibe_mood_cover_alt(&track.title),
                                                    kind: ArtFallbackKind::Track,
                                                    icon_size: 14,
                                                }
                                            }
                                            div { class: "flex-1 min-w-0",
                                                p { class: "text-[12.5px] font-semibold text-beet-text-primary truncate leading-tight",
                                                    "{track.title}"
                                                }
                                                p { class: "text-[11.5px] text-beet-text-secondary truncate leading-tight mt-0.5",
                                                    "{track.artist}"
                                                    if let Some(ref alb) = track.album {
                                                        if !alb.trim().is_empty() {
                                                            " · {alb}"
                                                        }
                                                    }
                                                }
                                            }
                                            if let Some(dur) = track.duration_s {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                    "{format_duration(dur)}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    } else if !preview_loading {
                        div { class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle py-7 px-4 text-center space-y-2.5",
                            p { class: "text-[13px] text-beet-text-secondary",
                                "{t.vibe_mood_no_matches()}"
                            }
                            if has_active_filters {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 h-8 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[12px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                                    onclick: move |_| on_filter_change.call(VibeFilter::default()),
                                    IconRefreshCw { size: 12 }
                                    span { "{t.vibe_mood_reset_filters()}" }
                                }
                            }
                        }
                    }

                    // Primary & Secondary CTAs
                    div { class: "flex flex-wrap items-center gap-2.5 pt-2 border-t border-beet-border-subtle",
                        button {
                            r#type: "button",
                            disabled: matching_count == 0 || playing_now,
                            class: "flex-1 inline-flex items-center justify-center gap-2 h-10 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-bold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed cursor-pointer transition-[filter] min-w-[130px]",
                            onclick: move |_| on_play_now.call(filter_for_play.clone()),
                            if playing_now {
                                IconLoader { size: 14, class: "animate-spin motion-reduce:animate-none".to_string() }
                                span { "{t.vibe_mood_starting()}" }
                            } else {
                                IconPlay { size: 14, filled: true }
                                span { "{t.vibe_mood_play_now()}" }
                            }
                        }
                        button {
                            r#type: "button",
                            disabled: matching_count == 0,
                            class: "inline-flex items-center justify-center gap-1.5 h-10 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[12.5px] font-semibold hover:bg-beet-surface-highest hover:border-beet-border-strong disabled:opacity-45 disabled:cursor-not-allowed cursor-pointer transition-colors shrink-0",
                            onclick: move |_| show_save_modal.set(true),
                            IconSparkles { size: 14, class: "text-beet-accent-text".to_string() }
                            span {
                                if editing_mix.is_some() {
                                    "{t.vibe_mood_update_living_mix()}"
                                } else {
                                    "{t.vibe_mood_save_living_mix()}"
                                }
                            }
                        }
                    }
                }
            }

            if show_save_modal() {
                SaveLivingMixModal {
                    filter: filter_for_modal,
                    matching_count,
                    editing_mix: editing_mix.clone(),
                    saving: saving_mix,
                    error: save_error.clone(),
                    on_close: move |_| show_save_modal.set(false),
                    on_save: move |req| on_save_living_mix.call(req),
                }
            }
        }
    }
}

/// Modal to save a Play a Mood configuration as a personal Living Mix.
/// Keeps basic saving 1-step (Name + Save), while collapsing optional Schedule & Weather cleanly.
#[component]
pub fn SaveLivingMixModal(
    filter: VibeFilter,
    matching_count: u32,
    #[props(default)] editing_mix: Option<ContextualMixDefinition>,
    saving: bool,
    #[props(default)] error: Option<String>,
    on_close: EventHandler<()>,
    on_save: EventHandler<SaveVibeMixRequest>,
) -> Element {
    let t = use_i18n();
    let default_name = editing_mix
        .as_ref()
        .map(|def| {
            format_mix_title_by_key_localized(
                &def.slug,
                Some(&def.i18n_key),
                def.custom_name.as_deref(),
                t,
            )
        })
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| filter.suggested_title());
    let initial_subtitle = editing_mix
        .as_ref()
        .and_then(|d| d.custom_description.clone())
        .unwrap_or_default();
    let initial_accent = editing_mix
        .as_ref()
        .and_then(|d| d.selection_rules.as_ref())
        .and_then(|r| r.accent.clone())
        .unwrap_or_else(|| "leaf".to_string());
    let initial_time_preset = match editing_mix.as_ref().and_then(|d| d.hour_window.as_ref()) {
        None => "anytime".to_string(),
        Some(hw) if hw.start_hour == 6 && hw.end_hour == 11 => "morning".to_string(),
        Some(hw) if hw.start_hour == 11 && hw.end_hour == 17 => "midday".to_string(),
        Some(hw) if hw.start_hour == 17 && hw.end_hour == 21 => "evening".to_string(),
        Some(hw) if hw.start_hour == 21 && hw.end_hour == 3 => "late_night".to_string(),
        Some(_) => "custom".to_string(),
    };
    let initial_start_hour = editing_mix
        .as_ref()
        .and_then(|d| d.hour_window.as_ref())
        .map(|h| h.start_hour)
        .unwrap_or(21);
    let initial_end_hour = editing_mix
        .as_ref()
        .and_then(|d| d.hour_window.as_ref())
        .map(|h| h.end_hour)
        .unwrap_or(2);
    let initial_days = editing_mix
        .as_ref()
        .map(|d| d.days_of_week.clone())
        .unwrap_or_default();
    let initial_weather = editing_mix
        .as_ref()
        .map(|d| d.weather_conditions.clone())
        .unwrap_or_default();
    let initial_target_tracks = editing_mix
        .as_ref()
        .map(|d| d.target_tracks.clamp(5, 100))
        .unwrap_or(25);
    let initial_schedule_open = editing_mix.as_ref().is_some_and(|d| {
        d.hour_window.is_some() || !d.days_of_week.is_empty() || !d.weather_conditions.is_empty()
    });

    let mut title = use_signal(move || default_name);
    let mut subtitle = use_signal(move || initial_subtitle);
    let mut accent = use_signal(move || initial_accent);
    let mut schedule_open = use_signal(move || initial_schedule_open);
    let mut time_preset = use_signal(move || initial_time_preset);
    let mut custom_start_hour = use_signal(move || initial_start_hour);
    let mut custom_end_hour = use_signal(move || initial_end_hour);
    let mut days_of_week = use_signal(move || initial_days);
    let mut weather_conditions = use_signal(move || initial_weather);
    let mut target_tracks = use_signal(move || initial_target_tracks);

    let resolved_hour_window = move || -> Option<HourWindow> {
        match time_preset().as_str() {
            "morning" => Some(HourWindow::new(6, 11)),
            "midday" => Some(HourWindow::new(11, 17)),
            "evening" => Some(HourWindow::new(17, 21)),
            "late_night" => Some(HourWindow::new(21, 3)),
            "custom" => Some(HourWindow::new(custom_start_hour(), custom_end_hour())),
            _ => None,
        }
    };

    let hour_win = resolved_hour_window();
    let days_now = days_of_week();
    let weather_now = weather_conditions();
    let schedule_summary = {
        let mut parts: Vec<String> = Vec::new();
        if let Some(ref hw) = hour_win {
            parts.push(format_hour_window_localized(hw, t));
        }
        if !days_now.is_empty() {
            parts.push(format_days_of_week_localized(&days_now, t));
        }
        for w in &weather_now {
            parts.push(format_weather_label_localized(*w, t).to_string());
        }
        if parts.is_empty() {
            t.vibe_modal_always_ready_discover().to_string()
        } else {
            parts.join(" · ")
        }
    };

    let is_update = editing_mix.is_some();
    let title_trimmed = title().trim().to_string();
    let can_save = !title_trimmed.is_empty() && title_trimmed.len() <= 80 && !saving;
    let sleeve_bg = custom_mix_accent_gradient(Some(&accent()));
    let sleeve_slug = editing_mix
        .as_ref()
        .map(|d| d.slug.as_str())
        .unwrap_or("curated_mix");

    let submit_filter = filter.clone();
    let submit_slug = editing_mix.as_ref().map(|d| d.slug.clone());

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            max_width_class: "max-w-lg".to_string(),
            header: rsx! {
                div {
                    h2 { class: "text-[17px] font-bold text-beet-text-primary",
                        if is_update { "{t.vibe_mood_update_living_mix()}" } else { "{t.vibe_mood_save_living_mix()}" }
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "{t.vibe_modal_save_subtitle()}"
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
                            let hw = resolved_hour_window();
                            let days = days_of_week();
                            let weather = weather_conditions();
                            let has_trigger = hw.is_some() || !days.is_empty() || !weather.is_empty();
                            let sub = subtitle().trim().to_string();
                            on_save.call(SaveVibeMixRequest {
                                title: title().trim().to_string(),
                                subtitle: (!sub.is_empty()).then_some(sub),
                                slug: submit_slug.clone(),
                                filter: submit_filter.clone(),
                                hour_window: hw,
                                days_of_week: days,
                                weather_conditions: weather,
                                always_surfaced: Some(!has_trigger),
                                target_tracks: Some(target_tracks()),
                                accent: Some(accent()),
                            });
                        },
                        if saving {
                            IconLoader { size: 13, class: "animate-spin motion-reduce:animate-none".to_string() }
                            span { "{t.vibe_modal_saving()}" }
                        } else {
                            IconCheck { size: 14 }
                            span { if is_update { "{t.vibe_modal_save_changes()}" } else { "{t.vibe_modal_create_living_mix()}" } }
                        }
                    }
                }
            },

            div { class: "space-y-4",
                // Live Mix Sleeve Preview
                div { class: "flex items-center gap-3.5 p-3 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                    div {
                        class: "w-16 h-16 rounded-[10px] overflow-hidden shrink-0 border border-beet-border-default relative",
                        style: "background: {sleeve_bg};",
                        {render_mix_sleeve_stage(
                            sleeve_slug,
                            "save-mix-preview",
                            MixSleeveLayout::Square,
                            false,
                            false,
                        )}
                    }
                    div { class: "min-w-0 flex-1 space-y-1",
                        p { class: "text-[14.5px] font-bold text-beet-text-primary truncate",
                            if title_trimmed.is_empty() { "{t.vibe_modal_untitled_living_mix()}" } else { "{title_trimmed}" }
                        }
                        p { class: "text-[12px] text-beet-text-secondary",
                            "{t.vibe_modal_songs_currently_match(u64::from(matching_count))}"
                        }
                        p { class: "text-[11px] text-beet-leaf-text truncate",
                            "{schedule_summary}"
                        }
                    }
                }

                if let Some(ref err_msg) = error {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3 py-2 text-[12px] text-beet-crimson-text",
                        "{err_msg}"
                    }
                }

                // Name
                div { class: "space-y-1.5",
                    label {
                        r#for: "save-living-mix-name",
                        class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_mix_name()}"
                    }
                    input {
                        id: "save-living-mix-name",
                        r#type: "text",
                        maxlength: "80",
                        placeholder: "{t.vibe_modal_mix_name_placeholder()}",
                        value: "{title}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                        oninput: move |evt| title.set(evt.value()),
                    }
                }

                // Optional Subtitle
                div { class: "space-y-1.5",
                    label {
                        r#for: "save-living-mix-note",
                        class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_short_note()}"
                    }
                    input {
                        id: "save-living-mix-note",
                        r#type: "text",
                        maxlength: "160",
                        placeholder: "{t.vibe_modal_short_note_placeholder()}",
                        value: "{subtitle}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                        oninput: move |evt| subtitle.set(evt.value()),
                    }
                }

                // Accent Color Picker
                div { class: "space-y-1.5",
                    span { class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_sleeve_accent()}"
                    }
                    div { class: "flex flex-wrap gap-2",
                        for (token, _label, hex) in LIVING_MIX_ACCENTS.iter().copied() {
                            {
                                let selected = accent() == token;
                                let accent_label = living_mix_accent_label(token, t);
                                let cls = if selected {
                                    "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-semibold bg-beet-surface-highest border border-beet-leaf-solid/50 text-beet-text-primary cursor-pointer transition-colors"
                                } else {
                                    "inline-flex items-center gap-1.5 h-8 px-3 rounded-full text-[12px] font-medium bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors"
                                };
                                rsx! {
                                    button {
                                        key: "acc-{token}",
                                        r#type: "button",
                                        aria_pressed: if selected { "true" } else { "false" },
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

                // Collapsible Schedule & Weather (Optional)
                div { class: "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle overflow-hidden",
                    button {
                        r#type: "button",
                        aria_expanded: if schedule_open() { "true" } else { "false" },
                        class: "w-full flex items-center justify-between gap-2 px-3.5 py-2.5 text-left hover:bg-beet-surface-high/40 cursor-pointer transition-colors",
                        onclick: move |_| schedule_open.toggle(),
                        div { class: "min-w-0",
                            span { class: "block text-[12.5px] font-semibold text-beet-text-primary",
                                "{t.vibe_modal_schedule_weather()}"
                            }
                            span { class: "block text-[11px] text-beet-text-tertiary truncate",
                                "{schedule_summary}"
                            }
                        }
                        if schedule_open() {
                            IconChevronUp { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                        } else {
                            IconChevronDown { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                        }
                    }

                    if schedule_open() {
                        div { class: "px-3.5 pb-3.5 pt-2 border-t border-beet-border-subtle space-y-3.5",
                            // Time of day
                            div { class: "space-y-1.5",
                                label {
                                    r#for: "save-mix-time",
                                    class: "block text-[11.5px] font-semibold text-beet-text-secondary",
                                    "{t.vibe_modal_time_of_day()}"
                                }
                                select {
                                    id: "save-mix-time",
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
                                            label { class: "block text-[11px] text-beet-text-tertiary mb-1", "{t.vibe_modal_start_hour()}" }
                                            input {
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_start_hour}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt| {
                                                    if let Ok(v) = evt.value().parse::<u8>() {
                                                        custom_start_hour.set(v.min(23));
                                                    }
                                                },
                                            }
                                        }
                                        div {
                                            label { class: "block text-[11px] text-beet-text-tertiary mb-1", "{t.vibe_modal_end_hour()}" }
                                            input {
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_end_hour}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt| {
                                                    if let Ok(v) = evt.value().parse::<u8>() {
                                                        custom_end_hour.set(v.min(23));
                                                    }
                                                },
                                            }
                                        }
                                    }
                                }
                            }

                            // Days of week
                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary",
                                    "{t.vibe_modal_days_of_week()}"
                                }
                                div { class: "flex flex-wrap gap-1.5",
                                    for day_num in 1u8..=7u8 {
                                        {
                                            let day_lbl = format_day_short_localized(day_num, t);
                                            let selected = days_now.contains(&day_num);
                                            let cls = if selected {
                                                "h-7 px-2.5 rounded-full text-[11.5px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer"
                                            } else {
                                                "h-7 px-2.5 rounded-full text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "day-{day_num}",
                                                    r#type: "button",
                                                    aria_pressed: if selected { "true" } else { "false" },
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

                            // Weather Triggers
                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary",
                                    "{t.vibe_modal_weather_trigger_hint()}"
                                }
                                div { class: "flex flex-wrap gap-1.5",
                                    for cond in [WeatherCondition::Rainy, WeatherCondition::Sunny, WeatherCondition::Snowy, WeatherCondition::Stormy] {
                                        {
                                            let selected = weather_now.contains(&cond);
                                            let cls = if selected {
                                                "inline-flex items-center gap-1 h-7 px-2.5 rounded-full text-[11.5px] font-semibold bg-beet-accent-surface border border-beet-accent/45 text-beet-accent-text cursor-pointer"
                                            } else {
                                                "inline-flex items-center gap-1 h-7 px-2.5 rounded-full text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "w-{cond.badge_label()}",
                                                    r#type: "button",
                                                    aria_pressed: if selected { "true" } else { "false" },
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
                                                    match cond {
                                                        WeatherCondition::Rainy => rsx! { IconCloudRain { size: 12 } },
                                                        WeatherCondition::Sunny => rsx! { IconSun { size: 12 } },
                                                        WeatherCondition::Snowy => rsx! { IconSnowflake { size: 12 } },
                                                        WeatherCondition::Stormy => rsx! { IconCloudLightning { size: 12 } },
                                                    }
                                                    span { "{format_weather_label_localized(cond, t)}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Target Track Count
                            div { class: "space-y-1.5",
                                span { class: "block text-[11.5px] font-semibold text-beet-text-secondary",
                                    "{t.vibe_modal_mix_size()}"
                                }
                                div { class: "flex flex-wrap gap-1.5",
                                    for count in [15u32, 25, 40, 50] {
                                        {
                                            let selected = target_tracks() == count;
                                            let cls = if selected {
                                                "h-7 px-3 rounded-full tabular-nums-mono text-[11.5px] font-semibold bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text cursor-pointer"
                                            } else {
                                                "h-7 px-3 rounded-full tabular-nums-mono text-[11.5px] font-medium bg-beet-surface border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary cursor-pointer"
                                            };
                                            rsx! {
                                                button {
                                                    key: "cnt-{count}",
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
    use shared::vibe::{DecadeFacet, StyleFacet};

    fn sample_caps(tier: AudioAnalysisTier) -> VibeCapabilities {
        VibeCapabilities {
            tier,
            analyzed_tracks: if tier == AudioAnalysisTier::LibraryOnly { 0 } else { 50 },
            full_profile_tracks: if tier == AudioAnalysisTier::FullAudio { 50 } else { 12 },
            total_tracks: 120,
            indexing_active: false,
            status_note: (tier == AudioAnalysisTier::BasicAudio)
                .then(|| "Mood tuning unlocks as your library scan completes (12 / 40 tracks).".into()),
            available_styles: vec![StyleFacet {
                label: "Dream Pop".into(),
                track_count: 18,
            }],
            available_decades: vec![DecadeFacet {
                decade: 1990,
                label: "1990s".into(),
                start_year: 1990,
                end_year: 1999,
                track_count: 24,
            }],
            presets: fallback_curated_presets(),
        }
    }

    #[test]
    fn library_only_hides_energy_slider_and_feel_chips() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                PlayAMoodPanel {
                    capabilities: Some(sample_caps(AudioAnalysisTier::LibraryOnly)),
                    capabilities_loading: false,
                    capabilities_error: None,
                    filter: VibeFilter::default(),
                    preview: None,
                    preview_loading: false,
                    preview_error: None,
                    playing_now: false,
                    saving_mix: false,
                    save_error: None,
                    on_filter_change: |_| {},
                    on_play_now: |_| {},
                    on_play_preview_track: |_| {},
                    on_save_living_mix: |_| {},
                    on_retry_capabilities: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Late Night Calm"));
        assert!(html.contains("Library Mood") && html.contains("Era Mixer"));
        assert!(!html.contains("Minimum Energy"));
        assert!(!html.contains("Minimum Pace BPM"));
        assert!(!html.contains("Any feel"));
    }

    #[test]
    fn bpm_slider_clamping_never_panics_on_extreme_bounds() {
        assert_eq!(clamp_bpm_min(60, 60), BPM_MIN_BOUND);
        assert_eq!(clamp_bpm_min(90, 60), BPM_MIN_BOUND);
        assert_eq!(clamp_bpm_min(70, 62), BPM_MIN_BOUND);
        assert_eq!(clamp_bpm_min(70, 0), BPM_MIN_BOUND);
        assert_eq!(clamp_bpm_max(180, 180), BPM_MAX_BOUND);
        assert_eq!(clamp_bpm_max(120, 180), BPM_MAX_BOUND);
        assert_eq!(clamp_bpm_max(120, 178), BPM_MAX_BOUND);
        assert_eq!(clamp_bpm_max(120, 250), BPM_MAX_BOUND);
        assert_eq!(format_energy_range_label(Some(50), Some(56)), "Warm");
        assert_eq!(format_energy_range_label(Some(20), Some(90)), "Quiet to Electric");
    }

    #[test]
    fn full_audio_renders_presets_sliders_and_zero_jargon() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                PlayAMoodPanel {
                    capabilities: Some(sample_caps(AudioAnalysisTier::FullAudio)),
                    capabilities_loading: false,
                    capabilities_error: None,
                    filter: VibeFilter::default(),
                    preview: Some(VibePreviewResponse {
                        matching_count: 24,
                        eligible_total: 120,
                        tier: AudioAnalysisTier::FullAudio,
                        summary: "24 tracks match".into(),
                        summary_tags: vec!["Dream Pop".into()],
                        generated_title: "Dream Pop Mix".into(),
                        tracks: Vec::new(),
                    }),
                    preview_loading: false,
                    preview_error: None,
                    playing_now: false,
                    saving_mix: false,
                    save_error: None,
                    on_filter_change: |_| {},
                    on_play_now: |_| {},
                    on_play_preview_track: |_| {},
                    on_save_living_mix: |_| {},
                    on_retry_capabilities: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Minimum Energy"));
        assert!(html.contains("Minimum Pace BPM"));
        assert!(html.contains("24 songs match"));
        assert!(html.contains("Save as Living Mix"));
        let lower = html.to_ascii_lowercase();
        for forbidden in ["sonic", "embedding", "centroid", "cosine", "quantile", "pipeline"] {
            assert!(!lower.contains(forbidden), "unexpected jargon: {forbidden}");
        }
    }

    #[test]
    fn save_living_mix_modal_prepopulates_all_fields_when_tuning_existing_mix() {
        let mut dom = VirtualDom::new(|| {
            let def = ContextualMixDefinition {
                slug: "rainy_midnight".into(),
                owner_user_id: Some("u1".into()),
                kind: shared::recommendation::ContextualMixKind::Moment,
                i18n_key: "mix.custom.rainy_midnight".into(),
                custom_name: Some("Rainy Midnight".into()),
                custom_description: Some("Warm vinyl late at night".into()),
                built_in: false,
                enabled: true,
                theme_tags: Vec::new(),
                international_queries: Vec::new(),
                calendar_window: None,
                hour_window: Some(HourWindow::new(21, 3)),
                days_of_week: vec![5, 6],
                weather_conditions: vec![WeatherCondition::Rainy],
                always_surfaced: false,
                countries: Vec::new(),
                owned_ratio: 1.0,
                default_local_ratio: None,
                exclude_from_core_taste: false,
                offline_priority: false,
                target_tracks: 40,
                sync_to_navidrome: false,
                selection_rules: Some(shared::recommendation::MixSelectionRules {
                    accent: Some("gold".into()),
                    vibe: Some(VibeFilter::default()),
                    ..Default::default()
                }),
            };
            rsx! {
                SaveLivingMixModal {
                    filter: VibeFilter::default(),
                    matching_count: 18,
                    editing_mix: Some(def),
                    saving: false,
                    on_close: |_| {},
                    on_save: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Update Living Mix"));
        assert!(html.contains("Rainy Midnight"));
        assert!(html.contains("Warm vinyl late at night"));
        assert!(html.contains("21:00 to 03:00"));
        assert!(html.contains("Rainy"));
        assert!(html.contains("40 songs"));
    }
}
