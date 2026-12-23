//! Global Studio keyboard shortcut listener (`#[cfg(feature = "web")]`).
//!
//! Respects [`ui::should_ignore_shortcut_target`] so typing inside `<input>`, `<textarea>`,
//! `<select>`, `[contenteditable]`, activating `<button>`/`<a>` with `Space`, or interacting
//! with open dialogs/drawers never triggers global playback or curation shortcuts.

#[cfg(feature = "web")]
use dioxus::prelude::*;
#[cfg(feature = "web")]
use ui::{use_player, DrawerTab, SongDecision};

#[cfg(feature = "web")]
use crate::auth::use_auth;
#[cfg(feature = "web")]
use crate::web_player::use_studio;
#[cfg(feature = "web")]
use crate::Route;

/// Installs the window-level keyboard shortcut listener for the Studio shell.
#[cfg(feature = "web")]
pub fn use_studio_shortcuts() {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let undo = ui::use_undo();

    use_hook(move || {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        let window = web_sys::window()?;
        let win_for_cb = window.clone();
        let runtime = dioxus::core::Runtime::current();
        let scope_id = dioxus::core::current_scope_id();

        let cb = Closure::<dyn FnMut(web_sys::KeyboardEvent)>::new(move |evt: web_sys::KeyboardEvent| {
            if evt.default_prevented() {
                return;
            }
            runtime.in_scope(scope_id, || {
                let key = evt.key();
                let ctrl_or_meta = evt.ctrl_key() || evt.meta_key();
                let shift = evt.shift_key();

                let cmdk_open = *studio.cmdk_open.peek();
                let downloads_open = *studio.downloads_drawer_open.peek();
                let notifications_open = *studio.notifications_drawer_open.peek();
                let (tag_name, role, is_editable, dom_dialog_open, native_dialog_open) =
                    inspect_dom_focus(&win_for_cb);
                // The notice lies in front of drawers and sheets, only a native dialog covers it.
                let undoes = ui::is_undo_chord(&key, ctrl_or_meta, shift, evt.alt_key());
                let dialog_open = if undoes {
                    native_dialog_open
                } else {
                    dom_dialog_open || downloads_open || notifications_open
                };

                if ui::should_ignore_shortcut_target(
                    &tag_name,
                    role.as_deref(),
                    is_editable,
                    dialog_open,
                    cmdk_open,
                    &key,
                    ctrl_or_meta,
                ) {
                    return;
                }

                if undoes {
                    if !evt.repeat() && undo.undo_latest() {
                        evt.prevent_default();
                    }
                    return;
                }

                // Ctrl+K / Cmd+K -> Toggle Command Palette
                if ctrl_or_meta && key.eq_ignore_ascii_case("k") {
                    evt.prevent_default();
                    studio.cmdk_open.toggle();
                    return;
                }

                if key == "Escape" {
                    // Let native `<dialog open>` `oncancel` own Escape so modals like
                    // SharedBatchModal close cleanly without touching background drawers.
                    if native_dialog_open {
                        return;
                    }
                    if *studio.shortcuts_modal_open.peek() {
                        evt.prevent_default();
                        studio.shortcuts_modal_open.set(false);
                    } else if *studio.cmdk_open.peek() {
                        evt.prevent_default();
                        studio.cmdk_open.set(false);
                    } else if *studio.downloads_drawer_open.peek() {
                        evt.prevent_default();
                        studio.downloads_drawer_open.set(false);
                    } else if *studio.notifications_drawer_open.peek() {
                        evt.prevent_default();
                        studio.notifications_drawer_open.set(false);
                    } else if studio.drawer_tab.peek().is_some() {
                        evt.prevent_default();
                        studio.drawer_tab.set(None);
                    }
                    return;
                }

                // Ignore other modified chords (Ctrl+C, Ctrl+R, Alt+Left, etc.)
                if ctrl_or_meta || evt.alt_key() {
                    return;
                }

                // A key that is held down decides once.
                if evt.repeat()
                    && matches!(key.as_str(), "s" | "S" | "p" | "P" | "x" | "X" | "r" | "R")
                {
                    return;
                }

                match key.as_str() {
                    "?" => {
                        evt.prevent_default();
                        studio.shortcuts_modal_open.toggle();
                    }
                    "/" => {
                        evt.prevent_default();
                        if let Some(el) = win_for_cb
                            .document()
                            .and_then(|d| {
                                d.query_selector(
                                    "input[type=\"search\"], input[data-search-input=\"true\"]",
                                )
                                .ok()
                                .flatten()
                            })
                            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok())
                        {
                            let _ = el.focus();
                        } else {
                            nav.push(Route::SearchPage {
                                query: crate::views::SearchRouteQuery::default(),
                            });
                            ui::focus_search_field();
                        }
                    }
                    " " => {
                        evt.prevent_default();
                        player.toggle_play_pause();
                    }
                    "ArrowUp" => {
                        evt.prevent_default();
                        let cur = player.state_signal().peek().volume;
                        player.set_volume((cur + 0.05).clamp(0.0, 1.0));
                    }
                    "ArrowDown" => {
                        evt.prevent_default();
                        let cur = player.state_signal().peek().volume;
                        player.set_volume((cur - 0.05).clamp(0.0, 1.0));
                    }
                    "ArrowLeft" => {
                        evt.prevent_default();
                        if shift {
                            player.previous();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek((cur - 5.0).max(0.0));
                        }
                    }
                    "ArrowRight" => {
                        evt.prevent_default();
                        if shift {
                            player.next();
                        } else {
                            let cur = *player.position_signal().peek();
                            player.seek(cur + 5.0);
                        }
                    }
                    "m" | "M" => {
                        evt.prevent_default();
                        player.toggle_mute();
                    }
                    "l" | "L" => {
                        evt.prevent_default();
                        studio.toggle_drawer(DrawerTab::Lyrics);
                    }
                    "q" | "Q" => {
                        evt.prevent_default();
                        studio.toggle_drawer(DrawerTab::Queue);
                    }
                    "i" | "I" => {
                        evt.prevent_default();
                        studio.toggle_drawer(DrawerTab::Inspector);
                    }
                    "s" | "S" => {
                        if let Some(track) = player.current_track() {
                            evt.prevent_default();
                            let decision = SongDecision::heart(&track);
                            studio.decide(auth, player, track, decision);
                        }
                    }
                    "p" | "P" => {
                        if let Some(track) = player.current_track() {
                            if track.is_discovery {
                                evt.prevent_default();
                                studio.decide(auth, player, track, SongDecision::Keep);
                            }
                        }
                    }
                    "x" | "X" => {
                        if let Some(track) = player.current_track() {
                            evt.prevent_default();
                            studio.decide(auth, player, track, SongDecision::Drop);
                        }
                    }
                    "r" | "R" => {
                        if let Some(track) = player.current_track() {
                            evt.prevent_default();
                            studio.decide(auth, player, track, SongDecision::Radio);
                        }
                    }
                    "1" | "2" | "3" | "4" | "5" => {
                        if let Some(track) = player.current_track() {
                            if let Ok(rating) = key.parse::<u8>() {
                                evt.prevent_default();
                                studio.rate_track(auth, player, track, rating);
                            }
                        }
                    }
                    _ => {}
                }
            });
        });

        let _ = window.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
        Some(std::rc::Rc::new(ShortcutListenerGuard { window, cb }))
    });
}

