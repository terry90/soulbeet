//! Stands where the guide will, while nobody knows yet whether the library has songs.

use super::first_songs::WAY_HEADING_TEXT;
use super::playlist_link::NotesRoom;
use super::*;
use crate::{use_i18n, ChangingWords, IconCloudOff, IconRefreshCw};

/// Why the library is not known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    Failed,
    OfflineOnly,
}

/// The guide with grey bars in the room of its words while the library is read. When that failed,
/// the reason and one button stand where the grey lines and Preview will.
#[component]
pub fn FirstSongsWaiting(
    #[props(default)] unread: Option<Unread>,
    /// Why reading failed, where it is known.
    #[props(default)]
    why: Option<&'static str>,
    /// The button was pressed and the library is read again.
    #[props(default)]
    trying: bool,
    /// Tries again, or leaves Offline Only.
    on_retry: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let bar = if unread.is_none() || trying {
        "rounded-[4px] bg-white/[0.06] animate-pulse motion-reduce:animate-none"
    } else {
        "rounded-[4px] bg-white/[0.06]"
    };
    let (reason, action) = match unread {
        Some(Unread::OfflineOnly) => (t.home_onboarding_unread_offline(), t.player_go_online()),
        _ => (why.unwrap_or(t.home_onboarding_unread()), t.errors_retry()),
    };
    let icon = match unread {
        Some(Unread::OfflineOnly) => rsx! { IconCloudOff { size: 16 } },
        _ => rsx! { IconRefreshCw { size: 16 } },
    };
    let grey = move |words: &str| {
        rsx! {
            span {
                class: "box-decoration-clone text-transparent select-none {bar}",
                aria_hidden: "true",
                "{words}"
            }
        }
    };
    rsx! {
        section { class: "@container min-w-0", aria_busy: (unread.is_none() || trying).then_some("true"),
            p { role: "status", class: "sr-only",
                if unread.is_none() || trying {
                    "{t.home_loading_aria()}"
                }
            }
            div { class: "flex min-h-[44px] items-center gap-[12px]",
                span { class: "size-[24px] shrink-0 !rounded-full {bar}", aria_hidden: "true" }
                p { class: "min-w-0 font-display text-[22px] leading-[28px] font-bold tracking-[-0.025em]",
                    {grey(t.home_onboarding_first_songs())}
                }
            }
            div { class: "mt-[16px] grid grid-cols-1 items-start gap-[24px] @min-[800px]:grid-cols-[minmax(0,1fr)_280px] @min-[800px]:gap-[32px] @min-[960px]:grid-cols-[minmax(0,1fr)_320px]",
                div { class: CARD,
                    p { class: "font-display {WAY_HEADING_TEXT}", {grey(t.home_onboarding_tab_playlist_title())} }
                    p { class: "mt-[4px] text-[13px] leading-[19.5px]", {grey(t.home_onboarding_playlist_sentence())} }
                    div { class: "@container mt-[16px] min-w-0",
                        p { class: "mb-[4px] text-[13px] leading-[18px] font-semibold", {grey(t.home_onboarding_playlist_link())} }
                        div { class: "flex min-w-0 flex-col gap-[8px] @min-[440px]:flex-row",
                            span { class: "h-[44px] min-w-0 rounded-[8px] border border-beet-border-subtle bg-beet-sunken @min-[440px]:flex-1", aria_hidden: "true" }
                            if unread.is_some() {
                                button {
                                    r#type: "button",
                                    class: "{PILL} {PRIMARY} shrink-0",
                                    aria_disabled: trying.then_some("true"),
                                    onclick: move |_| {
                                        if !trying {
                                            on_retry.call(());
                                        }
                                    },
                                    ChangingWords {
                                        words: button_words(t),
                                        showing: action,
                                        working: trying.then(|| action.to_string()),
                                        icon,
                                    }
                                }
                            } else {
                                span { class: "{PILL} shrink-0 {bar} !rounded-full", aria_hidden: "true",
                                    span { class: "invisible",
                                        ChangingWords { words: button_words(t), showing: action, icon }
                                    }
                                }
                            }
                        }
                        div { class: "mt-[12px] grid grid-cols-1 text-[13px] leading-[18px]",
                            div { class: "col-start-1 row-start-1", class: if unread.is_some() { "invisible" },
                                NotesRoom { is_admin: false, {grey(t.home_onboarding_playlist_services())} }
                                p { class: "mt-[4px]", {grey(t.home_onboarding_playlist_limits())} }
                            }
                            if unread.is_some() {
                                p { role: "alert", class: "col-start-1 row-start-1 text-beet-text-secondary break-words", "{reason}" }
                            }
                        }
                    }
                }
            }
        }
    }
}
