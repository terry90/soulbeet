//! Crisp Lucide-geometry inline SVG icon set for Soulbeet's Refined Midnight Studio UI.
//!
//! All icons use a 24x24 viewBox. Outlines default to a `1.75` stroke with round caps and joins,
//! `stroke="currentColor"`, and `aria-hidden="true"` by default (parent buttons supply
//! accessible labels).

use dioxus::prelude::*;

// ============================================================================
// Navigation Icons
// ============================================================================

const HOME_PATH: &str = "M3.3 10.1L10.1 4c1.3 -1.1 2.5 -1.1 3.8 0l6.8 6.1c0.6 0.6 0.9 1.4 0.8 2.3l-1 6.6c-0.2 1.2 -1.2 2 -2.5 2h-2.3c-0.9 0 -1.7 -0.7 -1.7 -1.6v-2.8a2 2 0 0 0 -4 0v2.8c0 0.9 -0.8 1.6 -1.7 1.6H6c-1.3 0 -2.3 -0.8 -2.5 -2l-1 -6.6c-0.1 -0.9 0.2 -1.7 0.8 -2.3Z";
const DISCOVER_PATH: &str = "M10 3c1.1 7 2 8 8.5 9.5C12 14 11.1 15 10 22c-1.1 -7 -2 -8 -8.5 -9.5C8 11 8.9 10 10 3Z M19 1v6M16 4h6M20 17v4M18 19h4";
const SEARCH_PATH: &str =
    "M2.7 10.6a7.9 7.9 0 1 1 15.8 0a7.9 7.9 0 1 1 -15.8 0Z M16.4 16.4L21.3 21.3";
const LIBRARY_PATH: &str = "M3.4 3.3h1.5a1.1 1.1 0 0 1 1.1 1.1v15.2a1.1 1.1 0 0 1 -1.1 1.1H3.4a1.1 1.1 0 0 1 -1.1 -1.1V4.4a1.1 1.1 0 0 1 1.1 -1.1Z M10 3.3v17.4 M14.2 5.2L17.7 4L22 19.8l-3.5 1Z";

fn navigation_icon(size: u32, class: String, path: &'static str, active: bool) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: if active { "2.15" } else { "1.75" },
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: path }
        }
    }
}

#[component]
pub fn IconHome(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
    #[props(default)] active: bool,
) -> Element {
    navigation_icon(size, class, HOME_PATH, active)
}

#[component]
pub fn IconDiscover(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
    #[props(default)] active: bool,
) -> Element {
    navigation_icon(size, class, DISCOVER_PATH, active)
}

#[component]
pub fn IconSearch(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
    #[props(default)] active: bool,
) -> Element {
    navigation_icon(size, class, SEARCH_PATH, active)
}

#[component]
pub fn IconLibrary(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
    #[props(default)] active: bool,
) -> Element {
    navigation_icon(size, class, LIBRARY_PATH, active)
}

#[component]
pub fn IconCompass(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "10" }
            polygon { points: "16.24 7.76 14.12 14.12 7.76 16.24 9.88 9.88 16.24 7.76" }
        }
    }
}

#[component]
pub fn IconActivity(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2" }
        }
    }
}

#[component]
pub fn IconSettings(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" }
            circle { cx: "12", cy: "12", r: "3" }
        }
    }
}

#[component]
pub fn IconSparkles(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M9.937 15.5A2 2 0 0 0 8.5 14.063l-6.135-1.582a.5.5 0 0 1 0-.962L8.5 9.936A2 2 0 0 0 9.937 8.5l1.582-6.135a.5.5 0 0 1 .963 0L14.063 8.5A2 2 0 0 0 15.5 9.937l6.135 1.581a.5.5 0 0 1 0 .964L15.5 14.063a2 2 0 0 0-1.437 1.437l-1.582 6.135a.5.5 0 0 1-.963 0z" }
            path { d: "M20 3v4" }
            path { d: "M22 5h-4" }
            path { d: "M4 17v2" }
            path { d: "M5 18H3" }
        }
    }
}

#[component]
pub fn IconRadio(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M4.9 19.1C1 15.2 1 8.8 4.9 4.9" }
            path { d: "M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5" }
            circle { cx: "12", cy: "12", r: "2" }
            path { d: "M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5" }
            path { d: "M19.1 4.9C23 8.8 23 15.1 19.1 19" }
        }
    }
}

