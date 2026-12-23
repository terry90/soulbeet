//! The filter card of Play a Mood: Energy and Pace, then Feel, Style, Era and Rotation as rows
//! that open in place.

use dioxus::prelude::*;
use shared::vibe::{
    AudioAnalysisTier, DecadeFacet, StyleFacet, VibeCapabilities, VibeFeel, VibeFilter,
    VibeRotation,
};
use soulbeet_i18n::{use_i18n, Translator};

use super::mood_controls::{
    choice_width, counted_choice_width, whole_choice_width, MoodChoice, MoodChoices, MoodRange,
    MoodRow, RangeArt, RangeEnd,
};
use super::{energy_word_localized, format_vibe_feel_localized, format_vibe_rotation_localized};
use crate::IconInfo;

const ENERGY_MIN_BOUND: u8 = 0;
const ENERGY_MAX_BOUND: u8 = 100;
const BPM_MIN_BOUND: u16 = 60;
const BPM_MAX_BOUND: u16 = 180;

/// The most feels and styles one mix can ask for.
const MOST_FEELS: usize = 6;
const MOST_STYLES: usize = 12;
const STYLES_SHOWN: usize = 18;

fn clamp_bpm_min(raw: u16, current_max: u16) -> u16 {
    let upper = current_max.saturating_sub(6).max(BPM_MIN_BOUND);
    raw.clamp(BPM_MIN_BOUND, upper)
}

fn clamp_bpm_max(raw: u16, current_min: u16) -> u16 {
    let lower = current_min.saturating_add(6).min(BPM_MAX_BOUND);
    raw.clamp(lower, BPM_MAX_BOUND)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Row {
    Feel,
    Style,
    Era,
    Rotation,
}

/// Which rows are open, kept while the app runs.
#[derive(Debug, Clone, PartialEq)]
struct OpenRows {
    narrow: Option<Row>,
    wide: Vec<Row>,
}

static OPEN_ROWS: GlobalSignal<OpenRows> = Signal::global(|| OpenRows {
    narrow: None,
    wide: vec![Row::Feel],
});

impl OpenRows {
    fn toggle_narrow(&mut self, row: Row) {
        self.narrow = (self.narrow != Some(row)).then_some(row);
    }

    fn toggle_wide(&mut self, row: Row) {
        if let Some(index) = self.wide.iter().position(|open| *open == row) {
            self.wide.remove(index);
        } else {
            self.wide.push(row);
        }
    }
}

/// Keeps the pressed row under the finger when an open row above it closes: the page is moved
/// back before it is painted.
fn hold_rows_in_place(id: &str) {
    document::eval(&format!(
        r#"(() => {{
            const card = document.getElementById("{id}");
            if (!card || card.dataset.held) return;
            card.dataset.held = "true";
            let row = null, top = 0;
            card.addEventListener("click", (event) => {{
                row = event.target.closest("[data-mood-row]");
                top = row ? row.getBoundingClientRect().top : 0;
            }}, true);
            new MutationObserver(() => {{
                if (!row) return;
                const moved = row.getBoundingClientRect().top - top;
                row = null;
                const page = card.closest("main") ?? document.scrollingElement;
                if (moved) page.scrollTop += moved;
            }}).observe(card, {{ attributes: true, attributeFilter: ["class"], subtree: true }});
        }})()"#
    ));
}

fn decade_label(range: (u16, u16), decades: &[DecadeFacet]) -> String {
    decades
        .iter()
        .find(|decade| (decade.start_year, decade.end_year) == range)
        .map_or_else(|| format!("{}-{}", range.0, range.1), |decade| decade.label.clone())
}

const FILTER_CARD: &str = "beet-mood-filters min-w-0 rounded-[14px] border border-beet-border-subtle bg-beet-surface px-[14px] lg:px-[16px]";

