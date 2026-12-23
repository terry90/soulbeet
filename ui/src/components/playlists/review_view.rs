//! The parts of a playlist review. They bring no side margin: each takes the one of the window
//! or card it stands in.

use dioxus::prelude::*;
use shared::playlist_import::{ImportMatchStatus, ImportPreviewTrack, ImportRefusal};
use soulbeet_i18n::{use_i18n, Translator};

use super::import_calls::ImportFailure;
use super::import_review::{totals_of, Blocker, PlaylistReview, RefusedSong, ReviewStage, Totals};
use crate::{ChangingWords, Checkbox, FieldLook, TextInput};

const TOTALS_ID: &str = "playlist-import-totals";
const NOTE: &str = "text-[13px] leading-[18px] [overflow-wrap:anywhere]";
const MAIN_BUTTON: &str = "w-full min-h-[44px] px-[16px] rounded-full inline-flex items-center justify-center gap-[8px] text-[14px] font-semibold tabular-nums transition-[filter,background-color,color]";
const READY: &str = "bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 cursor-pointer";
const NOT_READY: &str = "bg-beet-surface-high text-beet-text-tertiary cursor-not-allowed";
const BUSY: &str = "bg-beet-leaf-solid text-beet-leaf-ink cursor-progress";
const QUIET: &str = "min-h-[44px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors";

/// How bad a line above the button is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Plain,
    /// The listener can do something about it.
    ToDo,
    Failed,
}

impl Tone {
    fn class(self) -> &'static str {
        match self {
            Self::Plain => "text-beet-text-secondary",
            Self::ToDo => "text-beet-gold",
            Self::Failed => "text-beet-crimson-text",
        }
    }
}

fn totals_line(t: Translator, totals: Totals) -> String {
    let mut parts = Vec::new();
    if totals.in_library > 0 {
        parts.push(t.playlists_review_total_library(totals.in_library));
    }
    if totals.to_download > 0 {
        parts.push(t.playlists_review_total_download(totals.to_download));
    }
    if totals.to_check > 0 {
        parts.push(t.playlists_review_total_possible(totals.to_check as u64));
    }
    if totals.unchecked > 0 {
        parts.push(t.playlists_review_total_unchecked(totals.unchecked as u64));
    }
    parts.join(" · ")
}

/// What stands in the way, its tone, and whether looking again can help.
fn blocker_line(t: Translator, blocker: Blocker, library: Option<String>) -> (String, Tone, bool) {
    let away = || t.playlists_review_library_away().to_string();
    let (line, again) = match blocker {
        Blocker::Offline => (t.playlists_review_offline().to_string(), false),
        Blocker::LibraryUnchecked => (library.unwrap_or_else(away), true),
        Blocker::Folder => (t.playlists_folder_missing_banner().to_string(), true),
        Blocker::Name => (t.playlists_enter_name().to_string(), false),
        Blocker::NameTaken => (t.playlists_review_name_taken().to_string(), false),
        Blocker::NoSongs => (t.playlists_select_one_track().to_string(), false),
    };
    (line, Tone::ToDo, again)
}

/// Where the songs come from, that a long playlist was cut, and the way one step back. Takes
/// focus when it comes, which is when the link is looked up and its field goes.
#[component]
pub fn ReviewSource(
    review: PlaylistReview,
    /// Goes back to the link.
    #[props(default)]
    on_back: Option<EventHandler>,
) -> Element {
    let t = use_i18n();
    let (line, cut) = match review.preview.read().as_ref() {
        Some(preview) => {
            let count = preview.tracks.len() as u64;
            let songs = t.playlists_review_songs(count);
            let cut = preview.truncated_note.as_ref();
            (
                format!("{} · {songs}", preview.platform.display_name()),
                cut.map(|_| t.playlists_review_first_songs(count)),
            )
        }
        None => (review.link.read().clone(), None),
    };
    let to_result = use_callback(move |()| review.back_to_result());
    let back = match review.stage() {
        ReviewStage::Reading => on_back,
        ReviewStage::Choosing => on_back.filter(|_| !review.locked()),
        ReviewStage::Refused => Some(to_result),
        ReviewStage::Importing | ReviewStage::Result | ReviewStage::Retrying => None,
    };
    rsx! {
        div { class: "flex items-center justify-between gap-[12px] text-[13px] leading-[18px]",
            p {
                class: "min-w-0 truncate text-beet-text-tertiary tabular-nums outline-none",
                tabindex: "-1",
                onmounted: move |line| async move {
                    // A result has a line of its own that takes it.
                    if review.result.peek().is_none() {
                        _ = line.set_focus(true).await;
                    }
                },
                "{line}"
            }
            if let Some(back) = back {
                // Its target starts where the one of Close ends and reaches into the margin below.
                button {
                    r#type: "button",
                    class: "relative z-[5] shrink-0 font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors after:absolute after:-inset-x-[8px] after:top-[6px] after:h-[44px]",
                    onclick: move |_| back.call(()),
                    "{t.modal_back()}"
                }
            }
        }
        if let Some(cut) = cut {
            p { class: "pr-[64px] {NOTE} tabular-nums text-beet-text-tertiary", "{cut}" }
        }
    }
}

