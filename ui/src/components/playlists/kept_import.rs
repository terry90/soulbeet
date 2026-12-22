//! The last import with songs that could not start. The app keeps it, so that closing the window
//! does not lose them, until they started or the listener is done with it.

use dioxus::prelude::*;
use shared::playlist_import::{ImportOutcome, PlaylistImportPreview};
use soulbeet_i18n::{use_i18n, Translator};

use super::import_calls::{ImportEnd, ImportFailure, ImportService};
use super::import_modal::PlaylistImportModal;
use super::import_review::ImportResult;
use crate::{IconX, Notices, UndoSnackbar};

#[derive(Debug, Clone, PartialEq)]
pub struct KeptImport {
    pub(super) preview: PlaylistImportPreview,
    pub(super) result: ImportResult,
}

impl KeptImport {
    fn line(&self, t: Translator) -> String {
        t.playlists_review_toast_refused(self.result.refused as u64, &self.result.playlist_name)
    }

    fn open_word(&self, t: Translator) -> String {
        t.playlists_review_open_refused(self.result.refused as u64)
    }
}

/// Belongs to the signed-in listener: made where the app's own state is, cleared with it.
#[derive(Clone, Copy, PartialEq)]
pub struct KeptImports {
    last: Signal<Option<KeptImport>>,
    /// It ended unseen, so a notice has to tell of it.
    untold: Signal<bool>,
}

pub fn use_kept_imports() -> KeptImports {
    KeptImports {
        last: use_signal(|| None),
        untold: use_signal(|| false),
    }
}

impl KeptImports {
    pub(super) fn peek(self) -> Option<KeptImport> {
        self.last.peek().clone()
    }

    fn set(self, import: Option<KeptImport>, untold: bool) {
        let (mut last, mut told) = (self.last, self.untold);
        // An answer can come after the listener signed out and all of this is gone.
        if let Ok(mut last) = last.try_write() {
            *last = import;
        }
        if let Ok(mut told) = told.try_write() {
            *told = untold;
        };
    }

    pub fn clear(self) {
        self.set(None, false);
    }

    /// Keeps the songs of an import that could not start. One where all did changes nothing.
    pub fn ended(self, end: &ImportEnd) {
        if let Some(import) = &end.kept {
            self.set(Some(import.clone()), end.unseen);
        }
    }

    /// Takes in the answer to another try of the songs of `batch`.
    pub(super) fn learn(
        self,
        batch: &str,
        answer: &Result<Vec<ImportOutcome>, ImportFailure>,
        unseen: bool,
    ) {
        let last = (self.last.try_peek().ok()).and_then(|last| last.clone());
        if let Some(mut import) = last.filter(|import| import.result.is_of(batch)) {
            import.result.learn(answer);
            self.set((import.result.refused > 0).then_some(import), unseen);
        }
    }
}

/// Stands in the app's shell. Tells of an import that ended unseen with songs that could not
/// start, and opens them.
#[component]
pub fn KeptImportNotice(
    service: ImportService,
    notices: Notices,
    on_view_activity: EventHandler,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let kept = service.kept();
    let mut untold = kept.untold;
    // Behind a dialog its button could not be pressed, so it waits.
    let import = (kept.last.read().clone()).filter(|_| untold() && !notices.behind_dialog());
    rsx! {
        if let Some(import) = import {
            div { class: "fixed z-[1000] inset-x-0 mx-auto top-[calc(var(--beet-window-top)+env(safe-area-inset-top,0px)+10px)] px-[16px] w-full max-w-md",
                UndoSnackbar {
                    message: import.line(t),
                    action_label: import.open_word(t),
                    duration_ms: 8000,
                    on_undo: move |_| {
                        untold.set(false);
                        open.set(true);
                    },
                    on_dismiss: move |_| untold.set(false),
                }
            }
        }
        if open() {
            PlaylistImportModal {
                service: service.clone(),
                open_kept: true,
                on_close: move |_| open.set(false),
                on_view_activity: move |_| {
                    open.set(false);
                    on_view_activity.call(());
                },
            }
        }
    }
}

