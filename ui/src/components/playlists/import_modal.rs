use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::import_calls::{ImportFailure, ImportService};
use super::import_review::{use_playlist_review, ReviewStage};
use super::review_view::{ReviewBody, ReviewFoot, ReviewSource};
use crate::{FieldLook, Modal, TextInput};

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
) -> Element {
    let t = use_i18n();
    let review = use_playlist_review(service.clone());
    let first = initial_url.unwrap_or_default().trim().to_string();
    let mut link = use_signal(|| first.clone());
    let mut editing = use_signal(|| first.is_empty());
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
    use_hook(move || {
        if !first.is_empty() {
            look_up.call(());
        }
    });

    let title = (review.imported_name())
        .filter(|_| !editing())
        .unwrap_or_else(|| t.playlists_import_title().to_string());
    let back = use_callback(move |()| {
        *lookups.write() += 1;
        editing.set(true);
    });
    let shows_source = !matches!(
        review.stage(),
        ReviewStage::Result | ReviewStage::Refused | ReviewStage::Retrying
    );
    rsx! {
        Modal {
            on_close: move |()| on_close.call(()),
            grows: true,
            header: rsx! {
                h2 { class: "text-beet-text-primary truncate", "{title}" }
                if !editing() && shows_source {
                    div { class: "mt-[4px]",
                        ReviewSource { review, on_back: back }
                    }
                }
            },
            footer: rsx! {
                if editing() {
                    LinkFoot {
                        ready: !link.read().trim().is_empty(),
                        again: matches!(failure(), Some(f) if !is_link_wrong(f)),
                        on_cancel: on_close,
                        on_look_up: look_up,
                    }
                } else {
                    ReviewFoot { review, on_done: on_close, on_view_activity }
                }
            },
            if editing() {
                LinkStep {
                    link: link(),
                    failure: failure(),
                    on_edit: move |url| {
                        failure.set(None);
                        link.set(url);
                    },
                    on_enter: look_up,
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
        ImportFailure::NoAnswer => t.errors_server_unreachable(),
        _ => t.errors_try_again(),
    }
}

#[component]
fn LinkStep(
    link: String,
    failure: Option<ImportFailure>,
    on_edit: EventHandler<String>,
    on_enter: EventHandler,
) -> Element {
    let t = use_i18n();
    let hint = t.playlists_public_only_hint();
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
                on_enter,
                onmounted: move |field: MountedEvent| async move {
                    _ = field.set_focus(true).await;
                },
            }
            // The reason takes the place of the hint, so the field and the buttons stay.
            div { id: "playlist-import-hint", class: "mt-[8px] grid text-[13px] leading-[18px]",
                p {
                    class: if failure.is_some() { "[grid-area:1/1] invisible" } else { "[grid-area:1/1] text-beet-text-tertiary" },
                    aria_hidden: failure.is_some(),
                    "{hint}"
                }
                p {
                    role: "status",
                    class: "[grid-area:1/1] text-beet-crimson-text",
                    if let Some(failure) = failure {
                        "{link_failure_line(t, failure)}"
                    }
                }
            }
        }
    }
}

#[component]
fn LinkFoot(
    ready: bool,
    /// The same link can work another time.
    again: bool,
    on_cancel: EventHandler,
    on_look_up: EventHandler,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex items-center justify-between gap-[12px]",
            button {
                r#type: "button",
                class: "min-h-[44px] text-[14px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                onclick: move |_| on_cancel.call(()),
                "{t.modal_cancel()}"
            }
            button {
                r#type: "button",
                disabled: !ready,
                class: "min-h-[44px] px-[20px] rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 cursor-pointer transition-[filter] disabled:bg-beet-surface-high disabled:text-beet-text-tertiary disabled:cursor-not-allowed",
                onclick: move |_| on_look_up.call(()),
                if again {
                    "{t.modal_try_again()}"
                } else {
                    "{t.playlists_preview_btn()}"
                }
            }
        }
    }
}
