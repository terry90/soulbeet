//! What the filters match and what can be done with it: the bar of narrow windows, the panel of
//! wide ones and the songs shown as examples.

use dioxus::prelude::*;
use shared::recommendation::ContextualMixTrack;
use soulbeet_i18n::{format::format_number, use_i18n, Translator};

use super::mood_controls::text_width;
use super::mood_preview::{MoodStage, MOOD_PLAY_LIMIT};
use super::CoverArtMode;
use crate::{
    format_duration, ArtFallbackKind, ChangingWords, CoverImage, IconListPlus, IconLoader,
    IconPlay, IconRefreshCw,
};

const SAMPLE_ROWS: usize = 6;

/// The one main button of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MainAction {
    Play { ready: bool, starting: bool },
    Retry { keeps_filters: bool },
    Reset,
    /// Nothing helps right now, the button keeps its place.
    None,
}

impl MainAction {
    pub(super) fn of(stage: MoodStage, online: bool, starting: bool) -> Self {
        match stage {
            _ if starting => Self::Play { ready: false, starting: true },
            MoodStage::Match { .. } => Self::Play { ready: true, starting: false },
            MoodStage::Updating { .. } => Self::Play { ready: false, starting: false },
            MoodStage::NoMatch => Self::Reset,
            MoodStage::FirstFailed if online => Self::Retry { keeps_filters: false },
            MoodStage::Stale { .. } if online => Self::Retry { keeps_filters: true },
            MoodStage::FirstFailed | MoodStage::Stale { .. } | MoodStage::Checking => Self::None,
        }
    }
}

struct Words {
    title: String,
    line: String,
    warns: bool,
    busy: bool,
}

fn share_percent(count: u32, total: u32) -> String {
    match u64::from(count) * 100 / u64::from(total.max(1)) {
        0 => "<1".to_string(),
        percent => percent.min(100).to_string(),
    }
}

fn songs_match(count: u32, t: Translator) -> String {
    let count = u64::from(count);
    t.vibe_mood_songs_match(count, format_number(t.0, count))
}

fn last_preview(count: u32, t: Translator) -> String {
    let count = u64::from(count);
    t.vibe_mood_last_preview(count, format_number(t.0, count))
}

fn bar_words(stage: MoodStage, t: Translator) -> Words {
    let (title, line) = match stage {
        MoodStage::Checking => (t.vibe_mood_checking_library().to_string(), String::new()),
        MoodStage::FirstFailed => (
            t.vibe_mood_load_failed().to_string(),
            t.vibe_mood_check_connection().to_string(),
        ),
        MoodStage::Updating { last } => (
            t.vibe_mood_updating_short().to_string(),
            last_preview(last, t),
        ),
        MoodStage::Stale { .. } => (
            t.vibe_mood_changes_kept().to_string(),
            t.vibe_mood_preview_failed_short().to_string(),
        ),
        MoodStage::Match { count, .. } => (
            songs_match(count, t),
            if count > u32::from(MOOD_PLAY_LIMIT) {
                t.vibe_mood_plays_up_to(MOOD_PLAY_LIMIT)
            } else {
                t.vibe_mood_plays_all().to_string()
            },
        ),
        MoodStage::NoMatch => (
            t.vibe_mood_no_match().to_string(),
            t.vibe_mood_widen_short().to_string(),
        ),
    };
    Words {
        title,
        line,
        warns: matches!(stage, MoodStage::FirstFailed | MoodStage::Stale { .. }),
        busy: matches!(stage, MoodStage::Checking | MoodStage::Updating { .. }),
    }
}

/// Width inside the panel at its narrowest.
const PANEL_INSIDE: f32 = 282.0;

fn panel_words(stage: MoodStage, t: Translator) -> Words {
    let mut words = bar_words(stage, t);
    match stage {
        MoodStage::Updating { .. } => words.title = t.vibe_mood_updating().to_string(),
        MoodStage::Stale { last } => {
            let last = last_preview(last, t);
            // A title of two lines leaves room for one line below it.
            words.line = if text_width(&words.title, 20.0) > PANEL_INSIDE {
                last
            } else {
                format!("{} {last}.", t.vibe_mood_preview_failed())
            };
        }
        MoodStage::Match { count, total } => {
            let share = share_percent(count, total);
            words.line = if count > u32::from(MOOD_PLAY_LIMIT) {
                t.vibe_mood_share_plays_up_to(share, MOOD_PLAY_LIMIT)
            } else {
                t.vibe_mood_share_plays_all(share)
            };
        }
        MoodStage::NoMatch => words.line = t.vibe_mood_widen().to_string(),
        MoodStage::Checking | MoodStage::FirstFailed => {}
    }
    words
}

