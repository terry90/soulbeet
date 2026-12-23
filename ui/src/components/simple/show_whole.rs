use dioxus::prelude::*;

/// Scrolls just far enough to show the element with this id whole. The desktop app drops "nearest"
/// from the scroll options of Dioxus: it aligns with the top and can move the whole window.
pub fn show_whole(id: &str) {
    document::eval(&format!(
        r#"document.getElementById("{id}")?.scrollIntoView({{ block: "nearest" }})"#
    ));
}