/// The name and the songs, then what became of them.
#[component]
pub fn ReviewBody(review: PlaylistReview) -> Element {
    match review.stage() {
        ReviewStage::Reading => rsx! {
            NameField { review }
            GreyRows { review }
        },
        ReviewStage::Choosing | ReviewStage::Importing => rsx! {
            NameField { review }
            Songs { review }
        },
        ReviewStage::Result => rsx! { ResultView { review } },
        ReviewStage::Refused | ReviewStage::Retrying => rsx! { RefusedSongs { review } },
    }
}

#[component]
fn NameField(review: PlaylistReview) -> Element {
    let t = use_i18n();
    let reading = review.stage() == ReviewStage::Reading;
    let blocker = review.blocker().filter(|_| !reading);
    let wrong = matches!(blocker, Some(Blocker::Name | Blocker::NameTaken));
    let name = review.name.read().clone();
    rsx! {
        div { class: "flex flex-col gap-[4px]",
            label {
                r#for: "playlist-import-name",
                class: "text-[13px] leading-[18px] text-beet-text-secondary",
                "{t.playlists_name_label()}"
            }
            TextInput {
                id: "playlist-import-name",
                look: FieldLook::Tall,
                placeholder: if reading { "" } else { t.playlists_name_placeholder() },
                disabled: review.locked(),
                invalid: wrong,
                described_by: wrong.then(|| TOTALS_ID.to_string()),
                value: name,
                oninput: move |name: String| review.rename(name),
            }
        }
    }
}

const COUNT_ROW: &str = "flex items-center justify-between gap-[12px] min-h-[44px] mt-[8px] border-b border-beet-border-subtle";

/// How many are picked, and the one button that picks all or none.
#[component]
fn CountRow(review: PlaylistReview, picked: usize) -> Element {
    let t = use_i18n();
    let (clear, all) = (t.playlists_review_clear(), t.playlists_review_select_all());
    rsx! {
        div { class: COUNT_ROW,
            p { class: "text-[14px] leading-[20px] font-semibold tabular-nums text-beet-text-primary",
                "{t.playlists_review_selected(picked as u64)}"
            }
            button {
                r#type: "button",
                class: "{QUIET} text-[13px] aria-disabled:opacity-45 aria-disabled:cursor-default",
                aria_disabled: review.locked(),
                onclick: move |_| review.toggle_all(),
                ChangingWords {
                    words: vec![clear.to_string(), all.to_string()],
                    showing: if picked > 0 { clear } else { all },
                    align: "items-center justify-items-end",
                }
            }
        }
    }
}

#[component]
fn GreyRows(review: PlaylistReview) -> Element {
    rsx! {
        div { aria_hidden: true, onclick: move |_| review.press_before_rows(),
            div { class: COUNT_ROW,
                span { class: "h-[12px] w-[88px] rounded-[4px] bg-beet-surface-high" }
            }
            for (row, width) in ["w-[45%]", "w-[60%]", "w-[38%]", "w-[52%]", "w-[42%]"].into_iter().enumerate() {
                div {
                    key: "{row}",
                    class: "flex items-center gap-[12px] h-[56px] border-b border-beet-border-subtle last:border-b-0 motion-safe:animate-pulse",
                    span { class: "h-[20px] w-[20px] rounded-[6px] bg-beet-surface-high" }
                    div { class: "flex flex-1 flex-col gap-[8px]",
                        span { class: "h-[12px] {width} rounded-[4px] bg-beet-surface-high" }
                        span { class: "h-[10px] w-[28%] rounded-[4px] bg-beet-surface-high" }
                    }
                }
            }
        }
    }
}

/// How a song's row reads: what importing does with it.
fn state_of(t: Translator, track: &ImportPreviewTrack) -> (&'static str, &'static str) {
    match track.match_status {
        _ if track.lookup_failed => (t.playlists_review_state_unchecked(), "text-beet-gold"),
        ImportMatchStatus::InLibrary => (t.playlists_review_state_library(), "text-beet-leaf-text"),
        ImportMatchStatus::Fuzzy => (t.playlists_review_state_match(), "text-beet-gold"),
        ImportMatchStatus::Missing => (
            t.playlists_review_state_download(),
            "text-beet-text-secondary",
        ),
    }
}

