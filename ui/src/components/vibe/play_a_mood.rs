//! Play a Mood and the "Save as Living Mix" modal, shared by the web and desktop apps.
//!
//! Four named moods, the filters behind them, what those match and one way to play it.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixTrack, HourWindow, WeatherCondition,
};
use shared::vibe::{
    quick_moods, SaveVibeMixRequest, VibeCapabilities, VibeFilter, VibePreset,
};
use soulbeet_i18n::{use_i18n, Translator};

use crate::i18n::format_mix_title_by_key_localized;
use crate::{
    render_mix_sleeve_stage, try_use_player, IconCheck, IconChevronDown, IconChevronUp, IconCloudLightning, IconCloudRain, IconLoader,
    IconRefreshCw, IconSnowflake, IconSun, MixSleeveLayout, Modal,
};

use super::mood_controls::MoodCard;
use super::mood_filters::{blank_class, MoodFilterSkeleton, MoodFilters};
use super::mood_preview::{MoodStage, StartedWith};
use super::mood_result::{spoken_result, MoodBar, MoodPanel, MoodResultProps, MoodSamples};
use super::{
    custom_mix_accent_gradient, format_day_short_localized, format_days_of_week_localized,
    format_hour_window_localized, format_weather_label_localized, living_mix_accent_label,
    CoverArtMode, LIVING_MIX_ACCENTS,
};

/// The desktop app drops "nearest" from the scroll options of Dioxus. It would align the line with
/// the top instead, and move the whole window with it.
const SHOW_EDITED_MIX: &str =
    r#"document.getElementById("mood-edited-mix")?.scrollIntoView({ block: "nearest" })"#;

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

fn preset_sleeve(id: &str) -> &'static str {
    match id {
        "late_night_calm" => "late_night",
        "upbeat_sunny" => "sunny_day",
        "focus_instrumental" => "focus",
        _ => "deep_cuts",
    }
}

/// Two filters ask for the same songs whatever the order things were chosen in.
fn same_filter(one: &VibeFilter, other: &VibeFilter) -> bool {
    let sorted = |filter: &VibeFilter| {
        let mut filter = filter.clone();
        filter.feels.sort_by_key(|feel| feel.label());
        filter.styles = filter.styles.iter().map(|style| style.to_lowercase()).collect();
        filter.styles.sort();
        filter
    };
    sorted(one) == sorted(other)
}

async fn focus(element: Signal<Option<Rc<MountedData>>>) {
    let element = element.peek().clone();
    if let Some(element) = element {
        let _ = element.set_focus(true).await;
    }
}

