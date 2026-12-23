//! When a press on a control that lets files be deleted counts, on the website and in the desktop
//! app. `DeletionPress.kt` holds the same rule for Android.

use dioxus::prelude::*;

/// `data-starts-deletion` is "true" where a press turns deletion on and "false" where it turns it
/// off. Turning it on takes a control that has stood still for half a second, and as long without
/// a press on anything. Turning it off only has to be half a second away from the last press on
/// the same control.
const RULE: &str = r##"
(window.soulbeetDeletionPress ??= (() => {
    const WAIT = 500, GUARDED = "[data-starts-deletion]";
    const seen = new WeakMap();
    let last = -Infinity, shown = -Infinity, until = 0, begun = null, watching = false;
    const now = () => performance.now();
    const guarded = (event) => event.target instanceof Element ? event.target.closest(GUARDED) : null;
    const look = (control) => {
        const box = control.getBoundingClientRect(), view = window.visualViewport;
        const place = [box.x, box.y, view?.offsetLeft ?? 0, view?.offsetTop ?? 0, 100 * (view?.scale ?? 1)];
        const does = control.dataset.startsDeletion;
        let known = seen.get(control);
        if (!known) seen.set(control, known = { pressed: -Infinity });
        if (!known.place || known.does !== does || place.some((at, n) => Math.abs(at - known.place[n]) >= 1)) {
            Object.assign(known, { place, does, since: now() });
        }
        return known;
    };
    const still = (known, at) => at - Math.max(known.since, shown) >= WAIT;
    const watch = () => {
        // The switch is watched while it is not known too: it says nothing then.
        const controls = document.querySelectorAll(GUARDED + ", #one-star-deletion-switch");
        controls.forEach(look);
        watching = controls.length > 0 || now() < until;
        if (watching) requestAnimationFrame(watch);
    };
    const begin = (event) => {
        const at = now(), control = guarded(event), known = control && look(control);
        begun = {
            control,
            on: known && at - last >= WAIT && still(known, at),
            off: known && at - known.pressed >= WAIT,
        };
        last = at;
        if (known) known.pressed = at;
    };
    const end = (event) => {
        last = now();
        const control = guarded(event);
        if (control) look(control).pressed = last;
        if (begun && begun.control !== control) begun = null;
    };
    const isPress = (event) => event.key === "Enter" || event.key === " ";
    const refuse = (event) => {
        event.preventDefault();
        event.stopImmediatePropagation();
    };
    const on = (name, does) => window.addEventListener(name, does, true);
    on("pointerdown", begin);
    on("pointerup", end);
    on("pointercancel", () => { begun = null; });
    on("keydown", (event) => {
        if (!isPress(event)) return;
        if (!event.repeat) begin(event);
        // Held down, Enter would press again and again.
        else if (event.key === "Enter" && guarded(event)) refuse(event);
    });
    on("keyup", (event) => { if (isPress(event)) end(event); });
    on("click", (event) => {
        const control = guarded(event);
        // A screen reader presses without a pointer or a key.
        if (!begun || begun.control !== control) begin(event);
        const press = begun;
        begun = null;
        if (!control) return;
        const counts = control.dataset.startsDeletion === "true"
            ? press.on && still(look(control), now())
            : press.off;
        if (!counts) refuse(event);
    });
    document.addEventListener("visibilitychange", () => { shown = now(); });
    return () => {
        until = now() + 2000;
        if (!watching) watch();
    };
})())();
"##;

/// Holds the rule for the controls of this page that carry `data-starts-deletion`.
pub(super) fn use_deletion_press() {
    use_effect(|| {
        document::eval(RULE);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_is_watched_before_it_says_what_it_does() {
        assert!(RULE.contains(&format!("#{}", crate::settings::ONE_STAR_SWITCH_ID)));
    }
}
