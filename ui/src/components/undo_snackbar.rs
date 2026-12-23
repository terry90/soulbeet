use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{monotonic_ms, use_undo, UndoNotice, UndoPlace, UNDO_MS};

/// Shows the newest action that can be taken back, in front of the page and without moving it.
/// Of several mounted places only the innermost one shows it.
#[component]
pub fn UndoNotices(
    place: UndoPlace,
    /// Position and width. The layer itself lets clicks through.
    #[props(default)]
    class: String,
    #[props(default)] on_undo: EventHandler<()>,
) -> Element {
    let host = use_undo();
    use_hook(move || host.enter(place));
    use_drop(move || host.exit(place));
    let shown = (host.place() == Some(place))
        .then(|| host.latest())
        .flatten();

    rsx! {
        div {
            role: "status",
            aria_live: "polite",
            aria_atomic: "true",
            class: "pointer-events-none {class}",
            // The rail is a CSS animation, so another action needs another element.
            for notice in shown {
                UndoSnackbar {
                    key: "{notice.key}-{notice.deadline_ms}",
                    notice,
                    on_page: place == UndoPlace::Page,
                    on_undo: move |key: String| {
                        if host.undo(&key) {
                            on_undo.call(());
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn UndoSnackbar(notice: UndoNotice, on_page: bool, on_undo: EventHandler<String>) -> Element {
    let t = use_i18n();
    let host = use_undo();
    let elapsed = use_hook(|| notice.elapsed_ms(monotonic_ms()));
    let mut high = use_signal(|| false);

    rsx! {
        div {
            "data-high": high().then_some("true"),
            onmounted: move |evt| {
                if on_page {
                    spawn(async move {
                        if host.covers(evt.data()).await {
                            high.set(true);
                        }
                    });
                }
            },
            class: "beet-undo-in pointer-events-auto relative overflow-hidden flex items-center gap-[8px] min-h-[48px] pl-[14px] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-lg",
            p {
                class: "min-w-0 flex-1 py-[10px] line-clamp-2 break-words text-[14px] leading-[20px] font-medium text-beet-text-primary",
                title: "{notice.message}",
                "{notice.message}"
            }
            button {
                r#type: "button",
                "data-undo": "true",
                class: "shrink-0 self-stretch min-h-[44px] px-[14px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
                onclick: move |_| on_undo.call(notice.key.clone()),
                "{t.modal_undo()}"
            }
            div {
                aria_hidden: "true",
                class: "absolute inset-x-0 bottom-0 h-[2px] bg-beet-leaf-solid beet-countdown-rail",
                style: "--beet-countdown-duration:{UNDO_MS}ms;animation-delay:-{elapsed}ms;",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{use_undo_host, UndoOffer};

    #[component]
    fn Shell(drawer: bool) -> Element {
        let host = use_undo_host();
        use_hook(move || host.offer(UndoOffer::new("a", "Removed Cold Frame")));
        rsx! {
            UndoNotices { place: UndoPlace::Page, class: "page" }
            if drawer {
                UndoNotices { place: UndoPlace::Drawer, class: "drawer" }
            }
        }
    }

    fn html(drawer: bool) -> String {
        let mut dom = VirtualDom::new_with_props(Shell, ShellProps { drawer });
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        dioxus_ssr::render(&dom)
    }

    #[tokio::test]
    async fn one_place_shows_the_notice_and_every_place_can_announce_it() {
        let page = html(false);
        assert_eq!(page.matches("Removed Cold Frame</p>").count(), 1);
        assert!(page.contains("--beet-countdown-duration:5000ms"));
        assert!(!page.contains("modal.dismiss"));

        let both = html(true);
        assert_eq!(both.matches("Removed Cold Frame</p>").count(), 1);
        assert_eq!(both.matches("aria-live=\"polite\"").count(), 2);
        let drawer = both.split("class=\"pointer-events-none drawer\"").nth(1).unwrap();
        assert!(drawer.contains("Removed Cold Frame"), "the drawer lies in front of the page");
    }
}
