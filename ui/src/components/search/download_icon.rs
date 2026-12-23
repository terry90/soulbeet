use dioxus::prelude::*;
use shared::transfers::SongStatus;
use soulbeet_i18n::use_i18n;

use super::SignPill;
use crate::{IconAlertTriangle, IconCheck, IconLoader, IconSlidersHorizontal};

#[derive(Clone, PartialEq, Debug, Default)]
pub enum DownloadRowState {
    #[default]
    Idle,
    Searching,
    Downloading,
    Done,
    Failed(String),
    Disabled,
    /// Its file is there, and what is left to do with it is on the Transfers list.
    NeedsAttention,
    /// Imported, by a server that does not say whether the library shows it.
    Imported,
    InLibrary,
}

impl DownloadRowState {
    /// The state of a song that is on the Transfers list. None for one that has to be asked for
    /// again.
    pub fn of_listed(status: SongStatus) -> Option<Self> {
        match status {
            SongStatus::Queued
            | SongStatus::Downloading(_)
            | SongStatus::Waiting
            | SongStatus::Organizing
            | SongStatus::Adding => Some(Self::Downloading),
            SongStatus::NeedsAttention | SongStatus::NeedsMatch => Some(Self::NeedsAttention),
            SongStatus::Imported => Some(Self::Imported),
            SongStatus::InLibrary | SongStatus::AlreadyInLibrary => Some(Self::InLibrary),
            SongStatus::Failed | SongStatus::Cancelled => None,
        }
    }

    /// Whether the song is there already as far as is known, so that asking for it again would
    /// download it a second time.
    pub fn opens_transfers(&self) -> bool {
        matches!(self, Self::NeedsAttention | Self::Imported)
    }

    /// Whether it was asked for and has not ended.
    pub fn is_pending(&self) -> bool {
        matches!(self, Self::Searching | Self::Downloading | Self::Done)
    }
}

/// Leads from a song that is there already to the Transfers list.
#[component]
pub(crate) fn ShowTransfersButton(
    imported: bool,
    on_show: Option<EventHandler<()>>,
    #[props(default)] class: &'static str,
) -> Element {
    let t = use_i18n();
    let (words, sign, tone) = match imported {
        true => (
            t.downloads_state_imported(),
            rsx! { IconCheck { size: 16 } },
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
        ),
        false => (
            t.activity_badge_attention(),
            rsx! { IconAlertTriangle { size: 16 } },
            "bg-beet-gold-surface border-beet-gold/40 text-beet-gold",
        ),
    };
    rsx! {
        SignPill {
            sign: rsx! { span { class: "sm:hidden", {sign} } },
            words,
            class: "sm:px-3 border text-[12px] font-medium hover:brightness-110 transition-[filter] {tone} {class}",
            onclick: move |()| {
                if let Some(show) = on_show {
                    show.call(());
                }
            },
        }
    }
}

#[component]
pub(crate) fn InLibraryMark(#[props(default)] class: &'static str) -> Element {
    rsx! {
        SignPill {
            sign: rsx! { IconCheck { size: 14 } },
            words: use_i18n().downloads_state_in_library(),
            class: "gap-1 sm:px-2 text-beet-leaf-text text-[12px] font-medium {class}",
        }
    }
}

#[derive(Props, PartialEq, Clone)]
pub struct DownloadIconProps {
    pub state: DownloadRowState,
    #[props(into)]
    pub on_download: EventHandler<()>,
    #[props(default)]
    pub on_pick_source: Option<EventHandler<()>>,
    /// Shows the Transfers list, for a song that only it can help.
    #[props(default)]
    pub on_show_transfers: Option<EventHandler<()>>,
}

