//! What an empty list of the library offers.

use super::first_songs::Destination;
use super::*;
use crate::{use_i18n, IconFolder, IconListMusic, IconSearch, FOCUS_RING};

/// The same ways as in the guide on Home, in the same order and with the same names.
#[component]
pub fn LibraryEmptyActions(
    /// Left out where the page has its own button for it.
    #[props(default)]
    on_import_playlist: Option<EventHandler<()>>,
    on_import_disk: EventHandler<()>,
    /// The folder import opens the website.
    #[props(default)]
    disk_leaves: bool,
    on_find: EventHandler<()>,
    #[props(default)] find_href: Option<String>,
) -> Element {
    let t = use_i18n();
    let disk = t.home_onboarding_tab_disk_title();
    let opens = disk_leaves.then(|| t.home_onboarding_opens_website(disk));
    rsx! {
        div { class: "@container w-full min-w-0",
            div { class: "flex min-w-0 flex-col justify-center gap-[8px] @min-[560px]:flex-row @min-[560px]:flex-wrap",
                if let Some(on_import_playlist) = on_import_playlist {
                    button {
                        r#type: "button",
                        class: "{PILL} {PRIMARY} {FOCUS_RING}",
                        onclick: move |_| on_import_playlist.call(()),
                        IconListMusic { size: 16 }
                        "{t.home_onboarding_tab_playlist_title()}"
                    }
                }
                Destination {
                    title: opens,
                    class: "{PILL} {SECONDARY} {FOCUS_RING}",
                    onclick: on_import_disk,
                    IconFolder { size: 16 }
                    "{disk}"
                }
                Destination {
                    href: find_href,
                    class: "{PILL} {SECONDARY} {FOCUS_RING}",
                    onclick: on_find,
                    IconSearch { size: 16 }
                    "{t.home_onboarding_find_song()}"
                }
            }
        }
    }
}
