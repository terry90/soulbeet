use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use futures::future::{select, Either};
use shared::download::{DiscardOutcome, DiscardPreview, DiscardReply, DiscardReport, KeptImport};
use soulbeet_i18n::{use_i18n, Translator};

use super::{focus, kept_after, use_held, HELD_LOOK};
use crate::{
    button_classes, friendly_error, friendly_error_in, sleep_ms, use_press_place, ButtonShape,
    ButtonSize, ButtonVariant, ChangingWords, IconLoader, Modal, Notices,
};

/// One of each plural form, the last as wide as a number gets.
const COUNTS: [u64; 4] = [1, 2, 5, 999];

/// How long a confirmed discard may go without an answer.
const ANSWER_WAIT_MS: u32 = 30_000;

pub type DiscardAnswer = Pin<Box<dyn Future<Output = Result<DiscardReply, String>>>>;

/// How a list asks its server about a kept download.
#[derive(Clone, Copy, PartialEq)]
pub struct DiscardRequests {
    /// What discarding the download of this row would delete.
    pub preview: Callback<String, DiscardAnswer>,
    /// Discards the download of this row as reviewed, the second being the review's scope.
    pub discard: Callback<(String, String), DiscardAnswer>,
}

/// A kept download to review: the key of its row, and what its listener calls it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscardTarget {
    pub item: String,
    pub title: String,
}

/// What the refusal of either request settles. An open page can meet a server without them, which
/// is asked for nothing else.
fn settled(error: &ServerFnError) -> Option<DiscardReply> {
    match error {
        ServerFnError::ServerError {
            code: 404 | 405, ..
        } => Some(DiscardReply::Unsupported),
        _ => (kept_after(error) == Some(KeptImport::Gone)).then_some(DiscardReply::Gone),
    }
}

pub fn read_preview(answer: Result<DiscardPreview, ServerFnError>) -> Result<DiscardReply, String> {
    match answer {
        Ok(preview) => Ok(DiscardReply::Review(preview)),
        Err(error) => settled(&error).ok_or_else(|| friendly_error(&error)),
    }
}