#[cfg(feature = "web")]
struct ShortcutListenerGuard {
    window: web_sys::Window,
    cb: wasm_bindgen::closure::Closure<dyn FnMut(web_sys::KeyboardEvent)>,
}

#[cfg(feature = "web")]
impl Drop for ShortcutListenerGuard {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        let _ = self
            .window
            .remove_event_listener_with_callback("keydown", self.cb.as_ref().unchecked_ref());
    }
}

#[cfg(any(feature = "web", test))]
pub(crate) const NATIVE_DIALOG_SELECTOR: &str = "dialog[open]";

#[cfg(any(feature = "web", test))]
pub(crate) const MODAL_DIALOG_SELECTOR: &str =
    "dialog[open], [role=\"dialog\"][aria-modal=\"true\"]:not([inert])";

#[cfg(feature = "web")]
fn inspect_dom_focus(window: &web_sys::Window) -> (String, Option<String>, bool, bool, bool) {
    use wasm_bindgen::JsCast;

    let Some(doc) = window.document() else {
        return (String::new(), None, false, false, false);
    };
    let native_dialog_open = doc
        .query_selector(NATIVE_DIALOG_SELECTOR)
        .ok()
        .flatten()
        .is_some();
    let dialog_open = native_dialog_open
        || doc
            .query_selector(MODAL_DIALOG_SELECTOR)
            .ok()
            .flatten()
            .is_some();
    let Some(active) = doc.active_element() else {
        return (String::new(), None, false, dialog_open, native_dialog_open);
    };
    let tag = active.tag_name();
    let role = active.get_attribute("role");
    let is_editable = active
        .dyn_ref::<web_sys::HtmlElement>()
        .is_some_and(|el| el.is_content_editable());
    (tag, role, is_editable, dialog_open, native_dialog_open)
}

#[cfg(not(feature = "web"))]
pub fn use_studio_shortcuts() {}

#[cfg(test)]
mod tests {
    use super::{MODAL_DIALOG_SELECTOR, NATIVE_DIALOG_SELECTOR};

    #[test]
    fn modal_dialog_selector_ignores_non_modal_landmarks() {
        assert_eq!(NATIVE_DIALOG_SELECTOR, "dialog[open]");
        assert!(MODAL_DIALOG_SELECTOR.contains("dialog[open]"));
        assert!(
            MODAL_DIALOG_SELECTOR.contains("[role=\"dialog\"][aria-modal=\"true\"]:not([inert])")
        );
        // Non-modal docked drawers (`<aside>` without `aria-modal="true"`) do not match,
        // keeping desktop shortcuts active while the drawer is open.
        for (key, ctrl) in [
            (" ", false),
            ("ArrowRight", false),
            ("s", false),
            ("4", false),
            ("k", true),
            ("q", false),
            ("l", false),
            ("i", false),
        ] {
            assert!(
                !ui::should_ignore_shortcut_target("BODY", None, false, false, false, key, ctrl),
                "expected key {key:?} (ctrl={ctrl}) to stay active when no modal dialog is open"
            );
            assert!(
                ui::should_ignore_shortcut_target("BODY", None, false, true, false, key, ctrl),
                "expected key {key:?} (ctrl={ctrl}) to be suppressed when a modal dialog is open"
            );
        }
    }
}
