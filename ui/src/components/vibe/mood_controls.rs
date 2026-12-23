//! The controls of Play a Mood: mood cards, the two ranges, the rows and their choices.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{
    mix_sleeve_theme, render_mix_sleeve_stage, use_press_place, IconCheck, IconChevronDown,
    IconChevronUp, IconLoader, IconPlay, MixSleeveLayout,
};

/// Advance of each letter from space to tilde in Space Grotesk 600, in thousandths of the size.
const LETTER_WIDTHS: [u16; 95] = [
    255, 287, 492, 634, 608, 761, 594, 284, 393, 387, 535, 620, 284, 438, 287, 384, 646, 444, 596,
    607, 633, 600, 617, 556, 606, 617, 287, 287, 620, 620, 620, 579, 1017, 633, 663, 643, 665, 556,
    535, 661, 656, 259, 606, 622, 543, 878, 668, 674, 603, 674, 632, 608, 588, 671, 618, 892, 642,
    621, 576, 352, 384, 352, 620, 620, 292, 577, 639, 589, 639, 581, 437, 639, 615, 261, 263, 558,
    261, 855, 615, 613, 639, 639, 391, 525, 457, 615, 546, 788, 592, 615, 519, 458, 253, 458, 620,
];

/// Width of `text` in the display face at weight 600, close enough to choose a layout by.
pub(super) fn text_width(text: &str, size_px: f32) -> f32 {
    let thousandths: u32 = text
        .chars()
        .map(|letter| match letter {
            ' '..='~' => u32::from(LETTER_WIDTHS[letter as usize - 32]),
            '\u{ad}' => 0,
            // The face has no Cyrillic, the system's own is wider.
            '\u{400}'..='\u{4ff}' => 660,
            _ => 620,
        })
        .sum();
    thousandths as f32 * size_px / 1000.0
}

/// The narrowest place that takes `text` in two lines.
pub(super) fn two_line_width(text: &str, size_px: f32) -> f32 {
    text.match_indices(' ')
        .map(|(at, _)| text_width(&text[..at], size_px).max(text_width(&text[at + 1..], size_px)))
        .fold(text_width(text, size_px), f32::min)
}

/// The widest part of `text` that cannot be broken over two lines.
fn widest_piece(text: &str, size_px: f32) -> f32 {
    text.split([' ', '\u{a0}', '\u{ad}'])
        .flat_map(|word| word.split_inclusive('-'))
        .map(|piece| text_width(piece, size_px))
        .fold(0.0, f32::max)
}

/// Room of a choice beside its word: 30 before it and 10 after it.
const BESIDE_WORD: f32 = 40.0;
/// Room of a song count of up to three digits, 8 of it between word and count.
const BESIDE_COUNT: f32 = 30.0;
const DIGIT: f32 = 7.2;

pub(super) fn choice_width<'a>(words: impl IntoIterator<Item = &'a str>) -> f32 {
    words
        .into_iter()
        .map(|word| widest_piece(word, 14.0) + BESIDE_WORD)
        .fold(0.0, f32::max)
}

/// The same for words that shall stand on one line.
pub(super) fn whole_choice_width<'a>(words: impl IntoIterator<Item = &'a str>) -> f32 {
    words
        .into_iter()
        .map(|word| text_width(word, 14.0) + BESIDE_WORD)
        .fold(0.0, f32::max)
}

pub(super) fn counted_choice_width<'a>(
    choices: impl IntoIterator<Item = (&'a str, u32)>,
) -> f32 {
    choices
        .into_iter()
        .map(|(word, count)| {
            let extra_digits = count.checked_ilog10().unwrap_or(0).saturating_sub(2);
            widest_piece(word, 14.0) + BESIDE_WORD + BESIDE_COUNT + extra_digits as f32 * DIGIT
        })
        .fold(0.0, f32::max)
}