/// What a screen reader hears once a change has settled.
pub(super) fn spoken_result(stage: MoodStage, t: Translator) -> String {
    let words = panel_words(stage, t);
    if words.busy {
        String::new()
    } else {
        format!("{}. {}", words.title, words.line)
    }
}

fn spinner(size: u32) -> Element {
    rsx! {
        IconLoader {
            size,
            class: "inline animate-spin motion-reduce:animate-none text-beet-accent-text".to_string(),
        }
    }
}

#[component]
fn MainButton(
    action: MainAction,
    wide: bool,
    class: String,
    on_play: EventHandler<()>,
    on_retry: EventHandler<()>,
    on_reset: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let (look, able, name) = match action {
        MainAction::Play { starting, .. } if starting => (
            "bg-beet-leaf-solid text-beet-leaf-ink cursor-default",
            false,
            t.vibe_mood_starting(),
        ),
        MainAction::Play { ready, .. } => (
            if ready {
                "bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 cursor-pointer"
            } else {
                "bg-beet-surface-highest text-beet-text-tertiary cursor-not-allowed"
            },
            ready,
            t.vibe_mood_play_mix(),
        ),
        MainAction::Retry { .. } | MainAction::Reset => (
            "border border-beet-border-default bg-beet-surface-high text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer",
            true,
            match action {
                MainAction::Reset => t.vibe_mood_reset_filters(),
                MainAction::Retry { keeps_filters: true } if wide => t.vibe_mood_retry_filters(),
                _ => t.vibe_mood_retry(),
            },
        ),
        MainAction::None => ("invisible", false, t.vibe_mood_play_mix()),
    };
    let starting = matches!(action, MainAction::Play { starting: true, .. });
    let recovers = matches!(action, MainAction::Retry { .. } | MainAction::Reset);
    let icon = if recovers {
        rsx! { IconRefreshCw { size: 16 } }
    } else {
        rsx! { IconPlay { size: 16, filled: true } }
    };
    rsx! {
        button {
            r#type: "button",
            "data-testid": "mood-main",
            aria_label: "{name}",
            title: if wide { None } else { Some(name) },
            aria_busy: starting,
            aria_disabled: !able,
            class: "h-[48px] shrink-0 rounded-full inline-flex items-center justify-center text-[15px] font-bold leading-[20px] whitespace-nowrap transition-colors {look} {class}",
            onclick: move |_| match action {
                MainAction::Play { ready: true, starting: false } => on_play.call(()),
                MainAction::Retry { .. } => on_retry.call(()),
                MainAction::Reset => on_reset.call(()),
                MainAction::Play { .. } | MainAction::None => {}
            },
            span { class: "beet-mood-pill-words",
                ChangingWords {
                    words: if recovers { Vec::new() } else { vec![t.vibe_mood_play_mix().to_string()] },
                    working: (!recovers).then(|| t.vibe_mood_starting().to_string()),
                    showing: name,
                    icon: icon.clone(),
                }
            }
            span { class: "beet-mood-pill-icon hidden",
                if starting {
                    IconLoader { size: 18 }
                } else {
                    {icon}
                }
            }
        }
    }
}

