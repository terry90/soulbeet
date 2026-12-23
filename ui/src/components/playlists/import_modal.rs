use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::import_calls::{ImportFailure, ImportService};
use super::import_review::use_playlist_review;
use super::kept_import::KeptLine;
use super::review_view::{ReviewBody, ReviewFoot, ReviewSource};
use crate::{ChangingWords, FieldLook, Modal, TextInput};

/// Imports a playlist from a pasted link: the link, the review of its songs, then the result.
/// An import goes on when the window closes; `service` tells the app how it ended.
#[component]
pub fn PlaylistImportModal(
    service: ImportService,
    on_close: EventHandler,
    #[props(default)] on_view_activity: Option<EventHandler>,
    /// Looked up at once.
    #[props(default)]
    initial_url: Option<String>,
    /// Opens at the last import with songs that could not start.
    #[props(default)]
    open_kept: bool,
) -> Element {
    let t = use_i18n();
    let review = use_playlist_review(service.clone());
    let kept = service.kept();
    // Whether the line about it has a place is settled when the window opens.
    let offered = use_hook(|| kept.peek());
    let first = initial_url.unwrap_or_default().trim().to_string();
    let mut link = use_signal(|| first.clone());
    let mut editing = use_signal(|| first.is_empty() && !(open_kept && offered.is_some()));
    let mut failure = use_signal(|| None::<ImportFailure>);
    // Counts the links looked up, so that a late answer for an earlier one is dropped.
    let mut lookups = use_signal(|| 0u64);

    let look_up = use_callback(move |()| {
        let url = link.peek().trim().to_string();
        if url.is_empty() {
            return;
        }
        *lookups.write() += 1;
        let this = *lookups.peek();
        failure.set(None);
        review.read(&url);
        editing.set(false);
        let answer = service.preview(url);
        spawn(async move {
            let answer = answer.await;
            if *lookups.peek() != this {
                return;
            }
            match answer {
                Ok(preview) => review.show(preview),
                Err(reason) => {
                    failure.set(Some(reason));
                    editing.set(true);
                }
            }
        });
    });
    let show_kept = use_callback(move |()| {
        if let Some(import) = kept.peek() {
            kept.told();
            review.show_kept(import);
            editing.set(false);
        }
    });
    use_hook(move || {
        if !first.is_empty() {
            look_up.call(());
        } else if open_kept {
            show_kept.call(());
        }
    });

    let title = (review.imported_name())
        .filter(|_| !editing())
        .unwrap_or_else(|| t.playlists_import_title().to_string());
    let back = use_callback(move |()| {
        *lookups.write() += 1;
        editing.set(true);
    });
    rsx! {
        Modal {
            on_close: move |()| on_close.call(()),
            tall: !editing(),
            step: if editing() { 0 } else { review.step() },
            header: rsx! {
                h2 { class: "text-beet-text-primary truncate", "{title}" }
                if !editing() {
                    // As wide as the body, so that Back ends right under the cross.
                    div { class: "mt-[4px] -mr-[40px] md:-mr-[39px]",
                        ReviewSource { review, on_back: back }
                    }
                }
            },
            footer: (!editing()).then(|| rsx! {
                ReviewFoot { review, on_done: on_close, on_view_activity }
            }),
            if editing() {
                if let Some(shown) = offered {
                    KeptLine { kept, shown, on_open: show_kept }
                }
                LinkStep {
                    link: link(),
                    failure: failure(),
                    on_edit: move |url| {
                        failure.set(None);
                        link.set(url);
                    },
                    on_look_up: look_up,
                }
            } else {
                ReviewBody { review }
            }
        }
    }
}

/// Another link is needed: trying this one again gives the same answer.
pub fn is_link_wrong(failure: ImportFailure) -> bool {
    matches!(failure, ImportFailure::Unusable | ImportFailure::Gone)
}

/// Why a link could not be read.
pub fn link_failure_line(t: soulbeet_i18n::Translator, failure: ImportFailure) -> &'static str {
    match failure {
        failure if is_link_wrong(failure) => t.playlists_review_link_unusable(),
        ImportFailure::ServiceAway => t.playlists_review_link_away(),
        ImportFailure::NoAnswer | ImportFailure::Unreachable => t.errors_server_unreachable(),
        _ => t.errors_try_again(),
    }
}

