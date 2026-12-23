use dioxus::prelude::*;
use shared::transfers::SongStatus;
use soulbeet_i18n::use_i18n;

use crate::{IconAlertTriangle, IconCheck, IconSlidersHorizontal};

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
}

/// Leads from a song that is there already to the Transfers list.
#[component]
pub(crate) fn ShowTransfersButton(
    imported: bool,
    on_show: Option<EventHandler<()>>,
    #[props(default)] class: &'static str,
) -> Element {
    let t = use_i18n();
    let words = if imported {
        t.downloads_state_imported()
    } else {
        t.activity_badge_attention()
    };
    rsx! {
        button {
            r#type: "button",
            class: "inline-flex items-center min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] font-medium whitespace-nowrap shrink-0 hover:brightness-110 transition-[filter] cursor-pointer {class}",
            class: if imported {
                "bg-beet-surface-high border-beet-border-default text-beet-text-secondary"
            } else {
                "bg-beet-gold-surface border-beet-gold/40 text-beet-gold"
            },
            aria_label: words,
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();
                if let Some(show) = on_show {
                    show.call(());
                }
            },
            if imported {
                "{words}"
            } else {
                // Beside these words a small phone has no room for the name.
                span { class: "min-[390px]:hidden", IconAlertTriangle { size: 16 } }
                span { class: "hidden min-[390px]:inline", "{words}" }
            }
        }
    }
}

/// The word for a song in the library, or its check alone where a small phone has no room for both
/// the word and the name.
#[component]
pub(crate) fn InLibraryMark(#[props(default)] class: &'static str) -> Element {
    let words = use_i18n().downloads_state_in_library();
    rsx! {
        span {
            role: "img",
            aria_label: words,
            class: "inline-flex items-center gap-1 min-h-[36px] px-2 text-beet-leaf-text text-[12px] font-medium whitespace-nowrap shrink-0 {class}",
            IconCheck { size: 14 }
            span { class: "hidden min-[390px]:inline", "{words}" }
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
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1.5 min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text hover:brightness-110 transition-all cursor-pointer max-w-[180px] sm:max-w-[240px]",
                    aria_label: t.search_download_aria(),
                    title: "{msg}",
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        on_download.call(());
                    },
                    svg {
                        class: "w-3.5 h-3.5 shrink-0",
                        fill: "none",
                        stroke: "currentColor",
                        stroke_width: "1.75",
                        view_box: "0 0 24 24",
                        path {
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                            d: "M12 9v3.75m-9.303 3.376c-.866 1.5.217 3.374 1.948 3.374h14.71c1.73 0 2.813-1.874 1.948-3.374L13.949 3.378c-.866-1.5-3.032-1.5-3.898 0L2.697 16.126ZM12 15.75h.007v.008H12v-.008Z",
                        }
                    }
                    span {
                        role: "status",
                        aria_live: "polite",
                        class: "text-[11px] font-medium truncate",
                        "{msg}"
                    }
                }
                if let Some(pick) = on_pick_source {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1 min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-surface-high hover:bg-beet-accent-surface border border-beet-border-default hover:border-beet-accent/40 text-[11px] font-medium text-beet-text-primary hover:text-beet-accent-text transition-colors cursor-pointer shrink-0",
                        title: t.track_row_pick_source_manual(),
                        onclick: move |evt: MouseEvent| {
                            evt.stop_propagation();
                            pick.call(());
                        },
                        IconSlidersHorizontal { size: 12 }
                        span { "{t.downloads_pick_source()}" }
                    }
                }
            }
        },
        DownloadRowState::Done => rsx! {
            div { class: "relative shrink-0",
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1 min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text cursor-default",
                    aria_label: t.search_download_aria(),
                    disabled: true,
                    title: t.search_queued_download_title(),
                    svg {
                        class: "w-3.5 h-3.5 shrink-0",
                        fill: "none",
                        stroke: "currentColor",
                        stroke_width: "2",
                        view_box: "0 0 24 24",
                        path {
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                            d: "M4.5 12.75l6 6 9-13.5",
                        }
                    }
                    span { class: "text-[11px] font-medium", "{t.downloads_state_queued()}" }
                }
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
                    aria_label: t.search_download_aria(),
                    disabled: !is_interactive,
                    onclick: move |evt: MouseEvent| {
                        evt.stop_propagation();
                        if is_interactive {
                            on_download.call(());
                        }
                    },
                    title: match state {
                        DownloadRowState::Disabled => t.search_configure_folder_title(),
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
        assert!(html.contains("aria-label=\"Download\""), "{html}");
        assert!(html.contains(">No results found</span>"), "{html}");
        assert!(html.contains("Pick source"), "{html}");
    }

    #[test]
    fn a_song_says_where_it_is_also_where_only_its_sign_has_room() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                DownloadIcon { state: DownloadRowState::NeedsAttention, on_download: |_| {} }
                DownloadIcon { state: DownloadRowState::InLibrary, on_download: |_| {} }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("aria-label=\"Needs attention\""), "{html}");
        assert!(html.contains("min-[390px]:hidden\"><svg"), "{html}");
        assert!(
            html.contains("min-[390px]:inline\">Needs attention<"),
            "{html}"
        );
        assert!(
            html.contains("role=\"img\" aria-label=\"In library\""),
            "{html}"
        );
        assert!(html.contains("min-[390px]:inline\">In library<"), "{html}");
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