#[component]
fn Songs(review: PlaylistReview) -> Element {
    let t = use_i18n();
    let chosen = review.chosen.read();
    let locked = review.locked();
    rsx! {
        CountRow { review, picked: chosen.len() }
        ul { class: "@container",
            for track in review.preview.read().iter().flat_map(|p| &p.tracks) {
                SongRow {
                    key: "{track.index}",
                    title: track.title.clone(),
                    artist: track.artist.clone(),
                    state: state_of(t, track),
                    note: (track.match_status == ImportMatchStatus::Fuzzy && !track.lookup_failed)
                        .then(|| t.playlists_review_match_note(track.matched_label.as_deref().unwrap_or("?"))),
                    ticked: Some(chosen.contains(&track.index)),
                    locked,
                    review,
                    at: track.index,
                }
            }
        }
    }
}

/// One song. The whole row ticks it; without a tick it only tells.
#[component]
fn SongRow(
    title: String,
    artist: String,
    #[props(default)] state: Option<(&'static str, &'static str)>,
    #[props(default)] note: Option<String>,
    ticked: Option<bool>,
    locked: bool,
    review: PlaylistReview,
    /// What names it among the ticks of the review.
    at: usize,
) -> Element {
    let text = rsx! {
        div { class: "grid flex-1 min-w-0 gap-x-[12px] @min-[300px]:grid-cols-[minmax(0,1fr)_auto]",
            div { class: "min-w-0 [overflow-wrap:anywhere]",
                p { class: "text-[15px] leading-[20px] font-semibold text-beet-text-primary line-clamp-2", "{title}" }
                p { class: "text-[13px] leading-[18px] text-beet-text-tertiary line-clamp-2", "{artist}" }
            }
            if let Some((word, color)) = state {
                p { class: "text-[13px] leading-[18px] font-medium {color} @min-[300px]:col-start-2 @min-[300px]:row-start-1 @min-[300px]:row-span-2 @min-[300px]:self-center",
                    "{word}"
                }
            }
            if let Some(note) = note {
                p { class: "min-w-0 {NOTE} text-beet-gold @min-[300px]:col-start-1 @min-[300px]:row-start-2", "{note}" }
            }
        }
    };
    const ROW: &str = "flex items-center gap-[12px] min-h-[56px] py-[8px]";
    rsx! {
        li { class: "border-b border-beet-border-subtle last:border-b-0",
            if let Some(ticked) = ticked {
                label { class: "{ROW} relative cursor-pointer has-[:disabled]:cursor-default rounded-[8px] has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-beet-leaf-solid has-[:focus-visible]:-outline-offset-2",
                    input {
                        r#type: "checkbox",
                        // It stands in the middle of its row. Only the keyboard brings it clear of the fades: a press must not scroll.
                        class: "sr-only focus-visible:scroll-mt-[90px] focus-visible:scroll-mb-[110px]",
                        checked: ticked,
                        disabled: locked,
                        onclick: move |press| {
                            if !review.press_row() {
                                press.prevent_default();
                            }
                        },
                        onchange: move |_| review.toggle(at),
                    }
                    span { class: if locked { "shrink-0 opacity-45" } else { "shrink-0" },
                        Checkbox { is_selected: ticked }
                    }
                    {text}
                }
            } else {
                div { class: ROW, {text} }
            }
        }
    }
}

/// The line that takes focus once an import ended, so that it is read out.
#[component]
fn Heading(children: Element) -> Element {
    rsx! {
        h3 {
            class: "text-[15px] leading-[20px] font-semibold tabular-nums text-beet-text-primary outline-none",
            tabindex: "-1",
            // For a window that opens with it.
            autofocus: true,
            onmounted: move |heading| async move {
                _ = heading.set_focus(true).await;
            },
            {children}
        }
    }
}