/// Play a Mood: named moods, the filters behind them, what they match and the way to play or
/// save it.
#[component]
pub fn PlayAMoodPanel(
    capabilities: Option<VibeCapabilities>,
    filter: VibeFilter,
    stage: MoodStage,
    #[props(!optional)] library_songs: Option<u32>,
    starting: Option<(VibeFilter, StartedWith)>,
    samples: Vec<ContextualMixTrack>,
    #[props(default)] editing_mix: Option<ContextualMixDefinition>,
    saving_mix: bool,
    save_error: Option<String>,
    #[props(default)] save_success_tick: u64,
    #[props(default)] cover_mode: CoverArtMode,
    on_filter_change: EventHandler<VibeFilter>,
    on_play: EventHandler<()>,
    on_play_mood: EventHandler<VibeFilter>,
    on_play_sample: EventHandler<ContextualMixTrack>,
    on_save_living_mix: EventHandler<SaveVibeMixRequest>,
    on_retry: EventHandler<()>,
    on_go_online: EventHandler<()>,
    on_clear_editing_mix: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let nothing_set = filter.is_empty();
    let tier = capabilities.as_ref().map(|lists| lists.tier).unwrap_or_default();
    let mut heading = use_signal(|| None::<Rc<MountedData>>);
    let mut show_save_modal = use_signal(|| false);
    let mut last_seen_save_tick = use_signal(|| save_success_tick);

    use_effect(use_reactive(&save_success_tick, move |tick| {
        if tick != *last_seen_save_tick.peek() {
            last_seen_save_tick.set(tick);
            show_save_modal.set(false);
        }
    }));

    let editing_title = editing_mix.as_ref().map(|def| {
        format_mix_title_by_key_localized(
            &def.slug,
            Some(&def.i18n_key),
            def.custom_name.as_deref(),
            t,
        )
    });
    let started_with = starting.as_ref().map(|(_, with)| *with);
    let starting_card =
        starting.and_then(|(mix, with)| (with == StartedWith::MoodCard).then_some(mix));
    let result = MoodResultProps {
        stage,
        library_songs,
        tier,
        starting: started_with,
        editing: editing_mix.is_some(),
        on_play,
        on_retry,
        on_go_online,
        on_reset: EventHandler::new(move |()| on_filter_change.call(VibeFilter::default())),
        on_save: EventHandler::new(move |()| show_save_modal.set(true)),
    };
    let can_save = result.can_save();

    rsx! {
        div { class: "beet-mood min-w-0", "data-testid": "play-a-mood",
            if let Some(title) = editing_title {
                div {
                    id: "mood-edited-mix",
                    class: "my-[8px] scroll-mt-[80px] scroll-mb-[88px] flex items-center justify-between gap-[12px] rounded-[14px] bg-beet-surface-high px-[14px] lg:px-[16px] py-[8px]",
                    // The page can be opened far down, where nothing says which mix is changed.
                    onmounted: |_| {
                        document::eval(SHOW_EDITED_MIX);
                    },
                    div { class: "min-w-0",
                        p { class: "text-[15px] font-semibold leading-[20px] text-beet-text-primary [overflow-wrap:anywhere]", "{t.vibe_mood_editing(&title)}" }
                        p { class: "text-[13px] leading-[18px] text-beet-text-secondary", "{t.vibe_mood_editing_note()}" }
                    }
                    button {
                        r#type: "button",
                        aria_disabled: if can_save { "false" } else { "true" },
                        class: if can_save { "min-h-[44px] shrink-0 max-w-[45%] rounded-[8px] text-right text-[14px] font-semibold leading-[18px] text-beet-text-primary hover:text-beet-accent-text cursor-pointer transition-colors" } else { "min-h-[44px] shrink-0 max-w-[45%] rounded-[8px] text-right text-[14px] font-semibold leading-[18px] text-beet-text-disabled cursor-not-allowed transition-colors" },
                        onclick: move |_| async move {
                            if !can_save {
                                return;
                            }
                            // The dialog gives the focus back to where it was when it opened, and
                            // this button goes away.
                            focus(heading).await;
                            on_clear_editing_mix.call(());
                            show_save_modal.set(true);
                        },
                        "{t.vibe_mood_save_as_new()}"
                    }
                }
            }
            div { class: "flex items-center justify-between gap-[8px] min-h-[44px]",
                h2 {
                    class: "py-[4px] text-[17px] font-semibold leading-[22px] text-beet-text-primary outline-none",
                    tabindex: "-1",
                    onmounted: move |event| heading.set(Some(event.data())),
                    "{t.vibe_mood_quick_moods()}"
                }
                button {
                    r#type: "button",
                    class: if nothing_set { "invisible min-h-[44px] shrink-0 inline-flex items-center gap-[8px] text-[14px] font-semibold" } else { "min-h-[44px] shrink-0 inline-flex items-center gap-[8px] rounded-[8px] text-[14px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors" },
                    onclick: move |_| async move {
                        // The button goes away with the last filter.
                        focus(heading).await;
                        on_filter_change.call(VibeFilter::default());
                    },
                    IconRefreshCw { size: 16 }
                    "{t.vibe_mood_reset()}"
                }
            }
            if let Some(capabilities) = capabilities {
                MoodCards {
                    presets: capabilities.presets.clone(),
                    filter: filter.clone(),
                    starting: starting_card,
                    can_start: stage.moods_can_start(),
                    on_filter_change,
                    on_play_mood,
                }
                div { class: "mt-[16px] grid gap-[16px] lg:grid-cols-[minmax(0,7fr)_minmax(316px,5fr)] items-start",
                    MoodFilters { capabilities, filter: filter.clone(), on_filter_change }
                    MoodResultCard { result: result.clone(), samples, cover_mode, on_play_sample }
                }
            } else {
                MoodSkeleton { waiting: stage == MoodStage::Checking }
                div { class: "mt-[16px] grid gap-[16px] lg:grid-cols-[minmax(0,7fr)_minmax(316px,5fr)] items-start",
                    MoodFilterSkeleton { waiting: stage == MoodStage::Checking }
                    MoodResultCard { result: result.clone(), samples: Vec::new(), cover_mode, on_play_sample }
                }
            }
            MoodBar { ..result }
            p { class: "sr-only", role: "status", "{spoken_result(stage, tier, t)}" }

            if show_save_modal() {
                SaveLivingMixModal {
                    filter: filter.clone(),
                    matching_count: stage.count(),
                    editing_mix,
                    saving: saving_mix,
                    error: save_error,
                    on_close: move |_| show_save_modal.set(false),
                    on_save: move |req| on_save_living_mix.call(req),
                }
            }
        }
    }
}

