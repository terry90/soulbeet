//! The box that finds and adds missing covers and lyrics. Every state writes into the same frame:
//! a title, a row for covers and one for lyrics, a sentence and a button.

use std::cell::Cell;
use std::rc::Rc;

use dioxus::prelude::*;
use shared::library_care::{
    BackfillJobState, BackfillJobStatus, CareAsset, LibraryAuditSummary, DEFAULT_BACKFILL_LIMIT,
};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, ChangingWords, Checkbox, IconCheck,
    IconChevronRight, IconDisc3, IconMic2, IconMoreHorizontal, MenuTriggerRef, StudioMenu,
};

pub(super) const TITLE_ID: &str = "care-box-title";
const FIRST_CHOICE_ID: &str = "care-choice-covers";
pub(super) const DOTS_ID: &str = "care-box-menu";

/// Something for covers and for lyrics each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Pair<T> {
    pub covers: T,
    pub lyrics: T,
}

impl<T> Pair<T> {
    pub fn get_mut(&mut self, asset: CareAsset) -> &mut T {
        match asset {
            CareAsset::Artwork => &mut self.covers,
            CareAsset::Lyrics => &mut self.lyrics,
        }
    }
}

impl Pair<bool> {
    pub const BOTH: Self = Self {
        covers: true,
        lyrics: true,
    };

    pub fn any(self) -> bool {
        self.covers || self.lyrics
    }

    /// The word for what is on, or for both where nothing is.
    fn word<W>(self, both: W, covers: W, lyrics: W) -> W {
        match (self.covers, self.lyrics) {
            (true, false) => covers,
            (false, true) => lyrics,
            _ => both,
        }
    }
}

/// Albums without a cover and songs without lyrics.
pub(super) type Gaps = Pair<usize>;

impl Gaps {
    /// What a scan found, less what a run added since it was made.
    pub fn after(summary: &LibraryAuditSummary, added: Gaps) -> Self {
        Self {
            covers: summary.missing_cover_art.saturating_sub(added.covers),
            lyrics: summary.missing_lyrics.saturating_sub(added.lyrics),
        }
    }

    pub fn none(self) -> bool {
        self.covers == 0 && self.lyrics == 0
    }

    fn open(self) -> Pair<bool> {
        Pair {
            covers: self.covers > 0,
            lyrics: self.lyrics > 0,
        }
    }
}

/// What the box is about.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Facts {
    /// None while the library was never read.
    pub gaps: Option<Gaps>,
    /// Why the last scan gave no counts.
    pub scan_failed: Option<String>,
    pub scanning: bool,
    pub chosen: Pair<bool>,
    /// The listener opened "Replace existing files".
    pub replacing: bool,
    /// A run under way, or one that ended and whose result is still to be read.
    pub run: Option<BackfillJobStatus>,
    /// Why the last request about a run failed.
    pub refused: Option<String>,
    /// A run was asked for and has not answered.
    pub starting: bool,
    /// The frame was seen, so it stays when nothing is missing any more.
    pub seen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    Find,
    Stop,
    SeeSongs,
    ScanAgain,
    Review,
}

