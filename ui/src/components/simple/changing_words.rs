use dioxus::prelude::*;

use crate::IconLoader;

/// The words of a place that says different things, such as a button while it works. All of them
/// lie in one grid cell, so the place always has the size of the longest and nothing around it
/// moves. In a button that is the width, in a paragraph the height of the longest sentence.
#[component]
pub fn ChangingWords(
    /// What the place can say besides `showing`.
    words: Vec<String>,
    /// What it says now. Nothing while empty, the place stays.
    #[props(into)]
    showing: String,
    /// The one with a spinner before it, where no icon stands beside the words to give way to it.
    #[props(default, into)]
    working: Option<String>,
    /// How shorter words lie in the place, as grid classes.
    #[props(default = "place-items-center")]
    align: &'static str,
) -> Element {
    let hidden = (words.into_iter().chain(working.clone())).filter(|word| *word != showing);
    rsx! {
        span { class: "grid min-w-0 {align}",
            Words { spinner: working.as_ref() == Some(&showing), text: showing.clone() }
            for (index, word) in hidden.enumerate() {
                Words { key: "{index}", spinner: working.as_ref() == Some(&word), hidden: true, text: word.clone() }
            }
        }
    }
}

#[component]
fn Words(text: String, spinner: bool, #[props(default)] hidden: bool) -> Element {
    rsx! {
        span {
            class: "col-start-1 row-start-1 min-w-0",
            class: if spinner { "inline-flex items-center gap-[8px]" },
            class: if hidden { "invisible" },
            aria_hidden: hidden.then_some("true"),
            if spinner && hidden {
                span { class: "size-[16px] shrink-0" }
            } else if spinner {
                IconLoader { size: 16 }
            }
            "{text}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(showing: &str, working: Option<&str>) -> String {
        let mut dom = VirtualDom::new_with_props(
            ChangingWords,
            ChangingWordsProps {
                words: vec!["Save".into(), "Try again".into()],
                showing: showing.into(),
                working: working.map(str::to_string),
                align: "place-items-center",
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// The opening tag of the element that holds `word`.
    fn tag_of<'a>(html: &'a str, word: &str) -> &'a str {
        let end = html
            .find(&format!("{word}</span>"))
            .unwrap_or_else(|| panic!("{word} in {html}"));
        let start = html[..end].rfind("<span class=\"col-start-1").unwrap();
        &html[start..end]
    }

    #[test]
    fn every_word_lies_in_the_same_cell_and_only_one_is_seen_and_read() {
        let html = render("Save", None);
        for word in ["Save", "Try again"] {
            assert_eq!(html.matches(word).count(), 1, "{word} in {html}");
            assert!(
                tag_of(&html, word).contains("col-start-1 row-start-1"),
                "{html}"
            );
        }
        assert!(!tag_of(&html, "Save").contains("aria-hidden"), "{html}");
        assert!(!tag_of(&html, "Save").contains("invisible"), "{html}");
        assert!(
            tag_of(&html, "Try again").contains("aria-hidden=\"true\""),
            "{html}"
        );
        assert!(tag_of(&html, "Try again").contains("invisible"), "{html}");
        for focusable in ["tabindex", "<button", "<a", "<input"] {
            assert!(!html.contains(focusable), "{focusable} in {html}");
        }
    }

    #[test]
    fn the_word_with_the_spinner_keeps_its_room_and_does_not_turn_while_hidden() {
        let resting = render("Save", Some("Saving..."));
        assert!(!resting.contains("<svg"), "{resting}");
        assert!(
            tag_of(&resting, "Saving...").contains("size-[16px] shrink-0"),
            "{resting}"
        );
        assert!(
            tag_of(&resting, "Saving...").contains("gap-[8px]"),
            "{resting}"
        );
        assert!(
            tag_of(&resting, "Saving...").contains("aria-hidden=\"true\""),
            "{resting}"
        );

        let working = render("Saving...", Some("Saving..."));
        assert_eq!(working.matches("Saving...").count(), 1, "{working}");
        assert!(
            tag_of(&working, "Saving...").contains("width=\"16\""),
            "{working}"
        );
        assert!(
            tag_of(&working, "Saving...").contains("gap-[8px]"),
            "{working}"
        );
        assert!(tag_of(&working, "Save").contains("invisible"), "{working}");
    }

    #[test]
    fn a_place_with_nothing_to_say_keeps_its_words_hidden() {
        let html = render("", None);
        for word in ["Save", "Try again"] {
            assert!(
                tag_of(&html, word).contains("invisible"),
                "{word} in {html}"
            );
        }
    }
}
