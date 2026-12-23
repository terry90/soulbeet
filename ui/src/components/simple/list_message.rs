use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::prelude::*;

use crate::{IconLoader, FOCUS_RING};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

const PLACE: &str = "grid grid-cols-1 justify-items-center text-center";
const TITLE: &str = "text-[14px] font-medium leading-[20px] text-balance break-words";
const LINE: &str = "mt-[4px] text-[13px] leading-[20px] text-balance break-words";
const BUTTON: &str = "mt-[20px] inline-flex min-h-[44px] items-center justify-center rounded-full border px-[20px] text-[14px] font-semibold";
const QUIET: &str = "border-beet-border-default bg-beet-surface-high text-beet-text-primary not-aria-disabled:hover:border-beet-border-strong not-aria-disabled:hover:bg-beet-surface-highest";
const MAIN: &str = "gap-[8px] border-transparent bg-beet-leaf-solid text-beet-leaf-ink not-aria-disabled:hover:brightness-105";

/// Something a [`ListMessage`] can say besides a failure.
#[derive(Debug, Clone, PartialEq)]
pub struct ListHint {
    pub title: String,
    pub line: String,
    pub has_button: bool,
}

/// Stands where a list would: nothing in it yet, still loading, failed, or not to be had now. Icon
/// and title keep their place in all of these. Render one and change what it says, so that a screen
/// reader hears the change.
#[component]
pub fn ListMessage(
    /// 28 px. A spinner stands in its place while `busy`.
    icon: Element,
    #[props(into)] title: String,
    #[props(default, into)] line: Option<String>,
    /// The words of the one button.
    #[props(default, into)]
    action: Option<String>,
    #[props(default)] on_action: Option<EventHandler<()>>,
    /// 16 px. With it the button is the main one of the page.
    #[props(default)]
    action_icon: Option<Element>,
    /// The list is on its way. The button is held back.
    #[props(default)]
    busy: bool,
    /// The list could not be loaded, which trying again can mend.
    #[props(default)]
    failed: bool,
    /// The title for a list that failed. The place then always has the height of that title, a
    /// reason of two lines and the button, so that nothing below it moves. Longer reasons are cut.
    #[props(default, into)]
    room_for: Option<String>,
    /// The longest things it says besides a failure. There is room for these too.
    #[props(default)]
    room_for_hints: Vec<ListHint>,
    /// The space around it, as classes.
    #[props(default = "px-[24px] py-[48px]")]
    space: &'static str,
    /// The id of what takes the keyboard focus when a list comes in place of the focused message.
    #[props(default)]
    then_focus: Option<&'static str>,
    /// Shows a long reason to its end, where the place around it scrolls.
    #[props(default)]
    is_whole: bool,
    /// Something over it says the same. Screen readers do not hear it from here.
    #[props(default)]
    is_covered: bool,
) -> Element {
    let tone = if failed {
        "text-beet-gold"
    } else {
        "text-beet-text-secondary"
    };
    // Counts finished attempts: the same failure once more is new text, or nobody would hear it.
    let attempts = use_hook(|| Rc::new(Cell::new((false, 0u32))));
    let (was_busy, mut attempt) = attempts.get();
    attempt += u32::from(was_busy && !busy);
    attempts.set((busy, attempt));

    // Focus on a button that goes would fall back to the top of the page. The words get an id once
    // they need it: before that the server and the browser would count differently.
    let words = use_hook(|| Rc::new(Cell::new(None::<usize>)));
    let on_button = use_hook(|| Rc::new(Cell::new(false)));
    let on_words = use_hook(|| Rc::new(Cell::new(false)));
    if action.is_none() && on_button.take() {
        let id = words.get();
        words.set(id.or_else(|| Some(NEXT_ID.fetch_add(1, Ordering::Relaxed))));
        if let Some(id) = words.get() {
            document::eval(&focus_script(&words_id(id)));
        }
    }
    use_drop({
        let (on_button, on_words) = (on_button.clone(), on_words.clone());
        move || {
            if let (true, Some(id)) = (on_button.get() || on_words.get(), then_focus) {
                document::eval(&focus_script(id));
            }
        }
    });
    let cut = failed && room_for.is_some() && !is_whole;
    let look = if action_icon.is_some() { MAIN } else { QUIET };
    rsx! {
        div { class: "{PLACE} {space}",
            {unseen(room_for, room_for_hints)}
            div { class: "col-start-1 row-start-1 flex w-full flex-col items-center",
                div { class: "grid size-[44px] place-items-center {tone}",
                    if busy {
                        IconLoader { size: 28 }
                    } else {
                        {icon}
                    }
                }
                // An alert is read even when it takes the place of a list. Polite, it waits its turn.
                div {
                    class: "mt-[12px] w-full max-w-[384px] outline-none",
                    role: match failed {
                        _ if is_covered => None,
                        true => Some("alert"),
                        false => Some("status"),
                    },
                    aria_live: if is_covered { "off" } else { "polite" },
                    id: words.get().map(words_id),
                    tabindex: "-1",
                    onfocus: {
                        let on_words = on_words.clone();
                        move |_| on_words.set(true)
                    },
                    onblur: move |_| on_words.set(false),
                    for attempt in [attempt] {
                        div { key: "{attempt}",
                            p { class: "text-beet-text-primary {TITLE}", "{title}" }
                            if let Some(line) = &line {
                                p {
                                    class: "text-beet-text-secondary {LINE}",
                                    class: if cut { "line-clamp-2" },
                                    title: cut.then(|| line.clone()),
                                    "{line}"
                                }
                            }
                        }
                    }
                }
                if let Some(action) = action {
                    button {
                        r#type: "button",
                        class: "{BUTTON} cursor-pointer transition-colors aria-disabled:cursor-wait aria-disabled:opacity-50 {FOCUS_RING}",
                        class: "{look}",
                        aria_busy: busy.then_some("true"),
                        aria_disabled: busy.then_some("true"),
                        onfocus: {
                            let on_button = on_button.clone();
                            move |_| on_button.set(true)
                        },
                        onblur: move |_| on_button.set(false),
                        onclick: move |_| {
                            if let (false, Some(on_action)) = (busy, on_action) {
                                on_action.call(());
                            }
                        },
                        {action_icon}
                        "{action}"
                    }
                }
            }
        }
    }
}

