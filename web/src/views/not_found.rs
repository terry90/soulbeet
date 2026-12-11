//! 404 Not Found view for unmatched application paths.

use dioxus::prelude::*;
use ui::IconCompass;

use crate::Route;

fn format_unmatched_path(segments: &[String]) -> String {
    if segments.is_empty() {
        "/".to_string()
    } else {
        format!("/{}", segments.join("/"))
    }
}

/// Understated Refined Midnight Studio 404 view for unmatched paths.
#[component]
pub fn NotFoundPage(segments: Vec<String>) -> Element {
    let unmatched_path = format_unmatched_path(&segments);

    rsx! {
        document::Title { "Not Found · Soulbeet" }
        section {
            aria_label: "Page not found",
            class: "min-h-[60vh] flex flex-col items-center justify-center px-4 py-12 text-center",
            div { class: "w-12 h-12 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary flex items-center justify-center mb-5",
                IconCompass { size: 22 }
            }
            h1 { class: "text-[24px] sm:text-[28px] font-bold tracking-[-0.02em] text-beet-text-primary font-display",
                "Page not found"
            }
            p { class: "mt-2 text-[14px] text-beet-text-secondary max-w-md leading-relaxed",
                "No studio view matches "
                code { class: "tabular-nums-mono text-[13px] px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-primary break-all",
                    "{unmatched_path}"
                }
                ". The link may have moved or been removed."
            }
            div { class: "mt-6 flex flex-wrap items-center justify-center gap-3",
                Link {
                    to: Route::HomePage {},
                    class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer",
                    "Return Home"
                }
                Link {
                    to: Route::SearchPage {
                        query: crate::views::SearchRouteQuery::default(),
                    },
                    class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[14px] font-medium transition-colors cursor-pointer",
                    "Open Search"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_unmatched_segments_with_leading_slash() {
        assert_eq!(format_unmatched_path(&[]), "/");
        assert_eq!(
            format_unmatched_path(&["album".to_string(), "missing-42".to_string()]),
            "/album/missing-42"
        );
    }
}