#[component]
fn MoodCards(
    presets: Vec<VibePreset>,
    filter: VibeFilter,
    /// The filters of the mood that was pressed, whichever is chosen by now.
    starting: Option<VibeFilter>,
    can_start: bool,
    on_filter_change: EventHandler<VibeFilter>,
    on_play_mood: EventHandler<VibeFilter>,
) -> Element {
    let t = use_i18n();
    let player = try_use_player();
    let presets = if presets.is_empty() { quick_moods() } else { presets };
    rsx! {
        div { class: "grid grid-cols-2 lg:grid-cols-4 gap-[12px]",
            for preset in presets {
                {
                    let selected = same_filter(&preset.filter, &filter);
                    let starting = starting.as_ref().is_some_and(|mix| same_filter(&preset.filter, mix));
                    let (title, hint) = localize_preset_copy(&preset, t);
                    let (to_select, to_play) = (preset.filter.clone(), preset.filter.clone());
                    let now = player
                        .map(|player| player.mood_in_player(|mood| same_filter(&preset.filter, mood)))
                        .unwrap_or_default();
                    rsx! {
                        MoodCard {
                            key: "{preset.id}",
                            sleeve: preset_sleeve(&preset.id),
                            title,
                            hint,
                            selected,
                            starting,
                            can_start,
                            now,
                            on_select: move |()| on_filter_change.call(to_select.clone()),
                            on_play: move |()| on_play_mood.call(to_play.clone()),
                        }
                    }
                }
            }
        }
    }
}

/// The panel with its examples on a wide window, the examples alone on a narrow one.
#[component]
fn MoodResultCard(
    result: MoodResultProps,
    samples: Vec<ContextualMixTrack>,
    cover_mode: CoverArtMode,
    on_play_sample: EventHandler<ContextualMixTrack>,
) -> Element {
    let stage = result.stage;
    let bare =
        matches!(stage, MoodStage::NoMatch | MoodStage::FirstFailed(_) | MoodStage::EmptyLibrary);
    rsx! {
        div { class: if bare { "min-w-0 rounded-[14px] border border-transparent lg:border-beet-border-subtle lg:bg-beet-surface px-[14px] pt-[14px] pb-[6px] lg:px-[16px] lg:pt-[16px] lg:pb-[8px] lg:sticky lg:top-[16px]" } else { "min-w-0 rounded-[14px] border border-beet-border-subtle bg-beet-surface px-[14px] pt-[14px] pb-[6px] lg:px-[16px] lg:pt-[16px] lg:pb-[8px] lg:sticky lg:top-[16px]" },
            MoodPanel { ..result }
            MoodSamples { stage, samples, cover_mode, on_play: on_play_sample }
        }
    }
}

