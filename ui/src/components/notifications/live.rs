use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::words::say;
use super::{ShareInbox, SharedSongsRequest};
use crate::{IconBell, IconChevronRight, IconX};

/// Passes by at the top when someone shares music, and opens it.
#[component]
pub fn LiveShareCard(inbox: ShareInbox) -> Element {
    let t = use_i18n();
    let live = inbox.live.read().clone();
    let open = use_callback(move |()| {
        let Some(live) = inbox.live.peek().clone() else {
            return;
        };
        match live.last.share_payload() {
            Some(share) if live.count == 1 => inbox.open_songs(SharedSongsRequest {
                batch_id: share.batch_id,
                notification_id: Some(live.last.id),
                recipient_user_id: None,
            }),
            _ => inbox.toggle(),
        }
    });
    rsx! {
        div {
            class: "fixed z-40 top-[calc(var(--beet-window-top,0px)+72px+env(safe-area-inset-top,0px))] lg:top-[calc(var(--beet-window-top,0px)+68px)] right-[calc(var(--beet-window-edge,0px)+16px)] w-full sm:w-auto max-w-[min(calc(100vw-32px),384px)]",
            role: "status",
            aria_live: "polite",
            if let Some(live) = live {
                {
                    let said = say(&live.last, t);
                    rsx! {
                        div {
                            "data-testid": "live-notification-toast",
                            class: "rounded-[14px] bg-beet-surface-high border border-beet-accent/45 hover:border-beet-accent/70 shadow-2xl p-[12px] flex items-center transition-colors cursor-pointer",
                            onclick: move |_| open.call(()),
                            div { class: "size-[36px] mr-[12px] rounded-[10px] bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text grid place-items-center shrink-0",
                                IconBell { size: 18 }
                            }
                            // As high as its words, which are not cut.
                            div { class: "min-w-0 flex-1 mr-[8px] text-[13px] leading-[18px] text-beet-text-secondary [overflow-wrap:anywhere]",
                                if live.count == 1 {
                                    p { class: "line-clamp-2",
                                        "{said.before}"
                                        span { class: "font-semibold text-beet-text-primary", "{said.sender}" }
                                        "{said.after}"
                                    }
                                    p { class: "line-clamp-2 text-beet-text-primary", "{said.music()}" }
                                } else {
                                    p { class: "line-clamp-2 font-semibold text-beet-text-primary",
                                        if live.one_sender {
                                            "{t.notifications_toast_shared_items(live.count, &said.sender)}"
                                        } else {
                                            "{t.notifications_toast_new_count(live.count)}"
                                        }
                                    }
                                    p { class: "line-clamp-2", "{t.notifications_toast_ready_to_preview()}" }
                                }
                            }
                            // Below 360 px only its sign. The circle, not its target, keeps the distances.
                            button {
                                r#type: "button",
                                aria_label: t.notifications_view(),
                                class: "group/view shrink-0 h-[44px] -my-[4px] max-[359px]:w-[44px] max-[359px]:-mx-[6px] inline-flex items-center justify-center cursor-pointer",
                                onclick: move |evt| {
                                    evt.stop_propagation();
                                    open.call(());
                                },
                                span { class: "h-[32px] px-[14px] max-[359px]:w-[32px] max-[359px]:px-0 rounded-full bg-beet-accent-solid group-hover/view:brightness-110 text-beet-text-primary text-[13px] font-semibold transition-[filter] inline-flex items-center justify-center",
                                    span { class: "max-[359px]:hidden", "{t.notifications_view()}" }
                                    span { class: "hidden max-[359px]:inline-flex", IconChevronRight { size: 16 } }
                                }
                            }
                            button {
                                r#type: "button",
                                aria_label: t.modal_dismiss_notification(),
                                class: "group/hide relative shrink-0 size-[44px] -my-[4px] -mr-[6px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                                onclick: move |evt| {
                                    evt.stop_propagation();
                                    inbox.hide_card();
                                },
                                span { class: "size-[32px] rounded-full inline-flex items-center justify-center group-hover/hide:bg-beet-surface-highest transition-colors",
                                    IconX { size: 18 }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::{message, share, Shown};
    use super::*;
    use crate::click;

    fn arrive(shown: &mut Shown, sender: &str, title: &str) -> Vec<dioxus::core::ElementId> {
        let message = message(title, &share(sender, title, "Hollow Pines"));
        shown.act(|inbox| inbox.arrived(message))
    }

    #[tokio::test]
    async fn the_card_of_one_share_opens_its_songs_with_the_words_of_its_row() {
        let mut shown = Shown::with(&[]);
        shown.act(ShareInbox::toggle);
        let pressed = arrive(&mut shown, "Mina", "Night Garden");
        assert!(shown.has(" shared an album") && shown.has("Night Garden · Hollow Pines"));
        click(&mut shown.dom, pressed[1]);
        let songs = shown.inbox.songs.peek().clone().unwrap();
        assert_eq!(songs.notification_id.as_deref(), Some("Night Garden"));
        assert!(!shown.has("live-notification-toast"));
        assert_eq!(shown.inbox.unread(), 1, "seen is not read");
    }

    #[tokio::test]
    async fn several_shares_open_the_list() {
        for (second, words) in [
            ("Mina", "Mina shared 2 new items"),
            ("Sam", "2 new notifications"),
        ] {
            let mut shown = Shown::with(&[]);
            shown.act(ShareInbox::toggle);
            let pressed = arrive(&mut shown, "Mina", "Night Garden");
            arrive(&mut shown, second, "Salt Radio");
            assert!(shown.has(words), "{}", shown.html());
            click(&mut shown.dom, pressed[1]);
            assert_eq!(*shown.inbox.songs.peek(), None);
            assert!(*shown.inbox.is_open.peek());
        }
    }

    #[tokio::test]
    async fn an_open_list_needs_no_card() {
        let mut shown = Shown::with(&[]);
        arrive(&mut shown, "Mina", "Night Garden");
        assert!(!shown.has("live-notification-toast"));
        assert_eq!(shown.dots(), 1);
    }
}