#[component]
fn ResultView(review: PlaylistReview) -> Element {
    let t = use_i18n();
    let result = review.result.read();
    let Some(result) = result.as_ref() else {
        return rsx! {};
    };
    let heading = match result.started() {
        0 => t.playlists_review_none_started().to_string(),
        started => t.playlists_review_started(result.total() as u64, started),
    };
    let mut facts = Vec::new();
    if result.owned > 0 {
        facts.push(t.playlists_review_fact_library(result.owned));
    }
    if result.queued > 0 {
        facts.push(t.playlists_review_fact_queued(result.queued));
    }
    if result.running > 0 {
        facts.push(t.playlists_review_fact_running(result.running as u64));
    }
    let refused = result.refused as u64;
    let mut hint = Vec::new();
    if !result.refused_songs.is_empty() {
        hint.push(t.playlists_review_refused_hint(refused));
    }
    if result.queued + result.running > 0 {
        hint.push(t.playlists_review_others_continue().to_string());
    }
    rsx! {
        Heading { "{heading}" }
        if !facts.is_empty() {
            p { class: "mt-[4px] {NOTE} tabular-nums text-beet-text-secondary", "{facts.join(\" · \")}" }
        }
        if refused > 0 {
            div { class: "mt-[16px] p-[14px] rounded-[12px] border border-beet-border-default bg-beet-surface",
                p { class: "text-[13px] leading-[18px] font-semibold tabular-nums text-beet-gold",
                    "{t.playlists_review_refused(refused)}"
                }
                if !hint.is_empty() {
                    p { class: "mt-[4px] {NOTE} text-beet-text-secondary", "{hint.join(\" \")}" }
                }
                if !result.refused_songs.is_empty() {
                    button {
                        r#type: "button",
                        class: "{MAIN_BUTTON} {READY} mt-[12px]",
                        onclick: move |_| review.open_refused(),
                        "{t.playlists_review_open_refused(refused)}"
                    }
                }
            }
        }
    }
}

fn reason_of(t: Translator, song: &RefusedSong) -> &'static str {
    match song.reason {
        ImportRefusal::DownloadLimit => t.playlists_review_reason_limit(),
        ImportRefusal::LibraryCheck => t.playlists_review_reason_library(),
        ImportRefusal::Other => t.playlists_review_reason_other(),
    }
}

#[component]
fn RefusedSongs(review: PlaylistReview) -> Element {
    let t = use_i18n();
    let result = review.result.read();
    let Some(result) = result.as_ref() else {
        return rsx! {};
    };
    let again = review.again.read();
    let locked = review.locked();
    let can_retry = result.can_retry();
    let gone = if can_retry {
        ""
    } else {
        t.playlists_review_retry_gone()
    };
    rsx! {
        // Comes anew when the button goes that had focus.
        for can_retry in [can_retry] {
            Heading { key: "{can_retry}", "{t.playlists_review_refused(result.refused as u64)}" }
        }
        p { role: "status", class: "{NOTE} text-beet-crimson-text not-empty:mt-[4px]", {gone} }
        if can_retry {
            CountRow { review, picked: again.len() }
        }
        ul { class: "@container",
            for song in &result.refused_songs {
                SongRow {
                    key: "{song.position}",
                    title: song.track.title.clone(),
                    artist: song.track.artist.clone(),
                    note: reason_of(t, song).to_string(),
                    ticked: song.can_retry.then(|| again.contains(&song.position)),
                    locked,
                    review,
                    at: song.position,
                }
            }
        }
    }
}

/// The totals and the one button, or the way out once the import ended.
#[component]
pub fn ReviewFoot(
    review: PlaylistReview,
    on_done: EventHandler,
    #[props(default)] on_view_activity: Option<EventHandler>,
) -> Element {
    let t = use_i18n();
    let retries = (review.result.read().as_ref()).is_some_and(|result| result.can_retry());
    match review.stage() {
        ReviewStage::Reading | ReviewStage::Choosing | ReviewStage::Importing => {
            rsx! { ImportFoot { review, on_done } }
        }
        ReviewStage::Refused | ReviewStage::Retrying if retries => {
            rsx! { RetryFoot { review } }
        }
        _ => rsx! {
            div { class: "flex items-center justify-between gap-[12px]",
                button {
                    r#type: "button",
                    class: "{QUIET} text-[14px]",
                    onclick: move |_| on_done.call(()),
                    "{t.modal_done()}"
                }
                if let Some(on_view_activity) = on_view_activity {
                    button {
                        r#type: "button",
                        class: "min-h-[44px] px-[20px] rounded-full border border-beet-border-default bg-beet-surface-high text-[14px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                        onclick: move |_| on_view_activity.call(()),
                        "{t.playlists_view_activity()}"
                    }
                }
            }
        },
    }
}

/// One line above the button, as high as the longest of `all`, so that no change moves the list
/// or the button.
#[component]
fn Line(
    review: PlaylistReview,
    all: Vec<String>,
    text: String,
    tone: Tone,
    /// Ends with a button that looks at the library and the folder again.
    #[props(default)]
    again: bool,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "grid {NOTE} tabular-nums",
            for line in all {
                p { key: "{line}", class: "[grid-area:1/1] invisible", aria_hidden: true, "{line}" }
            }
            p {
                id: TOTALS_ID,
                role: "status",
                aria_live: "polite",
                class: "[grid-area:1/1] self-center {tone.class()}",
                "{text}"
                if again {
                    " "
                    button {
                        r#type: "button",
                        class: "relative font-semibold text-beet-text-primary underline underline-offset-2 cursor-pointer after:absolute after:-inset-x-[8px] after:-inset-y-[13px]",
                        onclick: move |_| review.check_again(),
                        "{t.playlists_review_check_again()}"
                    }
                }
            }
        }
    }
}

