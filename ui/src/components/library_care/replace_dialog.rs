use std::collections::HashSet;

use dioxus::prelude::*;
use shared::failure::FailureCode;
use shared::library_care::{
    BackfillJobStatus, CareAsset, ReplacementConfirmation, ReplacementFile, ReplacementReview,
    ReplacementReviewRequest,
};
use soulbeet_i18n::{use_i18n, Translator};

use super::focus::{catch_focus, element};
use super::loaded::{failure_in, reason};
use super::press_guard::use_press_guard;
use super::server::{is_older, CareApi};
use crate::{
    button_classes, ButtonShape, ButtonSize, ButtonVariant, ChangingWords, Checkbox, CoverImage,
    IconAlertTriangle, IconChevronRight, IconFolder, ListMessage, Modal, FOCUS_RING,
};

const CANCEL_ID: &str = "care-replace-cancel";
const CONTENT_ID: &str = "care-replace-content";
const SCROLLS: &str =
    "h-full overflow-y-auto studio-scrollbar [@media(max-height:560px)]:overflow-visible";
/// Brings the parts of a `ListMessage` together on a low window, so that its button is in sight.
const CLOSER: &str = "[@media(max-height:560px)]:[&>div]:py-0 [@media(max-height:560px)]:[&>div>div>:first-child]:size-[32px] [@media(max-height:560px)]:[&>div>div>[role]]:mt-[4px] [@media(max-height:560px)]:[&>div>div>button]:mt-[8px]";

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Checking,
    Pick(ReplacementReview),
    Starting(ReplacementReview),
    Unsupported,
    Refused(String),
}

/// The files changed, or the review was used, replaced or too old.
fn is_outdated(error: &ServerFnError) -> bool {
    failure_in(error).is_some_and(|failure| failure.code == FailureCode::DeleteChangedSincePreview)
}

fn confirm_label(picked: &[&ReplacementFile], t: Translator) -> String {
    let covers = picked.iter().filter(|f| f.asset == CareAsset::Artwork);
    match (covers.count() as u64, picked.len() as u64) {
        (_, 0) => t.care_replace().to_string(),
        (0, songs) => t.care_replace_n_lyrics(songs),
        (covers, all) if covers == all => t.care_replace_n_covers(all),
        (_, all) => t.care_replace_n_files(all),
    }
}

/// Every length the button can have in a review of `request`, before its list is known: each form
/// of each word, with one digit and with as many as a list can have.
fn confirm_labels(request: &ReplacementReviewRequest, t: Translator) -> Vec<String> {
    let (covers, lyrics) = (request.artwork, request.lyrics);
    let mut labels = vec![t.care_replace().to_string()];
    for n in [1, 2, 5, 1001, 1002, 1005] {
        labels.extend(covers.then(|| t.care_replace_n_covers(n)));
        labels.extend(lyrics.then(|| t.care_replace_n_lyrics(n)));
        labels.extend((covers && lyrics).then(|| t.care_replace_n_files(n)));
    }
    labels
}

