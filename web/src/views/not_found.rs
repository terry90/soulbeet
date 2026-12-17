//! 404 Not Found view for unmatched application paths.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, RichSegment};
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
    let t = use_i18n();
    let unmatched_path = format_unmatched_path(&segments);
    let body_segments = t.not_found_body(&unmatched_path);

    rsx! {
        document::Title { "{t.not_found_page_title()}" }
        section {
            aria_label: t.not_found_heading(),
            class: "min-h-[60vh] flex flex-col items-center justify-center px-4 py-12 text-center",
            div { class: "w-12 h-12 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary flex items-center justify-center mb-5",
                IconCompass { size: 22 }
            }
            h1 { class: "text-[24px] sm:text-[28px] font-bold tracking-[-0.02em] text-beet-text-primary font-display",
                "{t.not_found_heading()}"
            }
            p { class: "mt-2 text-[14px] text-beet-text-secondary max-w-md leading-relaxed",
                for segment in body_segments {
                    match segment {
                        RichSegment::Text(text) => rsx! { "{text}" },
                        RichSegment::Code(code_text) => rsx! {
                            code { class: "tabular-nums-mono text-[13px] px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-primary break-all",
                                "{code_text}"
                            }
                        },
                        RichSegment::Strong(text) => rsx! { strong { "{text}" } },
                        RichSegment::Link(text) => rsx! { "{text}" },
                    }
                }
            }
            div { class: "mt-6 flex flex-wrap items-center justify-center gap-3",
                Link {
                    to: Route::HomePage {},
                    class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 transition-[filter] cursor-pointer",
                    "{t.not_found_return_home()}"
                }
                Link {
                    to: Route::SearchPage {
                        query: crate::views::SearchRouteQuery::default(),
                    },
                    class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[14px] font-medium transition-colors cursor-pointer",
                    "{t.not_found_open_search()}"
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