// ============================================================================
// Playback Icons
// ============================================================================

#[component]
pub fn IconPlay(
    #[props(default = 18)] size: u32,
    #[props(default)] filled: bool,
    #[props(default)] class: String,
) -> Element {
    let fill = if filled { "currentColor" } else { "none" };
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "{fill}",
            stroke: "currentColor",
            stroke_width: if filled { "0" } else { "1.75" },
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            // The filled area balances at (12,12), including the rounded corners.
            path { d: "M6.43 4.7Q6.43 2.45 8.43 3.55L21.03 10.77Q23.08 12 21.03 13.23L8.43 20.45Q6.43 21.55 6.43 19.3Z" }
        }
    }
}

#[component]
pub fn IconPause(
    #[props(default = 18)] size: u32,
    #[props(default)] filled: bool,
    #[props(default)] class: String,
) -> Element {
    let fill = if filled { "currentColor" } else { "none" };
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "{fill}",
            stroke: "currentColor",
            stroke_width: if filled { "0" } else { "1.75" },
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            rect { x: "14.15", y: "3.2", width: "5.25", height: "17.6", rx: "1.7" }
            rect { x: "4.6", y: "3.2", width: "5.25", height: "17.6", rx: "1.7" }
        }
    }
}

#[component]
pub fn IconSkipBack(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            polygon { points: "19 20 9 12 19 4 19 20" }
            line { x1: "5", x2: "5", y1: "19", y2: "5" }
        }
    }
}

#[component]
pub fn IconSkipForward(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            polygon { points: "5 4 15 12 5 20 5 4" }
            line { x1: "19", x2: "19", y1: "5", y2: "19" }
        }
    }
}

#[component]
pub fn IconShuffle(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M2 18h1.4c1.3 0 2.5-.6 3.3-1.7l6.1-8.6c.7-1.1 2-1.7 3.3-1.7H22" }
            path { d: "m18 2 4 4-4 4" }
            path { d: "M2 6h1.9c1.5 0 2.9.9 3.6 2.2" }
            path { d: "M22 18h-5.9c-1.3 0-2.6-.7-3.3-1.8l-.5-.8" }
            path { d: "m18 14 4 4-4 4" }
        }
    }
}

#[component]
pub fn IconRepeat(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m17 2 4 4-4 4" }
            path { d: "M3 11v-1a4 4 0 0 1 4-4h14" }
            path { d: "m7 22-4-4 4-4" }
            path { d: "M21 13v1a4 4 0 0 1-4 4H3" }
        }
    }
}

#[component]
pub fn IconRepeatOne(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m17 2 4 4-4 4" }
            path { d: "M3 11v-1a4 4 0 0 1 4-4h14" }
            path { d: "m7 22-4-4 4-4" }
            path { d: "M21 13v1a4 4 0 0 1-4 4H3" }
            path { d: "M11 10h1v4" }
        }
    }
}

#[component]
pub fn IconVolume2(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z" }
            path { d: "M16 9a5 5 0 0 1 0 6" }
            path { d: "M19.364 18.364a9 9 0 0 0 0-12.728" }
        }
    }
}

#[component]
pub fn IconVolumeX(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z" }
            line { x1: "22", x2: "16", y1: "9", y2: "15" }
            line { x1: "16", x2: "22", y1: "9", y2: "15" }
        }
    }
}

#[component]
pub fn IconListMusic(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M21 15V6" }
            path { d: "M18.5 18a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z" }
            path { d: "M12 12H3" }
            path { d: "M16 6H3" }
            path { d: "M12 18H3" }
        }
    }
}

#[component]
pub fn IconMic2(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m12 8-9.04 9.06a2.82 2.82 0 1 0 3.98 3.98L16 12" }
            circle { cx: "17", cy: "7", r: "5" }
        }
    }
}

#[component]
pub fn IconInfo(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "10" }
            path { d: "M12 16v-4" }
            path { d: "M12 8h.01" }
        }
    }
}

#[component]
pub fn IconLaptop(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M20 16V7a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v9m16 0H4m16 0 1.28 2.55a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45L4 16" }
        }
    }
}

