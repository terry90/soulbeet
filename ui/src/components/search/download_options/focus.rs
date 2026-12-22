//! Where the keyboard goes on, when what had the focus is no longer on the page.

use dioxus::prelude::*;

use super::{RESULT_ID, TITLE_ID};

/// Puts the focus on `find`, once it is drawn.
fn focus_on(find: String) {
    document::eval(&format!(
        "let tries = 30; \
        const go = () => {{ \
            const at = {find}; \
            if (!at && tries-- > 0) return requestAnimationFrame(go); \
            at?.focus({{ preventScroll: true }}); \
            at?.scrollIntoView({{ block: 'nearest' }}); \
        }}; \
        requestAnimationFrame(go)"
    ));
}

const NAME: &str = "((at) => at.getAttribute('aria-label') || at.textContent.trim())";
const OPENER: &str = "window.soulbeetPickOpener";

pub(super) fn on_id(id: &str) {
    focus_on(format!("document.getElementById('{id}')"));
}

/// On the row of a song. Its source may be closed or hidden by now.
pub(super) fn on_song(key: &str) {
    let key = serde_json::Value::from(key);
    focus_on(format!(
        "(Array.from(document.querySelectorAll('[data-song]')).find((row) => row.dataset.song === {key}) \
            ?? document.getElementById('{RESULT_ID}') ?? document.getElementById('{TITLE_ID}'))"
    ));
}

/// The button that opens the page goes away with the view around it, and is another one when the
/// view is back. So it is known by its name and its place among those of the same name.
pub(super) fn remember_opener() {
    document::eval(&format!(
        "const at = document.activeElement; \
        const alike = (name) => Array.from(document.querySelectorAll('button')).filter((one) => {NAME}(one) === name); \
        {OPENER} = at?.tagName === 'BUTTON' \
            ? {{ name: {NAME}(at), nth: alike({NAME}(at)).indexOf(at) }} : null"
    ));
}

pub(super) fn on_opener() {
    focus_on(format!(
        "({OPENER} ? Array.from(document.querySelectorAll('button')) \
            .filter((one) => {NAME}(one) === {OPENER}.name)[{OPENER}.nth] : document.body)"
    ));
}
