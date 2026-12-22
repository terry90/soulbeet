//! The line between the tools of a list and its rows. It is always there and always as high, so
//! nothing under it moves when it speaks.

use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconLoader, IconRefreshCw, IconX};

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

/// One line with up to two buttons at its end. Counts and failures are spoken once they are
/// settled, what is still under way is only shown.
#[component]
pub fn ListStatus(
    /// Nothing to say keeps the line, empty.
    #[props(default, into)]
    text: ListStatusText,
    #[props(default)] tone: ListStatusTone,
    #[props(default)] on_retry: Option<EventHandler<()>>,
    #[props(default)] on_clear: Option<EventHandler<()>>,
    /// Gets the line, which can take the focus from a button that goes away.
    #[props(default)]
    on_line: Option<EventHandler<Rc<MountedData>>>,
) -> Element {
    const WORDS: &str = "h-[40px] px-[12px] rounded-full text-[13px] font-semibold whitespace-nowrap";
    let t = use_i18n();
    let mut room = use_signal(|| f64::INFINITY);
    let mut needed = use_signal(|| 0.0);
    let width = |e: &Event<ResizeData>| e.get_border_box_size().map(|size| size.width);
    // Sizes are rounded to fractions of a pixel.
    let fits = use_memo(move || needed() <= room() + 0.5);

    let busy = tone == ListStatusTone::Busy;
    let color = match tone {
        ListStatusTone::Quiet => "text-beet-text-secondary",
        ListStatusTone::Busy => "text-beet-text-primary",
        ListStatusTone::Warning => "text-beet-gold",
    };
    let shortened = (text.full != text.wide || text.full != text.phone).then(|| text.full.clone());
    let buttons = [
        on_retry.map(|press| (true, t.modal_retry(), press)),
        on_clear.map(|press| (false, t.library_clear_filter(), press)),
    ];
    let buttons: Vec<_> = buttons.into_iter().flatten().collect();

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
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // What the line takes with the words of its buttons, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "flex w-max pr-[8px]",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            needed.set(width);
                        }
                    },
                    span { class: "whitespace-nowrap", "{text.wide}" }
                    for (retries, word, _) in &buttons {
                        span { key: "{retries}", class: WORDS, "{word}" }
                    }
                }
            }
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
                if !busy {
                    "{text.full}"
                }
            }
            if !buttons.is_empty() {
                div { class: "flex shrink-0 sm:gap-[4px] ml-[8px] -mr-[14px] sm:-mr-[12px] text-beet-text-primary",
                    for (retries, word, press) in buttons {
                        button {
                            key: "{retries}",
                            r#type: "button",
                            aria_label: word,
                            title: word,
                            class: "inline-flex items-center justify-center cursor-pointer rounded-full hover:bg-beet-surface-high transition-colors w-[44px] h-[44px]",
                            class: if fits() { "sm:w-auto sm:h-[40px] sm:px-[12px]" } else { "sm:w-[40px] sm:h-[40px]" },
                            onclick: move |_| press.call(()),
                            span { class: if fits() { "inline-flex sm:hidden" } else { "inline-flex" },
                                if retries {
                                    IconRefreshCw { size: 16 }
                                } else {
                                    IconX { size: 16 }
                                }
                            }
                            if fits() {
                                span { class: "hidden sm:inline text-[13px] font-semibold whitespace-nowrap", "{word}" }
                            }
                        }
                    }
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
        assert!(html.contains("aria-label=\"Retry\""), "{html}");
        assert!(!html.contains("Clear filter"), "{html}");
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