#[component]
pub fn IconMinimize2(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            polyline { points: "4 14 10 14 10 20" }
            polyline { points: "20 10 14 10 14 4" }
            line { x1: "14", x2: "21", y1: "10", y2: "3" }
            line { x1: "3", x2: "10", y1: "21", y2: "14" }
        }
    }
}

#[component]
pub fn IconPictureInPicture2(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M21 9V6a2 2 0 0 0-2-2H4a2 2 0 0 0-2 2v10c0 1.1.9 2 2 2h4" }
            rect { width: "10", height: "7", x: "12", y: "13", rx: "2" }
        }
    }
}

// ============================================================================
// Curation & Status Icons
// ============================================================================

#[component]
pub fn IconStar(
    #[props(default = 18)] size: u32,
    #[props(default)] filled: bool,
    #[props(default)] class: String,
) -> Element {
    let fill = if filled { "currentColor" } else { "none" };
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "{fill}",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            polygon { points: "12 2 15.09 8.26 22 9.27 17 14.14 18.18 21.02 12 17.77 5.82 21.02 7 14.14 2 9.27 8.91 8.26 12 2" }
        }
    }
}

#[component]
pub fn IconHeart(
    #[props(default = 18)] size: u32,
    #[props(default)] filled: bool,
    #[props(default)] class: String,
) -> Element {
    let fill = if filled { "currentColor" } else { "none" };
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "{fill}",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M19 14c1.49-1.46 3-3.21 3-5.5A5.5 5.5 0 0 0 16.5 3c-1.76 0-3 .5-4.5 2-1.5-1.5-2.74-2-4.5-2A5.5 5.5 0 0 0 2 8.5c0 2.3 1.5 4.05 3 5.5l7 7Z" }
        }
    }
}

#[component]
pub fn IconCheck(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M20 6 9 17l-5-5" }
        }
    }
}

#[component]
pub fn IconThumbsDown(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M17 14V2" }
            path { d: "M9 18.12 10 14H4.17a2 2 0 0 1-1.92-2.56l2.33-8A2 2 0 0 1 6.5 2H20a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-2.76a2 2 0 0 0-1.79 1.11L12 22a3.13 3.13 0 0 1-3-3.88Z" }
        }
    }
}

#[component]
pub fn IconX(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M18 6 6 18" }
            path { d: "m6 6 12 12" }
        }
    }
}

#[component]
pub fn IconTrash2(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M3 6h18" }
            path { d: "M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6" }
            path { d: "M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2" }
            line { x1: "10", x2: "10", y1: "11", y2: "17" }
            line { x1: "14", x2: "14", y1: "11", y2: "17" }
        }
    }
}

#[component]
pub fn IconDownload(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4" }
            polyline { points: "7 10 12 15 17 10" }
            line { x1: "12", x2: "12", y1: "15", y2: "3" }
        }
    }
}

#[component]
pub fn IconWifiOff(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M12 20h.01" }
            path { d: "M8.5 16.429a5 5 0 0 1 7 0" }
            path { d: "M5 12.859a10 10 0 0 1 5.17-2.69" }
            path { d: "M19 12.859a10 10 0 0 0-2.007-1.523" }
            path { d: "M2 8.82a15 15 0 0 1 4.177-2.643" }
            path { d: "M22 8.82a15 15 0 0 0-11.288-3.764" }
            path { d: "m2 2 20 20" }
        }
    }
}

#[component]
pub fn IconCloudCheck(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242" }
            path { d: "m9 15 2 2 4-4" }
        }
    }
}

/// Downloads and plays. An arrow alone downloads without playing.
#[component]
pub fn IconCloudPlay(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z" }
            path { fill: "currentColor", stroke: "none", d: "M9.75 10.6v5.8a.5.5 0 0 0 .77.42l4.4-2.9a.5.5 0 0 0 0-.84l-4.4-2.9a.5.5 0 0 0-.77.42Z" }
        }
    }
}

#[component]
pub fn IconCloudOff(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m2 2 20 20" }
            path { d: "M5.782 5.782A7 7 0 0 0 9 19h8.5a4.5 4.5 0 0 0 1.307-.193" }
            path { d: "M21.532 16.5A4.5 4.5 0 0 0 17.5 10h-1.79A7.008 7.008 0 0 0 10 5.07" }
        }
    }
}

