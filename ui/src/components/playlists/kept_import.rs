//! The last import with songs that could not start. The app keeps it, so that closing the window
//! does not lose them, until they started or the listener is done with it.

use dioxus::prelude::*;
use shared::playlist_import::{ImportOutcome, PlaylistImportPreview};
use soulbeet_i18n::{use_i18n, Translator};

use super::import_calls::{ImportEnd, ImportFailure, ImportService};
use super::import_modal::PlaylistImportModal;
use super::import_review::ImportResult;
use crate::{sleep_ms, IconX, Notices};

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
    /// The listener is done with it. Undo takes that back.
    dismissed: Signal<bool>,
    /// It ended unseen, so a notice has to tell of it.
    untold: Signal<bool>,
}

pub fn use_kept_imports() -> KeptImports {
    KeptImports {
        last: use_signal(|| None),
        dismissed: use_signal(|| false),
        untold: use_signal(|| false),
    }
}

/// An answer can come after the listener signed out and all of this is gone.
fn write<T: 'static>(mut signal: Signal<T>, value: T) {
    if let Ok(mut now) = signal.try_write() {
        *now = value;
    }
}

impl KeptImports {
    pub(super) fn peek(self) -> Option<KeptImport> {
        (self.last.peek().clone()).filter(|_| !*self.dismissed.peek())
    }

    fn set(self, import: Option<KeptImport>, untold: bool) {
        write(self.last, import);
        write(self.dismissed, false);
        write(self.untold, untold);
    }

    pub fn clear(self) {
        self.set(None, false);
    }

    /// The listener has it in view, so no notice has to tell of it.
    pub(super) fn told(self) {
        write(self.untold, false);
    }