/// The kept import as one line above the link field. It is there when the window opens or not at
/// all, and its place stays when it is dismissed, so nothing below it moves.
#[component]
pub(super) fn KeptLine(kept: KeptImports, shown: KeptImport, on_open: EventHandler) -> Element {
    let t = use_i18n();
    let now = kept.last.read();
    let gone = now.is_none();
    // It also goes when its songs started meanwhile, which leaves nothing to undo.
    let mut dropped = use_signal(|| false);
    let import = now.as_ref().unwrap_or(&shown);
    let (line, open) = (import.line(t), import.open_word(t));
    let back = shown.clone();
    rsx! {
        div { class: "relative flex items-start gap-[12px] mb-[16px]",
            p {
                class: "min-w-0 flex-1 py-[13px] text-[13px] leading-[18px] tabular-nums text-beet-gold [overflow-wrap:anywhere]",
                class: if gone { "invisible" },
                aria_hidden: gone,
                "{line} "
                button {
                    r#type: "button",
                    class: "relative font-semibold text-beet-text-primary underline underline-offset-2 cursor-pointer after:absolute after:-inset-x-[8px] after:-inset-y-[13px]",
                    disabled: gone,
                    onclick: move |_| on_open.call(()),
                    "{open}"
                }
            }
            button {
                r#type: "button",
                class: "shrink-0 -mr-[8px] h-[44px] w-[44px] inline-flex items-center justify-center rounded-full text-beet-text-tertiary hover:text-beet-text-primary cursor-pointer transition-colors",
                class: if gone { "invisible" },
                aria_label: t.modal_dismiss(),
                title: t.modal_dismiss(),
                disabled: gone,
                onclick: move |_| {
                    dropped.set(true);
                    kept.clear();
                },
                IconX { size: 16 }
            }
            if gone && dropped() {
                button {
                    r#type: "button",
                    class: "absolute left-0 top-0 min-h-[44px] text-[13px] font-semibold text-beet-text-secondary hover:text-beet-text-primary underline underline-offset-2 cursor-pointer transition-colors",
                    onmounted: move |undo| async move {
                        _ = undo.set_focus(true).await;
                    },
                    onclick: move |_| kept.set(Some(back.clone()), false),
                    "{t.modal_undo()}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{night_walk, one_refused, Page, Server};
    use super::*;
    use futures::channel::oneshot;
    use shared::playlist_import::{ImportOutcomeStatus, ImportRefusal};

    fn has(page: &Page, wanted: &str) {
        let text = page.text();
        assert!(text.contains(wanted), "{wanted:?} in {text}");
    }

    fn refused_again() -> ImportOutcome {
        ImportOutcome {
            position: 4,
            status: ImportOutcomeStatus::Refused,
            reason: Some(ImportRefusal::LibraryCheck),
            can_retry: true,
        }
    }

    fn queued() -> ImportOutcome {
        ImportOutcome {
            status: ImportOutcomeStatus::Queued,
            reason: None,
            can_retry: false,
            ..refused_again()
        }
    }

    /// An import of eight songs that ended with one refused.
    fn ended(server: Server) -> Page {
        let mut page = Page::with(server, night_walk());
        page.act(|review| review.toggle(8));
        page.act(|review| review.import());
        page.answer(Ok(one_refused(true)));
        page
    }

    const LINE: &str = "&#34;Night Walk&#34; imported. 1 song couldn&#39;t start. Review song";

    #[test]
    fn a_refused_song_outlives_the_window_and_opens_again() {
        let mut page = ended(Server::default());
        page.close();
        assert!(!page.text().contains("couldn"), "it was seen");
        let window = page.open_window();
        has(&page, LINE);
        // The area around the panel, the panel and its close button come first.
        let result = page.click(window[3]);
        has(&page, "7 of 8 songs added or queued");
        page.click(result[0]);
        has(&page, "Kiln Weather");
        assert!(!page.text().contains("Moth Lantern"));
    }

    #[test]
    fn a_dismissed_import_leaves_its_place_and_can_be_brought_back() {
        let mut page = ended(Server::default());
        page.close();
        let window = page.open_window();
        let undo = page.click(window[4]);
        has(&page, "Undo Playlist URL");
        assert!(page.html().contains("Night Walk"), "it holds its place");
        page.click(undo[0]);
        has(&page, LINE);
        page.click(window[4]);
        page.close();
        page.open_window();
        assert!(!page.html().contains("Night Walk"));
    }

    // Without a runtime the notice's time is over at once.
    #[tokio::test]
    async fn an_import_that_ends_unseen_tells_of_its_refused_song_and_opens_it() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.close();
        let notice = page.answer(Ok(one_refused(true)));
        has(&page, LINE);
        page.click(notice[0]);
        has(&page, "7 of 8 songs added or queued");
        assert!(!page.text().contains("imported."), "the notice is gone");
    }

    // Without a runtime the notice's time is over at once.
    #[tokio::test]
    async fn another_try_that_ends_after_closing_is_kept_too() {
        let server = Server::default();
        (server.outcomes.borrow_mut()).extend([Ok(vec![refused_again()]), Ok(vec![queued()])]);
        let (answer, held) = oneshot::channel();
        *server.held_retry.borrow_mut() = Some(held);
        let mut page = ended(server);
        page.act(|review| review.open_refused());
        page.act(|review| review.retry());
        page.close();
        _ = answer.send(());
        let notice = page.settled();
        has(&page, LINE);
        // The foot of a window is made before its body.
        let result = page.click(notice[0]);
        let refused = page.click(*result.last().expect("a button in the body"));
        has(&page, "Your library did not answer for this song.");
        // Back, Try again, Clear selection.
        page.click(refused[1]);
        has(&page, "8 of 8 songs added or queued");
        page.open_window();
        assert!(
            !page.html().contains("couldn&#39;t start. "),
            "every song started"
        );
    }

    #[test]
    fn an_import_whose_songs_all_started_does_not_push_it_out() {
        let mut page = ended(Server::default());
        let mut whole = one_refused(true);
        (whole.refused, whole.queued_for_download) = (0, 5);
        whole.outcomes[4] = queued();
        page.act(|review| review.show(night_walk()));
        page.act(|review| review.import());
        page.answer(Ok(whole));
        page.close();
        page.open_window();
        has(&page, LINE);
    }

    #[test]
    fn signing_out_leaves_nothing() {
        let mut page = ended(Server::default());
        page.close();
        page.sign_out();
        page.open_window();
        assert!(!page.html().contains("Night Walk"));
    }
}