#[component]
fn LinkStep(
    link: String,
    failure: Option<ImportFailure>,
    on_edit: EventHandler<String>,
    on_look_up: EventHandler,
) -> Element {
    let t = use_i18n();
    let hint = t.playlists_public_only_hint();
    let reason = |failure| match failure {
        ImportFailure::Unusable => t.playlists_review_link_no_playlist(),
        failure => link_failure_line(t, failure),
    };
    let reasons = [
        ImportFailure::Unusable,
        ImportFailure::Gone,
        ImportFailure::ServiceAway,
        ImportFailure::NoAnswer,
        ImportFailure::Other,
    ]
    .map(reason);
    let ready = !link.trim().is_empty();
    // The same link can work another time.
    let again = failure.is_some_and(|failure| !is_link_wrong(failure));
    rsx! {
        div { class: "flex flex-col gap-[4px]",
            label {
                r#for: "playlist-import-url",
                class: "text-[13px] leading-[18px] text-beet-text-secondary",
                "{t.playlists_url_label()}"
            }
            TextInput {
                id: "playlist-import-url",
                look: FieldLook::Tall,
                placeholder: t.playlists_url_placeholder(),
                no_autocorrect: true,
                invalid: failure.is_some_and(is_link_wrong),
                described_by: "playlist-import-hint",
                value: link,
                oninput: on_edit,
                on_enter: on_look_up,
                onmounted: move |field: MountedEvent| async move {
                    _ = field.set_focus(true).await;
                },
            }
            // The reason takes the place of the hint, so the field and the button stay.
            p {
                id: "playlist-import-hint",
                role: "status",
                class: "mt-[8px] text-[13px] leading-[18px]",
                class: if failure.is_some() { "text-beet-crimson-text" } else { "text-beet-text-tertiary" },
                ChangingWords {
                    words: [hint].into_iter().chain(reasons).map(str::to_string).collect::<Vec<_>>(),
                    showing: failure.map_or(hint, reason),
                    align: "justify-items-start",
                }
            }
            // Between the places of Clear selection and Import, so that a second press lands on neither.
            button {
                r#type: "button",
                disabled: !ready,
                class: "mt-[24px] self-start min-h-[44px] px-[20px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 cursor-pointer transition-[filter] disabled:bg-beet-surface-high disabled:text-beet-text-tertiary disabled:cursor-not-allowed",
                onclick: move |_| on_look_up.call(()),
                ChangingWords {
                    words: vec![t.modal_try_again().to_string(), t.playlists_preview_btn().to_string()],
                    showing: if again { t.modal_try_again() } else { t.playlists_preview_btn() },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::super::kept_import::use_kept_imports;
    use super::super::testing::{night_walk, Server};
    use super::*;
    use crate::components::simple::settle;

    /// The window after `url` was looked up and `answer` came, or with an empty field.
    fn window(url: &str, answer: Option<ImportFailure>) -> String {
        let server = Server::default();
        (server.previews.borrow_mut()).push_back(answer.map_or(Ok(night_walk()), Err));
        let mut dom = VirtualDom::new_with_props(
            |(server, url): (Rc<Server>, String)| {
                let kept = use_kept_imports();
                let service = use_hook(|| server.service(kept));
                rsx! {
                    PlaylistImportModal { service, on_close: |_| {}, initial_url: url }
                }
            },
            (Rc::new(server), url.to_string()),
        );
        dom.rebuild_in_place();
        settle(&mut dom);
        dioxus_ssr::render(&dom)
    }

    /// Whether `word` stands in the scrolling body, and whether the window has a foot.
    fn places(html: &str, word: &str) -> (bool, bool) {
        let body = html.find("-body\"").expect("a body");
        let foot = html[body..].find("py-[12px] border-t").map(|at| body + at);
        let word = html.rfind(word).expect(word);
        (
            word > body && foot.is_none_or(|foot| word < foot),
            foot.is_some(),
        )
    }

    #[test]
    fn preview_stands_under_its_field_and_the_step_has_no_foot() {
        let html = window("", None);
        assert_eq!(places(&html, "Preview"), (true, false), "{html}");
        assert!(html.contains("data-tall=\"false\""), "{html}");
        let failed = window("https://example.org/1", Some(ImportFailure::NoAnswer));
        assert_eq!(places(&failed, "Try Again"), (true, false), "{failed}");
        assert!(failed.contains("data-tall=\"false\""), "{failed}");
    }

    #[test]
    fn the_review_takes_the_whole_height_and_has_its_button_in_the_foot() {
        let html = window("https://example.org/1", None);
        assert_eq!(places(&html, "Import 9 songs"), (false, true), "{html}");
        assert!(html.contains("data-tall=\"true\""), "{html}");
        assert!(!html.contains("Preview"), "{html}");
    }

    #[test]
    fn a_link_to_a_song_stays_in_its_field_with_the_reason() {
        let html = window("https://example.org/1", Some(ImportFailure::Unusable));
        assert!(html.contains("value=\"https://example.org/1\""), "{html}");
        let hint = &html[html.find("role=\"status\"").expect("a reason")..];
        let shown = hint
            .split("</span>")
            .find(|part| !part.contains("invisible"))
            .expect("one is shown");
        assert!(shown.contains("lead to a playlist with songs."), "{hint}");
    }
}
