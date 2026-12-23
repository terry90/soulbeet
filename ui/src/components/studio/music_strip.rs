//! One line on top of the player while the music is somewhere else.

use dioxus::prelude::*;

use super::device_words::{MusicPlace, PlaceMark};
use super::player_bar::{ConnectEqBars, DevicePlatformIcon};
use crate::{IconAlertTriangle, IconChevronRight, IconLoader};

/// The whole line opens Devices. Its words stay in one place, whatever they say.
#[component]
pub(super) fn MusicStrip(
    place: MusicPlace,
    open: bool,
    #[props(into)] class: String,
    on_open: EventHandler<()>,
) -> Element {
    let Some(line) = place.alone.clone() else {
        return rsx! {};
    };
    let playing = matches!(place.mark, PlaceMark::Device { playing: true, .. });
    let tone = if place.mark == PlaceMark::Warning {
        "bg-beet-gold-surface border-beet-gold/30 text-beet-gold [&_.beet-eq-bar]:bg-beet-gold"
    } else {
        "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text"
    };
    rsx! {
        button {
            r#type: "button",
            "data-music-strip": "",
            aria_haspopup: "dialog",
            aria_expanded: if open { "true" } else { "false" },
            class: "w-full flex items-center gap-[8px] text-left text-[13px] leading-[18px] font-semibold focus-visible:ring-inset hover:brightness-110 transition-[filter] cursor-pointer {tone} {class}",
            onclick: move |_| on_open.call(()),
            span { class: "size-[18px] shrink-0 inline-flex items-center justify-center",
                match place.mark {
                    PlaceMark::Device { platform, .. } | PlaceMark::Quiet(platform) => rsx! {
                        DevicePlatformIcon { platform, size: 18 }
                    },
                    PlaceMark::Warning => rsx! { IconAlertTriangle { size: 18 } },
                }
            }
            span { class: "w-[12px] shrink-0 inline-flex items-center", ConnectEqBars { still: !playing } }
            span { class: "min-w-0 flex-1 line-clamp-2 [overflow-wrap:anywhere]", "{line}" }
            span { class: "size-[18px] shrink-0 inline-flex items-center justify-center",
                if place.moving { IconLoader { size: 18 } } else { IconChevronRight { size: 18 } }
            }
        }
    }
}
