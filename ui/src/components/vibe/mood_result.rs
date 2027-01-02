//! What the filters match and what can be done with it: the bar of narrow windows, the panel of
//! wide ones and the songs shown as examples.

use std::{cell::Cell, rc::Rc};

use dioxus::prelude::*;
use shared::recommendation::ContextualMixTrack;
use shared::vibe::AudioAnalysisTier;
use soulbeet_i18n::{format::format_number, use_i18n, Translator};

use super::mood_controls::{text_width, two_line_width};
use super::mood_preview::{MoodStage, NoAnswer, StartedWith, MOOD_PLAY_LIMIT};
use super::CoverArtMode;
use crate::{
    format_duration, try_use_player, use_press_place, ArtFallbackKind, ChangingWords, CoverImage,
    CoverSign, IconCloudOff, IconGlobe, IconListPlus, IconLoader, IconPlay, IconRefreshCw,
    PressPlace,
};
use crate::components::play::{PLAY_PILL, SOLID};

const SAMPLE_ROWS: usize = 6;

/// The one main button of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MainAction {
    Play { ready: bool, starting: bool },
    Retry { keeps_filters: bool },
    Reset,
    GoOnline,
    /// The first answer is on its way. What stood here before stays, held back, except Play mix.
    Wait,
    /// Nothing on this page helps.
    None,
}

impl MainAction {
    pub(super) fn of(stage: MoodStage, starting: Option<StartedWith>) -> Self {
        match stage {
            _ if starting == Some(StartedWith::PlayMix) => Self::Play { ready: false, starting: true },
            MoodStage::Match { .. } => Self::Play { ready: true, starting: false },
            MoodStage::Updating { .. } => Self::Play { ready: false, starting: false },
            MoodStage::NoMatch => Self::Reset,
            MoodStage::EmptyLibrary => Self::Retry { keeps_filters: false },
            MoodStage::Checking => Self::Wait,
            MoodStage::FirstFailed(why) => Self::without_answer(why, false),
            MoodStage::Stale { why, .. } => Self::without_answer(why, true),
        }
    }

    fn without_answer(why: NoAnswer, keeps_filters: bool) -> Self {
        match why {
            NoAnswer::Failed | NoAnswer::SignedOut => Self::Retry { keeps_filters },
            NoAnswer::OfflineOnly => Self::GoOnline,
            NoAnswer::NoServer => Self::None,
        }
    }

    /// What stays while the first answer is asked for again. There is no mix to play then.
    fn held_back(self) -> Self {
        match self {
            Self::Play { .. } => Self::None,
            other => other,
        }
    }
}

/// What the place of the main button shows, and whether it is held back until an answer comes. A
/// button that went away would take the keyboard focus with it.
fn use_standing(action: MainAction) -> (MainAction, bool) {
    let stood = use_hook(|| Rc::new(Cell::new(MainAction::None)));
    if action == MainAction::Wait {
        return (stood.get().held_back(), true);
    }
    stood.set(action);
    (action, false)
}

