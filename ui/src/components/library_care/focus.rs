//! Moves focus and scroll once the page shows a change.

use dioxus::prelude::*;

/// Runs `then` in the first frame in which `ready` holds. The website has drawn a change by the
/// next frame, a desktop window draws it some frames after it runs the script.
pub(super) fn once(ready: &str, then: &str) {
    document::eval(&format!(
        "const once = (tries) => requestAnimationFrame(() => {{
            if ({ready}) {{ {then} }}
            else if (tries > 0) once(tries - 1);
        }});
        once(30);"
    ));
}

pub(super) fn element(id: &str) -> String {
    format!("document.getElementById(\"{id}\")")
}

fn focus(id: &str) -> String {
    format!("{}.focus({{ preventScroll: true }});", element(id))
}

/// Focuses what the current change brings.
pub(super) fn focus_soon(id: &str) {
    once(&element(id), &focus(id));
}

/// Takes the focus if the current change removes what had it.
pub(super) fn catch_focus(id: &str) {
    let lost = "[null, document.body].includes(document.activeElement)";
    once(&format!("{lost} && {}", element(id)), &focus(id));
}