#[component]
pub fn DownloadIcon(props: DownloadIconProps) -> Element {
    let t = use_i18n();
    let state = &props.state;
    let on_download = props.on_download;
    let on_pick_source = props.on_pick_source;
    let on_show_transfers = props.on_show_transfers;
    let is_interactive = matches!(state, DownloadRowState::Idle | DownloadRowState::Failed(_));

    match state {
        DownloadRowState::Failed(msg) => rsx! {
            div { class: "relative flex flex-wrap items-center justify-end gap-1.5 shrink-0 max-w-full",
                SignPill {
                    sign: rsx! { IconAlertTriangle { size: 14, class: "shrink-0" } },
                    words: msg.clone(),
                    name: format!("{msg}. {}", t.search_download_aria()),
                    class: "gap-1.5 sm:px-2.5 sm:max-w-[240px] bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text text-[11px] font-medium hover:brightness-110 transition-[filter]",
                    onclick: on_download,
                }
                span { class: "sr-only", role: "status", aria_live: "polite", "{msg}" }
                if let Some(pick) = on_pick_source {
                    SignPill {
                        sign: rsx! { IconSlidersHorizontal { size: 12 } },
                        words: t.downloads_pick_source(),
                        tip: t.track_row_pick_source_manual().to_string(),
                        class: "gap-1 sm:px-2.5 bg-beet-surface-high hover:bg-beet-accent-surface border border-beet-border-default hover:border-beet-accent/40 text-[11px] font-medium text-beet-text-primary hover:text-beet-accent-text transition-colors",
                        onclick: pick,
                    }
                }
            }
        },
        DownloadRowState::Done => rsx! {
            SignPill {
                sign: rsx! { IconLoader { size: 14 } },
                words: t.downloads_state_queued(),
                tip: t.search_queued_download_title().to_string(),
                class: "gap-1 sm:px-2.5 bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium",
            }
        },
        DownloadRowState::NeedsAttention | DownloadRowState::Imported => rsx! {
            ShowTransfersButton { imported: *state == DownloadRowState::Imported, on_show: on_show_transfers }
        },
        DownloadRowState::InLibrary => rsx! {
            InLibraryMark {}
        },
        _ => rsx! {
            div { class: "relative shrink-0",
                button {
                    r#type: "button",
                    class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] inline-flex items-center justify-center rounded-full hover:bg-beet-surface-highest transition-colors cursor-pointer group/dl disabled:cursor-not-allowed",
                    aria_label: match state {
                        DownloadRowState::Searching => t.search_searching_sources(),
                        DownloadRowState::Downloading => t.downloads_state_downloading(),
                        _ => t.search_download_aria(),
                    },
                    disabled: !is_interactive,
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        if is_interactive {
                            on_download.call(());
                        }
                    },
                    title: match state {
                        DownloadRowState::Disabled => t.search_configure_folder_title(),
                        DownloadRowState::Searching => t.search_searching_sources(),
                        DownloadRowState::Downloading => t.downloads_state_downloading(),
                        _ => t.search_auto_download_title(),
                    },

                    match state {
                        DownloadRowState::Idle => rsx! {
                            svg {
                                class: "w-4 h-4 text-beet-text-secondary group-hover/dl:text-beet-leaf-text transition-colors",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.75",
                                view_box: "0 0 24 24",
                                path {
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    d: "M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4",
                                }
                            }
                        },
                        DownloadRowState::Searching | DownloadRowState::Downloading => rsx! {
                            div {
                                class: "w-4 h-4 animate-spin rounded-full border-2 border-beet-border-subtle border-t-beet-accent-text border-b-beet-leaf-text",
                            }
                        },
                        DownloadRowState::Disabled => rsx! {
                            svg {
                                class: "w-4 h-4 text-beet-text-disabled cursor-not-allowed",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.75",
                                view_box: "0 0 24 24",
                                path {
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    d: "M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4",
                                }
                            }
                        },
                        _ => rsx! {},
                    }
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_state_renders_inline_reason_and_pick_source_recovery() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                DownloadIcon {
                    state: DownloadRowState::Failed("No results found".to_string()),
                    on_download: |_| {},
                    on_pick_source: Some(EventHandler::new(|_| {})),
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("title=\"No results found\""), "{html}");
        assert!(
            html.contains("aria-label=\"No results found. Download\""),
            "{html}"
        );
        assert!(
            html.contains("role=\"status\" aria-live=\"polite\">No results found<"),
            "{html}"
        );
        assert!(html.contains("aria-label=\"Pick source\""), "{html}");
    }

    #[test]
    fn a_narrow_window_shows_the_sign_alone_and_reads_out_the_words() {
        let mut dom = VirtualDom::new(|| {
            use DownloadRowState::*;
            let states = [
                NeedsAttention,
                Imported,
                InLibrary,
                Done,
                Failed("No source".into()),
            ];
            rsx! {
                for state in states {
                    DownloadIcon { state, on_download: |_| {}, on_pick_source: |_| {} }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let words = [
            "Needs attention",
            "Imported",
            "In library",
            "Queued",
            "No source",
            "Pick source",
        ];
        for words in words {
            let shown = format!("<span class=\"hidden sm:block min-w-0 truncate\">{words}</span>");
            assert_eq!(html.matches(&shown).count(), 1, "{words}: {html}");
            assert!(html.contains(&format!("aria-label=\"{words}")), "{html}");
        }
        assert_eq!(html.matches("<svg").count(), words.len(), "{html}");
        let of_library = crate::opening_tag(&html, "In library");
        assert!(of_library.contains("role=\"img\""), "{of_library}");
    }

    #[test]
    fn done_state_renders_visible_queued_label() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                DownloadIcon {
                    state: DownloadRowState::Done,
                    on_download: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Queued"), "{html}");
    }
}