/// Equal columns, as many as fit with every word whole and never more than `most`.
fn choice_columns(width: f32, most: Option<u8>) -> String {
    let least = match most {
        Some(most) => {
            let gaps = f32::from(most - 1) * 8.0 + 0.1;
            format!("max({width:.1}px,(100% - {gaps:.1}px)/{most})")
        }
        None => format!("{width:.1}px"),
    };
    format!("grid-template-columns:repeat(auto-fill,minmax(min(100%,{least}),1fr))")
}

#[component]
pub fn MoodCard(
    sleeve: &'static str,
    title: String,
    hint: String,
    selected: bool,
    starting: bool,
    /// Whether there is a library to play from.
    can_start: bool,
    on_select: EventHandler<()>,
    on_play: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let theme = mix_sleeve_theme(sleeve);
    let mut place = use_press_place();
    rsx! {
        div {
            "data-mix-sleeve-host": "true",
            "data-testid": "mood-card",
            class: "relative h-[104px] min-w-0 rounded-[14px] border transition-[filter] duration-150 hover:brightness-110",
            style: "background:{theme.background};border-color:{theme.border};",
            div { class: "absolute inset-0 overflow-hidden rounded-[13px] pointer-events-none", "aria-hidden": "true",
                {render_mix_sleeve_stage(sleeve, &format!("mood-{sleeve}"), MixSleeveLayout::Wide, false, true)}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(180deg,rgba(11,4,20,0) 0%,rgba(11,4,20,.12) 45%,rgba(11,4,20,.78) 100%);",
                }
            }
            button {
                r#type: "button",
                aria_label: "{t.vibe_mood_select_preset(&title)}",
                aria_pressed: if selected { "true" } else { "false" },
                title: "{hint}",
                class: "absolute -inset-px rounded-[14px] cursor-pointer",
                onclick: move |_| on_select.call(()),
            }
            if selected {
                div { class: "absolute -inset-px rounded-[14px] border-[3px] border-beet-accent-text pointer-events-none" }
                span { class: "absolute left-[11px] top-[11px] size-[24px] rounded-full bg-beet-accent-text text-beet-canvas inline-flex items-center justify-center pointer-events-none",
                    IconCheck { size: 14 }
                }
            }
            p { class: "absolute inset-x-[11px] bottom-[11px] text-[15px] max-[359px]:text-[14px] font-bold leading-[18px] text-beet-text-primary line-clamp-2 hyphens-manual pointer-events-none",
                "{title}"
            }
            button {
                r#type: "button",
                aria_label: "{t.vibe_mood_play_title(&title)}",
                title: "{t.vibe_mood_play_title(&title)}",
                aria_busy: starting,
                aria_disabled: !can_start,
                class: "absolute right-[7px] top-[7px] size-[44px] rounded-full inline-flex items-center justify-center cursor-pointer aria-disabled:cursor-not-allowed group/play",
                onclick: move |_| {
                    if place.press() && can_start {
                        on_play.call(());
                    }
                },
                span { class: "size-[36px] rounded-full bg-black/55 text-white inline-flex items-center justify-center transition-colors group-hover/play:bg-black/75 group-aria-disabled/play:bg-black/55 group-aria-disabled/play:text-white/50",
                    if starting {
                        IconLoader { size: 16, class: "animate-spin motion-reduce:animate-none".to_string() }
                    } else {
                        IconPlay { size: 16, filled: true, class: "translate-x-px".to_string() }
                    }
                }
            }
        }
    }
}

/// What is drawn behind the two handles of a range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeArt {
    /// Bars that grow.
    Energy,
    /// Lines that move closer together.
    Pace,
}