#[component]
fn ImportFoot(review: PlaylistReview, on_done: EventHandler) -> Element {
    let t = use_i18n();
    let stage = review.stage();
    let chosen = review.chosen.read();
    let preview = review.preview.read();
    let tracks = preview.as_ref().map_or(&[][..], |p| &p.tracks);
    let totals = totals_line(t, totals_of(tracks, &chosen));
    let trouble = *review.trouble.read();
    let library = review.library_notice();
    let blocker = (review.blocker()).filter(|_| stage == ReviewStage::Choosing);
    let checking = stage == ReviewStage::Reading || review.is_checking();

    let again = t.playlists_review_check_again();
    let all: Vec<String> = [
        Blocker::Offline,
        Blocker::LibraryUnchecked,
        Blocker::Folder,
        Blocker::Name,
        Blocker::NameTaken,
        Blocker::NoSongs,
    ]
    .into_iter()
    .map(|blocker| match blocker_line(t, blocker, library.clone()) {
        (line, _, true) => format!("{line} {again}"),
        (line, ..) => line,
    })
    .chain([
        t.playlists_review_no_answer().to_string(),
        t.playlists_review_already_there().to_string(),
        t.playlists_review_failed().to_string(),
        t.errors_server_unreachable().to_string(),
        t.settings_link_device_other_account().to_string(),
    ])
    .collect();

    let (text, tone, can_check) = match (checking, blocker, trouble) {
        (true, ..) => (
            t.playlists_checking_library().to_string(),
            Tone::Plain,
            false,
        ),
        (_, Some(blocker), _) => blocker_line(t, blocker, library),
        (_, _, Some(ImportFailure::NoAnswer)) => (
            t.playlists_review_no_answer().to_string(),
            Tone::Failed,
            false,
        ),
        (_, _, Some(ImportFailure::AlreadyThere)) => (
            t.playlists_review_already_there().to_string(),
            Tone::Plain,
            false,
        ),
        (_, _, Some(ImportFailure::Unreachable)) => (
            t.errors_server_unreachable().to_string(),
            Tone::Failed,
            false,
        ),
        (_, _, Some(ImportFailure::OtherAccount)) => (
            t.settings_link_device_other_account().to_string(),
            Tone::Failed,
            false,
        ),
        (_, _, Some(_)) => (t.playlists_review_failed().to_string(), Tone::Failed, false),
        _ => (totals, Tone::Plain, false),
    };
    let ready = stage == ReviewStage::Choosing && blocker.is_none() && !checking;
    let importing = stage == ReviewStage::Importing;
    let there = trouble == Some(ImportFailure::AlreadyThere);
    let class = match (importing, ready) {
        (true, _) => BUSY,
        (_, true) => READY,
        _ => NOT_READY,
    };
    let word = if importing {
        t.playlists_importing().to_string()
    } else if trouble == Some(ImportFailure::NoAnswer) {
        again.to_string()
    } else if there {
        t.playlists_review_open_playlist().to_string()
    } else if chosen.is_empty() {
        t.playlists_review_import_none().to_string()
    } else {
        t.playlists_review_import(chosen.len() as u64)
    };
    rsx! {
        div { class: "flex flex-col gap-[8px]",
            Line { review, all, text, tone, again: can_check }
            button {
                r#type: "button",
                class: "{MAIN_BUTTON} {class}",
                aria_busy: importing,
                aria_disabled: !ready,
                aria_describedby: TOTALS_ID,
                onclick: move |_| {
                    if ready && there {
                        on_done.call(());
                        review.open_playlist();
                    } else if ready {
                        review.import();
                    }
                },
                ChangingWords { words: vec![], showing: word, working: t.playlists_importing() }
            }
        }
    }
}