#[derive(Default)]
struct Words {
    title: String,
    line: String,
    warns: bool,
    busy: bool,
    offline: bool,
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

/// Empty when nothing matched before, which is no help now.
fn last_preview(count: u32, t: Translator) -> String {
    if count == 0 {
        return String::new();
    }
    let count = u64::from(count);
    t.vibe_mood_last_preview(count, format_number(t.0, count))
}

fn last_count(count: u32, t: Translator) -> String {
    if count == 0 {
        return String::new();
    }
    t.vibe_mood_last_count(format_number(t.0, u64::from(count)))
}

/// `None` for a failure, which has words of its own on every occasion.
fn words_without_answer(why: NoAnswer, t: Translator) -> Option<Words> {
    let (title, line) = match why {
        NoAnswer::Failed => return None,
        NoAnswer::SignedOut => (t.errors_session_expired(), ""),
        NoAnswer::OfflineOnly => (t.modal_offline_only(), t.vibe_mood_offline_line()),
        NoAnswer::NoServer => (t.activity_shares_no_server(), t.vibe_mood_connect_in_settings()),
    };
    Some(Words {
        title: title.to_string(),
        line: line.to_string(),
        warns: why == NoAnswer::SignedOut,
        offline: why == NoAnswer::OfflineOnly,
        busy: false,
    })
}

fn bar_words(stage: MoodStage, tier: AudioAnalysisTier, t: Translator) -> Words {
    if let MoodStage::FirstFailed(why) | MoodStage::Stale { why, .. } = stage {
        if let Some(words) = words_without_answer(why, t) {
            return words;
        }
    }
    let (title, line) = match stage {
        MoodStage::Checking => (t.vibe_mood_checking_library().to_string(), String::new()),
        MoodStage::FirstFailed(_) => (
            t.vibe_mood_load_failed().to_string(),
            t.vibe_mood_check_connection().to_string(),
        ),
        MoodStage::Updating { last } => {
            (t.vibe_mood_updating_short().to_string(), last_count(last, t))
        }
        MoodStage::Stale { .. } => (
            t.vibe_mood_changes_kept().to_string(),
            t.vibe_mood_preview_failed_short().to_string(),
        ),
        MoodStage::Match { count, .. } => (
            songs_match(count, t),
            match count {
                1 => String::new(),
                _ if count > u32::from(MOOD_PLAY_LIMIT) => t.vibe_mood_plays_up_to(MOOD_PLAY_LIMIT),
                _ => t.vibe_mood_plays_all().to_string(),
            },
        ),
        MoodStage::NoMatch => (
            t.vibe_mood_no_match().to_string(),
            match tier {
                AudioAnalysisTier::LibraryOnly => t.vibe_mood_loosen_short(),
                AudioAnalysisTier::BasicAudio | AudioAnalysisTier::FullAudio => t.vibe_mood_widen_short(),
            }
            .to_string(),
        ),
        MoodStage::EmptyLibrary => (
            t.vibe_mood_empty_library().to_string(),
            t.vibe_mood_fill_library_short().to_string(),
        ),
    };
    Words {
        title,
        line,
        warns: matches!(stage, MoodStage::FirstFailed(_) | MoodStage::Stale { .. }),
        busy: matches!(stage, MoodStage::Checking | MoodStage::Updating { .. }),
        offline: false,
    }
}

/// Width inside the panel at its narrowest.
const PANEL_INSIDE: f32 = 282.0;

fn panel_words(stage: MoodStage, tier: AudioAnalysisTier, t: Translator) -> Words {
    let mut words = bar_words(stage, tier, t);
    // A title of two lines leaves room for one line below it.
    let two_lines = text_width(&words.title, 20.0) * 1.02 > PANEL_INSIDE;
    match stage {
        MoodStage::Updating { last } => {
            words.title = t.vibe_mood_updating().to_string();
            words.line = last_preview(last, t);
        }
        MoodStage::Stale { last, why: NoAnswer::Failed } => {
            let last = last_preview(last, t);
            match (two_lines, last.is_empty()) {
                (true, true) => {}
                (true, false) => words.line = last,
                (false, true) => words.line = t.vibe_mood_preview_failed().to_string(),
                (false, false) => {
                    words.line = format!("{} {last}.", t.vibe_mood_preview_failed());
                }
            }
        }
        MoodStage::Match { count, total } => {
            let share = share_percent(count, total);
            match count {
                1 => {}
                _ if count > u32::from(MOOD_PLAY_LIMIT) => {
                    words.line = t.vibe_mood_share_plays_up_to(share, MOOD_PLAY_LIMIT);
                }
                _ => words.line = t.vibe_mood_share_plays_all(share),
            }
        }
        MoodStage::NoMatch => match tier {
            AudioAnalysisTier::FullAudio => words.line = t.vibe_mood_widen().to_string(),
            AudioAnalysisTier::LibraryOnly => words.line = t.vibe_mood_loosen().to_string(),
            // There is no Feel to take off.
            AudioAnalysisTier::BasicAudio => {}
        },
        MoodStage::EmptyLibrary if !two_lines => {
            words.line = t.vibe_mood_fill_library().to_string();
        }
        MoodStage::Checking
        | MoodStage::FirstFailed(_)
        | MoodStage::Stale { .. }
        | MoodStage::EmptyLibrary => {}
    }
    words
}

/// What a screen reader hears once a change has settled.
pub(super) fn spoken_result(stage: MoodStage, tier: AudioAnalysisTier, t: Translator) -> String {
    let words = panel_words(stage, tier, t);
    match (words.busy, words.line.is_empty()) {
        (true, _) => String::new(),
        (false, true) => words.title,
        (false, false) => format!("{}. {}", words.title, words.line),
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

fn cloud(size: u32) -> Element {
    rsx! {
        IconCloudOff { size, class: "inline align-[-3px] mr-[2px] text-beet-text-secondary".to_string() }
    }
}

#[component]
fn MainButton(
    action: MainAction,
    /// It stays, but an answer has to come first.
    held: bool,
    wide: bool,
    class: String,
    mut place: PressPlace,
    on_play: EventHandler<()>,
    on_retry: EventHandler<()>,
    on_reset: EventHandler<()>,
    on_go_online: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let (look, able, name) = match action {
        MainAction::Play { starting, .. } if starting => (
            format!("{SOLID} cursor-default"),
            false,
            t.vibe_mood_starting(),
        ),
        MainAction::Play { ready, .. } => (
            if ready {
                format!("{SOLID} hover:brightness-105 cursor-pointer")
            } else {
                format!("{SOLID} opacity-40 cursor-not-allowed")
            },
            ready,
            t.vibe_mood_play_mix(),
        ),
        MainAction::Retry { .. } | MainAction::Reset | MainAction::GoOnline => (
            if held {
                "border border-beet-border-default bg-beet-surface-high text-beet-text-primary opacity-50 cursor-wait".into()
            } else {
                "border border-beet-border-default bg-beet-surface-high text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer".into()
            },
            !held,
            match action {
                MainAction::Reset => t.vibe_mood_reset_filters(),
                MainAction::GoOnline => t.player_go_online(),
                MainAction::Retry { keeps_filters: true } if wide => t.vibe_mood_retry_filters(),
                _ => t.vibe_mood_retry(),
            },
        ),
        MainAction::Wait | MainAction::None => ("invisible".into(), false, t.vibe_mood_play_mix()),
    };
    let starting = matches!(action, MainAction::Play { starting: true, .. });
    let recovers =
        matches!(action, MainAction::Retry { .. } | MainAction::Reset | MainAction::GoOnline);
    let icon = match action {
        MainAction::Retry { .. } | MainAction::Reset => rsx! { IconRefreshCw { size: 16 } },
        MainAction::GoOnline => rsx! { IconGlobe { size: 16 } },
        _ => rsx! { IconPlay { size: 16, filled: true } },
    };
    rsx! {
        button {
            r#type: "button",
            "data-testid": "mood-main",
            aria_label: "{name}",
            title: if wide { None } else { Some(name) },
            aria_busy: starting || held,
            aria_disabled: !able,
            class: "{PLAY_PILL} {look} {class}",
            onclick: move |_| {
                if !place.press() || !able {
                    return;
                }
                match action {
                    MainAction::Play { .. } => on_play.call(()),
                    MainAction::Retry { .. } => on_retry.call(()),
                    MainAction::Reset => on_reset.call(()),
                    MainAction::GoOnline => on_go_online.call(()),
                    MainAction::Wait | MainAction::None => {}
                }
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
fn SaveButton(
    editing: bool,
    ready: bool,
    shown: bool,
    wide: bool,
    mut place: PressPlace,
    on_save: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let name = if editing { t.vibe_mood_update_living_mix() } else { t.vibe_mood_save_living_mix() };
    let shape = if wide {
        "w-full h-[40px] px-[10px] border border-beet-border-default bg-beet-surface-high"
    } else {
        "size-[48px] bg-beet-surface-highest"
    };
    let look = match (shown, ready) {
        (false, _) => "invisible",
        (true, true) => "text-beet-text-primary hover:brightness-125 cursor-pointer",
        (true, false) => "text-beet-text-disabled cursor-not-allowed",
    };
    rsx! {
        button {
            r#type: "button",
            "data-testid": "mood-save",
            aria_label: "{name}",
            title: if wide { None } else { Some(name) },
            aria_disabled: if ready { "false" } else { "true" },
            class: "shrink-0 rounded-full inline-flex items-center justify-center gap-[8px] text-[14px] font-semibold leading-[20px] transition-[color,filter] {shape} {look}",
            onclick: move |_| {
                if place.press() && ready {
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
    pub library_songs: Option<u32>,
    /// What the filters on this page can be, and with it what can be advised.
    pub tier: AudioAnalysisTier,
    pub starting: Option<StartedWith>,
    pub editing: bool,
    pub on_play: EventHandler<()>,
    pub on_retry: EventHandler<()>,
    pub on_reset: EventHandler<()>,
    pub on_go_online: EventHandler<()>,
    pub on_save: EventHandler<()>,
}

impl MoodResultProps {
    /// Only what can be played can be saved, and not while it is starting.
    pub(super) fn can_save(&self) -> bool {
        self.stage.playable() && self.starting != Some(StartedWith::PlayMix)
    }
}

/// Sides of the bar and the gap before its last button.
const BAR_AROUND: f32 = 28.0 + 8.0;
/// The save button and the gap before it.
const SAVE_ROOM: f32 = 48.0 + 8.0;
/// The gap, the spinner or cloud beside a title.
const BESIDE_TITLE: f32 = 5.0 + 18.0;

/// The room `words` need: the title on `lines` lines, the line below it on one.
fn words_width(words: &Words, lines: u8) -> f32 {
    let beside = if words.busy || words.offline { BESIDE_TITLE } else { 0.0 };
    let title = if lines == 1 { text_width(&words.title, 17.0) } else { two_line_width(&words.title, 17.0) };
    (title * 1.02 + beside).max(text_width(&words.line, 13.0) * 1.02)
}

/// Numbers with as many digits as the library has songs, for both endings of the word after them. A
/// library counts as one of thousands until its size is known.
fn counts_like(library_songs: Option<u32>) -> [u32; 2] {
    let digits = library_songs.unwrap_or(2_384).to_string().len().clamp(3, 7);
    // Wide digits. Beside a one there would be too little room for the others.
    let few = 4_644_844 % 10_u32.pow(digits as u32);
    [few, few + 3]
}

/// From which width of the bar its main button has room for its words beside everything the bar can
/// say with that button. It depends on the language and the size of the library alone, so the button
/// keeps its shape whatever matches. No count is longer than the library.
fn pill_threshold(action: MainAction, library_songs: Option<u32>, t: Translator) -> f32 {
    let pill = |words: &str| 56.0 + text_width(words, 14.0);
    let tier = AudioAnalysisTier::FullAudio;
    let room = |stages: &[MoodStage], lines: u8| {
        stages
            .iter()
            .map(|stage| words_width(&bar_words(*stage, tier, t), lines))
            .fold(0.0, f32::max)
    };
    let [few, many] = counts_like(library_songs);
    let (words, button) = match action {
        MainAction::Play { .. } => (
            SAVE_ROOM
                + room(
                    &[
                        MoodStage::Match { count: 42, total: few },
                        MoodStage::Match { count: few, total: few },
                        MoodStage::Match { count: many, total: many },
                        MoodStage::Updating { last: few },
                    ],
                    1,
                ),
            pill(t.vibe_mood_play_mix()).max(pill(t.vibe_mood_starting())),
        ),
        MainAction::Reset => (
            room(&[MoodStage::NoMatch], 2)
                .max(words_width(&bar_words(MoodStage::NoMatch, AudioAnalysisTier::LibraryOnly, t), 2)),
            pill(t.vibe_mood_reset_filters()),
        ),
        MainAction::GoOnline => (
            room(&[MoodStage::FirstFailed(NoAnswer::OfflineOnly)], 2),
            pill(t.player_go_online()),
        ),
        MainAction::Retry { .. } | MainAction::Wait | MainAction::None => (
            room(
                &[
                    MoodStage::FirstFailed(NoAnswer::Failed),
                    MoodStage::FirstFailed(NoAnswer::SignedOut),
                    MoodStage::Stale { last: 142, why: NoAnswer::Failed },
                    MoodStage::EmptyLibrary,
                ],
                2,
            ),
            pill(t.vibe_mood_retry()),
        ),
    };
    BAR_AROUND + words + button
}

/// The result on a narrow window, pinned to the end of the page.
#[component]
pub(super) fn MoodBar(props: MoodResultProps) -> Element {
    let t = use_i18n();
    let words = bar_words(props.stage, props.tier, t);
    let (action, held) = use_standing(MainAction::of(props.stage, props.starting));
    let plays = matches!(action, MainAction::Play { .. });
    let from = pill_threshold(action, props.library_songs, t);
    // Play mix comes where Reset filters and Retry stood, and Save where the wider ones began.
    let place = use_press_place();
    rsx! {
        div { class: "beet-mood-bar lg:hidden", "data-testid": "mood-bar",
            style {
                "@container mood-bar (max-width:{from:.1}px){{.beet-mood-bar .beet-mood-pill{{aspect-ratio:1;padding:0}}.beet-mood-bar .beet-mood-pill svg{{width:18px;height:18px}}.beet-mood-bar .beet-mood-pill-words{{display:none}}.beet-mood-bar .beet-mood-pill-icon{{display:block}}}}"
            }
            div { class: "beet-mood-bar-row flex items-center gap-[8px] h-[72px] border-t border-beet-border-default bg-beet-surface-high",
                div { class: "min-w-0 flex-1",
                    p { class: if words.warns { "text-[17px] font-bold leading-[22px] text-beet-gold" } else { "text-[17px] font-bold leading-[22px] text-beet-text-primary" },
                        if words.offline {
                            {cloud(18)}
                            " "
                        }
                        "{words.title}"
                        if words.busy {
                            " "
                            {spinner(14)}
                        }
                    }
                    // Empty for a single song, whose count stays on its line all the same.
                    if !words.line.is_empty() || !words.warns {
                        p { class: "h-[17px] text-[13px] leading-[17px] truncate text-beet-text-secondary", "{words.line}" }
                    }
                }
                if plays {
                    SaveButton {
                        editing: props.editing,
                        ready: props.can_save(),
                        shown: true,
                        wide: false,
                        place,
                        on_save: props.on_save,
                    }
                }
                MainButton {
                    action,
                    held,
                    wide: false,
                    class: "beet-mood-pill min-h-[48px] min-w-[48px]",
                    place,
                    on_play: props.on_play,
                    on_retry: props.on_retry,
                    on_reset: props.on_reset,
                    on_go_online: props.on_go_online,
                }
            }
        }
    }
}

/// The result on a wide window, above the examples in the same card.
#[component]
pub(super) fn MoodPanel(props: MoodResultProps) -> Element {
    let t = use_i18n();
    let words = panel_words(props.stage, props.tier, t);
    let (action, held) = use_standing(MainAction::of(props.stage, props.starting));
    let counts = matches!(props.stage, MoodStage::Match { .. });
    let (main_place, save_place) = (use_press_place(), use_press_place());
    let title_class = match (counts, words.warns) {
        (true, _) => "text-[24px] tracking-[-0.02em] text-beet-text-primary",
        (false, true) => "text-[20px] text-beet-gold",
        (false, false) => "text-[20px] text-beet-text-primary",
    };
    rsx! {
        div { class: "hidden lg:block", "data-testid": "mood-panel",
            div { class: "h-[72px]",
                p { class: "min-h-[31px] pt-[2.5px] text-[24px] font-bold leading-[26px]",
                    if words.offline {
                        {cloud(20)}
                        " "
                    }
                    span { class: "{title_class}", "{words.title}" }
                    if words.busy {
                        " "
                        {spinner(18)}
                    }
                }
                p { class: "text-[13px] leading-[18px] line-clamp-2 text-beet-text-secondary", "{words.line}" }
            }
            div { class: "mt-[16px] grid grid-cols-1 gap-[8px]",
                MainButton {
                    action,
                    held,
                    wide: true,
                    class: "w-full",
                    place: main_place,
                    on_play: props.on_play,
                    on_retry: props.on_retry,
                    on_reset: props.on_reset,
                    on_go_online: props.on_go_online,
                }
                SaveButton {
                    editing: props.editing,
                    ready: props.can_save(),
                    shown: action != MainAction::None,
                    wide: true,
                    place: save_place,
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
        MoodStage::NoMatch | MoodStage::FirstFailed(_) | MoodStage::EmptyLibrary => "invisible",
    };
    let all_shown = matches!(stage, MoodStage::Match { count, .. } if count as usize <= SAMPLE_ROWS);
    rsx! {
        div { class: "lg:mt-[16px] {look}", "data-testid": "mood-samples",
            h3 { class: "h-[32px] text-[14px] font-semibold leading-[20px] text-beet-text-secondary",
                if waiting {
                    span { class: "beet-mood-blank w-[96px] h-[12px]" }
                } else {
                    if all_shown {
                        "{t.vibe_mood_in_this_mix()}"
                    } else {
                        "{t.vibe_mood_samples()}"
                    }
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
    let now = try_use_player().map(|player| player.song_in_player(&song.song_id)).unwrap_or_default();
    rsx! {
        li { class: "border-t border-beet-border-subtle",
            button {
                r#type: "button",
                aria_label: "{t.vibe_mood_play_title(&title)}",
                aria_disabled: if ready { "false" } else { "true" },
                class: "group grid grid-cols-[40px_minmax(0,1fr)_auto] items-center gap-x-[12px] w-full h-[55px] rounded-[8px] text-left",
                class: if ready { "cursor-pointer" } else { "cursor-default" },
                onclick: move |_| {
                    if ready {
                        on_play.call(song.clone());
                    }
                },
                span { class: "relative size-[40px] rounded-[6px] overflow-hidden",
                    CoverImage { src: cover, alt: "", kind: ArtFallbackKind::Track, icon_size: 16 }
                    CoverSign { now, can_play: ready }
                }
                span { class: "min-w-0",
                    span {
                        class: "block truncate text-[14px] font-semibold leading-[18px]",
                        class: if now.is_here() { "text-beet-leaf-text" } else { "text-beet-text-primary" },
                        "{title}"
                    }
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

    const FULL: AudioAnalysisTier = AudioAnalysisTier::FullAudio;
    const LANGUAGES: [Locale; 5] = [Locale::En, Locale::De, Locale::Fr, Locale::Es, Locale::Ru];

    #[test]
    fn only_a_settled_count_can_be_played() {
        let ready = MainAction::Play { ready: true, starting: false };
        let found = MoodStage::Match { count: 142, total: 2_384 };
        assert_eq!(MainAction::of(found, None), ready);
        assert_ne!(MainAction::of(found, Some(StartedWith::PlayMix)), ready);
        for stage in [
            MoodStage::Checking,
            MoodStage::FirstFailed(NoAnswer::Failed),
            MoodStage::Updating { last: 142 },
            MoodStage::Stale { last: 142, why: NoAnswer::Failed },
            MoodStage::NoMatch,
            MoodStage::EmptyLibrary,
        ] {
            assert_ne!(MainAction::of(stage, None), ready, "{stage:?}");
        }
    }

    #[test]
    fn a_mix_started_on_a_mood_card_leaves_play_mix_as_it_is() {
        for stage in [MoodStage::Match { count: 142, total: 2_384 }, MoodStage::Updating { last: 142 }] {
            let card = MainAction::of(stage, Some(StartedWith::MoodCard));
            assert_eq!(card, MainAction::of(stage, None));
            let bar = MainAction::of(stage, Some(StartedWith::PlayMix));
            assert_eq!(bar, MainAction::Play { ready: false, starting: true });
        }
    }

    #[test]
    fn play_mix_goes_away_while_the_first_answer_is_asked_for_again() {
        for (ready, starting) in [(true, false), (false, true), (false, false)] {
            assert_eq!(MainAction::Play { ready, starting }.held_back(), MainAction::None);
        }
        assert_eq!(MainAction::Reset.held_back(), MainAction::Reset);
    }

    #[test]
    fn every_reason_for_no_answer_has_its_own_words_and_its_own_way_on() {
        let first = MoodStage::FirstFailed;
        let later = |why| MoodStage::Stale { last: 142, why };
        let action = |stage| MainAction::of(stage, None);
        assert_eq!(action(first(NoAnswer::Failed)), MainAction::Retry { keeps_filters: false });
        assert_eq!(action(later(NoAnswer::Failed)), MainAction::Retry { keeps_filters: true });
        assert_eq!(action(first(NoAnswer::SignedOut)), MainAction::Retry { keeps_filters: false });
        assert_eq!(action(MoodStage::EmptyLibrary), MainAction::Retry { keeps_filters: false });
        for stage in [first, later] {
            assert_eq!(action(stage(NoAnswer::OfflineOnly)), MainAction::GoOnline);
            assert_eq!(action(stage(NoAnswer::NoServer)), MainAction::None);
        }
        for locale in LANGUAGES {
            let t = Translator(locale);
            let words = |why| bar_words(first(why), FULL, t);
            let offline = words(NoAnswer::OfflineOnly);
            assert!(offline.offline && !offline.warns);
            let titles = [
                words(NoAnswer::Failed).title,
                words(NoAnswer::SignedOut).title,
                offline.title,
                words(NoAnswer::NoServer).title,
                bar_words(MoodStage::EmptyLibrary, FULL, t).title,
                bar_words(MoodStage::NoMatch, FULL, t).title,
            ];
            let different: std::collections::HashSet<_> = titles.iter().collect();
            assert_eq!(different.len(), titles.len(), "{locale:?}: {titles:?}");
        }
        let line = bar_words(first(NoAnswer::NoServer), FULL, Translator(Locale::En)).line;
        assert!(line.contains("Settings"));
    }

    #[test]
    fn the_words_say_how_much_will_play() {
        let t = Translator(Locale::En);
        let many = MoodStage::Match { count: 142, total: 2_384 };
        assert_eq!(bar_words(many, FULL, t).title, "142 songs match");
        assert_eq!(songs_match(2384, t), "2,384 songs match");
        assert_eq!(last_preview(2384, Translator(Locale::De)), "Letzte Vorschau: 2.384 Titel");
        assert_eq!(bar_words(many, FULL, t).line, "Plays up to 50");
        assert_eq!(panel_words(many, FULL, t).line, "5% of your library. Plays up to 50.");
        let few = MoodStage::Match { count: 9, total: 2_384 };
        assert_eq!(bar_words(few, FULL, t).line, "Plays all of them");
        assert_eq!(panel_words(few, FULL, t).line, "<1% of your library. Plays all of them.");
        let stale = MoodStage::Stale { last: 142, why: NoAnswer::Failed };
        assert_eq!(
            panel_words(stale, FULL, t).line,
            "The preview could not load. Last preview: 142 songs."
        );
        assert_eq!(
            panel_words(stale, FULL, Translator(Locale::Ru)).title,
            Translator(Locale::Ru).vibe_mood_changes_kept()
        );
    }

    #[test]
    fn one_song_is_not_called_all_of_them() {
        for locale in LANGUAGES {
            let one = MoodStage::Match { count: 1, total: 2_384 };
            for words in [bar_words, panel_words] {
                assert_eq!(words(one, FULL, Translator(locale)).line, "", "{locale:?}");
            }
            assert!(!spoken_result(one, FULL, Translator(locale)).contains('.'));
        }
    }

    #[test]
    fn advice_names_only_what_this_library_offers() {
        let t = Translator(Locale::En);
        let line = |tier| panel_words(MoodStage::NoMatch, tier, t).line;
        assert!(line(FULL).contains("range") && line(FULL).contains("feel"));
        assert!(line(AudioAnalysisTier::BasicAudio).contains("range"));
        assert!(!line(AudioAnalysisTier::BasicAudio).contains("feel"));
        let metadata = [panel_words, bar_words]
            .map(|words| words(MoodStage::NoMatch, AudioAnalysisTier::LibraryOnly, t).line);
        for line in metadata {
            assert!(!line.contains("range") && !line.contains("feel"), "{line}");
            assert!(line.contains("style") && line.contains("era"), "{line}");
        }
    }

    #[test]
    fn nothing_is_spoken_while_a_count_is_on_its_way() {
        let t = Translator(Locale::En);
        assert_eq!(spoken_result(MoodStage::Checking, FULL, t), "");
        assert_eq!(spoken_result(MoodStage::Updating { last: 142 }, FULL, t), "");
        assert!(spoken_result(MoodStage::NoMatch, FULL, t).starts_with("No songs match."));
    }

    #[test]
    fn play_mix_keeps_its_words_from_the_usual_phone_width() {
        let ready = MainAction::Play { ready: true, starting: false };
        let from = |locale, songs| pill_threshold(ready, songs, Translator(locale));
        for locale in [Locale::En, Locale::Fr] {
            assert!(from(locale, Some(42_384)) < 390.0, "{locale:?}: {}", from(locale, Some(42_384)));
        }
        // Two languages have room for them beside the counts of a small library only.
        for (locale, fits, too_many) in [(Locale::Es, 2_384, 42_384), (Locale::De, 384, 2_384)] {
            let widths = (from(locale, Some(fits)), from(locale, Some(too_many)));
            assert!(widths.0 < 390.0 && widths.1 > 390.0, "{locale:?}: {widths:?}");
        }
        assert!(from(Locale::Ru, Some(384)) > 390.0);
        for locale in LANGUAGES {
            assert_eq!(from(locale, None), from(locale, Some(2_384)));
        }
    }

    #[test]
    fn every_count_stays_on_its_line_beside_a_button_with_words() {
        let ready = MainAction::Play { ready: true, starting: false };
        for locale in LANGUAGES {
            let t = Translator(locale);
            let button = 56.0 + text_width(t.vibe_mood_play_mix(), 14.0);
            for library in [9, 99, 999, 9_999, 99_999, 999_999] {
                let room = pill_threshold(ready, Some(library), t) - BAR_AROUND - SAVE_ROOM - button;
                // The widest numbers are a four and noughts.
                let widest = [1, 4, 7, 40, 44, 400, 404, 4_000, 4_004, 40_000, 40_004, 400_000, 400_004];
                for count in widest.into_iter().filter(|count| *count <= library) {
                    let title = songs_match(count, t);
                    assert!(text_width(&title, 17.0) <= room, "{locale:?}, {library}: {title}");
                }
            }
        }
    }

    #[test]
    fn everything_the_panel_says_fits_above_its_buttons() {
        let lines = |words: &str, size: f32| match words {
            "" => 0,
            _ if text_width(words, size) <= PANEL_INSIDE => 1,
            _ if two_line_width(words, size) <= PANEL_INSIDE => 2,
            _ => 3,
        };
        for locale in LANGUAGES {
            let t = Translator(locale);
            let retry = t.vibe_mood_retry_filters();
            assert!(24.0 + text_width(retry, 14.0) * 1.02 <= PANEL_INSIDE, "{retry}");
            for tier in [FULL, AudioAnalysisTier::BasicAudio, AudioAnalysisTier::LibraryOnly] {
                let mut stages = vec![MoodStage::Checking, MoodStage::NoMatch, MoodStage::EmptyLibrary];
                for why in [
                    NoAnswer::Failed,
                    NoAnswer::SignedOut,
                    NoAnswer::OfflineOnly,
                    NoAnswer::NoServer,
                ] {
                    stages.push(MoodStage::FirstFailed(why));
                    stages.extend([0, 142, 12_385].map(|last| MoodStage::Stale { last, why }));
                }
                for count in [0, 1, 42, 142, 2_385, 12_385] {
                    stages.push(MoodStage::Updating { last: count });
                    stages.push(MoodStage::Match { count: count.max(1), total: 12_385 });
                }
                for stage in stages {
                    let words = panel_words(stage, tier, t);
                    let size = if matches!(stage, MoodStage::Match { .. }) { 24.0 } else { 20.0 };
                    let (title, line) = (lines(&words.title, size * 1.02), lines(&words.line, 13.0));
                    let fits = matches!((title, line), (1, 0..=2) | (2, 0..=1));
                    assert!(fits, "{locale:?} {stage:?}: {} / {}", words.title, words.line);
                }
            }
        }
    }

    #[test]
    fn a_count_of_nothing_is_not_named() {
        for locale in LANGUAGES {
            let t = Translator(locale);
            for words in [bar_words, panel_words] {
                let updating = words(MoodStage::Updating { last: 0 }, FULL, t);
                assert!(updating.busy && updating.line.is_empty(), "{locale:?}: {}", updating.line);
                let stale = words(MoodStage::Stale { last: 0, why: NoAnswer::Failed }, FULL, t);
                assert!(!stale.line.is_empty() && !stale.line.contains('0'), "{locale:?}: {}", stale.line);
            }
        }
        let stale = MoodStage::Stale { last: 0, why: NoAnswer::Failed };
        assert_eq!(panel_words(stale, FULL, Translator(Locale::En)).line, "The preview could not load.");
    }

    #[test]
    fn beside_a_button_with_words_nothing_the_bar_says_is_cut() {
        for locale in LANGUAGES {
            let t = Translator(locale);
            for stage in [
                MoodStage::Match { count: 142, total: 2_384 },
                MoodStage::Updating { last: 142 },
                MoodStage::Stale { last: 142, why: NoAnswer::Failed },
                MoodStage::FirstFailed(NoAnswer::Failed),
                MoodStage::FirstFailed(NoAnswer::SignedOut),
                MoodStage::FirstFailed(NoAnswer::OfflineOnly),
                MoodStage::NoMatch,
                MoodStage::EmptyLibrary,
            ] {
                let action = MainAction::of(stage, None);
                let button = match action {
                    MainAction::Play { .. } => SAVE_ROOM + 56.0 + text_width(t.vibe_mood_play_mix(), 14.0),
                    MainAction::Reset => 56.0 + text_width(t.vibe_mood_reset_filters(), 14.0),
                    MainAction::GoOnline => 56.0 + text_width(t.player_go_online(), 14.0),
                    _ => 56.0 + text_width(t.vibe_mood_retry(), 14.0),
                };
                let room = pill_threshold(action, Some(2_384), t) - BAR_AROUND - button;
                let words = bar_words(stage, FULL, t);
                assert!(two_line_width(&words.title, 17.0) <= room, "{locale:?}: {}", words.title);
                assert!(text_width(&words.line, 13.0) <= room, "{locale:?}: {}", words.line);
            }
        }
    }
}
