use std::collections::HashSet;

use dioxus::prelude::*;
use shared::failure::{Failure, FailureCode};
use shared::library_care::{
    BackfillJobStatus, CareAsset, ReplacementConfirmation, ReplacementFile, ReplacementReview,
    ReplacementReviewRequest,
};
use soulbeet_i18n::{use_i18n, Translator};

use super::server::{is_older, CareApi};
use crate::{
    button_classes, friendly_error, ButtonShape, ButtonSize, ButtonVariant, ChangingWords,
    Checkbox, CoverImage, IconLoader, Modal,
};

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Checking,
    Pick {
        review: ReplacementReview,
        /// The list looked at before is no longer the one on disk.
        changed: bool,
    },
    Starting(ReplacementReview),
    Unsupported,
    Refused(String),
}

/// The files changed, or the review was used, replaced or too old.
fn is_outdated(error: &ServerFnError) -> bool {
    let ServerFnError::ServerError {
        details: Some(details),
        ..
    } = error
    else {
        return false;
    };
    serde_json::from_value::<Failure>(details.clone())
        .is_ok_and(|failure| failure.code == FailureCode::DeleteChangedSincePreview)
}

fn covers_and_all(files: &[&ReplacementFile]) -> (u64, u64) {
    let covers = files.iter().filter(|f| f.asset == CareAsset::Artwork);
    (covers.count() as u64, files.len() as u64)
}

fn confirm_label(picked: &[&ReplacementFile], t: Translator) -> String {
    match covers_and_all(picked) {
        (_, 0) => t.care_replace().to_string(),
        (0, songs) => t.care_replace_n_lyrics(songs),
        (covers, all) if covers == all => t.care_replace_n_covers(all),
        (_, all) => t.care_replace_n_files(all),
    }
}

/// Every length the button can have while files of this list are ticked and unticked: each form of
/// each word, with one digit and with as many as the list needs.
fn confirm_labels(listed: &[&ReplacementFile], t: Translator) -> Vec<String> {
    let (covers, all) = covers_and_all(listed);
    let lyrics = all - covers;
    let up_to = |most: u64| (1..=most.min(9)).chain(most.saturating_sub(9).max(10)..=most);
    let files = if covers > 0 && lyrics > 0 { all } else { 0 };
    (up_to(covers).map(|n| t.care_replace_n_covers(n)))
        .chain(up_to(lyrics).map(|n| t.care_replace_n_lyrics(n)))
        .chain(up_to(files).map(|n| t.care_replace_n_files(n)))
        .chain([t.care_replace().to_string()])
        .collect()
}