/// Only a refusal says that nothing was deleted.
pub fn read_discard(
    answer: Result<DiscardOutcome, ServerFnError>,
    t: Translator,
) -> Result<DiscardReply, String> {
    let error = match answer {
        Ok(outcome) => return Ok(outcome.into()),
        Err(error) => error,
    };
    match (settled(&error), &error) {
        (Some(reply), _) => Ok(reply),
        (
            None,
            ServerFnError::ServerError {
                code: 400..=499, ..
            },
        ) => Err(friendly_error_in(&error, t)),
        _ => Ok(DiscardReply::Unconfirmed),
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Step {
    Checking,
    Review(DiscardPreview),
    /// The files are not the ones that were shown, so nothing was deleted.
    Changed,
    Deleting(DiscardPreview),
    /// Matching stopped, with files left on disk.
    Left(DiscardReport),
    Gone,
    Unsupported,
    Unconfirmed,
    Refused(String),
}

impl Step {
    fn after(answer: Result<DiscardReply, String>) -> Self {
        match answer {
            Ok(DiscardReply::Review(preview)) => Self::Review(preview),
            Ok(DiscardReply::Discarded(report)) => Self::Left(report),
            Ok(DiscardReply::Gone) => Self::Gone,
            Ok(DiscardReply::Unsupported) => Self::Unsupported,
            Ok(DiscardReply::Unconfirmed) => Self::Unconfirmed,
            Err(reason) => Self::Refused(reason),
        }
    }

    /// Nothing can be deleted here any more.
    fn is_over(&self) -> bool {
        matches!(self, Self::Left(_) | Self::Gone | Self::Unsupported)
    }
}

#[component]
fn FileNames(names: Vec<String>) -> Element {
    rsx! {
        ul {
            class: "min-h-[38px] overflow-y-auto studio-scrollbar rounded-[10px] bg-beet-surface border border-beet-border-subtle divide-y divide-beet-border-subtle",
            tabindex: "0",
            for name in names {
                li {
                    key: "{name}",
                    class: "px-3.5 py-2.5 text-[13px] leading-snug text-beet-text-primary [overflow-wrap:anywhere]",
                    "{name}"
                }
            }
        }
    }
}

/// Says what became of the files outside of the review.
fn tell(notices: Notices, t: Translator, name: &str, answer: Result<DiscardReply, String>) {
    match answer {
        Ok(DiscardReply::Discarded(report)) => match (report.left.len(), report.deleted) {
            (0, 0) => notices.confirm(t.downloads_discard_none_done(name)),
            (0, deleted) => notices.confirm(t.downloads_discard_done(deleted as u64)),
            (left, _) => notices.show(t.downloads_discard_left_title(left as u64)),
        },
        Ok(DiscardReply::Review(_)) => notices.show(t.downloads_discard_changed().into()),
        Ok(DiscardReply::Gone) => notices.show(t.downloads_discard_gone().into()),
        Ok(DiscardReply::Unsupported) => notices.show(t.downloads_discard_unsupported().into()),
        Ok(DiscardReply::Unconfirmed) => notices.show(t.downloads_discard_unconfirmed().into()),
        Err(reason) => notices.show(reason),
    }
}

/// Shows exactly what a discard would delete and deletes nothing before its listener says so. It
/// sits beside the list, so an update of the row does not take it away.
///
/// It has one size in every state, so that the red button never comes up under a pointer that is
/// about to press another.
#[component]
pub fn DiscardReview(
    target: DiscardTarget,
    requests: DiscardRequests,
    on_close: EventHandler,
) -> Element {
    let t = use_i18n();
    let held = use_held();
    let notices = try_use_context::<Notices>();
    let mut step = use_signal(|| Step::Checking);
    let mut keep = use_signal(|| None::<Rc<MountedData>>);
    // The press that opened this, and the one that deleted, can be a double one.
    let mut foot = use_press_place();
    let mut show = move |next: Step| {
        if next.is_over() {
            foot.press();
        }
        step.set(next);
    };

    let item = target.item.clone();
    // The button pressed is about to go, so the focus waits on the one that stays.
    let check = use_callback(move |()| {
        foot.press();
        focus(keep.peek().clone());
        step.set(Step::Checking);
        let answer = requests.preview.call(item.clone());
        spawn(async move { show(Step::after(answer.await)) });
    });
    use_hook(|| check.call(()));

    let DiscardTarget { item, title } = target;
    let name = title.clone();
    let discard = use_callback(move |()| {
        if held.is_some() {
            return;
        }
        let Step::Review(preview) = step.peek().clone() else {
            return;
        };
        let answer = requests.discard.call((item.clone(), preview.scope.clone()));
        focus(keep.peek().clone());
        step.set(Step::Deleting(preview));
        let name = name.clone();
        // It goes on when the review is left, and its listener still hears how it went.
        spawn_forever(async move {
            let answer = match select(answer, Box::pin(sleep_ms(ANSWER_WAIT_MS))).await {
                Either::Left((answer, _)) => answer,
                Either::Right(_) => Ok(DiscardReply::Unconfirmed),
            };
            let is_left = step.try_peek().is_err();
            let is_done = matches!(
                &answer,
                Ok(DiscardReply::Discarded(report)) if report.left.is_empty()
            );
            if is_left || is_done {
                if let Some(notices) = notices {
                    tell(notices, t, &name, answer);
                }
                if !is_left {
                    on_close.call(());
                }
                return;
            }
            show(match answer {
                Ok(DiscardReply::Review(_)) => Step::Changed,
                answer => Step::after(answer),
            });
        });
    });

    let step = step();
    let deleting = matches!(step, Step::Deleting(_));
    let over = step.is_over();
    let close = move |()| {
        if !deleting {
            on_close.call(());
        }
    };
    let heading = match &step {
        Step::Review(preview) | Step::Deleting(preview) => match preview.files.len() {
            0 => t.downloads_discard_none_title(&title),
            files => t.downloads_discard_title(files as u64, &title),
        },
        Step::Left(report) => t.downloads_discard_left_title(report.left.len() as u64),
        _ => t.downloads_discard_heading().to_string(),
    };
    let mut headings = vec![
        t.downloads_discard_heading().to_string(),
        t.downloads_discard_none_title(&title),
    ];
    headings.extend(COUNTS.map(|files| t.downloads_discard_title(files, &title)));
    headings.extend(COUNTS.map(|files| t.downloads_discard_left_title(files)));

    let (keep_files, closing) = (t.downloads_discard_keep(), t.modal_close());
    let undecided = matches!(
        step,
        Step::Checking | Step::Review(_) | Step::Changed | Step::Deleting(_)
    );
    let closings = vec![closing.to_string(), keep_files.to_string()];
    let stop = t.downloads_discard_none_confirm();
    let mut confirms = vec![stop.to_string()];
    confirms.extend(COUNTS.map(|files| t.downloads_discard_confirm(files)));
    let confirm = match &step {
        Step::Review(preview) | Step::Deleting(preview) => Some(match preview.files.len() {
            0 => stop.to_string(),
            files => t.downloads_discard_confirm(files as u64),
        }),
        _ => None,
    };
    let danger = button_classes(
        ButtonVariant::DangerSolid,
        ButtonSize::Lg,
        ButtonShape::Pill,
    );
    let room = rsx! {
        span { class: "{danger} invisible", aria_hidden: "true",
            ChangingWords { words: confirms, showing: "" }
        }
    };

    rsx! {
        Modal {
            on_close: close,
            header: rsx! {
                h2 { class: "text-base font-semibold text-beet-text-primary font-display leading-snug [overflow-wrap:anywhere]",
                    ChangingWords { words: headings, showing: heading, align: "items-center justify-items-start" }
                }
            },
            footer: rsx! {
                div { class: "grid grid-cols-1 select-none [&>*]:col-start-1 [&>*]:row-start-1",
                    div { class: "flex flex-wrap justify-end content-end gap-2.5 whitespace-nowrap max-sm:[&>*]:grow",
                        button {
                            r#type: "button",
                            class: format!(
                                "{} {}",
                                button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill),
                                if deleting { "opacity-50" } else { "" },
                            ),
                            autofocus: true,
                            aria_disabled: deleting,
                            onmounted: move |e| keep.set(Some(e.data())),
                            onclick: move |_| {
                                if !over || foot.press() {
                                    close(());
                                }
                            },
                            ChangingWords {
                                words: if over { vec![] } else { closings.clone() },
                                showing: if undecided { keep_files } else { closing },
                            }
                        }
                        if !over {
                            div { class: "relative",
                                {room.clone()}
                                if let Some(confirm) = confirm {
                                    button {
                                        r#type: "button",
                                        class: "{danger} absolute inset-0 size-full",
                                        class: if !deleting && held.is_some() { "{HELD_LOOK}" },
                                        disabled: deleting,
                                        aria_disabled: held.is_some(),
                                        title: held.filter(|_| !deleting),
                                        aria_busy: deleting,
                                        onclick: move |_| {
                                            if foot.press() {
                                                discard.call(());
                                            }
                                        },
                                        if deleting {
                                            IconLoader { size: 15 }
                                        }
                                        "{confirm}"
                                    }
                                }
                            }
                        }
                    }
                    // As high as with both buttons, which have a line each where they are long.
                    if over {
                        div {
                            class: "invisible flex flex-wrap gap-2.5 whitespace-nowrap",
                            aria_hidden: "true",
                            span { class: "{button_classes(ButtonVariant::Secondary, ButtonSize::Lg, ButtonShape::Pill)}",
                                ChangingWords { words: closings, showing: "" }
                            }
                            {room}
                        }
                    }
                }
            },
            div {
                class: "h-[232px] flex flex-col items-start gap-[12px] overflow-y-auto [&>ul]:w-full text-[14px] leading-relaxed text-beet-text-secondary",
                aria_live: "polite",
                match step {
                    Step::Checking => rsx! {
                        p { class: "flex items-center gap-2",
                            IconLoader { size: 14 }
                            "{t.downloads_discard_checking()}"
                        }
                    },
                    Step::Review(preview) | Step::Deleting(preview) => rsx! {
                        Consequences { files: preview.files }
                    },
                    Step::Changed => rsx! {
                        p { "{t.downloads_discard_changed()}" }
                        CheckAgain { on_check: check }
                    },
                    Step::Left(report) => rsx! {
                        p { "{t.downloads_discard_left_hint(report.deleted as u64)}" }
                        FileNames { names: report.left }
                    },
                    Step::Gone => rsx! { p { "{t.downloads_discard_gone()}" } },
                    Step::Unsupported => rsx! { p { "{t.downloads_discard_unsupported()}" } },
                    Step::Unconfirmed => rsx! {
                        p { "{t.downloads_discard_unconfirmed()}" }
                        CheckAgain { on_check: check }
                    },
                    Step::Refused(reason) => rsx! {
                        p { "{reason}" }
                        CheckAgain { on_check: check }
                    },
                }
            }
        }
    }
}

/// Not beside "Keep files": the red button comes up there.
#[component]
fn CheckAgain(on_check: Callback) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            r#type: "button",
            class: "{button_classes(ButtonVariant::Accent, ButtonSize::Lg, ButtonShape::Pill)} shrink-0",
            onclick: move |_| on_check.call(()),
            "{t.downloads_discard_check_again()}"
        }
    }
}

