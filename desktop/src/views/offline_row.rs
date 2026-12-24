//! The switch for Offline only in Library, and what stands there while nothing is saved.

use dioxus::prelude::*;
use ui::{use_i18n, use_press_place, IconCloudOff, ListMessage, Toggle};

const NAME: &str = "offline-only-name";
const HINT: &str = "offline-only-hint";

/// Shows the saved setting. When it could not be saved, that is said in the place of the words and
/// of the switch, so that the card keeps its height.
#[component]
pub fn OfflineRow(on: bool, not_saved: bool, on_set: EventHandler<bool>) -> Element {
    let t = use_i18n();
    // Retry comes up where the switch was.
    let mut place = use_press_place();
    let mut set = move || {
        if place.press() {
            on_set.call(!on);
        }
    };
    let (hint, failure) = if not_saved { ("invisible", "") } else { ("", "invisible") };
    rsx! {
        div { class: "flex items-center gap-[12px]",
            IconCloudOff {
                size: 18,
                class: if on { "text-beet-gold" } else { "text-beet-text-tertiary" },
            }
            div { class: "min-w-0 flex-1",
                p { id: NAME, class: "text-[14px] leading-[20px] font-medium text-beet-text-primary",
                    "{t.modal_offline_only()}"
                }
                div { class: "grid text-[13px] leading-[19.5px]",
                    p { id: HINT, class: "col-start-1 row-start-1 text-beet-text-secondary {hint}",
                        "{t.modal_offline_hint_computer()}"
                    }
                    p {
                        role: "status",
                        class: "col-start-1 row-start-1 text-beet-gold {failure}",
                        if not_saved {
                            "{t.modal_offline_not_saved()}"
                        }
                    }
                }
            }
            div { class: "grid shrink-0 items-center justify-items-end",
                div { class: "col-start-1 row-start-1 flex {hint}",
                    Toggle {
                        on,
                        on_class: "bg-beet-gold",
                        aria_label: t.modal_offline_only(),
                        aria_describedby: HINT,
                        onclick: move |_| set(),
                    }
                }
                button {
                    r#type: "button",
                    class: "col-start-1 row-start-1 min-h-[44px] rounded-[8px] text-[13px] font-semibold text-beet-gold cursor-pointer {failure}",
                    onclick: move |_| set(),
                    "{t.modal_retry()}"
                }
            }
        }
    }
}

/// In place of what Library lists, while Offline only is on and nothing here can be played.
#[component]
pub fn NothingSaved(
    going_online: bool,
    on_go_online: EventHandler<()>,
    then_focus: &'static str,
) -> Element {
    let t = use_i18n();
    rsx! {
        ListMessage {
            icon: rsx! {
                IconCloudOff { size: 28 }
            },
            title: t.modal_offline_nothing_computer(),
            line: t.modal_offline_nothing_line().to_string(),
            action: t.player_go_online().to_string(),
            on_action: on_go_online,
            busy: going_online,
            then_focus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(on: bool, not_saved: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(on, not_saved): (bool, bool)| rsx! {
                OfflineRow { on, not_saved, on_set: |_| {} }
            },
            (on, not_saved),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_words_and_the_switch_keep_their_room_when_saving_failed() {
        let saved = row(false, false);
        assert!(saved.contains(r#"aria-checked="false""#));
        assert!(saved.contains(r#"text-beet-gold cursor-pointer invisible"#), "{saved}");
        assert!(!saved.contains("Couldn’t save"), "{saved}");

        let failed = row(true, true);
        assert!(failed.contains(r#"aria-checked="true""#), "the saved setting is the truth");
        assert!(failed.contains("Couldn’t save this setting"));
        for words in ["Play music saved on this computer", "Retry", r#"role="switch""#] {
            assert!(saved.contains(words) && failed.contains(words), "{words}");
        }
        assert_eq!(saved.matches("invisible").count(), failed.matches("invisible").count());
    }
}
