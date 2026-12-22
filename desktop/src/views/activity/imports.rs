//! The imports of folders into the library, on the Activity page.

use dioxus::prelude::*;
use ui::{use_i18n, use_player, ImportWindow, LibraryImports};

use super::{CARD, HINT};
use crate::desktop_state::use_desktop_studio;
use crate::library_imports::DesktopImports;

#[component]
pub(super) fn ServerImports() -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let imports = use_context::<DesktopImports>();
    let handlers = imports.use_handlers(t);
    let requests = imports.use_window(t);
    let mut is_open = use_signal(|| false);
    use_effect(move || imports.show(true));
    use_drop(move || imports.show(false));
    let missing = if !studio.has_soulbeet_server() {
        Some(t.settings_desktop_activity_connect_imports_hint())
    } else if use_player().offline_only() {
        Some(t.settings_desktop_activity_offline_imports_hint())
    } else {
        None
    };
    if let Some(hint) = missing {
        return rsx! {
            p { class: "{CARD} p-[20px] {HINT}", "{hint}" }
        };
    }
    rsx! {
        LibraryImports { view: imports.view(), handlers, on_new: move |()| is_open.set(true) }
        ImportWindow { open: is_open, requests, on_started: move |_| {} }
    }
}
