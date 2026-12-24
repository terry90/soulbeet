//! What became of a changed setting, in a place that was there before.

use std::cell::RefCell;
use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::folder_manager::DETAIL;
use crate::{IconAlertCircle, IconLoader};

const RETRY: &str = "whitespace-nowrap font-semibold";

/// The reason, its first sentence, and nothing: the first that fits into `room` is shown.
fn shorter(reason: &str) -> [String; 2] {
    let first = reason.split_once(". ").map_or(reason.to_string(), |(first, _)| format!("{first}."));
    [reason.to_string(), first]
}

type Press = Rc<RefCell<dyn FnMut(())>>;

/// What Retry does. An `Option<EventHandler>` that is `None` while a change is saved and `Some`
/// once it failed belongs to a drawing that is dropped two drawings later, and the page panics.
#[derive(Clone, Default)]
pub struct Retry(Option<Press>);

impl<F: FnMut(()) + 'static> From<F> for Retry {
    fn from(press: F) -> Self {
        Self(Some(Rc::new(RefCell::new(press))))
    }
}

impl PartialEq for Retry {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

/// Runs like the text it covers, with Retry as its last word. A `reason` that would need more lines
/// than that text is shortened.
#[component]
pub fn SettingStatus(
    #[props(default)] saving: bool,
    /// Short words for what went wrong.
    #[props(default)]
    problem: String,
    #[props(default)] reason: String,
    #[props(default, into)] on_retry: Retry,
    /// What Retry asks for again, if it switches the deletion of files. See `deletion_press`.
    #[props(default)]
    starts_deletion: Option<bool>,
) -> Element {
    let t = use_i18n();
    let mut room = use_signal(|| None::<f64>);
    let mut needed = use_signal(|| [0.0_f64; 2]);
    if saving {
        return rsx! {
            p { role: "status", class: "{DETAIL} flex items-center gap-[8px]",
                IconLoader { size: 16 }
                "{t.settings_common_saving()}"
            }
        };
    }
    let reasons = shorter(&reason);
    let height = |e: Event<ResizeData>| e.get_border_box_size().ok().map(|size| size.height);
    // Sizes are rounded to fractions of a pixel.
    let fits = |n: usize| room().is_none_or(|room| needed()[n] <= room + 0.5);
    let said = (0..reasons.len()).find(|n| fits(*n)).map(|n| reasons[n].clone()).unwrap_or_default();
    let has_reason = !reason.is_empty();
    let words = |reason: &str| {
        rsx! {
            IconAlertCircle { size: 16, class: "inline-block align-[-3px] mr-[6px] text-beet-crimson-text" }
            span { class: "text-beet-crimson-text", "{problem}" }
            if !reason.is_empty() { " {reason}" }
        }
    };
    rsx! {
        div {
            // With a reason it is as high as what it covers, whatever is written in it.
            class: if has_reason { "{DETAIL} relative self-stretch [contain:size]" } else { "{DETAIL}" },
            onresize: move |e| {
                if let Some(height) = height(e) {
                    room.set(Some(height));
                }
            },
            // What each needs, measured and never shown.
            if has_reason {
                for (n, reason) in reasons.iter().enumerate() {
                    p { key: "{n}", aria_hidden: "true", class: "absolute inset-x-0 top-0 invisible",
                        onresize: move |e| {
                            if let Some(height) = height(e) {
                                needed.write()[n] = height;
                            }
                        },
                        {words(reason)}
                        if on_retry.0.is_some() {
                            " "
                            span { class: RETRY, "{t.errors_retry()}" }
                        }
                    }
                }
            }
            span { role: "alert", {words(&said)} }
            if let Some(retry) = on_retry.0 {
                " "
                button {
                    r#type: "button",
                    "data-starts-deletion": starts_deletion.map(|on| on.to_string()),
                    // One word for the eye, 44 high for the finger.
                    class: "relative {RETRY} text-beet-leaf-text underline underline-offset-4 cursor-pointer before:absolute before:-inset-x-[8px] before:top-1/2 before:h-[44px] before:-translate-y-1/2",
                    onclick: move |_| (retry.borrow_mut())(()),
                    "{t.errors_retry()}"
                }
            }
        }
    }
}

/// `status` lies in the place of a sentence that keeps its room, so nothing moves when it comes
/// or goes.
#[component]
pub fn InPlaceOf(
    #[props(default)] id: Option<&'static str>,
    sentence: String,
    status: Option<Element>,
    /// For a status that is usually over before anybody could read it.
    #[props(default)]
    late: bool,
) -> Element {
    let (below, above) = match (&status, late) {
        (None, _) => ("", ""),
        (Some(_), true) => ("beet-gives-way", "beet-comes-late"),
        (Some(_), false) => ("invisible", ""),
    };
    rsx! {
        div { class: "grid",
            p { id, class: "{DETAIL} col-start-1 row-start-1 {below}", "{sentence}" }
            if let Some(status) = status {
                div { class: "col-start-1 row-start-1 min-w-0 grid grid-cols-[minmax(0,1fr)] items-start {above}",
                    {status}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(props: InPlaceOfProps) -> String {
        let mut dom = VirtualDom::new_with_props(InPlaceOf, props);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn place(status: Option<Element>, late: bool) -> String {
        render(InPlaceOfProps {
            id: Some("why"),
            sentence: "A song stays".into(),
            status,
            late,
        })
    }

    #[test]
    fn a_status_covers_the_sentence_and_keeps_its_room() {
        let (sentence, covered) = (place(None, false), place(Some(rsx! { "Not saved" }), false));
        assert!(!sentence.contains("invisible") && !sentence.contains("Not saved"));
        assert!(covered.contains("invisible") && covered.contains("Not saved"));
        assert!(covered.contains("A song stays"));
        let late = place(Some(rsx! { "Checking" }), true);
        assert!(late.contains("beet-gives-way") && late.contains("beet-comes-late"));
    }

    #[test]
    fn a_long_reason_is_shortened_to_its_first_sentence() {
        let whole = "Could not reach the server. Check your connection.";
        assert_eq!(shorter(whole), [whole, "Could not reach the server."]);
        assert_eq!(shorter("Busy"), ["Busy", "Busy"]);
        assert_eq!(shorter(""), ["", ""]);
    }

    #[test]
    fn a_status_says_what_went_wrong_once_and_offers_retry() {
        let html = |props: SettingStatusProps| {
            let mut dom = VirtualDom::new_with_props(SettingStatus, props);
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let status = SettingStatusProps {
            saving: false,
            problem: "Couldn’t save.".into(),
            reason: "The server is busy.".into(),
            on_retry: Retry::from(|()| {}),
            starts_deletion: Some(true),
        };
        let refused = html(status.clone());
        let heard = refused.split("role=\"alert\"").nth(1).unwrap();
        assert_eq!(heard.matches("The server is busy.").count(), 1, "{refused}");
        assert!(refused.contains("Retry") && refused.contains("data-starts-deletion=\"true\""));
        let saving = html(SettingStatusProps { saving: true, ..status });
        assert!(saving.contains("Saving...") && !saving.contains("Retry"), "{saving}");
    }

    /// A page draws a failed row again and again, as when another row is saved.
    #[test]
    fn retry_outlives_the_drawing_that_brought_it() {
        thread_local!(static SAVING: std::cell::Cell<bool> = const { std::cell::Cell::new(true) });
        let mut dom = VirtualDom::new(|| {
            let status = if SAVING.get() {
                rsx! { SettingStatus { saving: true } }
            } else {
                rsx! { SettingStatus { problem: "Couldn’t save.", on_retry: |()| {} } }
            };
            rsx! { InPlaceOf { sentence: "A song stays", status } }
        });
        dom.rebuild_in_place();
        SAVING.set(false);
        for _ in 0..4 {
            dom.mark_dirty(ScopeId::APP);
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            assert!(dioxus_ssr::render(&dom).contains("Retry"));
        }
    }
}
