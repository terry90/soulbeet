//! The line between the tools of a list and its rows. It is always there and always as high, so
//! nothing under it moves when it speaks.

use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::IconLoader;

/// Letters of a quoted word that fit into the line on a phone and on a wide window.
const QUOTED_ON_PHONE: usize = 14;
const QUOTED_ON_WIDE: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListStatusTone {
    /// How it is.
    #[default]
    Quiet,
    /// An answer is on its way.
    Busy,
    /// Something failed. What was there is still there.
    Warning,
}

/// The words of the line. A word its listener typed is shortened before the sentence around it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListStatusText {
    full: String,
    wide: String,
    phone: String,
}

impl ListStatusText {
    /// `sentence` puts the typed word into its place.
    pub fn quoting(word: &str, sentence: impl Fn(&str) -> String) -> Self {
        Self {
            full: sentence(word),
            wide: sentence(&shorten(word, QUOTED_ON_WIDE)),
            phone: sentence(&shorten(word, QUOTED_ON_PHONE)),
        }
    }
}

impl From<String> for ListStatusText {
    fn from(text: String) -> Self {
        Self {
            wide: text.clone(),
            phone: text.clone(),
            full: text,
        }
    }
}

impl From<&str> for ListStatusText {
    fn from(text: &str) -> Self {
        text.to_string().into()
    }
}

fn shorten(word: &str, letters: usize) -> String {
    if word.chars().count() <= letters {
        return word.to_string();
    }
    let start: String = word.chars().take(letters).collect();
    format!("{}…", start.trim_end())
}

/// One line, with Retry at its end where something failed. Counts and failures are spoken once they
/// are settled, what is still under way is only shown.
#[component]
pub fn ListStatus(
    /// Nothing to say keeps the line, empty.
    #[props(default, into)]
    text: ListStatusText,
    #[props(default)] tone: ListStatusTone,
    #[props(default)] on_retry: Option<EventHandler<()>>,
    /// The place of the list says the same, and a screen reader needs to hear it once.
    #[props(default)]
    said_below: bool,
    /// Gets the line, which can take the focus from a button that goes away.
    #[props(default)]
    on_line: Option<EventHandler<Rc<MountedData>>>,
) -> Element {
    let t = use_i18n();
    let busy = tone == ListStatusTone::Busy;
    let color = match tone {
        ListStatusTone::Quiet => "text-beet-text-secondary",
        ListStatusTone::Busy => "text-beet-text-primary",
        ListStatusTone::Warning => "text-beet-gold",
    };
    let shortened = (text.full != text.wide || text.full != text.phone).then(|| text.full.clone());

    rsx! {
        div {
            class: "relative flex items-center h-[44px] text-[13px] leading-[18px] {color}",
            "data-list-status": "true",
            tabindex: "-1",
            onmounted: move |evt| {
                if let Some(line) = on_line {
                    line.call(evt.data());
                }
            },
            if busy {
                IconLoader { size: 16, class: "mr-[8px]" }
            }
            p {
                class: "flex-1 min-w-0",
                title: shortened,
                // The words are spoken below, once they are settled.
                aria_hidden: (!busy).then_some("true"),
                span { class: "sm:hidden line-clamp-2", "{text.phone}" }
                span { class: "hidden sm:block truncate", "{text.wide}" }
            }
            span { class: "sr-only", role: "status", aria_live: "polite",
                if !busy && !said_below {
                    "{text.full}"
                }
            }
            if let Some(retry) = on_retry {
                button {
                    r#type: "button",
                    // The word ends where the line ends.
                    class: "shrink-0 h-[44px] sm:h-[40px] ml-[8px] -mr-[12px] px-[12px] rounded-full font-semibold whitespace-nowrap text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors",
                    onclick: move |_| retry.call(()),
                    {t.modal_retry()}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(app: fn() -> Element) -> String {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_line_keeps_its_place_with_nothing_to_say() {
        let html = render(|| rsx! { ListStatus {} });
        assert!(html.contains("h-[44px]"), "{html}");
        assert!(!html.contains("<button"), "{html}");
    }

    #[test]
    fn counts_and_failures_are_spoken_and_a_search_under_way_is_not() {
        let spoken = "aria-live=\"polite\">";
        let html = render(|| rsx! { ListStatus { text: "4 tracks" } });
        assert!(html.contains(&format!("{spoken}4 tracks")), "{html}");
        let html = render(|| rsx! { ListStatus { text: "Searching…", tone: ListStatusTone::Busy } });
        assert!(html.contains(&format!("{spoken}</span>")), "{html}");
        assert!(html.contains("Searching…") && html.contains("animate-spin"), "{html}");
        assert!(!html.contains("<p class=\"flex-1 min-w-0\" aria-hidden"), "{html}");
        let html = render(|| {
            rsx! {
                ListStatus {
                    text: "Couldn't refresh. Last updated 14:32",
                    tone: ListStatusTone::Warning,
                    on_retry: |_| {},
                }
            }
        });
        assert!(html.contains("text-beet-gold"), "{html}");
        assert!(html.contains(">Retry</button>"), "{html}");
        let html = render(|| rsx! { ListStatus { text: "0 matching tracks", said_below: true } });
        assert!(html.contains("0 matching tracks</span>"), "{html}");
        assert!(html.contains(&format!("{spoken}</span>")), "{html}");
    }

    #[test]
    fn a_long_word_loses_its_end_and_the_sentence_does_not() {
        let text = ListStatusText::quoting("Der lange Heimweg nach Hause im Regen", |word| {
            format!("„{word}“ konnte nicht gesucht werden")
        });
        assert_eq!(text.phone, "„Der lange Heim…“ konnte nicht gesucht werden");
        assert!(text.wide.starts_with("„Der lange Heimweg nach Hause"), "{text:?}");
        assert!(text.full.contains("im Regen"), "{text:?}");
        assert_eq!(shorten("Привет", 6), "Привет");
    }
}