#[component]
pub fn IconShieldAlert(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z" }
            path { d: "M12 8v4" }
            path { d: "M12 16h.01" }
        }
    }
}

#[component]
pub fn IconSlidersHorizontal(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            line { x1: "21", x2: "14", y1: "4", y2: "4" }
            line { x1: "10", x2: "3", y1: "4", y2: "4" }
            line { x1: "21", x2: "12", y1: "12", y2: "12" }
            line { x1: "8", x2: "3", y1: "12", y2: "12" }
            line { x1: "21", x2: "16", y1: "20", y2: "20" }
            line { x1: "12", x2: "3", y1: "20", y2: "20" }
            line { x1: "14", x2: "14", y1: "2", y2: "6" }
            line { x1: "8", x2: "8", y1: "10", y2: "14" }
            line { x1: "16", x2: "16", y1: "18", y2: "22" }
        }
    }
}

#[component]
pub fn IconChevronRight(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m9 18 6-6-6-6" }
        }
    }
}

/// Says that a row or button leaves the app for the browser.
#[component]
pub fn IconExternalLink(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M15 3h6v6" }
            path { d: "M10 14 21 3" }
            path { d: "M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6" }
        }
    }
}

#[component]
pub fn IconChevronLeft(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m15 18-6-6 6-6" }
        }
    }
}

#[component]
pub fn IconPlus(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M5 12h14" }
            path { d: "M12 5v14" }
        }
    }
}

#[component]
pub fn IconRefreshCw(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M3 12a9 9 0 0 1 9-9 9.75 9.75 0 0 1 6.74 2.74L21 8" }
            path { d: "M21 3v5h-5" }
            path { d: "M21 12a9 9 0 0 1-9 9 9.75 9.75 0 0 1-6.74-2.74L3 16" }
            path { d: "M8 16H3v5" }
        }
    }
}

#[component]
pub fn IconUndo(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M9 14 4 9l5-5" }
            path { d: "M4 9h10.5a5.5 5.5 0 0 1 5.5 5.5a5.5 5.5 0 0 1-5.5 5.5H11" }
        }
    }
}

#[component]
pub fn IconLoader(
    #[props(default = 18)] size: u32,
    /// Nobody knows whether it goes on.
    #[props(default)]
    still: bool,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            class: if !still { "animate-spin motion-reduce:animate-none" },
            path { d: "M21 12a9 9 0 1 1-6.219-8.56" }
        }
    }
}

#[component]
pub fn IconMusic(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M9 18V5l12-2v13" }
            circle { cx: "6", cy: "18", r: "3" }
            circle { cx: "18", cy: "16", r: "3" }
        }
    }
}

#[component]
pub fn IconCommand(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M15 6v12a3 3 0 1 0 3-3H6a3 3 0 1 0 3 3V6a3 3 0 1 0-3 3h12a3 3 0 1 0-3-3" }
        }
    }
}

#[component]
pub fn IconLogOut(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" }
            polyline { points: "16 17 21 12 16 7" }
            line { x1: "21", x2: "9", y1: "12", y2: "12" }
        }
    }
}

#[component]
pub fn IconSmartphone(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            rect { width: "14", height: "20", x: "5", y: "2", rx: "2", ry: "2" }
            path { d: "M12 18h.01" }
        }
    }
}

#[component]
pub fn IconMonitor(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            rect { width: "20", height: "14", x: "2", y: "3", rx: "2" }
            line { x1: "8", x2: "16", y1: "21", y2: "21" }
            line { x1: "12", x2: "12", y1: "17", y2: "21" }
        }
    }
}

#[component]
pub fn IconCar(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M19 17h2c.6 0 1-.4 1-1v-3c0-.9-.7-1.7-1.5-1.9C18.7 10.6 16 10 16 10s-1.3-1.4-2.2-2.3c-.5-.4-1.1-.7-1.8-.7H5c-.6 0-1.1.4-1.4.9l-1.4 2.9A3.7 3.7 0 0 0 2 12v4c0 .6.4 1 1 1h2" }
            circle { cx: "7", cy: "17", r: "2" }
            path { d: "M9 17h6" }
            circle { cx: "17", cy: "17", r: "2" }
        }
    }
}