/// The room of a [`ListMessage`] with the same words and nothing in it, for a place that shows the
/// list at the same height.
#[component]
pub(crate) fn ListRoom(
    #[props(into)] room_for: String,
    room_for_hints: Vec<ListHint>,
    space: &'static str,
) -> Element {
    rsx! {
        div { class: "{PLACE} {space}", {unseen(Some(room_for), room_for_hints)} }
    }
}

/// Hidden real words, so that the room is right for every language and size of text.
fn unseen(room_for: Option<String>, room_for_hints: Vec<ListHint>) -> Element {
    let failure = room_for.map(|title| ListHint {
        title,
        line: "\u{a0}\n\u{a0}".to_string(),
        has_button: true,
    });
    rsx! {
        for hint in failure.into_iter().chain(room_for_hints) {
            // 56 is the icon above the title.
            div {
                class: "invisible col-start-1 row-start-1 flex w-full max-w-[384px] flex-col items-center pt-[56px]",
                aria_hidden: "true",
                p { class: TITLE, "{hint.title}" }
                p { class: "whitespace-pre-line {LINE}", "{hint.line}" }
                if hint.has_button {
                    span { class: BUTTON, "\u{a0}" }
                }
            }
        }
    }
}

fn words_id(id: usize) -> String {
    format!("list-message-{id}")
}

