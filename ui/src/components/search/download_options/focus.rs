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
            const there = {find}; \
            const found = there?.checkVisibility() ? there : null; \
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

/// The room for the focus before the first service, and the fade over the last one in sight.
const SERVICES_ROOM_PX: u32 = 4;
const SERVICES_FADE_PX: u32 = 40;
const NAME: &str = "((at) => at.getAttribute('aria-label') || at.textContent.trim())";
const OPENER: &str = "window.soulbeetPickOpener";
const PRESSED: &str = "window.soulbeetPressed";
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

/// Not every browser gives a pressed button the focus. An entry goes away with its menu, so the
/// button of the menu stands for it.
pub(super) fn watch_presses() {
    document::eval(&format!(
        "if ({PRESSED} === undefined) {{ \
            {PRESSED} = null; \
            document.addEventListener('click', (press) => {{ \
                const at = press.target.closest?.('button') ?? null; \
                const opened = '[aria-haspopup=menu][aria-expanded=true]'; \
                {PRESSED} = at?.closest('[role=menu]') ? document.querySelector(opened) : at; \
            }}, true); \
        }}"
    ));
}

/// The service with the focus and the chosen one are whole and clear of the fade, and a wheel
/// brings the rest of the row into sight. The chosen one is known once the row is drawn.
pub(super) fn watch_services() {
    document::eval(&format!(
        "for (const row of document.querySelectorAll('[data-services]')) {{ \
            if (row.isWatched) continue; \
            row.isWatched = true; \
            const show = (service) => {{ \
                const [at, all] = [service.getBoundingClientRect(), row.getBoundingClientRect()]; \
                const before = at.left - all.left - {SERVICES_ROOM_PX}; \
                const beyond = at.right - all.right + {SERVICES_FADE_PX}; \
                if (before < 0) row.scrollLeft += before; \
                else if (beyond > 0) row.scrollLeft += Math.min(before, beyond); \
            }}; \
            const chosen = row.querySelector('[aria-pressed=true]'); \
            if (chosen) show(chosen); \
            row.addEventListener('click', (press) => {{ \
                const service = press.target.closest('button'); \
                if (service) show(service); \
            }}); \
            row.addEventListener('focusin', (focus) => {{ \
                if (focus.target.matches(':focus-visible')) show(focus.target); \
            }}); \
            row.addEventListener('wheel', (wheel) => {{ \
                const {{ deltaX, deltaY, deltaMode }} = wheel; \
                if (wheel.ctrlKey || Math.abs(deltaX) >= Math.abs(deltaY)) return; \
                const by = deltaY * [1, 16, row.clientWidth][deltaMode]; \
                const last = row.scrollWidth - row.clientWidth; \
                const to = Math.min(Math.max(row.scrollLeft + by, 0), last); \
                if (Math.abs(to - row.scrollLeft) < 1) return; \
                wheel.preventDefault(); \
                row.scrollLeft = to; \
            }}, {{ passive: false }}); \
        }}"
    ));
}

/// The button that opens the page goes away with the view around it, and is another one when the
/// view is back. So it is known by its name and its place among those of the same name.
pub(super) fn remember_opener() {
    document::eval(&format!(
        "const at = {PRESSED}?.isConnected ? {PRESSED} : document.activeElement; \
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
