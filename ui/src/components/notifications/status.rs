//! What stands between the title of the list and its cross. Neither of them ever moves for it.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::inbox::{InboxHeader, InboxList, InboxTrouble};
use soulbeet_i18n::{use_i18n, Translator};

use super::drawer::CLOSE_ID;
use super::ShareInbox;
use crate::components::offline_pair::OfflinePair;
use crate::{
    focus, use_press_place, ChangingWords, IconAlertTriangle, IconCheck, IconLoader, IconRefreshCw,
    OfflineShown,
};

const TROUBLES: [InboxTrouble; 4] = [
    InboxTrouble::ReadAll,
    InboxTrouble::Read,
    InboxTrouble::Dismiss,
    InboxTrouble::List,
];
const ROW: &str = "flex items-center justify-end gap-x-[12px]";
const WORDS: &str = "text-[13px] leading-[18px]";
const PILL: &str = "h-[32px] px-[14px] rounded-full border inline-flex items-center text-[13px] font-semibold whitespace-nowrap";
const TARGET: &str = "h-[44px] shrink-0 inline-flex items-center justify-center";

fn words(trouble: InboxTrouble, t: Translator) -> &'static str {
    match trouble {
        InboxTrouble::ReadAll => t.notifications_mark_all_failed(),
        InboxTrouble::Read => t.notifications_mark_failed(),
        InboxTrouble::Dismiss => t.notifications_dismiss_failed(),
        InboxTrouble::List => t.notifications_refresh_failed(),
    }
}

/// How much of a failure has room. Each takes less than the one before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Room {
    Line,
    TwoLines,
    /// Retry is a circle with its arrow.
    Circle,
    /// The words are only a sign.
    Sign,
}

const ROOMS: [Room; 3] = [Room::Line, Room::TwoLines, Room::Circle];

/// Tells whether what is in it fits side by side into 44 px. Laid out and never shown.
#[component]
fn Measured(on_fit: EventHandler<bool>, children: Element) -> Element {
    rsx! {
        div {
            class: "flex-wrap {ROW}",
            onresize: move |e: Event<ResizeData>| {
                // The desktop app would hand the size on to the elements around it.
                e.stop_propagation();
                if let Ok(size) = e.get_border_box_size() {
                    on_fit.call(size.height > 0.0 && size.height < 45.0);
                }
            },
            {children}
        }
    }
}