#[component]
pub fn IconDisc3(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "10" }
            path { d: "M6 12c0-1.7.7-3.2 1.8-4.2" }
            circle { cx: "12", cy: "12", r: "2" }
            path { d: "M18 12c0 1.7-.7 3.2-1.8 4.2" }
        }
    }
}

#[component]
pub fn IconClock(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "10" }
            polyline { points: "12 6 12 12 16 14" }
        }
    }
}

#[component]
pub fn IconGrip(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "9", cy: "6", r: "1.5", fill: "currentColor", stroke: "none" }
            circle { cx: "9", cy: "12", r: "1.5", fill: "currentColor", stroke: "none" }
            circle { cx: "9", cy: "18", r: "1.5", fill: "currentColor", stroke: "none" }
            circle { cx: "15", cy: "6", r: "1.5", fill: "currentColor", stroke: "none" }
            circle { cx: "15", cy: "12", r: "1.5", fill: "currentColor", stroke: "none" }
            circle { cx: "15", cy: "18", r: "1.5", fill: "currentColor", stroke: "none" }
        }
    }
}

#[component]
pub fn IconMinus(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            // Two whole pixels at the size of 16, as bright there as on a sharper screen.
            stroke_width: "3",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M4.5 12h15" }
        }
    }
}

#[component]
pub fn IconArrowUp(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M12 19V5" }
            path { d: "m5 12 7-7 7 7" }
        }
    }
}

#[component]
pub fn IconArrowDown(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M12 5v14" }
            path { d: "m19 12-7 7-7-7" }
        }
    }
}

#[component]
pub fn IconListPlus(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M11 12H3" }
            path { d: "M16 6H3" }
            path { d: "M16 18H3" }
            path { d: "M18 9v6" }
            path { d: "M21 12h-6" }
        }
    }
}

/// The song plays next, before the others of the queue.
#[component]
pub fn IconListStart(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M16 12H3" }
            path { d: "M16 18H3" }
            path { d: "M10 6H3" }
            path { d: "M21 18V8a2 2 0 0 0-2-2h-5" }
            path { d: "m16 8-2-2 2-2" }
        }
    }
}

/// Three bars of different height, as of a sound.
#[component]
pub fn IconAudioBars(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M5 9.5v5" }
            path { d: "M12 5v14" }
            path { d: "M19 8v8" }
        }
    }
}

#[component]
pub fn IconVolume1(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M11 4.702a.705.705 0 0 0-1.203-.498L6.413 7.587A1.4 1.4 0 0 1 5.416 8H3a1 1 0 0 0-1 1v6a1 1 0 0 0 1 1h2.416a1.4 1.4 0 0 1 .997.413l3.383 3.384A.705.705 0 0 0 11 19.298z" }
            path { d: "M16 9a5 5 0 0 1 0 6" }
        }
    }
}

#[component]
pub fn IconArrowRight(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M5 12h14" }
            path { d: "m12 5 7 7-7 7" }
        }
    }
}

#[component]
pub fn IconShieldCheck(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z" }
            path { d: "m9 12 2 2 4-4" }
        }
    }
}

#[component]
pub fn IconMoreHorizontal(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "2",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "1" }
            circle { cx: "19", cy: "12", r: "1" }
            circle { cx: "5", cy: "12", r: "1" }
        }
    }
}

#[component]
pub fn IconChevronUp(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m18 15-6-6-6 6" }
        }
    }
}

#[component]
pub fn IconChevronDown(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m6 9 6 6 6-6" }
        }
    }
}

#[component]
pub fn IconLink(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71" }
            path { d: "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71" }
        }
    }
}

#[component]
pub fn IconPencil(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z" }
            path { d: "m15 5 4 4" }
        }
    }
}

#[component]
pub fn IconCopy(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            rect { width: "14", height: "14", x: "8", y: "8", rx: "2", ry: "2" }
            path { d: "M4 16c-1.1 0-2-.9-2-2V4c0-1.1.9-2 2-2h10c1.1 0 2 .9 2 2" }
        }
    }
}

#[component]
pub fn IconUser(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2" }
            circle { cx: "12", cy: "7", r: "4" }
        }
    }
}