/// The mood cards before their names are known.
#[component]
fn MoodSkeleton(waiting: bool) -> Element {
    rsx! {
        div { class: "grid grid-cols-2 lg:grid-cols-4 gap-[12px] {blank_class(waiting)}", "aria-hidden": "true",
            for card in 0..4 {
                div { key: "{card}", class: "h-[104px] rounded-[14px] border border-beet-border-subtle bg-beet-surface" }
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
    let can_save = !title_trimmed.is_empty() && title_trimmed.chars().count() <= 80 && !saving;
    let sleeve_bg = custom_mix_accent_gradient(Some(&accent()));
    let sleeve_slug = editing_mix
        .as_ref()
        .filter(|d| d.built_in)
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
                    crate::KeptInput {
                        id: "save-living-mix-name",
                        r#type: "text",
                        maxlength: "80",
                        placeholder: "{t.vibe_modal_mix_name_placeholder()}",
                        value: "{title}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                        oninput: move |evt: FormEvent| title.set(evt.value()),
                    }
                }

                // Optional Subtitle
                div { class: "space-y-1.5",
                    label {
                        r#for: "save-living-mix-note",
                        class: "block text-[12px] font-semibold text-beet-text-primary",
                        "{t.vibe_modal_short_note()}"
                    }
                    crate::KeptInput {
                        id: "save-living-mix-note",
                        r#type: "text",
                        maxlength: "160",
                        placeholder: "{t.vibe_modal_short_note_placeholder()}",
                        value: "{subtitle}",
                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                        oninput: move |evt: FormEvent| subtitle.set(evt.value()),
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
                                            crate::KeptInput {
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_start_hour}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt: FormEvent| {
                                                    if let Ok(v) = evt.value().parse::<u8>() {
                                                        custom_start_hour.set(v.min(23));
                                                    }
                                                },
                                            }
                                        }
                                        div {
                                            label { class: "block text-[11px] text-beet-text-tertiary mb-1", "{t.vibe_modal_end_hour()}" }
                                            crate::KeptInput {
                                                r#type: "number",
                                                min: "0",
                                                max: "23",
                                                value: "{custom_end_hour}",
                                                class: "w-full h-8 px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default tabular-nums-mono text-[12px] text-beet-text-primary",
                                                oninput: move |evt: FormEvent| {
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
    use super::super::NoAnswer;
    use shared::vibe::{AudioAnalysisTier, DecadeFacet, StyleFacet, VibeFeel};

    fn capabilities(tier: AudioAnalysisTier) -> VibeCapabilities {
        VibeCapabilities {
            tier,
            analyzed_tracks: 50,
            full_profile_tracks: 50,
            total_tracks: 120,
            indexing_active: false,
            status_note: Some("Mood tuning unlocks as your library scan completes (12 / 40).".into()),
            available_styles: vec![StyleFacet { label: "Dream Pop".into(), track_count: 18 }],
            available_decades: vec![DecadeFacet {
                decade: 1990,
                label: "1990s".into(),
                start_year: 1990,
                end_year: 1999,
                track_count: 24,
            }],
            presets: quick_moods(),
        }
    }

    fn mix(slug: &str, name: &str) -> ContextualMixDefinition {
        serde_json::from_value(serde_json::json!({
            "slug": slug, "owner_user_id": "u1", "kind": "moment", "i18n_key": "", "custom_name": name,
        }))
        .unwrap()
    }

    #[component]
    fn Panel(
        tier: Option<AudioAnalysisTier>,
        filter: VibeFilter,
        stage: MoodStage,
        library_songs: Option<u32>,
        #[props(default)] starting: Option<(VibeFilter, StartedWith)>,
        #[props(default)] editing_mix: Option<ContextualMixDefinition>,
    ) -> Element {
        rsx! {
            PlayAMoodPanel {
                capabilities: tier.map(capabilities),
                filter,
                stage,
                library_songs,
                starting,
                samples: Vec::new(),
                editing_mix,
                saving_mix: false,
                save_error: None,
                on_filter_change: |_| {},
                on_play: |_| {},
                on_play_mood: |_| {},
                on_play_sample: |_| {},
                on_save_living_mix: |_| {},
                on_retry: |_| {},
                on_go_online: |_| {},
                on_clear_editing_mix: |_| {},
            }
        }
    }

    fn html(tier: Option<AudioAnalysisTier>, filter: VibeFilter, stage: MoodStage) -> String {
        page(PanelProps { tier, filter, stage, library_songs: None, starting: None, editing_mix: None })
    }

    fn page(props: PanelProps) -> String {
        let mut dom = VirtualDom::new_with_props(Panel, props);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn buttons(html: &str, name: &str) -> Vec<String> {
        let buttons = html.split("<button").filter_map(|part| part.split("</button>").next());
        buttons.filter(|part| part.contains(name)).map(str::to_string).collect()
    }

    const FOUND: MoodStage = MoodStage::Match { count: 24, total: 120 };

    #[test]
    fn quick_moods_use_the_same_idle_play_disc_as_search_results() {
        let panel = html(Some(AudioAnalysisTier::FullAudio), VibeFilter::default(), FOUND);
        let mut disc = VirtualDom::new(|| rsx! { crate::PlayDisc {} });
        disc.rebuild_in_place();
        let item = dioxus_ssr::render(&disc);
        let play = buttons(&panel, "group/play");
        assert_eq!(play.len(), 4);
        for button in play {
            assert!(button.contains(&item), "{button}");
            assert!(button.contains("size-[48px]"), "{button}");
        }
    }

    #[test]
    fn a_library_without_a_scan_offers_only_what_works_there() {
        let html = html(Some(AudioAnalysisTier::LibraryOnly), VibeFilter::default(), FOUND);
        assert!(html.contains("Late Night Calm"));
        assert!(html.contains("Style, Era and Rotation for now"));
        for missing in ["Minimum Energy", "Minimum Pace", "Any feel"] {
            assert!(!html.contains(missing), "{missing}");
        }
    }

    #[test]
    fn a_started_scan_offers_everything_but_feel() {
        let html = html(Some(AudioAnalysisTier::BasicAudio), VibeFilter::default(), FOUND);
        assert!(html.contains("Feel is not ready yet"));
        assert!(html.contains("Minimum Energy"));
        assert!(!html.contains("Any feel"));
        assert!(!html.contains("12 / 40"), "the note of the server is not shown");
    }

    #[test]
    fn a_full_scan_offers_everything_in_plain_words() {
        let html = html(Some(AudioAnalysisTier::FullAudio), VibeFilter::default(), FOUND);
        for part in ["Minimum Energy", "Minimum Pace BPM", "Any feel", "24 songs match", "Save as Living Mix", "Play mix"] {
            assert!(html.contains(part), "{part}");
        }
        let lower = html.to_ascii_lowercase();
        for forbidden in ["sonic", "embedding", "centroid", "cosine", "quantile", "pipeline"] {
            assert!(!lower.contains(forbidden), "unexpected jargon: {forbidden}");
        }
    }

    #[test]
    fn a_mood_is_selected_only_while_the_filters_are_its_own() {
        let calm = quick_moods().remove(0).filter;
        let mut reordered = calm.clone();
        reordered.feels.reverse();
        let mut warmer = calm.clone();
        warmer.feels.push(VibeFeel::Warm);
        let selected = |filter| {
            let html = html(Some(AudioAnalysisTier::FullAudio), filter, FOUND);
            let card = html.split("data-testid=\"mood-card\"").nth(1).unwrap().to_string();
            let selected = card.contains("aria-pressed=\"true\"");
            assert_eq!(card.contains("border-beet-accent-text"), selected);
            assert!(!card.contains("M20 6 9 17l-5-5"), "the border alone indicates selection");
            selected
        };
        assert!(selected(calm));
        assert!(selected(reordered));
        assert!(!selected(warmer));
    }

    #[test]
    fn the_moods_and_save_are_held_back_while_nothing_can_be_played() {
        let page = |stage| html(Some(AudioAnalysisTier::FullAudio), VibeFilter::default(), stage);
        for why in [NoAnswer::OfflineOnly, NoAnswer::NoServer] {
            let cards = buttons(&page(MoodStage::Stale { last: 142, why }), "Play Late Night Calm");
            assert_eq!(cards.len(), 1);
            assert!(cards[0].contains("aria-disabled=true"), "{cards:?}");
        }
        for (stage, saves) in [
            (FOUND, true),
            (MoodStage::NoMatch, false),
            (MoodStage::Stale { last: 142, why: NoAnswer::Failed }, false),
            (MoodStage::Stale { last: 142, why: NoAnswer::OfflineOnly }, false),
        ] {
            let html = page(stage);
            let save = buttons(&html, ">Save as Living Mix<").pop().expect("the panel has it");
            assert!(!save.contains("invisible"), "{stage:?}");
            assert_eq!(save.contains("aria-disabled=\"true\""), !saves, "{stage:?}: {save}");
        }
    }

    #[test]
    fn a_new_mix_is_saved_only_when_an_edited_one_could_be() {
        let calm = quick_moods().remove(0).filter;
        for (stage, starting, saves) in [
            (FOUND, None, true),
            (FOUND, Some(StartedWith::PlayMix), false),
            (FOUND, Some(StartedWith::MoodCard), false),
            (MoodStage::Updating { last: 142 }, None, false),
            (MoodStage::Stale { last: 142, why: NoAnswer::Failed }, None, false),
            (MoodStage::NoMatch, None, false),
        ] {
            let html = page(PanelProps {
                tier: Some(AudioAnalysisTier::FullAudio),
                filter: calm.clone(),
                stage,
                library_songs: Some(120),
                starting: starting.map(|with| (calm.clone(), with)),
                editing_mix: Some(mix("rainy", "Rainy Midnight")),
            });
            let save = buttons(&html, ">Save as new").pop().expect("it is in the line of the mix");
            assert_eq!(save.contains("aria-disabled=\"false\""), saves, "{stage:?} {starting:?}: {save}");
        }
    }

    #[test]
    fn the_mood_that_was_pressed_turns_whichever_is_chosen_meanwhile() {
        let [calm, sunny] = [0, 1].map(|mood| quick_moods().remove(mood).filter);
        let turning = |filter: &VibeFilter, with| {
            let html = page(PanelProps {
                tier: Some(AudioAnalysisTier::FullAudio),
                filter: filter.clone(),
                stage: FOUND,
                library_songs: Some(120),
                starting: Some((calm.clone(), with)),
                editing_mix: None,
            });
            ["Play Late Night Calm", "Play Upbeat"]
                .map(|name| buttons(&html, name).pop().unwrap().contains("animate-spin"))
        };
        assert_eq!(turning(&calm, StartedWith::MoodCard), [true, false]);
        assert_eq!(turning(&sunny, StartedWith::MoodCard), [true, false]);
        assert_eq!(turning(&calm, StartedWith::PlayMix), [false, false]);
    }

    #[test]
    fn the_buttons_of_the_bar_keep_their_shape_whatever_matches() {
        let words_from = |library_songs, stage| {
            let html = page(PanelProps {
                tier: Some(AudioAnalysisTier::FullAudio),
                filter: VibeFilter::default(),
                stage,
                library_songs,
                starting: None,
                editing_mix: None,
            });
            html.split("mood-bar (max-width:").nth(1).unwrap().split("px").next().unwrap().to_string()
        };
        let found = |count| MoodStage::Match { count, total: 2_384 };
        let play_mix = words_from(Some(2_384), found(142));
        for count in [7, 142, 2_384] {
            assert_eq!(words_from(Some(2_384), found(count)), play_mix, "{count}");
            assert_eq!(words_from(Some(2_384), MoodStage::Updating { last: count }), play_mix, "{count}");
        }
        assert_eq!(words_from(None, found(142)), play_mix);
        assert_ne!(words_from(Some(384), found(142)), play_mix);

        let stale = |last| words_from(Some(2_384), MoodStage::Stale { last, why: NoAnswer::Failed });
        assert!(stale(7) == stale(142) && stale(142) == stale(2_384));
    }

    #[test]
    fn there_is_no_number_before_the_first_answer() {
        let html = html(None, VibeFilter::default(), MoodStage::Checking);
        assert!(html.contains("Checking your library…"));
        assert!(!html.contains("songs match"));
        assert!(!html.contains("data-testid=\"mood-card\""));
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