impl Act {
    fn look(self) -> ButtonVariant {
        match self {
            Act::Find | Act::Review => ButtonVariant::Primary,
            _ => ButtonVariant::Secondary,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shown {
    title: String,
    /// The title is good news.
    done: bool,
    /// The two rows are choices to make, or not now, or only counts.
    choices: Option<bool>,
    counts: Option<Gaps>,
    ticked: Pair<bool>,
    note: String,
    gold: bool,
    progress: Option<(usize, usize)>,
    /// The button, and whether it can be pressed.
    act: Option<(Act, bool)>,
    act_words: &'static str,
    /// The button was pressed and works on it.
    busy: bool,
    /// The songs a run found nothing for can be read.
    songs_in_menu: bool,
    menu: bool,
    title_only: bool,
}

impl Shown {
    pub fn act(&self) -> Option<Act> {
        self.act.map(|(act, _)| act)
    }

    /// Read out by a screen reader when it changes. Each checked song would be too much.
    fn spoken(&self) -> String {
        match self.progress {
            Some(_) if !self.gold => self.title.clone(),
            _ if self.gold || self.done => format!("{}. {}", self.title, self.note),
            _ => String::new(),
        }
    }
}

impl Facts {
    /// What "Find & add" would look for: never what is complete.
    pub fn wanted(&self) -> Pair<bool> {
        let open = self.gaps.unwrap_or_default().open();
        Pair {
            covers: self.chosen.covers && open.covers,
            lyrics: self.chosen.lyrics && open.lyrics,
        }
    }

    pub fn show(&self, t: Translator) -> Shown {
        let running = self.run.as_ref().filter(|run| !run.state.is_terminal());
        let mut shown = match (&self.run, running) {
            (_, Some(run)) => self.working(run, t),
            _ if self.replacing => self.replace(t),
            (Some(run), _) => self.result(run, t),
            _ => self.choose(t),
        };
        if let Some(reason) = &self.refused {
            (shown.note, shown.gold) = (reason.clone(), true);
        }
        if self.starting && shown.act() == Some(Act::Find) {
            (shown.busy, shown.act_words) = (true, t.care_starting());
        }
        shown
    }

    fn choose(&self, t: Translator) -> Shown {
        let wanted = self.wanted();
        let complete = self.gaps.is_some_and(Gaps::none) && self.scan_failed.is_none();
        let mut shown = Shown {
            title: t.care_missing_title().to_string(),
            done: false,
            choices: Some(!self.starting),
            counts: self.gaps,
            ticked: wanted,
            note: self.hint(t),
            gold: false,
            progress: None,
            act: Some((Act::Find, wanted.any() && !self.starting)),
            act_words: wanted.word(
                t.care_find_add(),
                t.care_find_add_covers(),
                t.care_find_add_lyrics(),
            ),
            busy: false,
            songs_in_menu: false,
            menu: true,
            title_only: false,
        };
        if self.gaps.is_none() {
            // Not known yet: ticked as it will be, and held back.
            shown.ticked = self.chosen;
            shown.choices = Some(false);
        }
        if let Some(reason) = &self.scan_failed {
            shown.note = reason.clone();
            shown.gold = true;
            shown.act = Some((Act::ScanAgain, !self.scanning));
            shown.busy = self.scanning;
            shown.act_words = if self.scanning {
                t.care_scanning()
            } else {
                t.downloads_try_again()
            };
        }
        if complete {
            shown.title = t.care_complete().to_string();
            shown.done = true;
            shown.choices = None;
            shown.note = String::new();
            shown.act = None;
            shown.title_only = !self.seen;
        }
        shown
    }

    fn hint(&self, t: Translator) -> String {
        let gaps = self.gaps.unwrap_or_default();
        let wanted = self.wanted();
        let of = |on: bool, count: usize| if on { count } else { 0 };
        if of(wanted.covers, gaps.covers) + of(wanted.lyrics, gaps.lyrics) > DEFAULT_BACKFILL_LIMIT
        {
            t.care_add_hint_limit(DEFAULT_BACKFILL_LIMIT)
        } else {
            t.care_add_hint().to_string()
        }
    }

    fn replace(&self, t: Translator) -> Shown {
        Shown {
            title: t.care_replace_title().to_string(),
            done: false,
            choices: Some(true),
            counts: None,
            ticked: self.chosen,
            note: t.care_replace_hint().to_string(),
            gold: false,
            progress: None,
            act: Some((Act::Review, self.chosen.any())),
            act_words: self.chosen.word(
                t.care_review_files(),
                t.care_review_covers(),
                t.care_review_lyrics(),
            ),
            busy: false,
            songs_in_menu: false,
            menu: false,
            title_only: false,
        }
    }

    /// A run under way.
    fn working(&self, run: &BackfillJobStatus, t: Translator) -> Shown {
        let what = looks_for(run);
        let title = if run.replacing {
            what.word(
                t.care_replacing_both(),
                t.care_replacing_covers(),
                t.care_replacing_lyrics(),
            )
        } else {
            what.word(
                t.care_adding_both(),
                t.care_adding_covers(),
                t.care_adding_lyrics(),
            )
        };
        let note = if run.state == BackfillJobState::Scanning {
            t.care_updating_library().to_string()
        } else if run.stopping {
            t.care_stopping().to_string()
        } else if run.replacing {
            t.care_files_checked(run.total as u64, run.processed)
        } else {
            t.care_songs_checked(run.total as u64, run.processed)
        };
        Shown {
            title: title.to_string(),
            choices: if run.replacing { None } else { Some(false) },
            counts: self.gaps.filter(|_| !run.replacing),
            ticked: what,
            note,
            progress: Some((run.processed, run.total)),
            act: Some((
                Act::Stop,
                run.state == BackfillJobState::Running && !run.stopping,
            )),
            act_words: t.care_stop(),
            menu: false,
            ..self.replace(t)
        }
    }

    /// A run that ended, until its listener moves on.
    fn result(&self, run: &BackfillJobStatus, t: Translator) -> Shown {
        let gaps = self.gaps.unwrap_or_default();
        let missed = Gaps {
            covers: run.artwork_not_found,
            lyrics: run.lyrics_not_found,
        };
        let has_songs = !run.missed.is_empty();
        let whole = run.state == BackfillJobState::Completed;
        let (note, gold) = match run.state {
            BackfillJobState::Cancelled => (t.care_run_stopped().to_string(), true),
            BackfillJobState::Failed => (t.care_run_failed().to_string(), true),
            _ if run.errors > 0 && run.replacing => {
                let kept = run.errors + run.kept_changed;
                (t.care_replace_failed_n(kept as u64), true)
            }
            _ if run.errors > 0 => (t.care_n_failed(run.errors as u64), true),
            _ if run.kept_changed > 0 => (t.care_replace_kept_n(run.kept_changed as u64), true),
            _ if run.kept_better > 0 => {
                let kept = run.kept_better + run.artwork_not_found + run.lyrics_not_found;
                (t.care_replace_better_n(kept as u64), false)
            }
            _ if run.waiting > 0 => (t.care_n_left(run.waiting as u64), false),
            _ if !missed.none() => (not_found(missed, t), false),
            _ if gaps.none() && !run.replacing => (t.care_complete().to_string(), false),
            _ => (String::new(), false),
        };
        let looked_for = looks_for(run);
        let open = gaps.open();
        // Something is left that this run did not look for or did not reach.
        let more = !whole
            || run.errors > 0
            || run.waiting > 0
            || (open.covers && (run.replacing || !looked_for.covers))
            || (open.lyrics && (run.replacing || !looked_for.lyrics));
        let wanted = self.wanted();
        let act = if more && !gaps.none() {
            Some((Act::Find, wanted.any() && !self.starting))
        } else {
            has_songs.then_some((Act::SeeSongs, true))
        };
        let choose = self.choose(t);
        Shown {
            title: match whole {
                true => changed(run, t),
                false => t.care_missing_title().to_string(),
            },
            done: whole && run.artwork_written + run.lyrics_written > 0,
            choices: match act {
                Some((Act::Find, _)) => Some(!self.starting),
                _ => None,
            },
            counts: self.gaps,
            ticked: wanted,
            note,
            gold,
            progress: None,
            act_words: match act {
                Some((Act::SeeSongs, _)) => t.care_see_songs(),
                _ => choose.act_words,
            },
            busy: false,
            songs_in_menu: has_songs && !matches!(act, Some((Act::SeeSongs, _))),
            act,
            menu: true,
            title_only: false,
        }
    }
}

/// An older server does not say what a run looks for.
fn looks_for(run: &BackfillJobStatus) -> Pair<bool> {
    Pair {
        covers: run.artwork,
        lyrics: run.lyrics,
    }
}

/// What a finished run changed.
fn changed(run: &BackfillJobStatus, t: Translator) -> String {
    let (covers, lyrics) = (run.artwork_written as u64, run.lyrics_written as u64);
    match (run.replacing, covers, lyrics) {
        (false, 0, 0) => t.care_added_none().to_string(),
        (false, _, 0) => t.care_added_covers(covers),
        (false, 0, _) => t.care_added_lyrics(lyrics),
        (false, ..) => t.care_added_both(t.care_n_covers(covers), t.care_n_lyrics(lyrics)),
        (true, 0, 0) => t.care_replaced_none().to_string(),
        (true, _, 0) => t.care_replaced_covers(covers),
        (true, 0, _) => t.care_replaced_lyrics(lyrics),
        (true, ..) => t.care_replaced_both(t.care_n_covers(covers), t.care_n_lyrics(lyrics)),
    }
}

fn not_found(missed: Gaps, t: Translator) -> String {
    let covers = t.care_covers_for(missed.covers as u64);
    let lyrics = t.care_lyrics_for(missed.lyrics as u64);
    match (missed.covers, missed.lyrics) {
        (_, 0) => t.care_not_found_one(covers),
        (0, _) => t.care_not_found_one(lyrics),
        _ => t.care_not_found_both(covers, lyrics),
    }
}

/// Every word the button can say, so that it has one width.
fn button_words(t: Translator) -> Vec<String> {
    [
        t.care_find_add(),
        t.care_find_add_covers(),
        t.care_find_add_lyrics(),
        t.care_stop(),
        t.care_see_songs(),
        t.downloads_try_again(),
        t.care_scanning(),
        t.care_starting(),
    ]
    .map(str::to_string)
    .to_vec()
}

pub(super) const ROW: &str = "relative isolate flex items-center gap-[12px] w-full min-h-[56px] py-[7px] text-left border-b border-beet-border-subtle before:absolute before:-z-10 before:inset-y-0 before:-inset-x-[8px] before:rounded-[8px]";
pub(super) const ROW_ACTIVE: &str =
    "cursor-pointer hover:before:bg-beet-surface-high/45 before:transition-colors";
pub(super) const ROW_NAME: &str =
    "flex-1 min-w-0 text-[15px] leading-[20px] font-medium text-beet-text-primary [overflow-wrap:anywhere]";
pub(super) const ROW_COUNT: &str = "shrink-0 text-[13px] leading-[18px] tabular-nums";

/// `dimmed` are counts that a scan under way is about to replace.
#[component]
pub(super) fn GapBox(
    shown: Shown,
    dimmed: bool,
    on_choose: EventHandler<CareAsset>,
    on_act: EventHandler<Act>,
    on_replace: EventHandler<bool>,
    on_songs: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut menu_open = use_signal(|| false);
    let mut dots = use_signal(|| None::<MenuTriggerRef>);
    let reviewing = shown.act() == Some(Act::Review);
    use_effect(use_reactive(&shown.menu, move |there| {
        if !there {
            menu_open.set(false);
        }
    }));
    let had_button = use_hook(|| Rc::new(Cell::new(false)));
    use_effect(use_reactive(&shown.act.is_some(), move |has_button| {
        if had_button.replace(has_button) && !has_button {
            catch_focus(TITLE_ID);
        }
    }));

    let row = |asset: CareAsset| {
        let (id, name, on, count) = match asset {
            CareAsset::Artwork => (
                FIRST_CHOICE_ID,
                t.care_covers(),
                shown.ticked.covers,
                shown
                    .counts
                    .map(|c| (c.covers, t.library_album_count(c.covers as u64))),
            ),
            CareAsset::Lyrics => (
                "care-choice-lyrics",
                t.care_lyrics(),
                shown.ticked.lyrics,
                shown
                    .counts
                    .map(|c| (c.lyrics, t.care_n_songs(c.lyrics as u64))),
            ),
        };
        // A row that is complete has nothing to choose.
        let free =
            shown.choices == Some(true) && (reviewing || count.as_ref().is_some_and(|c| c.0 > 0));
        let tone = match &count {
            Some((0, _)) => "text-beet-text-tertiary",
            _ => "text-beet-text-secondary",
        };
        rsx! {
            label {
                class: "{ROW} has-[:focus-visible]:before:shadow-[var(--beet-focus-ring)]",
                class: if free { "{ROW_ACTIVE}" },
                if shown.choices.is_some() {
                    input {
                        id,
                        r#type: "checkbox",
                        class: "sr-only",
                        checked: on,
                        disabled: !free,
                        aria_describedby: count.is_some().then(|| format!("{id}-count")),
                        onchange: move |_| on_choose.call(asset),
                    }
                    span { class: if !free { "opacity-50" }, Checkbox { is_selected: on } }
                } else {
                    span { class: "text-beet-text-secondary",
                        if asset == CareAsset::Artwork {
                            IconDisc3 { size: 20 }
                        } else {
                            IconMic2 { size: 20 }
                        }
                    }
                }
                span { class: ROW_NAME, "{name}" }
                if let Some((_, count)) = count {
                    span {
                        id: "{id}-count",
                        class: "{ROW_COUNT} {tone} transition-opacity",
                        class: if dimmed { "opacity-70" },
                        "{count}"
                    }
                }
            }
        }
    };
    let part = |done: usize, total: usize| (done as f64 / total.max(1) as f64 * 100.0).min(100.0);

    rsx! {
        section {
            aria_labelledby: TITLE_ID,
            class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle pt-[8px] px-[14px] md:px-[16px]",
            class: if shown.title_only { "pb-[8px]" } else { "pb-[14px] md:pb-[16px]" },
            div { class: "flex items-center gap-[8px] min-h-[44px]",
                if shown.done {
                    // Its ink starts on the line of the icons below, the title on that of their names.
                    IconCheck { size: 20, class: "mr-[4px] -translate-x-[2px] text-beet-leaf-text" }
                }
                h3 {
                    id: TITLE_ID,
                    tabindex: "-1",
                    class: "flex-1 min-w-0 outline-none text-[16px] leading-[22px] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                    "{shown.title}"
                }
                if shown.menu {
                    div { class: "relative shrink-0 -mr-[15px] md:-mr-[9px]",
                        button {
                            id: DOTS_ID,
                            r#type: "button",
                            class: "w-[44px] h-[44px] md:w-[32px] md:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                            aria_label: t.search_more_options(),
                            aria_haspopup: "menu",
                            aria_expanded: menu_open(),
                            onmounted: move |e| dots.set(Some(MenuTriggerRef(e.data()))),
                            onclick: move |_| menu_open.toggle(),
                            IconMoreHorizontal { size: 18 }
                        }
                        if menu_open() {
                            StudioMenu {
                                aria_label: t.search_more_options(),
                                trigger_el: dots(),
                                on_close: move |_| menu_open.set(false),
                                if shown.songs_in_menu {
                                    MenuItem {
                                        label: t.care_see_songs(),
                                        on_press: move |_| {
                                            menu_open.set(false);
                                            on_songs.call(());
                                        },
                                    }
                                }
                                MenuItem {
                                    label: t.care_replace_title(),
                                    on_press: move |_| {
                                        menu_open.set(false);
                                        on_replace.call(true);
                                        focus_soon(FIRST_CHOICE_ID);
                                    },
                                }
                            }
                        }
                    }
                }
            }
            if !shown.title_only {
                {row(CareAsset::Artwork)}
                div { class: "relative",
                    {row(CareAsset::Lyrics)}
                    if let Some((done, total)) = shown.progress {
                        div {
                            class: "absolute inset-x-0 -bottom-[2px] h-[4px] rounded-[2px] bg-beet-surface-highest overflow-hidden",
                            role: "progressbar",
                            aria_label: "{shown.title}",
                            aria_valuemin: "0",
                            aria_valuemax: "{total}",
                            aria_valuenow: "{done}",
                            aria_valuetext: "{shown.note}",
                            div {
                                class: "h-full rounded-[2px] bg-beet-leaf-solid transition-[width] duration-300",
                                style: "width: {part(done, total):.1}%",
                            }
                        }
                    }
                }
                p {
                    class: "mt-[12px] min-h-[36px] text-[13px] leading-[18px]",
                    class: if shown.gold { "text-beet-gold" } else { "text-beet-text-secondary" },
                    ChangingWords {
                        words: vec![t.care_add_hint().to_string(), t.care_replace_hint().to_string()],
                        showing: shown.note.clone(),
                        align: "justify-items-start",
                    }
                }
                div { class: "mt-[12px] min-h-[44px] flex justify-end gap-[8px]",
                    if reviewing {
                        button {
                            r#type: "button",
                            class: "{button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill)} max-md:px-[12px]",
                            onclick: move |_| {
                                on_replace.call(false);
                                focus_soon(DOTS_ID);
                            },
                            "{t.modal_cancel()}"
                        }
                    }
                    if let Some((act, free)) = shown.act {
                        button {
                            id: "care-box-act",
                            r#type: "button",
                            // One weight and one border for both looks, or its edge would move.
                            class: "{button_classes(act.look(), ButtonSize::Lg, ButtonShape::Pill)} font-semibold! max-md:flex-1 aria-disabled:cursor-default",
                            class: if act.look() == ButtonVariant::Primary { "border border-transparent" },
                            class: if reviewing { "max-md:px-[12px]" },
                            class: if !free && !shown.busy { "opacity-50" },
                            // Not `disabled`, which would drop the keyboard focus.
                            aria_disabled: !free,
                            aria_busy: shown.busy,
                            onclick: move |_| {
                                if free {
                                    on_act.call(act);
                                }
                            },
                            // The arrow stands beside its word, not after the room for the longest one.
                            span { class: "grid min-w-0 place-items-center *:col-start-1 *:row-start-1",
                                ChangingWords {
                                    words: if reviewing {
                                        vec![
                                            t.care_review_files().to_string(),
                                            t.care_review_covers().to_string(),
                                            t.care_review_lyrics().to_string(),
                                        ]
                                    } else {
                                        button_words(t)
                                    },
                                    working: shown.busy.then(|| shown.act_words.to_string()),
                                    showing: if act == Act::SeeSongs { "" } else { shown.act_words },
                                }
                                if act == Act::SeeSongs {
                                    span { class: "inline-flex items-center gap-[4px]",
                                        "{shown.act_words}"
                                        IconChevronRight { size: 16 }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            p { class: "sr-only", role: "status", "{shown.spoken()}" }
        }
    }
}

#[component]
fn MenuItem(label: &'static str, on_press: EventHandler) -> Element {
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            tabindex: "-1",
            class: "w-full min-h-[44px] flex items-center p-[10px] rounded-[8px] text-left text-[14px] font-medium leading-[20px] text-beet-text-primary hover:bg-beet-surface-highest focus:bg-beet-surface-highest transition-colors cursor-pointer",
            onclick: move |_| on_press.call(()),
            "{label}"
        }
    }
}

/// Moves the focus to an element that the current change is about to draw.
pub(super) fn focus_soon(id: &str) {
    document::eval(&format!(
        r#"requestAnimationFrame(() => document.getElementById("{id}")?.focus({{ preventScroll: true }}))"#
    ));
}

/// Takes the focus if the current change removes what had it.
pub(super) fn catch_focus(id: &str) {
    document::eval(&format!(
        r#"requestAnimationFrame(() => {{
            if (!document.activeElement || document.activeElement === document.body)
                document.getElementById("{id}")?.focus({{ preventScroll: true }});
        }})"#
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::library_care::BackfillEntrySummary;
    use soulbeet_i18n::Locale;

    const EN: Translator = Translator(Locale::En);

    fn gaps(covers: usize, lyrics: usize) -> Gaps {
        Gaps { covers, lyrics }
    }

    fn facts(found: Option<Gaps>, run: Option<BackfillJobStatus>) -> Facts {
        Facts {
            gaps: found,
            scan_failed: None,
            scanning: false,
            chosen: Pair::BOTH,
            replacing: false,
            run,
            refused: None,
            starting: false,
            seen: true,
        }
    }

    fn run(state: BackfillJobState) -> BackfillJobStatus {
        BackfillJobStatus {
            processed: 3,
            total: 8,
            artwork: true,
            lyrics: true,
            ..crate::components::library_care::page_tests::run("job", state)
        }
    }

    fn song(title: &str) -> BackfillEntrySummary {
        BackfillEntrySummary {
            song_id: title.into(),
            title: title.into(),
            artist: "Hollow Pines".into(),
            album: "Night Garden".into(),
            artwork_status: None,
            lyrics_status: None,
            synced_lyrics: None,
            note: None,
        }
    }

    #[test]
    fn only_what_is_missing_is_ticked_and_named_on_the_button() {
        for (found, ticked, words) in [
            (gaps(3, 12), (true, true), "Find & add"),
            (gaps(3, 0), (true, false), "Find & add covers"),
            (gaps(0, 12), (false, true), "Find & add lyrics"),
        ] {
            let shown = facts(Some(found), None).show(EN);
            assert_eq!((shown.ticked.covers, shown.ticked.lyrics), ticked);
            assert_eq!(shown.act_words, words);
            assert_eq!(shown.act, Some((Act::Find, true)));
            assert_eq!(shown.note, EN.care_add_hint());
        }
        let nothing_chosen = Facts {
            chosen: Pair::default(),
            ..facts(Some(gaps(3, 12)), None)
        };
        assert_eq!(nothing_chosen.show(EN).act, Some((Act::Find, false)));
    }

    #[test]
    fn a_long_list_says_how_many_songs_one_run_checks() {
        let many = facts(Some(gaps(40, 90)), None);
        assert!(many.show(EN).note.contains("100"));
        let only_covers = Facts {
            chosen: Pair {
                covers: true,
                lyrics: false,
            },
            ..many
        };
        assert_eq!(only_covers.show(EN).note, EN.care_add_hint());
    }

    #[test]
    fn a_complete_library_is_one_line_unless_the_frame_was_seen() {
        let seen = facts(Some(gaps(0, 0)), None);
        let shown = seen.show(EN);
        assert_eq!(shown.title, EN.care_complete());
        assert_eq!(shown.act, None);
        assert!(shown.done && !shown.title_only);
        assert!(
            Facts {
                seen: false,
                ..seen
            }
            .show(EN)
            .title_only
        );
    }

    #[test]
    fn an_unread_library_is_held_back_and_a_failed_scan_can_be_repeated() {
        let unread = facts(None, None);
        let shown = unread.show(EN);
        assert_eq!((shown.counts, shown.choices), (None, Some(false)));
        assert_eq!(shown.act, Some((Act::Find, false)));

        let failed = Facts {
            scan_failed: Some("No answer.".into()),
            ..unread
        };
        let shown = failed.show(EN);
        assert_eq!((shown.note.as_str(), shown.gold), ("No answer.", true));
        assert_eq!(shown.act, Some((Act::ScanAgain, true)));
    }

    #[test]
    fn a_run_under_way_only_offers_to_stop() {
        let mut now = run(BackfillJobState::Running);
        let shown = facts(Some(gaps(3, 12)), Some(now.clone())).show(EN);
        assert_eq!(shown.title, "Adding covers & lyrics");
        assert_eq!(shown.note, "3 of 8 songs checked");
        assert_eq!(shown.act, Some((Act::Stop, true)));
        assert_eq!((shown.choices, shown.menu), (Some(false), false));

        now.stopping = true;
        let shown = facts(Some(gaps(3, 12)), Some(now)).show(EN);
        assert_eq!(shown.note, "Stopping...");
        assert_eq!(shown.act, Some((Act::Stop, false)));

        let scanning = run(BackfillJobState::Scanning);
        let shown = facts(Some(gaps(3, 12)), Some(scanning)).show(EN);
        assert_eq!(shown.note, "Updating your library...");
        assert_eq!(shown.act, Some((Act::Stop, false)));
    }

    #[test]
    fn a_result_says_what_was_added_and_what_was_not_found() {
        let mut done = BackfillJobStatus {
            artwork_written: 2,
            lyrics_written: 9,
            artwork_not_found: 1,
            lyrics_not_found: 3,
            missed: vec![song("Low Tide")],
            ..run(BackfillJobState::Completed)
        };
        let shown = facts(Some(gaps(1, 3)), Some(done.clone())).show(EN);
        assert_eq!(shown.title, "Added 2 covers and lyrics for 9 songs");
        assert_eq!(
            shown.note,
            "We couldn’t find a cover for 1 album or lyrics for 3 songs."
        );
        assert_eq!(shown.act, Some((Act::SeeSongs, true)));
        assert!(shown.done && !shown.gold && !shown.songs_in_menu);

        // Songs no run looked at yet come first.
        done.waiting = 40;
        let shown = facts(Some(gaps(1, 43)), Some(done)).show(EN);
        assert_eq!(shown.note, "40 songs are left to check.");
        assert_eq!(shown.act, Some((Act::Find, true)));
        assert!(shown.songs_in_menu);
    }

    #[test]
    fn a_run_that_did_not_finish_says_that_its_work_stays() {
        for (state, note) in [
            (BackfillJobState::Cancelled, EN.care_run_stopped()),
            (BackfillJobState::Failed, EN.care_run_failed()),
        ] {
            let shown = facts(Some(gaps(3, 12)), Some(run(state))).show(EN);
            assert_eq!((shown.note.as_str(), shown.gold), (note, true));
            assert_eq!(shown.act, Some((Act::Find, true)));
            assert!(!shown.done);
        }
    }

    #[test]
    fn files_that_were_kept_are_never_called_replaced() {
        let kept = BackfillJobStatus {
            replacing: true,
            lyrics: false,
            artwork_written: 1,
            kept_changed: 2,
            ..run(BackfillJobState::Completed)
        };
        let shown = facts(Some(gaps(0, 0)), Some(kept.clone())).show(EN);
        assert_eq!(shown.title, "Replaced 1 cover");
        assert_eq!(
            shown.note,
            "2 files changed after your review and were kept."
        );
        assert!(shown.gold);

        let failed_too = BackfillJobStatus {
            errors: 1,
            ..kept.clone()
        };
        assert_eq!(
            facts(Some(gaps(0, 0)), Some(failed_too)).show(EN).note,
            "3 files couldn’t be replaced and were kept."
        );

        let poorer = BackfillJobStatus {
            kept_changed: 0,
            kept_better: 2,
            artwork_not_found: 1,
            ..kept.clone()
        };
        let shown = facts(Some(gaps(0, 0)), Some(poorer)).show(EN);
        assert_eq!(shown.note, "No better version was found for 3 files.");
        assert!(!shown.gold);

        let none = BackfillJobStatus {
            artwork_written: 0,
            ..kept
        };
        let shown = facts(Some(gaps(0, 0)), Some(none)).show(EN);
        assert_eq!(shown.title, EN.care_replaced_none());
        assert!(!shown.done);
    }

    #[test]
    fn replacing_starts_with_a_review_and_not_with_a_run() {
        let replacing = Facts {
            replacing: true,
            ..facts(Some(gaps(0, 0)), None)
        };
        let shown = replacing.show(EN);
        assert_eq!(shown.act, Some((Act::Review, true)));
        assert_eq!(shown.act_words, "Review files");
        assert_eq!(shown.note, EN.care_replace_hint());
    }

    #[test]
    fn a_refusal_is_said_whether_something_runs_or_not() {
        let refused = Facts {
            refused: Some("The server is busy.".into()),
            ..facts(Some(gaps(3, 12)), None)
        };
        let shown = refused.show(EN);
        assert_eq!(
            (shown.note.as_str(), shown.gold),
            ("The server is busy.", true)
        );
        let working = Facts {
            run: Some(run(BackfillJobState::Running)),
            ..refused
        };
        let shown = working.show(EN);
        assert_eq!(
            (shown.note.as_str(), shown.gold),
            ("The server is busy.", true)
        );
        assert_eq!(shown.progress, Some((3, 8)));
        assert!(shown.spoken().contains("The server is busy."));
    }
}