#[component]
pub fn IconShare2(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "18", cy: "5", r: "3" }
            circle { cx: "6", cy: "12", r: "3" }
            circle { cx: "18", cy: "19", r: "3" }
            line { x1: "8.59", x2: "15.42", y1: "13.51", y2: "17.49" }
            line { x1: "15.41", x2: "8.59", y1: "6.51", y2: "10.49" }
        }
    }
}

#[component]
pub fn IconEye(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M2.062 12.348a1 1 0 0 1 0-.696 10.75 10.75 0 0 1 19.876 0 1 1 0 0 1 0 .696 10.75 10.75 0 0 1-19.876 0" }
            circle { cx: "12", cy: "12", r: "3" }
        }
    }
}

#[component]
pub fn IconEyeOff(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M10.733 5.076a10.744 10.744 0 0 1 11.205 6.575 1 1 0 0 1 0 .696 10.747 10.747 0 0 1-1.444 2.49" }
            path { d: "M14.084 14.158a3 3 0 0 1-4.242-4.242" }
            path { d: "M17.479 17.499a10.75 10.75 0 0 1-15.417-5.151 1 1 0 0 1 0-.696 10.75 10.75 0 0 1 4.446-5.143" }
            path { d: "m2 2 20 20" }
        }
    }
}

#[component]
pub fn IconQrCode(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            rect { x: "3", y: "3", width: "7", height: "7", rx: "1" }
            rect { x: "14", y: "3", width: "7", height: "7", rx: "1" }
            rect { x: "3", y: "14", width: "7", height: "7", rx: "1" }
            path { d: "M14 14h3v3h-3z" }
            path { d: "M20 14v3h-1" }
            path { d: "M14 20h6v-1" }
        }
    }
}

#[component]
pub fn IconLinkOff(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M9 17H7A5 5 0 0 1 7 7" }
            path { d: "M15 7h2a5 5 0 0 1 4 8" }
            path { d: "M8 12h4" }
            path { d: "m2 2 20 20" }
        }
    }
}

#[component]
pub fn IconGlobe(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "9" }
            path { d: "M3 12h18" }
            path { d: "M12 3a14 14 0 0 1 0 18" }
            path { d: "M12 3a14 14 0 0 0 0 18" }
        }
    }
}

#[component]
pub fn IconKeyRound(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "7.5", cy: "15.5", r: "4.5" }
            path { d: "m21 2-9.6 9.6" }
            path { d: "m15.5 7.5 3 3L22 7l-3-3" }
        }
    }
}

#[component]
pub fn IconAlertCircle(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "10" }
            path { d: "M12 8v4" }
            path { d: "M12 16h.01" }
        }
    }
}

#[component]
pub fn IconAlertTriangle(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3Z" }
            path { d: "M12 9v4" }
            path { d: "M12 17h.01" }
        }
    }
}

#[component]
pub fn IconSun(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "12", cy: "12", r: "4" }
            path { d: "M12 2v2" }
            path { d: "M12 20v2" }
            path { d: "m4.93 4.93 1.41 1.41" }
            path { d: "m17.66 17.66 1.41 1.41" }
            path { d: "M2 12h2" }
            path { d: "M20 12h2" }
            path { d: "m6.34 17.66-1.41 1.41" }
            path { d: "m19.07 4.93-1.41 1.41" }
        }
    }
}

#[component]
pub fn IconCloudRain(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M4 14.899A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 2.5 8.242" }
            path { d: "M16 14v6" }
            path { d: "M8 14v6" }
            path { d: "M12 16v6" }
        }
    }
}

#[component]
pub fn IconCloudLightning(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M6 16.326A7 7 0 1 1 15.71 8h1.79a4.5 4.5 0 0 1 .5 8.973" }
            path { d: "m13 12-3 5h4l-3 5" }
        }
    }
}

#[component]
pub fn IconSnowflake(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            line { x1: "2", x2: "22", y1: "12", y2: "12" }
            line { x1: "12", x2: "12", y1: "2", y2: "22" }
            path { d: "m20 16-4-4 4-4" }
            path { d: "m4 8 4 4-4 4" }
            path { d: "m16 4-4 4-4-4" }
            path { d: "m8 20 4-4 4 4" }
        }
    }
}

#[component]
pub fn IconTrendingUp(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            polyline { points: "22 7 13.5 15.5 8.5 10.5 2 17" }
            polyline { points: "16 7 22 7 22 13" }
        }
    }
}