#[component]
pub(super) fn InboxStatus(
    inbox: ShareInbox,
    /// Takes the keyboard focus once the command is gone.
    then_focus: ReadSignal<Option<Rc<MountedData>>>,
    offline: OfflineShown,
    on_go_online: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    let header = use_memo(move || inbox.inbox.read().header());
    let mut has_words = use_signal(|| true);
    let mut fits = use_signal(|| [[true; 3]; 4]);
    let mut place = use_press_place();
    let mut focused = use_hook(|| CopyValue::new(false));
    let mut was_marking = use_hook(|| CopyValue::new(false));
    let mut marked = use_signal(|| false);

    use_effect(move || {
        let header = header();
        let done =
            *was_marking.peek() && matches!(header, InboxHeader::Quiet | InboxHeader::Unread);
        was_marking.set(header == InboxHeader::Marking);
        if *marked.peek() != done {
            marked.set(done);
        }
        if header == InboxHeader::Quiet && *focused.peek() {
            focused.set(false);
            focus(then_focus.peek().clone());
        }
    });

    let header = header();
    let trouble = match header {
        InboxHeader::Failed(trouble) => Some(trouble),
        _ => None,
    };
    let room = trouble.map(|trouble| {
        let fits = fits.read()[trouble as usize];
        let first = ROOMS.into_iter().zip(fits).find(|(_, fits)| *fits);
        first.map_or(Room::Sign, |(room, _)| room)
    });
    let marking = header == InboxHeader::Marking;
    let gone = header == InboxHeader::Quiet;
    let mark = t.notifications_mark_all_read();
    let retry = t.modal_retry();
    let name = match (trouble, marking) {
        (Some(_), _) => retry,
        (None, true) => t.notifications_marking(),
        (None, false) => mark,
    };
    let is_circle = matches!(room, Some(Room::Circle | Room::Sign));

    // Nothing here works without the server, so the way back to it takes the place. A list that
    // never came has it in its own words.
    let has_list = || matches!(inbox.inbox.read().list(), InboxList::Rows | InboxList::Empty);
    if offline != OfflineShown::Online && has_list() {
        return rsx! {
            div { class: "relative flex-1 min-w-0 h-[44px]",
                OfflinePair {
                    shown: offline,
                    ground: "bg-beet-surface-low",
                    then_focus: CLOSE_ID,
                    on_go_online: move |()| {
                        if let (true, Some(go_online)) = (place.press(), on_go_online) {
                            go_online.call(());
                        }
                    },
                }
            }
        };
    }

    rsx! {
        div { class: "relative flex-1 min-w-0 h-[44px] {ROW}",
            div { class: "absolute inset-x-0 top-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                Measured { on_fit: move |fit| has_words.set(fit),
                    // Apart, so that they wrap where they have no room.
                    span { class: "w-[10px] h-[44px]" }
                    MarkAll { marking: false }
                }
                for (row, trouble) in TROUBLES.into_iter().enumerate() {
                    for (column, room) in ROOMS.into_iter().enumerate() {
                        Measured {
                            key: "{row}-{column}",
                            on_fit: move |fit| fits.write()[row][column] = fit,
                            span {
                                class: "grow basis-0 min-w-min {WORDS}",
                                class: if room == Room::Line { "whitespace-nowrap" },
                                "{words(trouble, t)}"
                            }
                            span { class: TARGET,
                                span { class: if room == Room::Circle { "w-[32px]" } else { PILL }, if room != Room::Circle { "{retry}" } }
                            }
                        }
                    }
                }
            }
            if let (Some(trouble), Some(room)) = (trouble, room) {
                if room == Room::Sign {
                    span {
                        class: "shrink-0 text-beet-gold",
                        role: "img",
                        aria_label: words(trouble, t),
                        title: words(trouble, t),
                        IconAlertTriangle { size: 16 }
                    }
                } else {
                    span {
                        class: "min-w-0 text-right text-balance text-beet-gold {WORDS}",
                        aria_hidden: "true",
                        "{words(trouble, t)}"
                    }
                }
            }
            button {
                r#type: "button",
                aria_label: name,
                title: (is_circle || trouble.is_none() && !has_words()).then_some(name),
                aria_busy: marking,
                // It keeps the keyboard focus while it waits.
                aria_disabled: marking,
                class: "group/status {TARGET} transition-[opacity,visibility,color] duration-150 cursor-pointer aria-disabled:cursor-wait",
                class: if gone { "invisible opacity-0" },
                class: if trouble.is_none() { "text-beet-text-secondary hover:text-beet-text-primary" } else { "text-beet-text-primary" },
                class: if trouble.is_none() && !has_words() { "w-[44px]" },
                // The 44 px reach over the gap, the circle keeps its distance.
                class: if is_circle { "relative before:absolute before:inset-y-0 before:right-0 before:w-[44px]" },
                onfocus: move |_| focused.set(true),
                onblur: move |_| focused.set(false),
                onclick: move |_| {
                    let counts = place.press();
                    if !counts || marking {
                        return;
                    }
                    if trouble.is_some() {
                        inbox.retry();
                    } else {
                        inbox.mark_all_read();
                    }
                },
                if trouble.is_none() && has_words() {
                    MarkAll { marking }
                } else if marking {
                    IconLoader { size: 16 }
                } else if trouble.is_none() {
                    IconCheck { size: 16 }
                } else if is_circle {
                    span { class: "size-[32px] rounded-full border border-beet-border-default bg-beet-surface-high group-hover/status:bg-beet-surface-highest inline-flex items-center justify-center transition-colors",
                        IconRefreshCw { size: 16 }
                    }
                } else {
                    span { class: "{PILL} border-beet-border-default bg-beet-surface-high group-hover/status:bg-beet-surface-highest transition-colors", "{retry}" }
                }
            }
            span { class: "sr-only", role: "status", aria_live: "polite",
                if let Some(trouble) = trouble {
                    "{words(trouble, t)}"
                } else if marked() {
                    "{t.notifications_marked()}"
                }
            }
        }
    }
}

/// The check and its words, as wide as the longer of the two they can say.
#[component]
fn MarkAll(marking: bool) -> Element {
    let t = use_i18n();
    let (mark, busy) = (t.notifications_mark_all_read(), t.notifications_marking());
    rsx! {
        span { class: "h-[44px] shrink-0 inline-flex items-center text-[13px] font-semibold whitespace-nowrap",
            ChangingWords {
                words: vec![mark.to_string()],
                working: busy,
                showing: if marking { busy } else { mark },
                icon: rsx! { IconCheck { size: 16 } },
                icon_gap: "mr-[6px]",
                align: "items-center justify-items-start",
            }
        }
    }
}
