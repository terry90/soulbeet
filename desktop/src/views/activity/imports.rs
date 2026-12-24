//! The imports of folders and of playlists, on the Activity page.

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::JobDiagnostics;
use ui::{
    use_i18n, use_player, ImportWindow, LibraryImports, OfflineMessage, PlaylistImports,
    PlaylistImportsSection,
};

use super::{CARD, HINT};
use crate::desktop_state::use_desktop_studio;
use crate::library_imports::DesktopImports;

#[component]
pub(super) fn ServerImports(playlists: PlaylistImports) -> Element {
    let t = use_i18n();
    let studio = use_desktop_studio();
    let imports = use_context::<DesktopImports>();
    let handlers = imports.use_handlers(t);
    let requests = imports.use_window(t);
    let mut is_open = use_signal(|| false);
    let load_diagnostics = use_callback(
        move |job_id: String| -> Pin<Box<dyn Future<Output = Result<JobDiagnostics, String>>>> {
            Box::pin(studio.job_diagnostics(job_id))
        },
    );
    let is_offline = use_memo(move || imports.view().read().is_offline);
    use_effect(move || imports.show(true));
    use_drop(move || imports.show(false));
    let player = use_player();
    if !studio.has_soulbeet_server() {
        return rsx! {
            p { class: "{CARD} p-[20px] {HINT}", {t.settings_desktop_activity_connect_imports_hint()} }
        };
    }
    if player.offline_only() {
        return rsx! {
            OfflineMessage {
                line: t.settings_desktop_activity_offline_imports_hint(),
                on_go_online: move |()| player.set_offline_only(false),
            }
        };
    }
    rsx! {
        div { class: "space-y-[32px]",
            LibraryImports { view: imports.view(), handlers, on_new: move |()| is_open.set(true) }
            PlaylistImportsSection {
                imports: playlists,
                none: t.settings_desktop_activity_no_playlist_imports(),
                is_offline: is_offline(),
                load_diagnostics: Some(load_diagnostics),
            }
        }
        ImportWindow { open: is_open, requests, on_started: move |_| {} }
    }
}