    fn dismiss(self, dismissed: bool) {
        write(self.dismissed, dismissed);
        self.told();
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
            write(self.last, (import.result.refused > 0).then_some(import));
            let dismissed = self.dismissed.try_peek().is_ok_and(|dismissed| *dismissed);
            write(self.untold, unseen && !dismissed);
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
    // Behind a dialog its button could not be pressed, so it waits.
    let import = (kept.last.read().clone()).filter(|_| (kept.untold)() && !notices.behind_dialog());
    rsx! {
        // Another import needs another element, whose time starts anew.
        for import in import {
            RefusedNotice {
                key: "{import.line(t)}",
                import,
                on_open: move |_| {
                    kept.told();
                    open.set(true);
                },
                on_end: move |_| kept.told(),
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

const NOTICE_MS: u32 = 8000;

#[component]
fn RefusedNotice(import: KeptImport, on_open: EventHandler, on_end: EventHandler) -> Element {
    let t = use_i18n();
    use_future(move || async move {
        sleep_ms(NOTICE_MS).await;
        on_end.call(());
    });
    rsx! {
        div {
            role: "status",
            aria_live: "polite",
            aria_atomic: "true",
            class: "fixed z-[1000] inset-x-0 mx-auto top-[calc(var(--beet-window-top,0px)+env(safe-area-inset-top,0px)+10px)] px-[16px] w-full max-w-md",
            div { class: "beet-undo-in relative overflow-hidden flex items-center min-h-[48px] pl-[14px] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-lg",
                p { class: "min-w-0 flex-1 py-[10px] break-words text-[14px] leading-[20px] font-medium text-beet-text-primary",
                    "{import.line(t)}"
                }
                button {
                    r#type: "button",
                    class: "shrink-0 self-stretch min-h-[44px] pl-[14px] pr-[8px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
                    onclick: move |_| on_open.call(()),
                    "{import.open_word(t)}"
                }
                button {
                    r#type: "button",
                    aria_label: t.modal_dismiss_notification(),
                    title: t.modal_dismiss(),
                    class: "shrink-0 self-stretch w-[44px] min-h-[44px] flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary transition-colors duration-150 cursor-pointer",
                    onclick: move |_| on_end.call(()),
                    IconX { size: 15 }
                }
                div {
                    aria_hidden: "true",
                    class: "absolute inset-x-0 bottom-0 h-[2px] bg-beet-leaf-solid beet-countdown-rail",
                    style: "--beet-countdown-duration:{NOTICE_MS}ms;",
                }
            }
        }
    }
}

const LINE_WORD: &str = "relative font-semibold text-beet-text-primary underline underline-offset-2 cursor-pointer after:absolute after:-inset-x-[8px] after:-inset-y-[13px]";

/// The kept import as one line above the link field. It is there when the window opens or not at
/// all, and its place stays when it is dismissed, so nothing below it moves.
#[component]
pub(super) fn KeptLine(kept: KeptImports, shown: KeptImport, on_open: EventHandler) -> Element {
    let t = use_i18n();
    let last = kept.last.read();
    let dismissed = (kept.dismissed)();
    let gone = dismissed || last.is_none();
    let mut undone = use_signal(|| false);
    let import = last.as_ref().unwrap_or(&shown);
    rsx! {
        // Its own room to press reaches into the margin of the window.
        div { class: "relative -mt-[13px] mb-[16px]",
            for gone in [gone] {
                div {
                    key: "{gone}",
                    class: "flex flex-wrap gap-x-[12px] gap-y-[8px] py-[13px] text-[13px] leading-[18px]",
                    class: if gone { "invisible" },
                    aria_hidden: gone,
                    p { class: "min-w-0 tabular-nums text-beet-gold [overflow-wrap:anywhere]", "{import.line(t)}" }
                    // Ends before the place where Back of the review was pressed.
                    div { class: "flex flex-wrap gap-x-[20px] gap-y-[8px] mr-[clamp(0px,100%-200px,72px)]",
                        button {
                            r#type: "button",
                            class: LINE_WORD,
                            disabled: gone,
                            onmounted: move |opener| async move {
                                if !gone && undone() {
                                    _ = opener.set_focus(true).await;
                                }
                            },
                            onclick: move |_| on_open.call(()),
                            "{import.open_word(t)}"
                        }
                        button {
                            r#type: "button",
                            class: LINE_WORD,
                            disabled: gone,
                            onclick: move |_| kept.dismiss(true),
                            "{t.modal_dismiss()}"
                        }
                    }
                }
            }
            if dismissed && last.is_some() {
                button {
                    r#type: "button",
                    class: "absolute left-0 top-0 min-h-[44px] text-[13px] font-semibold text-beet-text-secondary hover:text-beet-text-primary underline underline-offset-2 cursor-pointer transition-colors",
                    onmounted: move |undo| async move {
                        _ = undo.set_focus(true).await;
                    },
                    onclick: move |_| {
                        undone.set(true);
                        kept.dismiss(false);
                    },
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

    const TOLD: &str = "&#34;Night Walk&#34; imported. 1 song couldn&#39;t start. Review song";
    const LINE: &str =
        "&#34;Night Walk&#34; imported. 1 song couldn&#39;t start. Review song Dismiss";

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
        let line = page.click(*undo.last().expect("Undo"));
        has(&page, LINE);
        page.click(line[1]);
        page.close();
        page.open_window();
        assert!(!page.html().contains("Night Walk"));
    }

    #[test]
    fn undo_gives_back_what_was_dismissed_and_not_what_the_window_opened_with() {
        let mut page = ended(Server::default());
        page.close();
        let window = page.open_window();
        let kept = page.kept();
        page.act(|_| {
            let mut newer = kept.peek().expect("it is kept");
            newer.result.playlist_name = "Late Trains".into();
            kept.set(Some(newer), true);
        });
        let undo = page.click(window[4]);
        assert!(!page.text().contains("couldn"));
        page.click(*undo.last().expect("Undo"));
        has(&page, "&#34;Late Trains&#34; imported.");
        assert!(!page.html().contains("Night Walk"));
    }

    #[test]
    fn a_try_that_ends_after_dismissing_leaves_nothing_to_undo_and_tells_nothing() {
        let mut page = ended(Server::default());
        page.close();
        let window = page.open_window();
        page.click(window[4]);
        has(&page, "Undo Playlist URL");
        let kept = page.kept();
        page.act(|_| kept.learn("batch", &Ok(vec![refused_again()]), true));
        has(&page, "Undo Playlist URL");
        page.act(|_| kept.learn("batch", &Ok(vec![queued()]), true));
        assert!(!page.text().contains("Undo"));
        page.close();
        assert!(!page.html().contains("Night Walk"));
    }

    #[tokio::test]
    async fn an_import_opened_from_its_line_is_not_told_once_more() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.close();
        page.answer(Ok(one_refused(true)));
        has(&page, TOLD);
        let window = page.open_window();
        page.click(window[3]);
        has(&page, "7 of 8 songs added or queued");
        page.close();
        assert!(!page.text().contains("imported."), "{}", page.text());
    }

    // Without a runtime the notice's time is over at once.
    #[tokio::test]
    async fn an_import_that_ends_unseen_tells_of_its_refused_song_and_opens_it() {
        let mut page = Page::with(Server::default(), night_walk());
        page.act(|review| review.import());
        page.close();
        let notice = page.answer(Ok(one_refused(true)));
        has(&page, TOLD);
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
        has(&page, TOLD);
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
