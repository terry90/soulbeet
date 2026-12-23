//! Says that Offline only is on, and ends it: the words and Go online, beside each other.

use std::cell::Cell;
use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::components::simple::focus_script;
use crate::{IconCloudOff, IconLoader, ListMessage, FOCUS_RING};

/// The id of the name of the section in the top bar. It takes the keyboard focus from Go online,
/// which is gone once the app is online.
pub const SECTION_TITLE: &str = "section-title";

const WORDS: &str = "text-[13px] font-semibold text-beet-gold";
const PILL: &str = "h-[32px] rounded-full border px-[11px] text-[13px] leading-[16px] font-semibold whitespace-nowrap";

/// What the pages show of the mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OfflineShown {
    #[default]
    Online,
    On,
    /// Until the server has answered or could not.
    GoingOnline,
}

/// In the side bar, above the account. Nothing while the app is online.
#[component]
pub(crate) fn OfflineBox(shown: OfflineShown, on_go_online: Option<EventHandler<()>>) -> Element {
    let t = use_i18n();
    if shown == OfflineShown::Online {
        return rsx! {};
    }
    rsx! {
        div { class: "shrink-0 border-t border-beet-border-subtle p-[12px]",
            div {
                class: "flex h-[44px] items-center rounded-[10px] border border-beet-gold/45 bg-beet-gold-surface pr-[5px] pl-[11px]",
                title: says(t, shown),
                IconCloudOff { size: 17, class: "text-beet-gold" }
                // A word that is wider than its room falls to a second line, which is cut off. The
                // wheel stands for the dots, as Connecting fits only without them.
                div {
                    class: "flex h-[32px] min-w-0 flex-1 flex-wrap overflow-hidden pl-[10px]",
                    class: if shown == OfflineShown::GoingOnline { "pr-[4px]" } else { "pr-[8px]" },
                    span { class: "h-full w-0" }
                    p {
                        role: "status",
                        class: "flex h-full min-w-min flex-1 items-center leading-[16px] {WORDS}",
                        {says(t, shown).trim_end_matches(['.', '…'])}
                    }
                }
                GoOnline { going: shown == OfflineShown::GoingOnline, on_go_online }
            }
        }
    }
}

/// In the top bar of a window without the side bar. The room is kept while the app is online, so
/// that nothing beside it moves.
#[component]
pub(crate) fn OfflineSlot(shown: OfflineShown, on_go_online: Option<EventHandler<()>>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "lg:hidden relative flex h-[44px] flex-1 justify-end",
            span { class: "invisible border border-transparent ml-[24px] {PILL}", aria_hidden: "true",
                "{t.player_go_online()}"
            }
            if shown != OfflineShown::Online {
                OfflinePair { shown, on_go_online }
            }
        }
    }
}

/// Fills a row of 44 px that is `relative`, and ends where it ends.
#[component]
pub(crate) fn OfflinePair(
    shown: OfflineShown,
    on_go_online: Option<EventHandler<()>>,
    /// What the row stands on.
    #[props(default = "bg-beet-canvas")]
    ground: &'static str,
    #[props(default = SECTION_TITLE)] then_focus: &'static str,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "absolute inset-0 flex items-center", title: says(t, shown),
            // The words lie over the icon. Without room they fall to a second line, which
            // is cut off, and the icon is seen.
            div { class: "relative flex h-[44px] min-w-0 flex-1 flex-wrap justify-end overflow-hidden",
                IconCloudOff {
                    size: 18,
                    class: "absolute top-[13px] right-[6px] text-beet-gold",
                }
                span { class: "h-full w-0" }
                p {
                    role: "status",
                    class: "relative h-full {ground} pr-[8px] leading-[44px] whitespace-nowrap {WORDS}",
                    {says(t, shown)}
                }
            }
            GoOnline { going: shown == OfflineShown::GoingOnline, on_go_online, then_focus }
        }
    }
}

/// In place of what only the server has, while Offline only is on.
#[component]
pub fn OfflineMessage(
    #[props(into)] line: String,
    on_go_online: EventHandler<()>,
    /// The id of what takes the keyboard focus once the app is online.
    #[props(default = SECTION_TITLE)]
    then_focus: &'static str,
) -> Element {
    let t = use_i18n();
    rsx! {
        ListMessage {
            icon: rsx! {
                IconCloudOff { size: 28 }
            },
            title: t.modal_offline_only(),
            line,
            action: t.player_go_online().to_string(),
            on_action: on_go_online,
            then_focus,
        }
    }
}