#[component]
fn SaveButton(editing: bool, ready: bool, held_back: bool, wide: bool, on_save: EventHandler<()>) -> Element {
    let t = use_i18n();
    let name = if editing { t.vibe_mood_update_living_mix() } else { t.vibe_mood_save_living_mix() };
    let shape = if wide {
        "w-full px-[16px] border border-beet-border-default bg-beet-surface-high"
    } else {
        "w-[48px] bg-beet-surface-highest"
    };
    let look = match (held_back, ready) {
        (true, _) => "invisible",
        (false, true) => "text-beet-text-primary hover:brightness-125 cursor-pointer",
        (false, false) => "text-beet-text-disabled cursor-not-allowed",
    };
    rsx! {
        button {
            r#type: "button",
            "data-testid": "mood-save",
            aria_label: "{name}",
            title: if wide { None } else { Some(name) },
            aria_disabled: if ready { "false" } else { "true" },
            class: "h-[48px] shrink-0 rounded-full inline-flex items-center justify-center gap-[8px] text-[15px] font-semibold leading-[20px] transition-[color,filter] {shape} {look}",
            onclick: move |_| {
                if ready {
                    on_save.call(());
                }
            },
            if wide {
                IconListPlus { size: 16 }
                span { class: "truncate", "{name}" }
            } else {
                IconListPlus { size: 20 }
            }
        }
    }
}

/// Everything the bar and the panel need to know and to report.
#[derive(Clone, PartialEq, Props)]
pub(super) struct MoodResultProps {
    pub stage: MoodStage,
    pub online: bool,
    pub starting: bool,
    pub editing: bool,
    pub on_play: EventHandler<()>,
    pub on_retry: EventHandler<()>,
    pub on_reset: EventHandler<()>,
    pub on_save: EventHandler<()>,
}

/// Sides, gaps and the save button beside the words and the main button.
const BAR_AROUND: f32 = 28.0 + 8.0 + 48.0 + 8.0;

/// From which width of the bar its main button has room for its words. It depends on the language
/// alone, so the button never changes shape between two states.
fn pill_thresholds(t: Translator) -> (f32, f32) {
    let pill = |words: &str| 56.0 + text_width(words, 15.0) * 1.01;
    let play = pill(t.vibe_mood_play_mix()).max(pill(t.vibe_mood_starting()));
    let count = text_width(&songs_match(142, t), 17.0) * 1.01;
    let recover = pill(t.vibe_mood_retry()).max(pill(t.vibe_mood_reset_filters()));
    let title = [t.vibe_mood_no_match(), t.vibe_mood_changes_kept()]
        .map(|title| text_width(title, 17.0) / 2.0 + 17.0)
        .into_iter()
        .fold(0.0, f32::max);
    (BAR_AROUND + count + play, 36.0 + title + recover)
}

/// The result on a narrow window, pinned to the end of the page.
#[component]
pub(super) fn MoodBar(props: MoodResultProps) -> Element {
    let t = use_i18n();
    let words = bar_words(props.stage, t);
    let action = MainAction::of(props.stage, props.online, props.starting);
    let plays = matches!(action, MainAction::Play { .. });
    let (play_from, recover_from) = pill_thresholds(t);
    let from = if plays { play_from } else { recover_from };
    rsx! {
        div { class: "beet-mood-bar lg:hidden", "data-testid": "mood-bar",
            style {
                "@container mood-bar (max-width:{from:.1}px){{.beet-mood-bar .beet-mood-pill{{width:48px;padding:0}}.beet-mood-bar .beet-mood-pill svg{{width:18px;height:18px}}.beet-mood-bar .beet-mood-pill-words{{display:none}}.beet-mood-bar .beet-mood-pill-icon{{display:block}}}}"
            }
            div { class: "beet-mood-bar-row flex items-center gap-[8px] h-[72px] border-t border-beet-border-default bg-beet-surface-high",
                div { class: "min-w-0 flex-1",
                    p { class: if words.warns { "text-[17px] font-bold leading-[22px] text-beet-gold" } else { "text-[17px] font-bold leading-[22px] text-beet-text-primary" },
                        "{words.title}"
                        if words.busy {
                            " "
                            {spinner(14)}
                        }
                    }
                    p { class: "h-[17px] text-[13px] leading-[17px] truncate text-beet-text-secondary", "{words.line}" }
                }
                if plays {
                    SaveButton {
                        editing: props.editing,
                        ready: props.stage.playable() && !props.starting,
                        held_back: false,
                        wide: false,
                        on_save: props.on_save,
                    }
                }
                MainButton {
                    action,
                    wide: false,
                    class: "beet-mood-pill px-[16px]",
                    on_play: props.on_play,
                    on_retry: props.on_retry,
                    on_reset: props.on_reset,
                }
            }
        }
    }
}