#[component]
fn Consequences(files: Vec<String>) -> Element {
    let t = use_i18n();
    rsx! {
        if files.is_empty() {
            p { "{t.downloads_discard_none_hint()}" }
        } else {
            p { "{t.downloads_discard_hint()}" }
            FileNames { names: files }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::status::testing::{becomes, use_list_that_is};
    use super::*;
    use futures::channel::oneshot;
    use shared::freshness::Freshness;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    type Reply = Result<DiscardReply, String>;

    thread_local! {
        static ANSWERS: RefCell<VecDeque<Reply>> = const { RefCell::new(VecDeque::new()) };
        /// The answer after those, which the test gives later.
        static HELD: Cell<Option<oneshot::Receiver<Reply>>> = const { Cell::new(None) };
        static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
        static CLOSED: Cell<bool> = const { Cell::new(false) };
    }

    fn answer(asked: String) -> DiscardAnswer {
        ASKED.with(|a| a.borrow_mut().push(asked));
        let next = ANSWERS.with(|a| a.borrow_mut().pop_front());
        let held = next.is_none().then(|| HELD.take()).flatten();
        Box::pin(async move {
            match (next, held) {
                (Some(answer), _) => answer,
                (None, Some(held)) => held.await.unwrap(),
                (None, None) => std::future::pending().await,
            }
        })
    }

    fn preview(scope: &str, files: &[&str]) -> DiscardPreview {
        DiscardPreview {
            scope: scope.into(),
            items: vec!["a".into()],
            files: files.iter().map(|f| f.to_string()).collect(),
        }
    }

    /// The dialog once the first of `answers` has come in, and its actions after the close button.
    struct Dialog {
        dom: VirtualDom,
        actions: Vec<dioxus::core::ElementId>,
    }

    impl Dialog {
        fn open(answers: impl IntoIterator<Item = Result<DiscardReply, String>>) -> Self {
            ANSWERS.with(|a| *a.borrow_mut() = answers.into_iter().collect());
            ASKED.with(|a| a.borrow_mut().clear());
            CLOSED.with(|c| c.set(false));
            let mut dom = VirtualDom::new(|| {
                use_list_that_is(Freshness::Live);
                let requests = DiscardRequests {
                    preview: use_callback(|item| answer(format!("preview {item}"))),
                    discard: use_callback(|(item, scope)| {
                        answer(format!("discard {item} {scope}"))
                    }),
                };
                let target = DiscardTarget {
                    item: "a".into(),
                    title: "Night Garden".into(),
                };
                // They count their seconds with tokio.
                let notices = tokio::runtime::Handle::try_current().map(|_| crate::use_notices());
                rsx! {
                    if !CLOSED.with(Cell::get) {
                        DiscardReview { target, requests, on_close: |_| CLOSED.with(|c| c.set(true)) }
                    }
                    if let Ok(notices) = notices {
                        crate::FloatingNotice { notices }
                    }
                }
            });
            // The area around, the panel, the close button, then "Keep files".
            let mut actions = crate::listeners(&mut dom, "click").split_off(3);
            actions.extend(crate::settle_and_find(&mut dom, "click"));
            Self { dom, actions }
        }

        /// Without the words that only keep room.
        fn html(&self) -> String {
            dioxus_ssr::render(&self.dom)
                .split("</span>")
                .filter_map(|part| part.split("invisible\" aria-hidden=\"true\">").next())
                .collect()
        }

        /// The red button, pressed when the press that opened the review is long over.
        fn delete(&mut self) -> dioxus::core::ElementId {
            wait_out();
            let delete = self.actions[1];
            crate::click(&mut self.dom, delete);
            delete
        }

        fn asked(&self) -> Vec<String> {
            ASKED.with(|a| a.borrow().clone())
        }
    }

    /// Until a press is not the second half of a double one any more.
    fn wait_out() {
        std::thread::sleep(std::time::Duration::from_millis(600));
    }

    /// The menu entry that opens the review can lie where the red button comes up.
    #[test]
    fn the_second_half_of_the_press_that_opened_the_review_deletes_nothing() {
        let mut dialog = Dialog::open([Ok(DiscardReply::Review(preview("s1", &["01.flac"])))]);
        let delete = dialog.actions[1];
        crate::click(&mut dialog.dom, delete);
        assert_eq!(dialog.asked(), ["preview a"]);
        dialog.delete();
        assert_eq!(dialog.asked(), ["preview a", "discard a s1"]);
    }

    #[tokio::test]
    async fn nothing_is_deleted_before_the_named_files_are_confirmed() {
        let files = ["01 Wisteria.flac", "02 Moth Lantern.flac"];
        let mut dialog = Dialog::open([Ok(DiscardReply::Review(preview("s1", &files)))]);
        let html = dialog.html();
        assert!(
            html.contains("Delete 2 downloaded files for Night Garden?"),
            "{html}"
        );
        assert!(files.iter().all(|file| html.contains(file)), "{html}");
        assert!(
            html.contains("Songs already in your library stay."),
            "{html}"
        );
        let keep = crate::opening_tag(&html, "autofocus");
        assert!(
            html[html.find(keep).unwrap()..].contains("Keep files"),
            "{html}"
        );
        assert_eq!(dialog.asked(), ["preview a"]);

        // Twice, while the server has not answered.
        dialog.delete();
        dialog.delete();
        assert_eq!(dialog.asked(), ["preview a", "discard a s1"]);

        // "Keep files" can no longer stop it, but holds the focus until the answer.
        let html = dialog.html();
        let held = crate::opening_tag(&html, "autofocus");
        assert!(held.contains("aria-disabled=true"), "{held}");
        assert!(!held.contains(" disabled="), "{held}");
        let keep = dialog.actions[0];
        crate::click(&mut dialog.dom, keep);
        assert!(!CLOSED.with(Cell::get));
    }

    #[test]
    fn nothing_is_deleted_while_the_connection_is_gone() {
        let mut dialog = Dialog::open([Ok(DiscardReply::Review(preview("s1", &["01.flac"])))]);
        becomes(&mut dialog.dom, Freshness::Stale);
        let delete = dialog.actions[1];
        crate::click(&mut dialog.dom, delete);
        assert_eq!(dialog.asked(), ["preview a"]);
        let html = dialog.html();
        assert!(html.contains("01.flac"), "{html}");
        let held = crate::opening_tag(&html, "title=\"Reconnecting…\"");
        assert!(held.contains("aria-disabled=true"), "{held}");

        becomes(&mut dialog.dom, Freshness::Live);
        assert_eq!(dialog.asked(), ["preview a"], "nothing is sent by itself");
        crate::click_later(&mut dialog.dom, delete);
        assert_eq!(dialog.asked(), ["preview a", "discard a s1"]);
    }

    #[test]
    fn keeping_the_files_asks_for_nothing_more() {
        let mut dialog = Dialog::open([Ok(DiscardReply::Review(preview("s1", &["01.flac"])))]);
        let keep = dialog.actions[0];
        crate::click(&mut dialog.dom, keep);
        assert!(CLOSED.with(Cell::get));
        assert_eq!(dialog.asked(), ["preview a"]);
    }

    #[test]
    fn changed_files_are_reviewed_again_before_any_is_deleted() {
        let now = || Ok(DiscardReply::Review(preview("s2", &["01.flac", "02.flac"])));
        let mut dialog = Dialog::open([
            Ok(DiscardReply::Review(preview("s1", &["01.flac"]))),
            now(),
            now(),
        ]);
        wait_out();
        let delete = dialog.actions[1];
        let check = crate::click_and_find(&mut dialog.dom, delete, "click");
        let html = dialog.html();
        assert!(html.contains("These files changed"), "{html}");
        assert!(html.contains("Keep files"), "{html}");
        assert!(!html.contains("Delete "), "no red button: {html}");
        assert_eq!(check.len(), 1, "only Check again");

        crate::click(&mut dialog.dom, check[0]);
        let html = dialog.html();
        assert!(html.contains("Delete 2 downloaded files"), "{html}");
        assert_eq!(dialog.asked(), ["preview a", "discard a s1", "preview a"]);
    }

    #[test]
    fn a_file_that_could_not_be_deleted_is_named() {
        let mut dialog = Dialog::open([
            Ok(DiscardReply::Review(preview("s1", &["01.flac", "02.flac"]))),
            Ok(DiscardReply::Discarded(DiscardReport {
                items: vec!["a".into()],
                deleted: 1,
                left: vec!["02.flac".into()],
            })),
        ]);
        dialog.delete();
        let html = dialog.html();
        assert!(html.contains("1 file could not be deleted"), "{html}");
        assert!(html.contains("1 file was deleted"), "{html}");
        assert!(
            html.contains("02.flac") && !html.contains("01.flac"),
            "{html}"
        );
        assert!(
            !html.contains("Keep files") && !html.contains("Delete 1 file"),
            "{html}"
        );

        // Close has come up where Delete was pressed.
        let close = dialog.actions[0];
        crate::click(&mut dialog.dom, close);
        assert!(!CLOSED.with(Cell::get));
        wait_out();
        crate::click(&mut dialog.dom, close);
        assert!(CLOSED.with(Cell::get));
    }

    #[tokio::test]
    async fn a_deletion_goes_on_without_its_review_and_says_how_it_went() {
        let report = |deleted, left: &[&str]| DiscardReport {
            items: vec!["a".into()],
            deleted,
            left: left.iter().map(|file| file.to_string()).collect(),
        };
        let t = Translator(soulbeet_i18n::Locale::En);
        let files = preview("s1", &["01.flac", "02.flac"]);
        let left = report(1, &["02.flac"]);
        for (answer, said) in [
            (
                Ok(DiscardReply::Discarded(report(2, &[]))),
                t.downloads_discard_done(2),
            ),
            (
                Ok(DiscardReply::Discarded(left)),
                t.downloads_discard_left_title(1),
            ),
            (
                Ok(DiscardReply::Review(files.clone())),
                t.downloads_discard_changed().into(),
            ),
            (Ok(DiscardReply::Gone), t.downloads_discard_gone().into()),
            (
                Ok(DiscardReply::Unconfirmed),
                t.downloads_discard_unconfirmed().into(),
            ),
            (Err("Try again.".to_string()), "Try again.".into()),
        ] {
            let (give, held) = oneshot::channel();
            let mut dialog = Dialog::open([Ok(DiscardReply::Review(files.clone()))]);
            HELD.set(Some(held));
            dialog.delete();
            assert_eq!(dialog.asked(), ["preview a", "discard a s1"]);

            CLOSED.with(|closed| closed.set(true));
            dialog.dom.mark_all_dirty();
            crate::settle_and_find(&mut dialog.dom, "click");
            assert!(!dialog.html().contains("<dialog"), "{}", dialog.html());
            give.send(answer).unwrap();
            crate::settle_and_find(&mut dialog.dom, "click");
            let html = dialog.html();
            let notice = &html[html
                .find("beet-notice-label")
                .unwrap_or_else(|| panic!("{said}: {html}"))..];
            assert!(notice.contains(&said), "{said}: {html}");
        }
    }

    #[test]
    fn a_server_without_the_review_offers_no_discard() {
        let dialog = Dialog::open([Ok(DiscardReply::Unsupported)]);
        let html = dialog.html();
        assert!(html.contains("Update Soulbeet on your server"), "{html}");
        assert_eq!(dialog.actions.len(), 1, "only Close");
        assert_eq!(dialog.asked(), ["preview a"]);
    }

    #[test]
    fn an_unanswered_discard_is_checked_before_another_one() {
        let mut dialog = Dialog::open([
            Ok(DiscardReply::Review(preview("s1", &["01.flac"]))),
            Ok(DiscardReply::Unconfirmed),
            Ok(DiscardReply::Gone),
        ]);
        wait_out();
        let delete = dialog.actions[1];
        let check = crate::click_and_find(&mut dialog.dom, delete, "click");
        let html = dialog.html();
        assert!(html.contains("may already be deleted"), "{html}");
        assert_eq!(check.len(), 1, "only Check again");
        // The red button takes no place of another.
        let foot = html.find("autofocus").unwrap();
        assert!(html.find("Check again").unwrap() < foot, "{html}");
        crate::click(&mut dialog.dom, check[0]);
        assert!(dialog.html().contains("Nothing is waiting here any more"));
        assert_eq!(dialog.asked(), ["preview a", "discard a s1", "preview a"]);
    }

    #[test]
    fn only_an_answer_says_what_became_of_the_files() {
        let t = Translator(soulbeet_i18n::Locale::En);
        let error = |code| ServerFnError::ServerError {
            message: "no".into(),
            code,
            details: None,
        };
        for code in [404, 405] {
            assert_eq!(
                read_preview(Err(error(code))),
                Ok(DiscardReply::Unsupported)
            );
            assert_eq!(
                read_discard(Err(error(code)), t),
                Ok(DiscardReply::Unsupported)
            );
        }
        assert_eq!(
            read_discard(Err(error(401)), t),
            Err(t.errors_session_expired().into())
        );
        assert!(read_preview(Err(error(502))).is_err());
        let garbled = ServerFnError::Deserialization("eof".into());
        for lost in [error(502), garbled] {
            assert_eq!(read_discard(Err(lost), t), Ok(DiscardReply::Unconfirmed));
        }
    }
}