fn range_art(art: RangeArt, class: &str, style: &str) -> Element {
    rsx! {
        svg {
            class: "absolute inset-0 size-full {class}",
            style: "{style}",
            preserve_aspect_ratio: "none",
            view_box: match art {
                RangeArt::Energy => "0 0 40 36",
                RangeArt::Pace => "0 0 100 36",
            },
            "aria-hidden": "true",
            match art {
                RangeArt::Energy => rsx! {
                    for bar in 0..40u8 {
                        {
                            let height = 9.0 + f32::from(bar) * 0.62 + [0.0, 2.0, 1.0, 3.0][usize::from(bar % 4)];
                            let (x, y) = (f32::from(bar) + 0.18, 36.0 - height);
                            rsx! { rect { key: "{bar}", x: "{x:.2}", y: "{y:.1}", width: "0.64", height: "{height:.1}", fill: "currentColor" } }
                        }
                    }
                },
                RangeArt::Pace => rsx! {
                    for line in 0..=34u8 {
                        {
                            let step = f32::from(line) / 34.0;
                            let x = 0.4 + 99.2 * (step - 0.4 * step * step) / 0.6;
                            rsx! {
                                line {
                                    key: "{line}", x1: "{x:.2}", x2: "{x:.2}", y1: "4", y2: "32",
                                    stroke: "currentColor", stroke_width: "2", "vector-effect": "non-scaling-stroke",
                                }
                            }
                        }
                    }
                },
            }
        }
    }
}

/// One end of a range: what the listener hears about it and where it may go.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeEnd {
    pub value: u16,
    pub label: &'static str,
    pub spoken: String,
}

/// A range with two handles over a drawing. Changes come as the raw position of a handle, the
/// owner keeps the ends apart.
#[component]
pub fn MoodRange(
    title: String,
    value: String,
    is_set: bool,
    art: RangeArt,
    bounds: (u16, u16),
    low: RangeEnd,
    high: RangeEnd,
    words: (&'static str, &'static str),
    on_low: EventHandler<u16>,
    on_high: EventHandler<u16>,
) -> Element {
    // A handle that is pulled too far keeps the finger's position until it is let go. A browser
    // sends no change for one that is back where it started, so every way to let go counts.
    let mut pulled = use_signal(|| (None::<u16>, None::<u16>));
    let mut let_go = move || {
        if *pulled.peek() != (None, None) {
            pulled.set((None, None));
        }
    };
    let span = f32::from(bounds.1 - bounds.0).max(1.0);
    let part = |value: u16| f32::from(value.clamp(bounds.0, bounds.1) - bounds.0) / span;
    let (from, to) = (part(low.value), part(high.value));
    let value_class = if is_set {
        "font-semibold text-beet-accent-text"
    } else {
        "text-beet-text-tertiary"
    };
    rsx! {
        div { class: "min-w-0", role: "group", aria_label: "{title}",
            div { class: "flex items-baseline justify-between gap-[8px]",
                span { class: "text-[15px] font-semibold leading-[20px] text-beet-text-primary shrink-0", "{title}" }
                span { class: "text-[14px] leading-[20px] truncate {value_class}", "{value}" }
            }
            div {
                class: "beet-mood-range",
                style: "--from:{from:.4};--to:{to:.4}",
                onpointerup: move |_| let_go(),
                onpointercancel: move |_| let_go(),
                ontouchend: move |_| let_go(),
                onkeyup: move |_| let_go(),
                onfocusout: move |_| let_go(),
                {range_art(art, "text-beet-border-strong", "")}
                {range_art(art, "text-beet-accent-text", "clip-path:inset(0 calc(3px + (1 - var(--to)) * (100% - 6px)) 0 calc(3px + var(--from) * (100% - 6px)))")}
                input {
                    r#type: "range",
                    class: "beet-mood-range-low",
                    min: "{bounds.0}",
                    max: "{bounds.1}",
                    step: "2",
                    value: "{pulled().0.unwrap_or(low.value)}",
                    aria_label: "{low.label}",
                    aria_valuetext: "{low.spoken}",
                    oninput: move |event| {
                        if let Ok(raw) = event.value().parse() {
                            pulled.write().0 = Some(raw);
                            on_low.call(raw);
                        }
                    },
                    onchange: move |_| let_go(),
                }
                span { class: "beet-mood-range-handle", style: "left:calc(var(--from) * (100% - 6px))" }
                input {
                    r#type: "range",
                    class: "beet-mood-range-high",
                    min: "{bounds.0}",
                    max: "{bounds.1}",
                    step: "2",
                    value: "{pulled().1.unwrap_or(high.value)}",
                    aria_label: "{high.label}",
                    aria_valuetext: "{high.spoken}",
                    oninput: move |event| {
                        if let Ok(raw) = event.value().parse() {
                            pulled.write().1 = Some(raw);
                            on_high.call(raw);
                        }
                    },
                    onchange: move |_| let_go(),
                }
                span { class: "beet-mood-range-handle", style: "left:calc(var(--to) * (100% - 6px))" }
            }
            div { class: "flex justify-between gap-[8px] text-[12px] leading-[16px] text-beet-text-tertiary", "aria-hidden": "true",
                span { "{words.0}" }
                span { "{words.1}" }
            }
        }
    }
}