/// The result on a wide window, above the examples in the same card.
#[component]
pub(super) fn MoodPanel(props: MoodResultProps) -> Element {
    let t = use_i18n();
    let words = panel_words(props.stage, t);
    let action = MainAction::of(props.stage, props.online, props.starting);
    let counts = matches!(props.stage, MoodStage::Match { .. });
    let title_class = match (counts, words.warns) {
        (true, _) => "text-[24px] tracking-[-0.02em] text-beet-text-primary",
        (false, true) => "text-[20px] text-beet-gold",
        (false, false) => "text-[20px] text-beet-text-primary",
    };
    rsx! {
        div { class: "hidden lg:block", "data-testid": "mood-panel",
            div { class: "h-[72px]",
                p { class: "min-h-[31px] pt-[2.5px] text-[24px] font-bold leading-[26px]",
                    span { class: "{title_class}", "{words.title}" }
                    if words.busy {
                        " "
                        {spinner(18)}
                    }
                }
                p { class: "text-[13px] leading-[18px] line-clamp-2 text-beet-text-secondary", "{words.line}" }
            }
            div { class: "mt-[16px] grid gap-[8px]",
                MainButton {
                    action,
                    wide: true,
                    class: "w-full px-[16px]",
                    on_play: props.on_play,
                    on_retry: props.on_retry,
                    on_reset: props.on_reset,
                }
                SaveButton {
                    editing: props.editing,
                    ready: props.stage.playable() && !props.starting,
                    held_back: !matches!(action, MainAction::Play { .. }),
                    wide: true,
                    on_save: props.on_save,
                }
            }
        }
    }
}

/// Six songs of the mix, or their room while there are none to show.
#[component]
pub(super) fn MoodSamples(
    stage: MoodStage,
    samples: Vec<ContextualMixTrack>,
    cover_mode: CoverArtMode,
    on_play: EventHandler<ContextualMixTrack>,
) -> Element {
    let t = use_i18n();
    let ready = stage.playable();
    let waiting = stage == MoodStage::Checking;
    let look = match stage {
        MoodStage::Match { .. } | MoodStage::Checking => "",
        MoodStage::Updating { .. } | MoodStage::Stale { .. } => "opacity-45",
        MoodStage::NoMatch | MoodStage::FirstFailed => "invisible",
    };
    rsx! {
        div { class: "lg:mt-[16px] {look}", "data-testid": "mood-samples",
            h3 { class: "h-[32px] text-[14px] font-semibold leading-[20px] text-beet-text-secondary",
                if waiting {
                    span { class: "beet-mood-blank w-[96px] h-[12px]" }
                } else {
                    "{t.vibe_mood_samples()}"
                }
            }
            ul { class: "min-h-[336px]",
                if waiting {
                    for row in 0..SAMPLE_ROWS {
                        li { key: "blank-{row}", class: "flex items-center gap-[12px] h-[56px] border-t border-beet-border-subtle",
                            span { class: "beet-mood-blank size-[40px]" }
                            span { class: "beet-mood-blank w-[45%] h-[12px]" }
                        }
                    }
                } else {
                    for song in samples.into_iter().take(SAMPLE_ROWS) {
                        MoodSample { key: "{song.song_id}", song, ready, cover_mode, on_play }
                    }
                }
            }
        }
    }
}

