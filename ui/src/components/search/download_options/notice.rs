//! The message that says what became of a download once its page is closed.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::PickMessage;
use crate::sleep_ms;
use crate::{IconAlertCircle, IconCheck, IconChevronRight, IconX};

const SHOWN_MS: u32 = 7000;

/// Holds one message at a time, which goes away by itself.
#[derive(Clone, Copy, PartialEq)]
pub struct PickNotice {
    slot: Signal<(u64, Option<PickMessage>)>,
}

pub fn use_pick_notice() -> PickNotice {
    PickNotice {
        slot: use_signal(|| (0, None)),
    }
}

impl PickNotice {
    pub fn show(self, message: PickMessage) {
        let mut slot = self.slot;
        let id = slot.peek().0.wrapping_add(1);
        slot.set((id, Some(message)));
        spawn(async move {
            sleep_ms(SHOWN_MS).await;
            if slot.peek().0 == id {
                slot.write().1 = None;
            }
        });
    }

    pub fn is_shown(self) -> bool {
        self.slot.read().1.is_some()
    }

    pub fn clear(self) {
        let mut slot = self.slot;
        slot.write().1 = None;
    }
}

#[component]
pub fn PickNoticeCard(notice: PickNotice, on_view_transfers: EventHandler) -> Element {
    let t = use_i18n();
    let Some(message) = notice.slot.read().1.clone() else {
        return rsx! {};
    };
    rsx! {
        div {
            role: "status",
            "data-testid": "download-notice",
            class: "grid grid-cols-[20px_minmax(0,1fr)_44px] gap-x-[10px] pl-[13px] bg-beet-surface-high border rounded-[12px] shadow-xl",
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
                if message.transfers {
                    button {
                        r#type: "button",
                        class: "-mt-[2px] min-h-[44px] inline-flex items-center gap-[2px] text-[14px] font-medium text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        onclick: move |_| {
                            notice.clear();
                            on_view_transfers.call(());
                        },
                        "{t.search_view_transfers()}"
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