fn says(t: Translator, shown: OfflineShown) -> &'static str {
    if shown == OfflineShown::GoingOnline {
        t.settings_navidrome_creds_connecting()
    } else {
        t.modal_offline_only()
    }
}

/// Keeps its size and the focus while the app connects.
#[component]
fn GoOnline(
    going: bool,
    on_go_online: Option<EventHandler<()>>,
    /// The id of what takes the keyboard focus from it.
    #[props(default = SECTION_TITLE)]
    then_focus: &'static str,
) -> Element {
    let t = use_i18n();
    let has_focus = use_hook(|| Rc::new(Cell::new(false)));
    use_drop({
        let has_focus = has_focus.clone();
        move || {
            if has_focus.get() {
                document::eval(&focus_script(then_focus));
            }
        }
    });
    rsx! {
        button {
            r#type: "button",
            class: "group inline-flex min-h-[44px] shrink-0 items-center rounded-full cursor-pointer aria-disabled:cursor-wait {FOCUS_RING}",
            aria_label: t.player_go_online(),
            aria_busy: going.then_some("true"),
            aria_disabled: going.then_some("true"),
            onfocus: {
                let has_focus = has_focus.clone();
                move |_| has_focus.set(true)
            },
            onblur: move |_| has_focus.set(false),
            onclick: move |_| {
                if let (false, Some(on_go_online)) = (going, on_go_online) {
                    on_go_online.call(());
                }
            },
            span { class: "relative inline-flex items-center border-beet-gold/45 bg-beet-gold-surface text-beet-gold transition-[border-color] group-hover:border-beet-gold/70 {PILL}",
                span { class: if going { "invisible" }, "{t.player_go_online()}" }
                if going {
                    span { class: "absolute inset-0 grid place-items-center", IconLoader { size: 16 } }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners};

    type Heard = Rc<Cell<u32>>;

    fn both(shown: OfflineShown) -> (VirtualDom, Heard) {
        let heard = Heard::default();
        let dom = VirtualDom::new_with_props(
            |(shown, heard): (OfflineShown, Heard)| {
                let on_go_online = use_callback(move |()| heard.set(heard.get() + 1));
                rsx! {
                    OfflineBox { shown, on_go_online: Some(on_go_online) }
                    OfflineSlot { shown, on_go_online: Some(on_go_online) }
                }
            },
            (shown, heard.clone()),
        );
        (dom, heard)
    }

    fn html(shown: OfflineShown) -> String {
        let (mut dom, _) = both(shown);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn only_the_room_in_the_top_bar_is_there_while_the_app_is_online() {
        let online = html(OfflineShown::Online);
        assert!(!online.contains("<button") && !online.contains("Offline only"), "{online}");
        assert_eq!(online.matches("Go online").count(), 1, "{online}");
        assert!(online.contains("invisible"), "{online}");

        let on = html(OfflineShown::On);
        assert_eq!(on.matches("<button").count(), 2, "{on}");
        assert_eq!(on.matches(">Offline only</p>").count(), 2, "{on}");
    }

    #[test]
    fn only_the_pill_can_be_pressed_and_only_until_the_app_connects() {
        for (shown, presses) in [(OfflineShown::On, 1), (OfflineShown::GoingOnline, 0)] {
            let (mut dom, heard) = both(shown);
            let pills = listeners(&mut dom, "click");
            assert_eq!(pills.len(), 2);
            click(&mut dom, pills[0]);
            assert_eq!(heard.get(), presses, "{shown:?}");
        }
        let going = html(OfflineShown::GoingOnline);
        assert!(going.contains(">Connecting</p>"), "without dots in the side bar: {going}");
        assert!(going.contains(">Connecting...</p>"), "{going}");
        assert_eq!(going.matches("px-[11px] text-[13px] leading-[16px]").count(), 3, "{going}");
        assert_eq!(going.matches(r#"aria-disabled="true""#).count(), 2, "{going}");
        // Unseen, the words keep the size of the pill.
        assert_eq!(going.matches(r#"class="invisible">Go online"#).count(), 2, "{going}");
    }
}