/// Shows the exact existing files and replaces only the ones ticked here.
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

    let check = use_callback({
        let server = server.clone();
        move |changed: bool| {
            step.set(Step::Checking);
            picked.write().clear();
            let answer = server.review_files(request.clone());
            spawn(async move {
                step.set(match answer.await {
                    Ok(review) => Step::Pick { review, changed },
                    Err(e) if is_older(&e) => Step::Unsupported,
                    Err(e) => Step::Refused(friendly_error(&e)),
                });
            });
        }
    });
    use_hook(|| check.call(false));

    let to = server.clone();
    let replace = use_callback(move |()| {
        let Step::Pick { review, .. } = step.peek().clone() else {
            return;
        };
        let file_ids: Vec<String> = (review.files.iter())
            .filter(|file| picked.peek().contains(&file.file_id))
            .map(|file| file.file_id.clone())
            .collect();
        let Some(review_id) = review.review_id.clone().filter(|_| !file_ids.is_empty()) else {
            return;
        };
        step.set(Step::Starting(review));
        let answer = to.replace_files(ReplacementConfirmation {
            review_id,
            file_ids,
        });
        spawn(async move {
            match answer.await {
                Ok(status) => on_started.call(status),
                Err(e) if is_outdated(&e) => check.call(true),
                Err(e) => {
                    step.set(Step::Refused(friendly_error(&e)));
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
    let (review, changed) = match &now {
        Step::Pick { review, changed } => (Some(review), *changed),
        Step::Starting(review) => (Some(review), false),
        _ => (None, false),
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
    let every = (listed.iter())
        .flat_map(|review| &review.files)
        .collect::<Vec<_>>();
    let labels = confirm_labels(&every, t);
    let all = listed.is_some_and(|review| review.files.len() == ticked.len());
    let all_ids: Vec<String> = (listed.iter())
        .flat_map(|review| &review.files)
        .map(|file| file.file_id.clone())
        .collect();

    rsx! {
        Modal {
            on_close: close,
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display leading-snug [overflow-wrap:anywhere]",
                    "{t.care_replace_title()}"
                }
            },
            footer: rsx! {
                div { class: "flex flex-wrap justify-end gap-2.5 max-sm:[&>button]:grow",
                    button {
                        r#type: "button",
                        class: button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                        autofocus: true,
                        aria_disabled: starting,
                        onclick: move |_| close(()),
                        if listed.is_some() || now == Step::Checking {
                            "{t.modal_cancel()}"
                        } else {
                            "{t.modal_close()}"
                        }
                    }
                    if listed.is_some() {
                        button {
                            r#type: "button",
                            class: "{button_classes(ButtonVariant::DangerSolid, ButtonSize::Lg, ButtonShape::Pill)} tabular-nums",
                            class: if ticked.is_empty() { "opacity-50 cursor-default" },
                            aria_disabled: starting || ticked.is_empty(),
                            aria_busy: starting,
                            onclick: move |_| replace.call(()),
                            ChangingWords {
                                words: labels,
                                working: t.care_starting(),
                                showing: if starting { t.care_starting().to_string() } else { confirm_label(&ticked, t) },
                            }
                        }
                    } else if let Step::Refused(_) = &now {
                        button {
                            r#type: "button",
                            class: button_classes(ButtonVariant::Primary, ButtonSize::Lg, ButtonShape::Pill),
                            onclick: move |_| check.call(false),
                            "{t.downloads_discard_check_again()}"
                        }
                    }
                }
            },
            div { class: "space-y-[12px] text-[14px] leading-[20px] text-beet-text-secondary",
                div { aria_live: "polite", class: "space-y-[8px]",
                    match &now {
                        Step::Checking => rsx! {
                            p { class: "flex items-center gap-[8px]",
                                IconLoader { size: 16 }
                                "{t.care_replace_checking()}"
                            }
                        },
                        Step::Unsupported => rsx! { p { "{t.care_replace_unsupported()}" } },
                        Step::Refused(reason) => rsx! { p { "{reason}" } },
                        _ if nothing => rsx! { p { "{t.care_replace_nothing()}" } },
                        _ => rsx! {
                            if changed {
                                p { class: "text-beet-gold", "{t.care_replace_changed()}" }
                            }
                            p { "{t.care_replace_pick()}" }
                        },
                    }
                }
                if let Some(review) = listed {
                    ul {
                        class: "max-h-[38dvh] overflow-y-auto studio-scrollbar rounded-[10px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
                        li {
                            PickRow {
                                on: all,
                                held: starting,
                                on_toggle: move |_| {
                                    let mut picked = picked.write();
                                    picked.clear();
                                    if !all {
                                        picked.extend(all_ids.iter().cloned());
                                    }
                                },
                                span { class: "text-[14px] leading-[20px] font-medium text-beet-text-primary",
                                    "{t.modal_select_all()}"
                                }
                            }
                        }
                        for file in review.files.iter() {
                            li { key: "{file.file_id}",
                                FileRow {
                                    file: file.clone(),
                                    cover: server.cover_url(&file.song_id),
                                    on: picked.read().contains(&file.file_id),
                                    held: starting,
                                    on_toggle: toggle,
                                }
                            }
                        }
                    }
                    if review.total > review.files.len() {
                        p { class: "text-[13px] leading-[18px]",
                            "{t.care_first_of(review.files.len(), review.total)}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PickRow(on: bool, held: bool, on_toggle: EventHandler, children: Element) -> Element {
    rsx! {
        // relative keeps the hidden checkbox in its row, or focus scrolls the whole window to it.
        label {
            class: "relative flex items-center gap-[12px] min-h-[56px] px-[12px] py-[6px] has-[:focus-visible]:shadow-[var(--beet-focus-ring)]",
            class: if held { "opacity-50" } else { "cursor-pointer hover:bg-beet-surface-high/45" },
            input {
                r#type: "checkbox",
                class: "sr-only",
                checked: on,
                disabled: held,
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
    cover: Option<String>,
    on: bool,
    held: bool,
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
            on_toggle: move |_| on_toggle.call(id.clone()),
            div { class: "w-[44px] h-[44px] shrink-0 rounded-[6px] overflow-hidden",
                CoverImage { src: cover, alt: "", icon_size: 20 }
            }
            span { class: "min-w-0 flex-1",
                span { class: "block truncate text-[14px] leading-[20px] font-medium text-beet-text-primary", "{file.title}" }
                span { class: "block truncate text-[13px] leading-[18px] text-beet-text-secondary", "{under}" }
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
        let files: Vec<_> = (0..23)
            .map(|_| file(CareAsset::Artwork))
            .chain((0..9).map(|_| file(CareAsset::Lyrics)))
            .collect();
        let (covers, lyrics) = files.split_at(23);
        // Digits are equally wide.
        let form = |label: &str| label.replace(|c: char| c.is_ascii_digit(), "0");
        for locale in [Locale::En, Locale::De, Locale::Fr, Locale::Es, Locale::Ru] {
            let t = Translator(locale);
            let room: Vec<_> = confirm_labels(&files.iter().collect::<Vec<_>>(), t)
                .iter()
                .map(|label| form(label))
                .collect();
            for c in 0..=covers.len() {
                for l in 0..=lyrics.len() {
                    let ticked: Vec<_> = covers[..c].iter().chain(&lyrics[..l]).collect();
                    let label = confirm_label(&ticked, t);
                    assert!(room.contains(&form(&label)), "{label}");
                }
            }
        }
    }
}