#[component]
fn MoodSample(
    song: ContextualMixTrack,
    ready: bool,
    cover_mode: CoverArtMode,
    on_play: EventHandler<ContextualMixTrack>,
) -> Element {
    let t = use_i18n();
    let byline = match song.album.as_deref().map(str::trim) {
        Some(album) if !album.is_empty() => format!("{} · {album}", song.artist),
        _ => song.artist.clone(),
    };
    let duration = song.duration_s.map(format_duration);
    let cover = cover_mode.url_for(Some(song.song_id.as_str()), 128);
    let title = song.title.clone();
    rsx! {
        li { class: "border-t border-beet-border-subtle",
            button {
                r#type: "button",
                aria_label: "{t.vibe_mood_play_title(&title)}",
                aria_disabled: if ready { "false" } else { "true" },
                class: if ready { "grid grid-cols-[40px_minmax(0,1fr)_auto] items-center gap-x-[12px] w-full h-[55px] rounded-[8px] text-left cursor-pointer hover:brightness-125" } else { "grid grid-cols-[40px_minmax(0,1fr)_auto] items-center gap-x-[12px] w-full h-[55px] rounded-[8px] text-left cursor-default" },
                onclick: move |_| {
                    if ready {
                        on_play.call(song.clone());
                    }
                },
                span { class: "size-[40px] rounded-[6px] overflow-hidden",
                    CoverImage { src: cover, alt: "", kind: ArtFallbackKind::Track, icon_size: 16 }
                }
                span { class: "min-w-0",
                    span { class: "block truncate text-[14px] font-semibold leading-[18px] text-beet-text-primary", "{title}" }
                    span { class: "block truncate text-[12px] leading-[16px] text-beet-text-secondary", "{byline}" }
                }
                if let Some(duration) = duration {
                    span { class: "tabular-nums-mono text-[12px] text-beet-text-tertiary", "{duration}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use soulbeet_i18n::Locale;

    #[test]
    fn only_a_settled_count_can_be_played() {
        let ready = MainAction::Play { ready: true, starting: false };
        let found = MoodStage::Match { count: 142, total: 2_384 };
        assert_eq!(MainAction::of(found, true, false), ready);
        assert_ne!(MainAction::of(found, true, true), ready);
        for stage in [
            MoodStage::Checking,
            MoodStage::FirstFailed,
            MoodStage::Updating { last: 142 },
            MoodStage::Stale { last: 142 },
            MoodStage::NoMatch,
        ] {
            assert_ne!(MainAction::of(stage, true, false), ready, "{stage:?}");
        }
    }

    #[test]
    fn retry_is_offered_only_with_a_connection() {
        for (stage, keeps_filters) in [(MoodStage::FirstFailed, false), (MoodStage::Stale { last: 142 }, true)] {
            assert_eq!(MainAction::of(stage, true, false), MainAction::Retry { keeps_filters });
            assert_eq!(MainAction::of(stage, false, false), MainAction::None);
        }
    }

    #[test]
    fn the_words_say_how_much_will_play() {
        let t = Translator(Locale::En);
        let many = MoodStage::Match { count: 142, total: 2_384 };
        assert_eq!(bar_words(many, t).title, "142 songs match");
        assert_eq!(songs_match(2384, t), "2,384 songs match");
        assert_eq!(last_preview(2384, Translator(Locale::De)), "Letzte Vorschau: 2.384 Titel");
        assert_eq!(bar_words(many, t).line, "Plays up to 50");
        assert_eq!(panel_words(many, t).line, "5% of your library. Plays up to 50.");
        let few = MoodStage::Match { count: 9, total: 2_384 };
        assert_eq!(bar_words(few, t).line, "Plays all of them");
        assert_eq!(panel_words(few, t).line, "<1% of your library. Plays all of them.");
        let stale = MoodStage::Stale { last: 142 };
        assert_eq!(
            panel_words(stale, t).line,
            "The preview could not load. Last preview: 142 songs."
        );
        assert_eq!(
            panel_words(stale, Translator(Locale::Ru)).title,
            Translator(Locale::Ru).vibe_mood_changes_kept()
        );
    }

    #[test]
    fn nothing_is_spoken_while_a_count_is_on_its_way() {
        let t = Translator(Locale::En);
        assert_eq!(spoken_result(MoodStage::Checking, t), "");
        assert_eq!(spoken_result(MoodStage::Updating { last: 142 }, t), "");
        assert!(spoken_result(MoodStage::NoMatch, t).starts_with("No songs match."));
    }

    #[test]
    fn play_mix_keeps_its_words_from_the_usual_phone_width() {
        for (locale, from) in [
            (Locale::En, 356.0),
            (Locale::Fr, 323.0),
            (Locale::De, 379.0),
            (Locale::Es, 385.0),
            (Locale::Ru, 435.0),
        ] {
            let (play, _) = pill_thresholds(Translator(locale));
            assert!((play - from).abs() < 14.0, "{locale:?}: {play}");
        }
        assert!(pill_thresholds(Translator(Locale::En)).0 < 360.0);
    }
}