/// Shows the exact existing files and replaces only the ones ticked here. Its frame and its buttons
/// have their place before the files are known.
#[component]
pub(super) fn ReplaceDialog(
    server: CareApi,
    request: ReplacementReviewRequest,
    /// The replacement runs.
    on_started: EventHandler<BackfillJobStatus>,
    /// A confirmed replacement got no clear answer, so it may run.
    on_unsure: EventHandler,
    /// Closed, and whether there was anything to replace.
    on_close: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    let mut step = use_signal(|| Step::Checking);
    let mut picked = use_signal(HashSet::<String>::new);
    // The list looked at before is no longer the one on disk.
    let mut changed = use_signal(|| false);
    // Where the part of a very long list starts that is shown.
    let mut part = use_signal(|| 0usize);
    let guard = use_press_guard();
    let labels = confirm_labels(&request, t);

    let check = use_callback({
        let server = server.clone();
        move |()| {
            step.set(Step::Checking);
            // On a low window the whole content scrolls, and a new list starts at its top.
            document::eval(&format!(
                "{}?.parentElement.scrollTo(0, 0)",
                element(CONTENT_ID)
            ));
            picked.write().clear();
            guard.start();
            let answer = server.review_files(ReplacementReviewRequest {
                offset: *part.peek(),
                ..request.clone()
            });
            spawn(async move {
                step.set(match answer.await {
                    Ok(review) => Step::Pick(review),
                    Err(e) if is_older(&e) => Step::Unsupported,
                    Err(e) => Step::Refused(reason(&e, t)),
                });
                catch_focus(CANCEL_ID);
            });
        }
    });
    use_hook(|| check.call(()));

    let to = server.clone();
    let replace = use_callback(move |()| {
        let Step::Pick(review) = step.peek().clone() else {
            return;
        };
        let file_ids: Vec<String> = (review.files.iter())
            .filter(|file| picked.peek().contains(&file.file_id))
            .map(|file| file.file_id.clone())
            .collect();
        let Some(review_id) = review.review_id.clone().filter(|_| !file_ids.is_empty()) else {
            return;
        };
        changed.set(false);
        step.set(Step::Starting(review));
        let answer = to.replace_files(ReplacementConfirmation {
            review_id,
            file_ids,
        });
        spawn(async move {
            match answer.await {
                Ok(status) => on_started.call(status),
                Err(e) if is_outdated(&e) => {
                    changed.set(true);
                    check.call(());
                }
                Err(e) => {
                    step.set(Step::Refused(reason(&e, t)));
                    on_unsure.call(());
                }
            }
        });
    });
    let toggle = use_callback(move |id: String| {
        let mut picked = picked.write();
        if !picked.remove(&id) {
            picked.insert(id);
        }
    });

    let now = step.read().clone();
    let starting = matches!(now, Step::Starting(_));
    let review = match &now {
        Step::Pick(review) | Step::Starting(review) => Some(review),
        _ => None,
    };
    let listed = review.filter(|review| !review.files.is_empty());
    let nothing = review.is_some() && listed.is_none();
    let close = move |()| {
        if !starting {
            on_close.call(!nothing);
        }
    };
    let ticked: Vec<&ReplacementFile> = (listed.iter())
        .flat_map(|review| &review.files)
        .filter(|file| picked.read().contains(&file.file_id))
        .collect();
    let choosing = listed.is_some() || now == Step::Checking;
    let hint = if changed() {
        t.care_replace_changed()
    } else if choosing {
        t.care_replace_pick()
    } else {
        ""
    };
    let instead = match &now {
        Step::Checking => t.care_replace_checking().to_string(),
        Step::Unsupported => t.care_replace_unsupported().to_string(),
        Step::Refused(reason) => reason.clone(),
        _ if review.is_some_and(|review| review.unsupported > 0) => {
            t.care_replace_storage_none().to_string()
        }
        _ => t.care_replace_nothing().to_string(),
    };
    let refused = matches!(now, Step::Refused(_));
    let icon = if refused {
        rsx! { IconAlertTriangle { size: 28 } }
    } else {
        rsx! { IconFolder { size: 28 } }
    };

    rsx! {
        Modal {
            on_close: close,
            // On a low window it has one height, whatever it shows.
            max_width_class: Some("max-w-lg [@media(max-height:560px)]:h-[85dvh]".to_string()),
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display leading-snug [overflow-wrap:anywhere]",
                    "{t.care_replace_title()}"
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap justify-end gap-[8px] max-sm:[&>button]:grow max-sm:[&>button]:px-[12px]",
                    button {
                        id: CANCEL_ID,
                        r#type: "button",
                        class: button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                        autofocus: true,
                        aria_disabled: starting,
                        onclick: move |_| close(()),
                        ChangingWords {
                            words: vec![t.modal_cancel().to_string(), t.modal_close().to_string()],
                            showing: if choosing { t.modal_cancel() } else { t.modal_close() },
                        }
                    }
                    button {
                        r#type: "button",
                        class: "{button_classes(ButtonVariant::DangerSolid, ButtonSize::Lg, ButtonShape::Pill)} tabular-nums",
                        class: if listed.is_none() { "invisible" },
                        class: if ticked.is_empty() { "opacity-50 cursor-default" },
                        disabled: listed.is_none(),
                        aria_disabled: starting || ticked.is_empty(),
                        aria_busy: starting,
                        onclick: move |_| {
                            if !guard.on() {
                                replace.call(());
                            }
                        },
                        ChangingWords {
                            words: labels,
                            working: t.care_starting(),
                            showing: if starting { t.care_starting().to_string() } else { confirm_label(&ticked, t) },
                        }
                    }
                }
            },
            // The list gives way to a smaller window, so that it is the only thing that scrolls. On a
            // low one it has no room of its own: the whole content scrolls, the sentence with the list.
            div {
                id: CONTENT_ID,
                class: "relative grid grid-rows-[auto_clamp(112px,85dvh_-_370px,38dvh)] gap-y-[12px] text-[14px] leading-[20px] text-beet-text-secondary [@media(max-height:560px)]:min-h-full [@media(max-height:560px)]:grid-rows-[auto_1fr]",
                p {
                    class: "col-start-1 row-start-1",
                    class: if listed.is_none() { "[@media(max-height:560px)]:sr-only" },
                    class: if changed() { "text-beet-gold" },
                    aria_live: "polite",
                    ChangingWords {
                        words: vec![t.care_replace_pick().to_string(), t.care_replace_changed().to_string()],
                        showing: hint,
                        align: "justify-items-start",
                    }
                }
                div {
                    class: "col-start-1 min-h-0 overflow-hidden rounded-[10px] bg-beet-surface border border-beet-border-subtle",
                    // Where there is nothing to choose it takes the place of the sentence too.
                    class: if hint.is_empty() { "row-start-1 row-end-3" } else { "row-start-2" },
                    class: if listed.is_none() { "[@media(max-height:560px)]:row-start-1 [@media(max-height:560px)]:row-end-3" },
                    if let Some(review) = listed {
                        // Its own element, so that a new list starts at its top.
                        div { class: SCROLLS,
                            FileList {
                                review: review.clone(),
                                picked: picked(),
                                server,
                                held: starting,
                                fresh: guard.on(),
                                on_toggle: toggle,
                                on_all: move |ids: HashSet<String>| picked.set(ids),
                                on_part: move |start| {
                                    if !starting && !guard.on() {
                                        changed.set(false);
                                        part.set(start);
                                        check.call(());
                                    }
                                },
                            }
                        }
                    } else {
                        div { class: SCROLLS,
                            div { class: "grid min-h-full items-center {CLOSER}",
                                ListMessage {
                                    icon,
                                    title: instead,
                                    action: refused.then(|| t.downloads_discard_check_again().to_string()),
                                    on_action: move |_| check.call(()),
                                    busy: now == Step::Checking,
                                    failed: refused,
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn FileList(
    review: ReplacementReview,
    picked: HashSet<String>,
    server: CareApi,
    held: bool,
    /// The list has just appeared, so a press may still be meant for what was here before.
    fresh: bool,
    on_toggle: Callback<String>,
    on_all: EventHandler<HashSet<String>>,
    /// Shows the part of the list that starts there.
    on_part: EventHandler<usize>,
) -> Element {
    let t = use_i18n();
    let review_id = review.review_id.clone().unwrap_or_default();
    let ids = || review.files.iter().map(|file| file.file_id.clone());
    let all = ids().all(|id| picked.contains(&id));
    let every: HashSet<String> = if all { HashSet::new() } else { ids().collect() };
    let end = review.offset + review.files.len();
    let in_parts = review.total > review.files.len();
    rsx! {
        ul { class: "divide-y divide-beet-border-subtle",
            li {
                PickRow {
                    on: all,
                    held,
                    fresh,
                    on_toggle: move |_| on_all.call(every.clone()),
                    span { class: "flex-1 text-[14px] leading-[20px] font-medium text-beet-text-primary",
                        "{t.modal_select_all()}"
                    }
                    if in_parts {
                        span { class: "text-[13px] leading-[18px] tabular-nums text-right",
                            "{t.care_files_range(review.offset + 1, end, review.total)}"
                        }
                    }
                }
            }
            if review.unsupported > 0 {
                li { class: "px-[12px] py-[10px] text-[13px] leading-[18px]",
                    "{t.care_replace_storage_n(review.unsupported as u64)}"
                }
            }
            for file in review.files.iter() {
                li { key: "{file.file_id}",
                    FileRow {
                        file: file.clone(),
                        // A cover shows itself, never one that only looks like it.
                        picture: match file.asset {
                            CareAsset::Artwork => server.picture_url(&review_id, &file.file_id),
                            CareAsset::Lyrics => server.cover_url(&file.song_id),
                        },
                        on: picked.contains(&file.file_id),
                        held,
                        fresh,
                        on_toggle,
                    }
                }
            }
            if in_parts {
                li {
                    button {
                        r#type: "button",
                        class: "w-full min-h-[56px] px-[12px] py-[6px] flex items-center gap-[12px] text-left text-[14px] leading-[20px] font-medium text-beet-text-primary cursor-pointer hover:bg-beet-surface-high/45 aria-disabled:opacity-50 {FOCUS_RING}",
                        aria_disabled: held,
                        onclick: move |_| on_part.call(if end < review.total { end } else { 0 }),
                        span { class: "flex-1",
                            if end < review.total {
                                "{t.care_next_files()}"
                            } else {
                                "{t.care_first_files()}"
                            }
                        }
                        IconChevronRight { size: 16 }
                    }
                }
            }
        }
    }
}

#[component]
fn PickRow(
    on: bool,
    held: bool,
    fresh: bool,
    on_toggle: EventHandler,
    children: Element,
) -> Element {
    rsx! {
        // relative keeps the hidden checkbox in its row, or focus scrolls the whole window to it.
        label {
            class: "relative flex items-center gap-[12px] min-h-[56px] px-[12px] py-[6px] has-[:focus-visible]:shadow-[var(--beet-focus-ring)]",
            class: if held { "opacity-50" } else { "cursor-pointer hover:bg-beet-surface-high/45" },
            input {
                r#type: "checkbox",
                class: "sr-only",
                checked: on,
                disabled: held || fresh,
                onchange: move |_| on_toggle.call(()),
            }
            Checkbox { is_selected: on }
            {children}
        }
    }
}

#[component]
fn FileRow(
    file: ReplacementFile,
    picture: Option<String>,
    on: bool,
    held: bool,
    fresh: bool,
    on_toggle: Callback<String>,
) -> Element {
    let t = use_i18n();
    let under = match file.asset {
        CareAsset::Artwork => file.artist.clone(),
        CareAsset::Lyrics => format!("{} · {}", t.care_lyrics(), file.artist),
    };
    let id = file.file_id.clone();
    rsx! {
        PickRow {
            on,
            held,
            fresh,
            on_toggle: move |_| on_toggle.call(id.clone()),
            div { class: "w-[44px] h-[44px] shrink-0 rounded-[6px] overflow-hidden",
                CoverImage { src: picture, alt: "", icon_size: 20 }
            }
            span { class: "min-w-0 flex-1",
                span { class: "block truncate text-[14px] leading-[20px] font-medium text-beet-text-primary", "{file.title}" }
                span { class: "flex text-[13px] leading-[18px] text-beet-text-secondary",
                    span { class: "truncate", "{under}" }
                    if let Some(place) = &file.place {
                        // Two rows can differ in this only, so it is not the part that is cut.
                        span { class: "shrink-0 max-w-[70%] truncate whitespace-pre", " · {place}" }
                    }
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
    fn the_button_has_room_for_whatever_is_ticked() {
        let file = |asset| ReplacementFile {
            file_id: String::new(),
            asset,
            song_id: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            file_name: String::new(),
            place: None,
        };
        let covers = vec![file(CareAsset::Artwork); 23];
        let lyrics = vec![file(CareAsset::Lyrics); 9];
        // Digits are equally wide, and no list needs more than four.
        let form = |label: &str| {
            let words: Vec<_> = label.split(|c: char| c.is_ascii_digit()).collect();
            words
                .into_iter()
                .filter(|word| !word.is_empty())
                .collect::<Vec<_>>()
                .join("#")
        };
        let most = shared::library_care::MAX_REPLACEMENT_REVIEW;
        assert!(most < 10_000, "{most}");
        for locale in [Locale::En, Locale::De, Locale::Fr, Locale::Es, Locale::Ru] {
            let t = Translator(locale);
            for (artwork, with_lyrics) in [(true, true), (true, false), (false, true)] {
                let request = ReplacementReviewRequest {
                    folder_id: None,
                    artwork,
                    lyrics: with_lyrics,
                    offset: 0,
                };
                let labels = confirm_labels(&request, t);
                let room: Vec<_> = labels.iter().map(|label| form(label)).collect();
                for c in 0..=if artwork { covers.len() } else { 0 } {
                    for l in 0..=if with_lyrics { lyrics.len() } else { 0 } {
                        let ticked: Vec<_> = covers[..c].iter().chain(&lyrics[..l]).collect();
                        let label = confirm_label(&ticked, t);
                        assert!(room.contains(&form(&label)), "{label}");
                    }
                }
            }
        }
    }
}
