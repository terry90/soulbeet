//! Where the keyboard goes on, when what had the focus is no longer on the page.

use dioxus::prelude::*;

use super::{RESULT_ID, TITLE_ID};

/// Puts the focus on `find`, once it is drawn, or on `else_on` when it does not come.
fn focus_on(find: String, else_on: &str) {
    document::eval(&script(&find, else_on));
}

fn script(find: &str, else_on: &str) -> String {
    format!(
        "let tries = 30; \
        const go = () => {{ \
            const found = {find}; \
            if (!found && tries-- > 0) return requestAnimationFrame(go); \
            const at = found ?? {else_on}; \
            const types = !found && at?.tagName === 'INPUT'; \
            if (types) at.readOnly = true; \
            at?.focus({{ preventScroll: true }}); \
            if (types) setTimeout(() => {{ at.readOnly = false; }}, 100); \
            at?.scrollIntoView({{ block: 'nearest' }}); \
        }}; \
        requestAnimationFrame(go)"
    )
}

/// On the first of `ids` that is there, when what had the focus goes away with what was around it,
/// else it stays.
pub(in crate::components::search) fn on_id_if_lost(ids: &[&str]) {
    let ids: Vec<String> = (ids.iter())
        .map(|id| format!("document.getElementById('{id}')"))
        .collect();
    let on_id = script(&format!("({})", ids.join(" ?? ")), SEARCH_FIELD);
    document::eval(&format!(
        "let waits = 15; \
        const look = () => {{ \
            const at = document.activeElement; \
            if (!at || at === document.body) {{ {on_id} }} \
            else if (waits-- > 0) requestAnimationFrame(look); \
        }}; \
        requestAnimationFrame(look)"
    ));
}

const NAME: &str = "((at) => at.getAttribute('aria-label') || at.textContent.trim())";
const OPENER: &str = "window.soulbeetPickOpener";
/// It is read only while it gets the focus, so that a phone keeps its keyboard down.
const SEARCH_FIELD: &str = "document.getElementById('search-query')";

pub(in crate::components::search) fn on_id(id: &str) {
    focus_on(format!("document.getElementById('{id}')"), "null");
}

/// Scrolls `id` up until it stands above the bar `bar`, which covers the end of the page. The page
/// stays where it is when it stands there already.
pub(super) fn into_sight(id: &str, bar: &str) {
    document::eval(&format!(
        "let tries = 30; \
        const go = () => {{ \
            const at = document.getElementById('{id}'); \
            if (!at) return tries-- > 0 && requestAnimationFrame(go); \
            const bar = document.getElementById('{bar}'); \
            at.style.scrollMarginBottom = `${{bar?.offsetHeight ?? 0}}px`; \
            at.scrollIntoView({{ block: 'nearest' }}); \
        }}; \
        requestAnimationFrame(go)"
    ));
}

/// On the row of a song. Its source may be closed or hidden by now.
pub(super) fn on_song(key: &str) {
    let key = serde_json::Value::from(key);
    let find = format!(
        "(Array.from(document.querySelectorAll('[data-song]')).find((row) => row.dataset.song === {key}) \
            ?? document.getElementById('{RESULT_ID}') ?? document.getElementById('{TITLE_ID}'))"
    );
    focus_on(find, "null");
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

/// The view around the page may have to search again before its button is there. The search field
/// is there from the start.
pub(super) fn on_opener() {
    let find = format!(
        "({OPENER} && Array.from(document.querySelectorAll('button')) \
            .filter((one) => {NAME}(one) === {OPENER}.name)[{OPENER}.nth])"
    );
    focus_on(find, SEARCH_FIELD);
}