/// Once this change is through, and again for a heading that comes a moment later. The page stays
/// where it was scrolled to.
pub(crate) fn focus_script(id: &str) -> String {
    format!(
        r#"const next = () => document.getElementById("{id}")?.focus({{ preventScroll: true }});
        queueMicrotask(next);
        setTimeout(() => {{ if (document.activeElement === document.body) next(); }}, 50);"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, give_focus, listeners, opening_tag, settle, IconCloudOff};
    use dioxus::core::Mutation;
    use dioxus::document::{Document, Eval, NoOpDocument};
    use soulbeet_i18n::{Locale, Translator};
    use std::{cell::RefCell, collections::BTreeSet};

    /// A list that failed to load, and how often its button was heard.
    fn failed(locale: Locale, busy: bool) -> (VirtualDom, Rc<Cell<u32>>) {
        let heard = Rc::new(Cell::new(0));
        let dom = VirtualDom::new_with_props(
            |(locale, busy, heard): (Locale, bool, Rc<Cell<u32>>)| {
                let t = Translator(locale);
                rsx! {
                    ListMessage {
                        icon: rsx! { IconCloudOff { size: 28 } },
                        title: t.activity_err_load_shares(),
                        line: "Timed out",
                        action: t.modal_retry(),
                        on_action: move |_| heard.set(heard.get() + 1),
                        busy,
                        failed: true,
                    }
                }
            },
            (locale, busy, heard.clone()),
        );
        (dom, heard)
    }

    #[test]
    fn a_failure_is_read_politely_and_can_be_tried_again() {
        for (locale, title, retry) in [
            (Locale::En, "Could not load shared music history", "Retry"),
            (
                Locale::Ru,
                "Не удалось загрузить историю обмена",
                "Повторить",
            ),
        ] {
            let (mut dom, heard) = failed(locale, false);
            let button = listeners(&mut dom, "click")[0];
            let html = dioxus_ssr::render(&dom);
            let (_, region) = html
                .split_once("role=\"alert\" aria-live=\"polite\"")
                .unwrap();
            let (read, after) = region.split_once("</div>").unwrap();
            assert!(read.contains(title) && read.contains("Timed out"), "{html}");
            assert!(after.contains(retry) && !read.contains(retry), "{html}");
            assert!(html.contains("text-beet-gold") && !html.contains("animate-spin"));
            click(&mut dom, button);
            assert_eq!(heard.get(), 1);
        }
    }

    #[test]
    fn the_button_stays_and_is_held_back_while_the_list_loads_again() {
        let (mut dom, heard) = failed(Locale::En, true);
        let button = listeners(&mut dom, "click")[0];
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains("animate-spin") && !html.contains("m2 2 20 20"),
            "{html}"
        );
        let tag = crate::opening_tag(&html, "type=\"button\"");
        assert!(
            tag.contains("aria-busy=\"true\"") && tag.contains("aria-disabled=\"true\""),
            "{tag}"
        );
        assert!(
            !tag.contains(" disabled="),
            "keeps the keyboard focus: {tag}"
        );
        click(&mut dom, button);
        assert_eq!(heard.get(), 0);
    }

    #[test]
    fn an_empty_list_is_no_failure() {
        let html = dioxus_ssr::render_element(rsx! {
            ListMessage { icon: rsx! { IconCloudOff { size: 28 } }, title: "Nothing here" }
        });
        assert!(
            html.contains("role=\"status\" aria-live=\"polite\""),
            "{html}"
        );
        assert!(
            !html.contains("text-beet-gold") && !html.contains("<button"),
            "{html}"
        );
    }

    /// Hidden under what it says lie the failure with two lines and the longest hints, in the type
    /// of the shown ones.
    #[test]
    fn a_place_with_room_is_as_high_in_every_state() {
        let failure = "Could not load shared music history";
        let hint = |line: &str, has_button| ListHint {
            title: "Hint".to_string(),
            line: line.to_string(),
            has_button,
        };
        let reason = "The server took too long";
        let html = |failed: bool| {
            let (title, line) = if failed {
                (failure, Some(reason.to_string()))
            } else {
                ("Loading...", None)
            };
            dioxus_ssr::render_element(rsx! {
                ListMessage {
                    icon: rsx! { IconCloudOff { size: 28 } },
                    title,
                    line,
                    action: failed.then(|| "Retry".to_string()),
                    busy: !failed,
                    failed,
                    room_for: failure,
                    room_for_hints: vec![hint("Turn this mode off", true), hint("Click Share", false)],
                }
            })
        };
        let (loading, failed) = (html(false), html(true));
        let room = |html: &str| {
            let rest = &html[html.find("<div class=\"invisible").unwrap()..];
            rest[..rest.find("size-[44px]").unwrap()].to_string()
        };
        let hidden = room(&loading);
        assert_eq!(hidden, room(&failed));
        assert_eq!(hidden.matches("aria-hidden=\"true\"").count(), 3);
        assert_eq!(
            hidden.matches(&format!("<span class=\"{BUTTON}\"")).count(),
            2
        );
        assert!(hidden.contains(&format!(
            "<p class=\"{TITLE}\">{failure}</p><p class=\"whitespace-pre-line {LINE}\">\u{a0}\n\u{a0}</p>"
        )));
        for line in ["Turn this mode off</p><span", "Click Share</p></div>"] {
            assert!(hidden.contains(line), "{line} in {hidden}");
        }
        for (same, times) in [(TITLE, 4), (LINE, 4), (BUTTON, 3)] {
            assert_eq!(failed.matches(same).count(), times, "{same} in {failed}");
        }
        assert!(
            failed.contains("line-clamp-2") && failed.contains(&format!("title=\"{reason}\"")),
            "{failed}"
        );
        assert!(!loading.contains("line-clamp-2"), "{loading}");
    }

    /// What was asked of the page.
    #[derive(Default)]
    struct Scripts(RefCell<Vec<String>>);

    impl Document for Scripts {
        fn eval(&self, js: String) -> Eval {
            self.0.borrow_mut().push(js.clone());
            NoOpDocument.eval(js)
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Shown {
        Failed,
        Loading,
        Empty,
        Songs,
    }

    /// What the page is asked when the message changes from a failure to `next`, one after the
    /// other, and how it looks in the end.
    fn after_retry(on_button: bool, next: &[Shown]) -> (Vec<String>, String) {
        type Handle = Rc<RefCell<Option<Signal<Shown>>>>;
        let (handle, scripts) = (Handle::default(), Rc::new(Scripts::default()));
        let mut dom = VirtualDom::new_with_props(
            |handle: Handle| {
                let shown = use_signal(|| Shown::Failed);
                *handle.borrow_mut() = Some(shown);
                rsx! {
                    h2 { id: "songs", tabindex: "-1", "Songs" }
                    if shown() != Shown::Songs {
                        ListMessage {
                            icon: rsx! { IconCloudOff { size: 28 } },
                            title: "Could not load",
                            action: (shown() == Shown::Failed).then(|| "Retry".to_string()),
                            busy: shown() == Shown::Loading,
                            failed: shown() == Shown::Failed,
                            then_focus: "songs",
                        }
                    }
                }
            },
            handle.clone(),
        )
        .with_root_context(scripts.clone() as Rc<dyn Document>);
        let places = listeners(&mut dom, "focus");
        assert_eq!(places.len(), 2, "the words and the button");
        if on_button {
            give_focus(&mut dom, places[1]);
        }
        let mut shown = handle.borrow().unwrap();
        for next in next {
            dom.in_scope(ScopeId::APP, || shown.set(*next));
            settle(&mut dom);
        }
        (scripts.0.take(), dioxus_ssr::render(&dom))
    }

    #[test]
    fn the_focus_of_the_button_goes_on_to_the_heading_of_the_list() {
        let list = [Shown::Songs];
        assert_eq!(after_retry(true, &list).0, [focus_script("songs")]);
        assert!(focus_script("songs")
            .contains("getElementById(\"songs\")?.focus({ preventScroll: true })"));
        assert!(after_retry(false, &list).0.is_empty());
    }

    #[test]
    fn the_focus_of_the_button_goes_on_to_the_words_without_it() {
        let changes = [Shown::Loading, Shown::Empty];
        let (scripts, html) = after_retry(true, &changes);
        let words = opening_tag(&html, "role=\"status\"");
        let id = words
            .split("id=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next());
        assert_eq!(scripts, [focus_script(id.expect("the words have an id"))]);
        let (scripts, html) = after_retry(false, &changes);
        assert!(
            scripts.is_empty() && !html.contains("list-message-"),
            "{html}"
        );
    }

    #[test]
    fn the_same_failure_once_more_is_read_once_more() {
        type Handle = Rc<RefCell<Option<Signal<bool>>>>;
        let handle = Handle::default();
        let mut dom = VirtualDom::new_with_props(
            |handle: Handle| {
                let busy = use_signal(|| false);
                *handle.borrow_mut() = Some(busy);
                rsx! {
                    ListMessage {
                        icon: rsx! { IconCloudOff { size: 28 } },
                        title: "Could not load",
                        line: "Timed out",
                        action: "Retry",
                        busy: busy(),
                        failed: true,
                    }
                }
            },
            handle.clone(),
        );
        dom.rebuild_in_place();
        let mut busy = handle.borrow().unwrap();
        let mut said = |now: bool| {
            dom.in_scope(ScopeId::APP, || busy.set(now));
            let edits = dom.render_immediate_to_vec().edits.into_iter();
            let texts = edits.filter_map(|edit| match edit {
                Mutation::CreateTextNode { value, .. } => Some(value),
                _ => None,
            });
            texts.collect::<BTreeSet<_>>()
        };
        for _ in 0..2 {
            assert!(said(true).is_empty(), "nothing new while it tries again");
            let again = ["Could not load", "Timed out"].map(String::from);
            assert_eq!(said(false), BTreeSet::from(again));
        }
    }
}
