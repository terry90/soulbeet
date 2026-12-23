//! The guide a listener sees while the library has no songs yet.

use crate::{components::mcp_access::copy_text_to_clipboard, Translator};
use dioxus::prelude::*;
use shared::library_import::LibraryImportMode;

mod assistant;
mod disk;
mod first_songs;
mod hold;
mod library_empty;
mod mcp;
mod playlist_link;
mod waiting;

#[cfg(test)]
mod tests;

pub use first_songs::{Arriving, FirstSongs, GuideFolder, GuidePlace, GuideSettings, StartingWay};
pub use hold::{GuideHold, GuideSettling, GUIDE_PLACE};
pub use library_empty::LibraryEmptyActions;
pub use waiting::{FirstSongsWaiting, Unread};

const PILL: &str = "inline-flex items-center justify-center gap-[8px] min-h-[44px] max-w-full px-[20px] py-[4px] rounded-full text-[14px] leading-[20px] font-semibold cursor-pointer transition-[color,background-color,border-color,filter] duration-150";
const PRIMARY: &str = "bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105";
const SECONDARY: &str = "bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest hover:border-beet-border-strong";
/// The buttons of a panel, the main one first for Tab and screen readers. On phones all of them are
/// as wide as the panel, on wide pages the row is turned round so that the main one is drawn last.
const BUTTONS: &str = "flex min-w-0 max-w-full flex-col gap-[8px] @min-[600px]:flex-row-reverse @min-[600px]:flex-wrap-reverse @min-[600px]:items-center @min-[600px]:justify-end";
/// The one big card of the page.
const CARD: &str = "min-w-0 rounded-[16px] border border-beet-border-default bg-beet-surface-low p-[14px] @min-[600px]:p-[24px]";

const COPY_FEEDBACK_MS: u32 = 1800;

/// All that the one button of the playlist card can say while the library is read and after. Each
/// holds its room, so that the field beside the button keeps its width.
fn button_words(t: Translator) -> Vec<String> {
    vec![
        t.home_onboarding_playlist_preview_btn().into(),
        t.errors_retry().into(),
        t.player_go_online().into(),
    ]
}

/// Whether playlists can be saved: the state of the music server behind Soulbeet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavidromeOnboardingState {
    #[default]
    Connected,
    Unconfigured,
    NotLinked,
    Offline,
}

/// Payload emitted when launching the disk library import flow from onboarding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskImportRequest {
    pub mode: LibraryImportMode,
    pub source_path: Option<String>,
}

/// Normalizes a pasted playlist URL; whitespace-only input returns `None`.
fn normalize_playlist_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn focus_element_by_id(id: &str) {
    if let Ok(id_js) = serde_json::to_string(id) {
        let _ = dioxus::document::eval(&format!(
            "const el = document.getElementById({id_js}); if (el) el.focus();"
        ));
    }
}

#[component]
fn StudioVinylMark(#[props(default = 30)] size: u32, #[props(default)] class: String) -> Element {
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 36 36",
            fill: "none",
            "aria-hidden": "true",
            class: "shrink-0 {class}",
            circle { cx: "18", cy: "18", r: "15.5", stroke: "currentColor", stroke_width: "1.5", opacity: "0.9" }
            circle { cx: "18", cy: "18", r: "11.5", stroke: "currentColor", stroke_width: "1.1", opacity: "0.42" }
            circle { cx: "18", cy: "18", r: "7.5", stroke: "currentColor", stroke_width: "1.1", opacity: "0.28" }
            path {
                d: "M18 6.5 A11.5 11.5 0 0 1 28.5 13.5",
                stroke: "currentColor",
                stroke_width: "1.8",
                stroke_linecap: "round",
            }
            circle { cx: "18", cy: "18", r: "3.2", fill: "currentColor" }
        }
    }
}
