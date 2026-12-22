//! What the lists of songs share around their rows.

use dioxus::prelude::*;

/// A list of [`TrackRow`](crate::TrackRow)s on a page. Covers, numbers and dots stand on the page
/// margin and the surface of a row reaches past it.
pub const SONG_ROWS: &str = "-mx-[10px] md:-mx-[13px] space-y-[4px]";

/// The same rows inside a card, which keeps its own inset.
pub const SONG_ROWS_IN_CARD: &str = "space-y-[4px]";

/// Size and inside of a song row, also while its song is on its way.
pub(crate) const SONG_ROW: &str =
    "flex items-center gap-[12px] px-[9px] md:px-[12px] py-[8px] min-h-[62px] rounded-[8px] border";

/// Rows as large as those of real songs, so nothing moves when the songs arrive.
#[component]
pub fn SongRowsLoading(
    /// None where something around them says it.
    #[props(default, into)]
    label: Option<String>,
    #[props(default = 8)] count: usize,
    /// The songs will have a number before their cover.
    #[props(default)]
    numbered: bool,
    #[props(default = SONG_ROWS)] class: &'static str,
) -> Element {
    rsx! {
        div { role: label.is_some().then_some("status"), aria_label: label, class: "{class}",
            for row in 0..count {
                div {
                    key: "{row}",
                    class: "{SONG_ROW} border-transparent animate-pulse motion-reduce:animate-none",
                    if numbered {
                        div { class: "w-[24px] shrink-0" }
                    }
                    div { class: "w-[44px] h-[44px] rounded-[6px] bg-beet-surface-high shrink-0" }
                    div { class: "flex-1 min-w-0 space-y-[8px]",
                        div { class: "h-[12px] w-[192px] max-w-[60%] rounded bg-beet-surface-high" }
                        div { class: "h-[10px] w-[128px] max-w-[40%] rounded bg-beet-surface-high/70" }
                    }
                }
            }
        }
    }
}
