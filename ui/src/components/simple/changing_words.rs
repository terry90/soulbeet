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
    /// The one with a spinner before it.
    #[props(default, into)]
    working: Option<String>,
    /// 16 px, stands before every other word and gives way to the spinner. Icon and word lie in
    /// the place as one.
    #[props(default)]
    icon: Option<Element>,
    /// Between icon and word.
    #[props(default = "mr-[8px]")]
    icon_gap: &'static str,
    /// How shorter words lie in the place, as grid classes.
    #[props(default = "place-items-center")]
    align: &'static str,
) -> Element {
    let hidden = (words.into_iter().chain(working.clone())).filter(|word| *word != showing);
    let before = |word: &str| {
        if word.is_empty() {
            None
        } else if working.as_deref() == Some(word) {
            Some(rsx! { IconLoader { size: 16 } })
        } else {
            icon.clone()
        }
    };
    rsx! {
        span { class: "grid min-w-0 {align}",
            Words { before: before(&showing), icon_gap, shown: true, text: showing.clone() }
            for (index, word) in hidden.enumerate() {
                Words { key: "{index}", before: before(&word), icon_gap, text: word.clone() }
            }
        }
    }
}

#[component]
fn Words(
    text: String,
    before: Option<Element>,
    icon_gap: &'static str,
    #[props(default)] shown: bool,
) -> Element {
    rsx! {
        span {
            class: "col-start-1 row-start-1 min-w-0",
            class: if !shown { "invisible" },
            aria_hidden: (!shown).then_some("true"),
            if let Some(before) = &before {
                // In the line, not beside it, so that it stays with words that need two lines. Its
                // middle is that of a capital.
                span { class: "{icon_gap} inline-grid size-[16px] place-items-center align-[calc(0.35em-8px)]",
                    if shown {
                        {before}
                    }
                }
            }
            "{text}"
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::IconUndo;

    /// The place before a word, 16 px and 8 to the word.
    const BEFORE: &str = "mr-[8px] inline-grid size-[16px]";

    fn render(showing: &str, working: Option<&str>) -> String {
        render_with(None, showing, working)
    }

    fn render_with(icon: Option<Element>, showing: &str, working: Option<&str>) -> String {
        let mut dom = VirtualDom::new_with_props(
            ChangingWords,
            ChangingWordsProps {
                words: vec!["Save".into(), "Try again".into()],
                showing: showing.into(),
                working: working.map(str::to_string),
                icon,
                icon_gap: "mr-[8px]",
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
        assert!(tag_of(&resting, "Saving...").contains(BEFORE), "{resting}");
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
        assert!(tag_of(&working, "Saving...").contains(BEFORE), "{working}");
        assert!(tag_of(&working, "Save").contains("invisible"), "{working}");
    }

    #[test]
    fn an_icon_is_not_seen_while_nothing_is_said() {
        let html = render_with(Some(rsx! { IconUndo { size: 16 } }), "", Some("Saving..."));
        assert!(!html.contains("<svg"), "{html}");
        assert_eq!(html.matches(BEFORE).count(), 3, "{html}");
    }

    #[test]
    fn an_icon_lies_in_the_cell_with_every_word_and_gives_way_to_the_spinner() {
        let icon = || Some(rsx! { IconUndo { size: 16 } });
        let resting = render_with(icon(), "Save", Some("Saving..."));
        for word in ["Save", "Try again", "Saving..."] {
            let tag = tag_of(&resting, word);
            assert!(tag.contains(BEFORE), "{tag}");
            assert_eq!(tag.contains("<svg"), word == "Save", "{tag}");
        }
        assert!(!resting.contains("animate-spin"), "{resting}");

        let working = render_with(icon(), "Saving...", Some("Saving..."));
        assert_eq!(working.matches("<svg").count(), 1, "{working}");
        assert!(
            tag_of(&working, "Saving...").contains("animate-spin"),
            "{working}"
        );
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
