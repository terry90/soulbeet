//! The message that says what became of a download once its page is closed.

use dioxus::prelude::*;
use shared::download::DownloadQuery;
use soulbeet_i18n::use_i18n;

use super::{words, PickMessage};
use crate::sleep_ms;
use crate::{ChangingWords, IconAlertCircle, IconCheck, IconChevronRight, IconX};

const SHOWN_MS: u32 = 7000;

/// Holds one message at a time, which goes away by itself.
#[derive(Clone, Copy, PartialEq)]
pub struct PickNotice {
    slot: Signal<(u64, Option<PickMessage>)>,
    /// Counts down in the view that holds the message, not in the one that shows it.
    hide_later: Callback<u64>,
}

pub fn use_pick_notice() -> PickNotice {
    let mut slot = use_signal(|| (0, None));
    PickNotice {
        slot,
        hide_later: use_callback(move |id| {
            spawn(async move {
                sleep_ms(SHOWN_MS).await;
                if slot.peek().0 == id {
                    slot.write().1 = None;
                }
            });
        }),
    }
}

impl PickNotice {
    pub fn show(self, message: PickMessage) {
        let mut slot = self.slot;
        let id = slot.peek().0.wrapping_add(1);
        slot.set((id, Some(message)));
        self.hide_later.call(id);
    }

    /// What is told now.
    pub fn message(self) -> Option<PickMessage> {
        self.slot.read().1.clone()
    }

    pub fn clear(self) {
        let mut slot = self.slot;
        slot.write().1 = None;
    }

    /// Takes a message back that came from the page of `query`.
    pub(super) fn clear_of(self, query: &DownloadQuery) {
        let is_of_it = |message: &PickMessage| message.opened_for.as_ref() == Some(query);
        if self.slot.peek().1.as_ref().is_some_and(is_of_it) {
            self.clear();
        }
    }
}

#[component]
pub fn PickNoticeCard(
    notice: PickNotice,
    on_view_transfers: EventHandler,
    /// Without it a notice only tells that no source is sure.
    #[props(default)]
    on_pick_source: Option<EventHandler<DownloadQuery>>,
) -> Element {
    let t = use_i18n();
    let Some(message) = notice.message() else {
        return rsx! {};
    };
    let choice = message.choice.zip(on_pick_source);
    let way = match &choice {
        Some(_) => Some(t.downloads_pick_source()),
        None => message.transfers.then(|| t.search_view_transfers()),
    };
    rsx! {
        div {
            role: "status",
            "data-testid": "download-notice",
            class: "beet-undo-in pointer-events-auto grid grid-cols-[20px_minmax(0,1fr)_44px] gap-x-[10px] pl-[13px] bg-beet-surface-high border rounded-[12px] shadow-xl",
            class: if message.all_queued { "border-beet-leaf-solid/40" } else { "border-beet-border-default" },
            if message.all_queued {
                span { class: "mt-[12px] w-[20px] h-[20px] rounded-full inline-flex items-center justify-center bg-beet-leaf-surface text-beet-leaf-text",
                    IconCheck { size: 14 }
                }
            } else {
                span { class: "mt-[12px] w-[20px] h-[20px] text-beet-text-secondary",
                    IconAlertCircle { size: 20 }
                }
            }
            div { class: "min-w-0 pt-[12px] [overflow-wrap:anywhere]",
                p { class: "text-[14px] font-medium leading-[20px] text-beet-text-primary", "{message.text}" }
                if let Some(detail) = message.detail {
                    p { class: "text-[13px] leading-[19px] text-beet-text-secondary", "{detail}" }
                }
                if let Some(way) = way {
                    button {
                        r#type: "button",
                        class: "-mt-[2px] min-h-[44px] inline-flex items-center gap-[2px] text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| {
                            notice.clear();
                            match choice.clone() {
                                Some((query, on_pick)) => on_pick.call(query),
                                None => on_view_transfers.call(()),
                            }
                        },
                        "{way}"
                        IconChevronRight { size: 16 }
                    }
                } else {
                    div { class: "h-[12px]" }
                }
            }
            button {
                r#type: "button",
                aria_label: t.search_dismiss_notice(),
                class: "w-[44px] h-[44px] inline-flex items-center justify-center rounded-full text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                onclick: move |_| notice.clear(),
                IconX { size: 18 }
            }
        }
    }
}

/// Why a song that was sent alone is not on its way. Its place is there from the start, so that
/// nothing moves when the server refuses.
#[component]
pub fn OneSongRefusal(title: String, why: Option<String>) -> Element {
    let t = use_i18n();
    rsx! {
        div {
            role: "status",
            class: "text-[13px] leading-[19px] text-beet-text-primary [overflow-wrap:anywhere]",
            ChangingWords {
                words: words::one_song_refusals(t, &title),
                showing: why.unwrap_or_default(),
                align: "items-center",
            }
        }
    }
}