#[component]
pub(super) fn MoodFilters(
    capabilities: VibeCapabilities,
    filter: VibeFilter,
    on_filter_change: EventHandler<VibeFilter>,
) -> Element {
    let t = use_i18n();
    // What the scan offers and says is settled when the screen opens.
    let tier = capabilities.tier;
    let notice = match tier {
        AudioAnalysisTier::FullAudio => None,
        AudioAnalysisTier::BasicAudio => {
            Some((t.vibe_mood_basic_audio_fallback(), t.vibe_mood_basic_audio_detail()))
        }
        AudioAnalysisTier::LibraryOnly => {
            Some((t.vibe_mood_library_only_title(), t.vibe_mood_library_only_fallback()))
        }
    };
    let change = use_callback(move |next: VibeFilter| on_filter_change.call(next));
    let card = "mood-filters";
    let row = |row: Row| {
        let open = OPEN_ROWS.read();
        (open.narrow == Some(row), open.wide.contains(&row))
    };

    // A Living Mix can carry a feel that is not offered here. It must stay possible to take it off.
    let carried = filter.feels.iter().filter(|feel| !VibeFeel::PRIMARY.contains(feel));
    let feels: Vec<VibeFeel> = VibeFeel::PRIMARY.iter().chain(carried).copied().collect();
    let feel_words = |feels: &[VibeFeel]| -> Vec<&'static str> {
        feels.iter().map(|feel| format_vibe_feel_localized(*feel, t)).collect()
    };
    let mut styles: Vec<StyleFacet> =
        capabilities.available_styles.iter().take(STYLES_SHOWN).cloned().collect();
    for chosen in &filter.styles {
        if !styles.iter().any(|style| style.label.eq_ignore_ascii_case(chosen)) {
            let known = capabilities
                .available_styles
                .iter()
                .find(|style| style.label.eq_ignore_ascii_case(chosen));
            styles.push(known.cloned().unwrap_or(StyleFacet {
                label: chosen.clone(),
                track_count: 0,
            }));
        }
    }
    let mut eras: Vec<(Option<(u16, u16)>, String)> = vec![(None, t.vibe_mood_any_era().to_string())];
    eras.extend(
        capabilities
            .available_decades
            .iter()
            .map(|decade| (Some((decade.start_year, decade.end_year)), decade.label.clone())),
    );
    if let Some(range) = filter.year_range {
        if !eras.iter().any(|(era, _)| *era == Some(range)) {
            eras.push((Some(range), decade_label(range, &[])));
        }
    }
    let rotations = [
        (VibeRotation::AllLibrary, t.vibe_mood_rotation_everything_hint()),
        (VibeRotation::FavoritesOnly, t.vibe_mood_rotation_favorites_hint()),
        (VibeRotation::Unheard, t.vibe_mood_rotation_unheard_hint()),
        (VibeRotation::Rediscover, t.vibe_mood_rotation_rediscover_hint()),
    ];
    let (feel_open, style_open) = (row(Row::Feel), row(Row::Style));
    let (era_open, rotation_open) = (row(Row::Era), row(Row::Rotation));
    let change_with = |edit: fn(&mut VibeFilter, u16)| {
        let filter = filter.clone();
        move |value: u16| {
            let mut next = filter.clone();
            edit(&mut next, value);
            change.call(next);
        }
    };
    let energy = (
        filter.energy_min.unwrap_or(ENERGY_MIN_BOUND),
        filter.energy_max.unwrap_or(ENERGY_MAX_BOUND),
    );
    let pace = (
        filter.bpm_min.unwrap_or(BPM_MIN_BOUND).clamp(BPM_MIN_BOUND, BPM_MAX_BOUND),
        filter.bpm_max.unwrap_or(BPM_MAX_BOUND).clamp(BPM_MIN_BOUND, BPM_MAX_BOUND),
    );

    rsx! {
        div { class: "min-w-0",
            if let Some((title, detail)) = notice {
                div { class: "mb-[16px] flex items-start gap-[12px] rounded-[14px] border border-beet-border-subtle bg-beet-surface px-[14px] lg:px-[16px] py-[12px]",
                    IconInfo { size: 18, class: "mt-px text-beet-text-tertiary".to_string() }
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-semibold leading-[20px] text-beet-text-primary", "{title}" }
                        p { class: "text-[13px] leading-[18px] text-beet-text-secondary", "{detail}" }
                    }
                }
            }
            div { id: "{card}", class: "{FILTER_CARD}", onmounted: move |_| hold_rows_in_place(card),
                if tier != AudioAnalysisTier::LibraryOnly {
                    div { class: "beet-mood-ranges",
                        MoodRange {
                            title: t.vibe_mood_energy(),
                            value: format_energy_range_label_localized(filter.energy_min, filter.energy_max, t),
                            is_set: filter.energy_min.is_some() || filter.energy_max.is_some(),
                            art: RangeArt::Energy,
                            bounds: (u16::from(ENERGY_MIN_BOUND), u16::from(ENERGY_MAX_BOUND)),
                            low: RangeEnd {
                                value: u16::from(energy.0),
                                label: t.vibe_mood_min_energy_aria(),
                                spoken: energy_word_localized(energy.0, t).to_string(),
                            },
                            high: RangeEnd {
                                value: u16::from(energy.1),
                                label: t.vibe_mood_max_energy_aria(),
                                spoken: energy_word_localized(energy.1, t).to_string(),
                            },
                            words: (t.vibe_energy_quiet(), t.vibe_energy_electric()),
                            on_low: change_with(set_energy_min),
                            on_high: change_with(set_energy_max),
                        }
                        MoodRange {
                            title: t.vibe_mood_pace(),
                            value: format_bpm_range_label_localized(filter.bpm_min, filter.bpm_max, t),
                            is_set: filter.bpm_min.is_some() || filter.bpm_max.is_some(),
                            art: RangeArt::Pace,
                            bounds: (BPM_MIN_BOUND, BPM_MAX_BOUND),
                            low: RangeEnd {
                                value: pace.0,
                                label: t.vibe_mood_min_pace_aria(),
                                spoken: format!("{} BPM", pace.0),
                            },
                            high: RangeEnd {
                                value: pace.1,
                                label: t.vibe_mood_max_pace_aria(),
                                spoken: format!("{} BPM", pace.1),
                            },
                            words: (t.vibe_pace_slow(), t.vibe_pace_fast()),
                            on_low: change_with(set_pace_min),
                            on_high: change_with(set_pace_max),
                        }
                    }
                }
                if tier == AudioAnalysisTier::FullAudio {
                    MoodRow {
                        name: "feel",
                        title: t.vibe_mood_feel(),
                        value: if filter.feels.is_empty() { t.vibe_mood_any_feel().to_string() } else { feel_words(&filter.feels).join(", ") },
                        is_set: !filter.feels.is_empty(),
                        chosen_of: (!filter.feels.is_empty()).then(|| t.vibe_mood_chosen_of(filter.feels.len(), MOST_FEELS)),
                        open_narrow: feel_open.0,
                        open_wide: feel_open.1,
                        on_toggle_narrow: move |()| OPEN_ROWS.write().toggle_narrow(Row::Feel),
                        on_toggle_wide: move |()| OPEN_ROWS.write().toggle_wide(Row::Feel),
                        MoodChoices { width: choice_width(feel_words(&feels)),
                            for feel in feels.iter().copied() {
                                {
                                    let chosen = filter.feels.contains(&feel);
                                    let filter = filter.clone();
                                    rsx! {
                                        MoodChoice {
                                            key: "{feel.label()}",
                                            label: format_vibe_feel_localized(feel, t),
                                            chosen,
                                            disabled: !chosen && filter.feels.len() >= MOST_FEELS,
                                            on_choose: move |()| change.call(with_feel_toggled(&filter, feel)),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                if !styles.is_empty() {
                    MoodRow {
                        name: "style",
                        title: t.vibe_mood_style(),
                        value: if filter.styles.is_empty() { t.vibe_mood_all_library_styles().to_string() } else { filter.styles.join(", ") },
                        is_set: !filter.styles.is_empty(),
                        chosen_of: (!filter.styles.is_empty()).then(|| t.vibe_mood_chosen_of(filter.styles.len(), MOST_STYLES)),
                        open_narrow: style_open.0,
                        open_wide: style_open.1,
                        on_toggle_narrow: move |()| OPEN_ROWS.write().toggle_narrow(Row::Style),
                        on_toggle_wide: move |()| OPEN_ROWS.write().toggle_wide(Row::Style),
                        MoodChoices { width: counted_choice_width(styles.iter().map(|style| (style.label.as_str(), style.track_count))),
                            for style in styles.iter().cloned() {
                                {
                                    let chosen = filter.styles.iter().any(|name| name.eq_ignore_ascii_case(&style.label));
                                    let filter = filter.clone();
                                    let label = style.label.clone();
                                    rsx! {
                                        MoodChoice {
                                            key: "{style.label}",
                                            label: style.label.clone(),
                                            count: (style.track_count > 0).then_some(style.track_count),
                                            chosen,
                                            disabled: !chosen && filter.styles.len() >= MOST_STYLES,
                                            on_choose: move |()| change.call(with_style_toggled(&filter, &label)),
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                MoodRow {
                    name: "era",
                    title: t.vibe_mood_era(),
                    value: filter.year_range.map_or_else(|| t.vibe_mood_any_era().to_string(), |range| decade_label(range, &capabilities.available_decades)),
                    is_set: filter.year_range.is_some(),
                    open_narrow: era_open.0,
                    open_wide: era_open.1,
                    on_toggle_narrow: move |()| OPEN_ROWS.write().toggle_narrow(Row::Era),
                    on_toggle_wide: move |()| OPEN_ROWS.write().toggle_wide(Row::Era),
                    MoodChoices { width: whole_choice_width(eras.iter().map(|(_, label)| label.as_str())), most: 3,
                        for (era, label) in eras.iter().cloned() {
                            {
                                let filter = filter.clone();
                                rsx! {
                                    MoodChoice {
                                        key: "{label}",
                                        label,
                                        chosen: filter.year_range == era,
                                        on_choose: move |()| {
                                            let mut next = filter.clone();
                                            next.year_range = era;
                                            change.call(next);
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
                MoodRow {
                    name: "rotation",
                    title: t.vibe_mood_rotation(),
                    value: format_vibe_rotation_localized(filter.rotation, t),
                    is_set: filter.rotation != VibeRotation::AllLibrary,
                    open_narrow: rotation_open.0,
                    open_wide: rotation_open.1,
                    on_toggle_narrow: move |()| OPEN_ROWS.write().toggle_narrow(Row::Rotation),
                    on_toggle_wide: move |()| OPEN_ROWS.write().toggle_wide(Row::Rotation),
                    MoodChoices {
                        width: choice_width(rotations.iter().map(|(rotation, _)| format_vibe_rotation_localized(*rotation, t))),
                        most: 2,
                        same_height: true,
                        for (rotation, hint) in rotations {
                            {
                                let filter = filter.clone();
                                rsx! {
                                    MoodChoice {
                                        key: "{rotation.label()}",
                                        label: format_vibe_rotation_localized(rotation, t),
                                        note: hint,
                                        chosen: filter.rotation == rotation,
                                        on_choose: move |()| {
                                            let mut next = filter.clone();
                                            next.rotation = rotation;
                                            change.call(next);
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

fn set_energy_min(filter: &mut VibeFilter, raw: u16) {
    let most = filter.energy_max.unwrap_or(ENERGY_MAX_BOUND).saturating_sub(4);
    let value = u8::try_from(raw).unwrap_or(ENERGY_MAX_BOUND).min(most);
    filter.energy_min = (value > ENERGY_MIN_BOUND).then_some(value);
}

fn set_energy_max(filter: &mut VibeFilter, raw: u16) {
    let least = filter.energy_min.unwrap_or(ENERGY_MIN_BOUND).saturating_add(4);
    let value = u8::try_from(raw).unwrap_or(ENERGY_MAX_BOUND).max(least);
    filter.energy_max = (value < ENERGY_MAX_BOUND).then_some(value);
}

fn set_pace_min(filter: &mut VibeFilter, raw: u16) {
    let value = clamp_bpm_min(raw, filter.bpm_max.unwrap_or(BPM_MAX_BOUND));
    filter.bpm_min = (value > BPM_MIN_BOUND).then_some(value);
}

fn set_pace_max(filter: &mut VibeFilter, raw: u16) {
    let value = clamp_bpm_max(raw, filter.bpm_min.unwrap_or(BPM_MIN_BOUND));
    filter.bpm_max = (value < BPM_MAX_BOUND).then_some(value);
}

fn with_feel_toggled(filter: &VibeFilter, feel: VibeFeel) -> VibeFilter {
    let mut next = filter.clone();
    if let Some(index) = next.feels.iter().position(|chosen| *chosen == feel) {
        next.feels.remove(index);
    } else if next.feels.len() < MOST_FEELS {
        next.feels.push(feel);
    }
    next
}

fn with_style_toggled(filter: &VibeFilter, label: &str) -> VibeFilter {
    let mut next = filter.clone();
    if let Some(index) = next.styles.iter().position(|chosen| chosen.eq_ignore_ascii_case(label)) {
        next.styles.remove(index);
    } else if next.styles.len() < MOST_STYLES {
        next.styles.push(label.to_string());
    }
    next
}

/// Places that wait for their content move, places that will stay empty for now do not.
pub(super) fn blank_class(waiting: bool) -> &'static str {
    if waiting {
        "animate-pulse motion-reduce:animate-none"
    } else {
        "opacity-45"
    }
}

/// The filter card in its later size: both ranges, the four rows and what stands open.
#[component]
pub(super) fn MoodFilterSkeleton(waiting: bool) -> Element {
    let t = use_i18n();
    let wide = OPEN_ROWS.read().wide.clone();
    rsx! {
        div { class: "{FILTER_CARD} {blank_class(waiting)}", "aria-hidden": "true",
            div { class: "beet-mood-ranges",
                for range in 0..2 {
                    div { key: "{range}",
                        div { class: "h-[20px]", span { class: "beet-mood-blank align-top w-[72px] h-[20px]" } }
                        div { class: "beet-mood-range bg-beet-surface-high rounded-[6px]" }
                        div { class: "h-[16px]" }
                    }
                }
            }
            for row in [Row::Feel, Row::Style, Row::Era, Row::Rotation] {
                div { key: "{row:?}", class: "border-t border-beet-border-subtle",
                    div { class: "h-[56px] flex items-center justify-between",
                        span { class: "beet-mood-blank w-[64px] h-[14px]" }
                        span { class: "beet-mood-blank w-[88px] h-[14px]" }
                    }
                    if row == Row::Feel && wide.contains(&row) {
                        div { class: "hidden lg:block",
                            MoodChoices { width: choice_width(VibeFeel::PRIMARY.iter().map(|feel| format_vibe_feel_localized(*feel, t))),
                                for feel in 0..VibeFeel::PRIMARY.len() {
                                    span { key: "{feel}", class: "h-[44px] rounded-[10px] bg-beet-surface-high" }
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

    fn format_energy_range_label(min: Option<u8>, max: Option<u8>) -> String {
        format_energy_range_label_localized(min, max, crate::i18n::active_translator())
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
    fn the_ends_of_a_range_keep_their_distance() {
        let mut filter = VibeFilter { energy_max: Some(42), bpm_min: Some(100), ..Default::default() };
        set_energy_min(&mut filter, 90);
        assert_eq!(filter.energy_min, Some(38));
        set_energy_max(&mut filter, 0);
        assert_eq!(filter.energy_max, Some(42));
        set_pace_max(&mut filter, 60);
        assert_eq!(filter.bpm_max, Some(106));
        set_energy_max(&mut filter, 100);
        set_energy_min(&mut filter, 0);
        assert_eq!((filter.energy_min, filter.energy_max), (None, None));
    }

    #[test]
    fn no_more_than_six_feels_and_twelve_styles_are_taken() {
        let feels = VibeFeel::PRIMARY.iter().fold(VibeFilter::default(), |filter, feel| with_feel_toggled(&filter, *feel));
        assert_eq!(feels.feels.len(), MOST_FEELS);
        assert_eq!(with_feel_toggled(&feels, feels.feels[0]).feels.len(), MOST_FEELS - 1);
        let styles = (0..20).fold(VibeFilter::default(), |filter, index| with_style_toggled(&filter, &format!("Style {index}")));
        assert_eq!(styles.styles.len(), MOST_STYLES);
        assert!(with_style_toggled(&styles, "STYLE 3").styles.iter().all(|style| style != "Style 3"));
    }

    #[test]
    fn a_narrow_window_keeps_one_row_open_and_a_wide_one_any() {
        let mut rows = OpenRows { narrow: None, wide: vec![Row::Feel] };
        rows.toggle_narrow(Row::Feel);
        rows.toggle_narrow(Row::Style);
        assert_eq!(rows.narrow, Some(Row::Style));
        rows.toggle_narrow(Row::Style);
        assert_eq!(rows.narrow, None);
        rows.toggle_wide(Row::Style);
        assert_eq!(rows.wide, [Row::Feel, Row::Style]);
        rows.toggle_wide(Row::Feel);
        assert_eq!(rows.wide, [Row::Style]);
    }
}