#[component]
pub fn IconBell(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M6 8a6 6 0 0 1 12 0c0 7 3 9 3 9H3s3-2 3-9" }
            path { d: "M10.3 21a1.94 1.94 0 0 0 3.4 0" }
        }
    }
}

#[component]
pub fn IconFolder(#[props(default = 18)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M20 20a2 2 0 0 0 2-2V8a2 2 0 0 0-2-2h-7.9a2 2 0 0 1-1.69-.9L9.6 3.9A2 2 0 0 0 7.93 3H4a2 2 0 0 0-2 2v13a2 2 0 0 0 2 2Z" }
        }
    }
}

#[component]
pub fn IconFolderInput(
    #[props(default = 18)] size: u32,
    #[props(default)] class: String,
) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: "1.75",
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            path { d: "M2 9V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H20a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2v-1" }
            path { d: "M2 13h10" }
            path { d: "m9 16 3-3-3-3" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_crossed_out_cloud_and_undo_look_like_the_other_icons() {
        let draw = dioxus_ssr::render_element;
        let frame = |html: String| html.split_once("<path").unwrap().0.to_owned();
        let known = draw(rsx! { IconCloudCheck { size: 28, class: "gold" } });
        for (html, path) in [
            (
                draw(rsx! { IconCloudOff { size: 28, class: "gold" } }),
                "m2 2 20 20",
            ),
            (
                draw(rsx! { IconUndo { size: 28, class: "gold" } }),
                "M9 14 4 9l5-5",
            ),
        ] {
            assert!(html.contains(path), "{html}");
            assert_eq!(frame(html), frame(known.clone()));
        }
    }

    #[test]
    fn both_navigation_bars_keep_the_same_outline_when_selected() {
        use crate::{StudioMobileNav, StudioNavSection, StudioSidebar};

        let tabs = [
            (StudioNavSection::Home, HOME_PATH),
            (StudioNavSection::Discover, DISCOVER_PATH),
            (StudioNavSection::Search, SEARCH_PATH),
            (StudioNavSection::Library, LIBRARY_PATH),
        ];
        for (active, _) in tabs {
            let mut dom = VirtualDom::new_with_props(
                |active: StudioNavSection| rsx! {
                    StudioSidebar {
                        active,
                        on_navigate: |_| {},
                        on_logout: |_| {},
                    }
                    StudioMobileNav { active, on_navigate: |_| {} }
                },
                active,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            for (section, path) in tabs {
                let width = if section == active { "2.15" } else { "1.75" };
                let expected = format!(r#"href="{}""#, section.href());
                let links: Vec<_> = html
                    .split("</a>")
                    .filter(|a| a.contains(&expected))
                    .collect();
                assert_eq!(links.len(), 2);
                for link in links {
                    let icon = link.rsplit_once("<svg").unwrap().1;
                    assert!(icon.contains(path));
                    assert!(icon.contains(r#"fill="none""#));
                    assert!(icon.contains(&format!(r#"stroke-width="{width}""#)));
                }
            }
        }
    }

    #[test]
    fn navigation_paths_match_android_and_auto() {
        let android = include_str!(
            "../../../android/app/src/main/kotlin/org/soulbeet/app/ui/components/TabIcons.kt"
        );
        for (name, path) in [
            ("HOME_PATH", HOME_PATH),
            ("DISCOVER_PATH", DISCOVER_PATH),
            ("SEARCH_PATH", SEARCH_PATH),
            ("LIBRARY_PATH", LIBRARY_PATH),
        ] {
            assert!(
                android.contains(&format!(r#"val {name} = "{path}""#)),
                "Android {name} differs"
            );
        }
        let library = include_str!(
            "../../../android/android-media/src/main/res/drawable/ic_auto_tab_library.xml"
        );
        let for_you = include_str!(
            "../../../android/android-media/src/main/res/drawable/ic_auto_tab_for_you.xml"
        );
        for (auto, path) in [(library, LIBRARY_PATH), (for_you, DISCOVER_PATH)] {
            assert!(auto.contains(&format!(r#"android:pathData="{path}""#)));
            assert!(auto.contains(r#"android:fillColor="@android:color/transparent""#));
            assert!(auto.contains(r#"android:strokeWidth="1.75""#));
        }
    }
}