/// A row that opens its choices in place. On a narrow window the owner keeps one of them open,
/// on a wide one each is on its own, so the two states are kept apart.
#[component]
pub fn MoodRow(
    name: &'static str,
    title: String,
    value: String,
    is_set: bool,
    /// Takes the place of the value while the row is open on a narrow window.
    #[props(default)]
    chosen_of: Option<String>,
    open_narrow: bool,
    open_wide: bool,
    on_toggle_narrow: EventHandler<()>,
    on_toggle_wide: EventHandler<()>,
    children: Element,
) -> Element {
    let region = format!("mood-choices-{name}");
    let shown = match (open_narrow, open_wide) {
        (true, true) => "block",
        (true, false) => "block lg:hidden",
        (false, true) => "hidden lg:block",
        (false, false) => "hidden",
    };
    let header = |open: bool, only: &'static str, value: &str, on_toggle: EventHandler<()>| {
        let value_class = if is_set {
            "font-semibold text-beet-accent-text"
        } else {
            "text-beet-text-tertiary"
        };
        rsx! {
            button {
                r#type: "button",
                "data-testid": "mood-row-{name}",
                "data-mood-row": "{name}",
                aria_expanded: if open { "true" } else { "false" },
                aria_controls: "{region}",
                class: "{only} w-full min-h-[56px] items-center gap-[8px] text-left cursor-pointer rounded-[8px]",
                onclick: move |_| on_toggle.call(()),
                span { class: "text-[15px] font-semibold leading-[20px] text-beet-text-primary shrink-0", "{title}" }
                span { class: "ml-auto min-w-0 truncate text-[14px] leading-[20px] {value_class}", "{value}" }
                span { class: "-ml-[4px] -mr-[4px] text-beet-text-tertiary shrink-0",
                    if open {
                        IconChevronUp { size: 18 }
                    } else {
                        IconChevronDown { size: 18 }
                    }
                }
            }
        }
    };
    let narrow_value = chosen_of.filter(|_| open_narrow).unwrap_or_else(|| value.clone());
    rsx! {
        div { class: "border-t border-beet-border-subtle first:border-t-0 min-w-0",
            {header(open_narrow, "flex lg:hidden", &narrow_value, on_toggle_narrow)}
            {header(open_wide, "hidden lg:flex", &value, on_toggle_wide)}
            div { id: "{region}", role: "group", aria_label: "{title}", class: "{shown}", {children} }
        }
    }
}

/// The grid that keeps every choice of a row the same width, and with `same_height` every cell
/// as high as the highest.
#[component]
pub fn MoodChoices(
    width: f32,
    #[props(default)] most: Option<u8>,
    #[props(default)] same_height: bool,
    children: Element,
) -> Element {
    rsx! {
        div {
            class: if same_height { "grid gap-[8px] auto-rows-fr pt-[4px] pb-[14px] lg:pb-[16px]" } else { "grid gap-[8px] pt-[4px] pb-[14px] lg:pb-[16px]" },
            style: "{choice_columns(width, most)}",
            {children}
        }
    }
}