#[component]
fn RetryFoot(review: PlaylistReview) -> Element {
    let t = use_i18n();
    let picked = review.again.read().len();
    let retrying = review.stage() == ReviewStage::Retrying;
    let note = t.playlists_review_retry_note();
    let failed = t.playlists_review_retry_failed();
    let offline = t.playlists_review_offline();
    let unreachable = t.errors_server_unreachable();
    let still_refused = |count: usize| t.playlists_review_retry_refused(count as u64);
    let is_offline = review.is_offline();
    let (text, tone) = match (
        is_offline,
        *review.trouble.read(),
        *review.still_refused.read(),
    ) {
        (true, ..) => (offline.to_string(), Tone::ToDo),
        (_, Some(ImportFailure::Unreachable), _) => (unreachable.to_string(), Tone::Failed),
        (_, Some(_), _) => (failed.to_string(), Tone::Failed),
        (_, _, 0) => (note.to_string(), Tone::Plain),
        (_, _, count) => (still_refused(count), Tone::ToDo),
    };
    let refused = review
        .result
        .read()
        .as_ref()
        .map_or(0, |result| result.refused);
    let all = [note, failed, offline, unreachable]
        .map(str::to_string)
        .into_iter()
        .chain([still_refused(refused)])
        .collect::<Vec<_>>();
    let ready = !retrying && !is_offline && picked > 0;
    let class = match (retrying, ready) {
        (true, _) => BUSY,
        (_, true) => READY,
        _ => NOT_READY,
    };
    let word = if retrying {
        t.playlists_review_retrying().to_string()
    } else if picked == 0 {
        t.playlists_review_retry_none().to_string()
    } else {
        t.playlists_review_retry(picked as u64)
    };
    rsx! {
        div { class: "flex flex-col gap-[8px]",
            Line { review, all, text, tone }
            button {
                r#type: "button",
                class: "{MAIN_BUTTON} {class}",
                aria_busy: retrying,
                aria_disabled: !ready,
                onclick: move |_| review.retry(),
                ChangingWords { words: vec![], showing: word, working: t.playlists_review_retrying() }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::playlist_import::{ImportOutcome, ImportOutcomeStatus};

    use super::super::testing::{night_walk, one_refused, playlist, song, Page, Server};
    use super::*;
    use crate::components::simple::opening_tag;

    fn has(page: &Page, wanted: &str) {
        let text = page.text();
        assert!(text.contains(wanted), "{wanted:?} in {text}");
    }

    #[test]
    fn every_song_is_shown_with_what_importing_does() {
        let page = Page::with(Server::default(), night_walk());
        has(&page, "Spotify · 9 songs Back");
        has(&page, "9 selected Clear selection");
        has(&page, "Moth Lantern Hollow Pines In library");
        has(&page, "Quiet Antenna Hollow Pines Check match Closest in library: Hollow Pines - Quiet Antenna (Live).");
        has(&page, "Cold Frame Hollow Pines Download");
        has(&page, "2 in library · 6 to download · 1 to check");
        has(&page, "Import 9 songs");
        assert_eq!(page.html().matches("type=\"checkbox\"").count(), 9);
    }

    #[test]
    fn ticking_changes_the_numbers_in_place() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.toggle(8));
        has(&page, "8 selected");
        has(&page, "2 in library · 5 to download · 1 to check");
        has(&page, "Import 8 songs");
        page.act(|review| review.toggle_all());
        has(&page, "0 selected Select all");
        has(&page, "Import songs");
        let button = page.html();
        assert!(
            opening_tag(&button, "aria-describedby=\"playlist-import-totals\"")
                .contains("aria-disabled=true")
        );
    }

    #[test]
    fn a_running_import_keeps_its_button_focusable_and_says_it_is_busy() {
        let mut page = Page::with(Server::default(), night_walk());
        let tag = |page: &Page| {
            opening_tag(&page.html(), "aria-describedby=\"playlist-import-totals\"").to_string()
        };
        assert!(tag(&page).contains("aria-busy=false"), "{}", tag(&page));
        page.act(|review| review.import());
        has(&page, "Importing...");
        let busy = tag(&page);
        assert!(busy.contains("aria-busy=true"), "{busy}");
        assert!(busy.contains("aria-disabled=true"), "{busy}");
        assert!(!busy.contains(" disabled"), "{busy}");
    }

    #[test]
    fn the_line_above_the_button_already_holds_the_place_of_every_reason() {
        let mut page = Page::with(Server::default(), night_walk());
        let held = |page: &Page| page.html().matches("[grid-area:1/1] invisible").count();
        let before = held(&page);
        assert!(page
            .html()
            .contains("You already have a playlist with this name."));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        assert_eq!(held(&page), before);
        has(&page, "You already have a playlist with this name.");
        let html = page.html();
        let field = opening_tag(&html, "id=\"playlist-import-name\"");
        assert!(field.contains("aria-invalid=\"true\""), "{field}");
    }

    #[test]
    fn a_cut_playlist_says_so_beside_its_source() {
        let mut long = playlist(
            (0..500)
                .map(|i| song(i, &format!("Song {i}"), ImportMatchStatus::Missing))
                .collect(),
        );
        long.truncated_note = Some("raw words of the server".into());
        let page = Page::with(Server::default(), long);
        has(&page, "Spotify · 500 songs Back First 500 songs shown");
        has(&page, "Import 500 songs");
        assert!(!page.html().contains("raw words"));
        assert_eq!(page.html().matches("type=\"checkbox\"").count(), 500);
    }

    #[test]
    fn a_song_the_library_did_not_answer_for_is_not_called_missing() {
        let mut one = song(0, "Low Water", ImportMatchStatus::Missing);
        one.lookup_failed = true;
        let page = Page::with(Server::default(), playlist(vec![one]));
        has(&page, "Low Water Hollow Pines Not checked");
        has(&page, "1 not checked");
    }

    #[test]
    fn the_result_counts_every_song_and_opens_only_the_refused_one() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        has(&page, "7 of 8 songs added or queued");
        has(&page, "2 in your library · 4 queued · 1 downloading");
        has(&page, "1 song couldn&#39;t start");
        has(&page, "Review song Done View activity");
        page.act(|review| review.open_refused());
        has(
            &page,
            "Kiln Weather Hollow Pines You have too many unfinished downloads.",
        );
        has(&page, "Try 1 song again");
        assert!(!page.text().contains("Moth Lantern"));
        // Where Done of the result stands there is nothing to go back with.
        assert!(page.text().starts_with("Spotify · 9 songs Back "));
        assert_eq!(page.text().matches("Back").count(), 1);
        page.act(|review| review.back_to_result());
        assert!(page.text().starts_with("Spotify · 9 songs 7 of 8 songs"));
        has(&page, "Review song Done View activity");
    }

    #[test]
    fn an_import_the_server_forgot_says_why_no_song_can_be_tried_again() {
        let server = Server::default();
        server
            .outcomes
            .borrow_mut()
            .push_back(Err(ImportFailure::Gone));
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        page.act(|review| review.retry());
        has(
            &page,
            "This import is no longer kept. Search for the songs to add them.",
        );
        has(&page, "Done View activity");
        assert_eq!(page.html().matches("type=\"checkbox\"").count(), 0);
    }

    #[test]
    fn a_server_that_only_counts_offers_activity_and_no_review() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        let mut answer = one_refused(false);
        answer.outcomes.clear();
        page.answer(Ok(answer));
        has(&page, "The others will continue. Done View activity");
        assert!(!page.text().contains("Review song"));
    }

    #[test]
    fn an_import_with_no_song_started_says_that() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        let mut answer = one_refused(false);
        (answer.already_in_library, answer.queued_for_download) = (0, 0);
        (answer.already_running, answer.refused) = (0, 8);
        page.answer(Ok(answer));
        has(&page, "No songs could start");
        assert!(!page.text().contains("others will continue"));
    }

    #[test]
    fn songs_the_library_already_has_are_not_said_to_go_on() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        let mut answer = one_refused(true);
        (answer.queued_for_download, answer.already_running) = (0, 0);
        answer.refused = 6;
        page.answer(Ok(answer));
        has(&page, "2 of 8 songs added or queued");
        assert!(!page.text().contains("others will continue"));
    }

    #[test]
    fn a_song_refused_again_says_so_above_the_button() {
        let server = Server::default();
        let refused = ImportOutcome {
            position: 4,
            status: ImportOutcomeStatus::Refused,
            reason: Some(ImportRefusal::DownloadLimit),
            can_retry: true,
        };
        server
            .outcomes
            .borrow_mut()
            .extend([Ok(vec![refused]), Err(ImportFailure::Other)]);
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        let held = |page: &Page| page.html().matches("[grid-area:1/1] invisible").count();
        let places = held(&page);
        has(
            &page,
            "Each song keeps its place in the playlist. Try 1 song again",
        );
        page.act(|review| review.retry());
        has(&page, "1 song still couldn&#39;t start Try 1 song again");
        assert_eq!(held(&page), places);
        page.act(|review| review.retry());
        has(&page, "That did not work. Try again. Try 1 song again");
        page.act(|review| review.toggle(4));
        has(
            &page,
            "Each song keeps its place in the playlist. Try songs again",
        );
    }

    #[test]
    fn a_second_try_takes_the_reason_of_the_first_away_until_it_failed_too() {
        const AWAY: &str = "That did not work. Try again.";
        const NOTE: &str = "Each song keeps its place in the playlist.";
        let away = || Err(ImportFailure::LibraryAway);
        let server = Server::default();
        (server.outcomes.borrow_mut()).extend([away(), away()]);
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page.act(|review| review.open_refused());
        page.act(|review| review.retry());
        has(&page, AWAY);
        page.act(|review| review.toggle(4));
        has(&page, NOTE);
        page.act(|review| review.toggle(4));

        let (answer, held) = futures::channel::oneshot::channel();
        *page.server.held_retry.borrow_mut() = Some(held);
        page.act(|review| review.retry());
        has(&page, &format!("{NOTE} Trying again..."));
        _ = answer.send(());
        page.settled();
        has(&page, &format!("{AWAY} Try 1 song again"));
        page.act(|review| review.back_to_result());
        page.act(|review| review.open_refused());
        has(&page, &format!("{NOTE} Try 1 song again"));
    }

    #[test]
    fn a_tick_does_not_free_a_name_that_is_taken() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        page.act(|review| review.toggle(8));
        page.act(|review| review.toggle_all());
        page.act(|review| review.toggle_all());
        page.act(|review| review.rename("Night Walk ".into()));
        has(&page, "You already have a playlist with this name.");
        page.act(|review| review.import());
        assert_eq!(page.server.commits.borrow().len(), 1);
        page.act(|review| review.rename("Night Walk 2".into()));
        has(&page, "2 in library · 6 to download · 1 to check");
    }

    #[test]
    fn an_import_from_the_page_of_another_account_says_so() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::OtherAccount));
        has(
            &page,
            "Another account is signed in now. Load this page again.",
        );
    }

    #[test]
    fn refused_songs_wait_while_offline_only_is_on() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        *page.server.offline.borrow_mut() = true;
        page.act(|review| review.open_refused());
        has(
            &page,
            "Offline Only is on. Turn it off to import. Try 1 song again",
        );
        page.act(|review| review.retry());
        assert!(page.server.retries.borrow().is_empty());
    }

    #[test]
    fn a_name_the_lost_answer_took_offers_the_playlist_and_no_other_name() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(
            &page,
            "This playlist is there now. Open it to see its songs. Open playlist",
        );
        assert!(!page.text().contains("Choose another name"));
        page.act(|review| review.import());
        assert_eq!(page.server.commits.borrow().len(), 2);
        page.act(|review| review.open_playlist());
        assert_eq!(*page.server.opened.borrow(), ["Night Walk"]);
    }

    #[test]
    fn a_lost_answer_is_remembered_until_its_name_has_one() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::LibraryAway));
        (page.server.previews.borrow_mut()).push_back(Ok(night_walk()));
        page.act(|review| review.check_again());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::Unreachable));
        has(&page, "No answer from the server.");
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(
            &page,
            "This playlist is there now. Open it to see its songs.",
        );
        let commits = page.server.commits.borrow();
        assert_eq!(commits.len(), 4);
        assert!(commits.iter().all(|commit| commit == &commits[0]));
    }

    #[test]
    fn other_songs_after_a_lost_answer_are_another_request() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::Other));
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(&page, "This playlist is there now.");
        let commits = page.server.commits.borrow();
        assert_eq!(commits[0].request_id, commits[1].request_id);
        assert_ne!(commits[0].request_id, commits[2].request_id);
    }

    #[test]
    fn another_name_after_a_lost_answer_has_none_of_its_own() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::Other));
        page.act(|review| review.rename("Late Trains".into()));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(&page, "You already have a playlist with this name.");
    }

    #[test]
    fn a_playlist_the_listener_had_before_is_not_said_to_be_there_now() {
        let server = Server::default();
        server.playlists.borrow_mut().push("Night Walk".into());
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(
            &page,
            "You already have a playlist with this name. Choose another name.",
        );
        page.act(|review| review.rename("Night Walk 2".into()));
        has(&page, "Import 9 songs");
    }

    #[test]
    fn a_playlist_that_came_with_the_lost_import_does_not_count_as_had() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NoAnswer));
        (page.server.playlists.borrow_mut()).push("Night Walk".into());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::Other));
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::NameTaken));
        has(&page, "This playlist is there now.");
    }

    #[test]
    fn a_failure_goes_with_its_cause() {
        let server = Server::default();
        *server.no_folder.borrow_mut() = true;
        let mut page = Page::with(server, night_walk());
        *page.server.no_folder.borrow_mut() = false;
        page.act(|review| review.check_again());
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::FolderRequired));
        page.act(|review| review.check_again());
        has(
            &page,
            "2 in library · 6 to download · 1 to check Import 9 songs",
        );
        page.act(|review| review.import());
        page.answer(Err(ImportFailure::Other));
        has(
            &page,
            "The import could not start. Try again. Import 9 songs",
        );
        page.act(|review| review.toggle(8));
        has(
            &page,
            "2 in library · 5 to download · 1 to check Import 8 songs",
        );
    }
}