/// One choice. The check has a fixed place and the bold word its room, so choosing moves nothing.
#[component]
pub fn MoodChoice(
    label: String,
    #[props(default)] note: Option<String>,
    #[props(default)] count: Option<u32>,
    chosen: bool,
    #[props(default)] disabled: bool,
    on_choose: EventHandler<()>,
) -> Element {
    let look = if chosen {
        "bg-beet-accent-solid text-white font-semibold cursor-pointer"
    } else {
        "bg-beet-surface-high text-beet-text-secondary font-medium enabled:hover:bg-beet-surface-highest enabled:hover:text-beet-text-primary enabled:cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed"
    };
    let height = if note.is_some() { "min-h-[56px]" } else { "min-h-[44px]" };
    let note_class = if chosen { "text-white/90" } else { "text-beet-text-tertiary" };
    rsx! {
        button {
            r#type: "button",
            disabled,
            aria_pressed: if chosen { "true" } else { "false" },
            class: "grid grid-cols-[14px_minmax(0,1fr)_auto] items-center gap-x-[6px] min-w-0 {height} px-[10px] py-[6px] rounded-[10px] text-left text-[14px] leading-[18px] transition-colors {look}",
            onclick: move |_| on_choose.call(()),
            span { class: "size-[14px]",
                if chosen {
                    IconCheck { size: 14 }
                }
            }
            span { class: "min-w-0",
                span { class: "beet-steady-word hyphens-manual", "data-word": "{label}",
                    span { "{label}" }
                }
                if let Some(note) = note {
                    span { class: "block text-[12px] leading-[16px] font-normal {note_class}", "{note}" }
                }
            }
            if let Some(count) = count {
                span { class: "pl-[2px] tabular-nums-mono text-[12px] font-normal", "{count}" }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_keep_their_words_whole_at_every_width() {
        let columns = |width: f32, inside: f32| ((inside + 8.0) / (width + 8.0)).floor() as u32;
        let english = choice_width(["Instrumental", "Late Night"]);
        let german = choice_width(["Stimmungsvoll", "Energiegeladen"]);
        for (phone, inside) in [(390.0, 332.0), (360.0, 302.0)] {
            assert_eq!(columns(english, inside), 2, "{phone}");
            assert_eq!(columns(german, inside), 2, "{phone}");
        }
        assert_eq!(columns(english, 262.0), 2);
        assert_eq!(columns(german, 262.0), 1);
        assert_eq!(columns(counted_choice_width([("Synth-pop", 94), ("Dream Pop", 288)]), 302.0), 2);
        assert_eq!(columns(counted_choice_width([("Soundtrack", 94)]), 302.0), 1);
        assert!(counted_choice_width([("Folk", 12_345)]) > counted_choice_width([("Folk", 345)]));
    }

    #[test]
    fn long_russian_words_and_whole_labels_get_a_column_that_holds_them() {
        let columns = |width: f32, inside: f32| ((inside + 8.0) / (width + 8.0)).floor() as u32;
        // 126.8 px in the bold cut that draws Cyrillic here.
        assert!(text_width("Непрослушанные", 14.0) >= 126.8);
        let any_era = |label: &str| whole_choice_width([label, "1990s"]);
        assert_eq!(columns(any_era("Any era"), 302.0), 3);
        for label in ["Любая эпоха", "Cualquier época"] {
            assert_eq!(columns(any_era(label), 332.0).min(3), 2, "{label}");
        }
        assert_eq!(two_line_width("Late Night Calm", 17.0), text_width("Late Night", 17.0));
    }

    #[test]
    fn a_word_breaks_at_spaces_and_hyphens() {
        assert_eq!(widest_piece("Late Night", 14.0), text_width("Night", 14.0));
        assert_eq!(widest_piece("Synth-pop", 14.0), text_width("Synth-", 14.0));
        assert_eq!(
            widest_piece("Инструмен\u{ad}тальный", 10.0),
            text_width("Инструмен", 10.0)
        );
    }

    #[test]
    fn a_capped_grid_never_gets_more_columns() {
        assert_eq!(
            choice_columns(91.3, Some(3)),
            "grid-template-columns:repeat(auto-fill,minmax(min(100%,max(91.3px,(100% - 16.1px)/3)),1fr))"
        );
        assert_eq!(
            choice_columns(127.2, None),
            "grid-template-columns:repeat(auto-fill,minmax(min(100%,127.2px),1fr))"
        );
    }
}
