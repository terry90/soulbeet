use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{monotonic_ms, use_undo, NamedMessage, UndoNotice, UndoPlace, UNDO_MS};

// With large letters Undo goes below the words before it leaves them no room.
const BOX: &str = "min-h-[48px] px-[14px] border flex flex-wrap items-center gap-x-[8px] rounded-[12px]";
const WORDS: &str = "min-w-0 flex-[1_1_7em] py-[10px] break-words text-[14px] leading-[20px] font-medium";
// Its press area reaches the edge, its word keeps the margin of the box.
const UNDO: &str = "shrink-0 ml-auto -mr-[14px] min-h-[44px] flex items-center px-[14px] text-[14px] leading-[20px] font-semibold";

/// Shows the newest action that can be taken back, in front of the page and without moving it.
/// Of several places on screen only the innermost one shows it.
#[component]
pub fn UndoNotices(
    place: UndoPlace,
    /// Position and width. The layer itself lets clicks through.
    #[props(default)]
    class: String,
) -> Element {
    let host = use_undo();
    let mut here = use_hook(|| {
        host.enter(place);
        CopyValue::new(true)
    });
    use_drop(move || {
        if *here.peek() {
            host.exit(place);
        }
    });
    let in_front = host.place() == Some(place);
    let shown = in_front.then(|| host.latest()).flatten();
    let gone = in_front.then(|| host.gone()).flatten();

    rsx! {
        div {
            role: "status",
            aria_live: "polite",
            aria_atomic: "true",
            class: "pointer-events-none {class}",
            // A place inside something that is hidden has no width. Measured on an element without
            // children, because on desktop the last report of a removed element can reach a new one
            // and bubble up from there.
            div {
                aria_hidden: "true",
                onresize: move |e: Event<ResizeData>| {
                    let on_screen = e.get_border_box_size().is_ok_and(|size| size.width > 0.0);
                    if *here.peek() != on_screen {
                        here.set(on_screen);
                        if on_screen { host.enter(place) } else { host.exit(place) }
                    }
                },
            }
            div {
                class: "relative",
                onresize: move |e: Event<ResizeData>| {
                    host.measured(e.get_border_box_size().map_or(0.0, |size| size.height));
                },
                if let Some(gone) = gone {
                    div {
                        aria_hidden: "true",
                        "data-undo-rest": "true",
                        class: format!(
                            "pointer-events-auto opacity-0 z-10 border-transparent {BOX} {}",
                            if shown.is_some() { "absolute inset-0" } else { "" },
                        ),
                        span { class: WORDS, Message { notice: gone } }
                        UndoWord {}
                    }
                }
                // The rail is a CSS animation, so another action needs another element.
                for notice in shown {
                    UndoSnackbar {
                        key: "{notice.key}-{notice.deadline_ms}",
                        notice,
                        on_undo: move |key: String| {
                            host.undo(&key);
                        },
                    }
                }
            }
        }
    }
}

/// Two lines are enough where the message ends with the name. Words without a name behind them are
/// never cut and take the lines they need, and a name shares one with what comes before it.
#[component]
fn Message(notice: UndoNotice) -> Element {
    let Some(NamedMessage { before, open, name, close, after }) = notice.named() else {
        let class = if notice.name.is_empty() { "" } else { "line-clamp-2" };
        return rsx! {
            span { class, "{notice.message}" }
        };
    };
    rsx! {
        span { class: "inline-flex flex-wrap max-w-full align-bottom",
            if !before.is_empty() {
                span { class: "max-w-full whitespace-pre-wrap", "{before}" }
            }
            span { class: "flex-[1_1_8ch] max-w-max min-w-0 flex whitespace-pre",
                "{open}"
                span { class: "min-w-0 truncate", "{name}" }
                "{close}"
            }
        }
        "{after}"
    }
}

#[component]
fn UndoWord() -> Element {
    let t = use_i18n();
    rsx! {
        span { class: UNDO, "{t.modal_undo()}" }
    }
}

#[component]
fn UndoSnackbar(notice: UndoNotice, on_undo: EventHandler<String>) -> Element {
    let t = use_i18n();
    let elapsed = use_hook(|| notice.elapsed_ms(monotonic_ms()));

    rsx! {
        div { class: "beet-undo-in pointer-events-auto relative overflow-hidden {BOX} bg-beet-surface-high border-beet-border-default shadow-lg",
            p {
                class: "{WORDS} text-beet-text-primary",
                title: "{notice.message}",
                Message { notice: notice.clone() }
            }
            button {
                r#type: "button",
                "data-undo": "true",
                class: "{UNDO} self-stretch text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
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
    use crate::{listeners, resize, use_undo_host, UndoOffer};

    #[component]
    fn Shell(drawer: bool, #[props(default)] undone: bool) -> Element {
        let host = use_undo_host();
        use_hook(move || {
            host.offer(UndoOffer::new("a", "Removed Cold Frame"));
            if undone {
                host.undo("a");
            }
        });
        rsx! {
            UndoNotices { place: UndoPlace::Page, class: "page" }
            if drawer {
                UndoNotices { place: UndoPlace::Drawer, class: "drawer" }
            }
        }
    }

    fn html(drawer: bool) -> String {
        rendered(ShellProps { drawer, undone: false })
    }

    fn rendered(props: ShellProps) -> String {
        let mut dom = VirtualDom::new_with_props(Shell, props);
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn the_place_of_a_notice_rests_for_half_a_second_after_it_has_gone() {
        let shots = std::rc::Rc::new(std::cell::RefCell::new(Vec::<(u64, bool, bool)>::new()));
        let seen = shots.clone();
        crate::undo::tests::with_host(move |host, _, _| async move {
            let look = move |at: u64| {
                seen.borrow_mut().push((at, host.latest().is_some(), host.gone().is_some()));
            };
            host.offer(UndoOffer::new("a", "Removed Cold Frame"));
            host.offer(UndoOffer::new("b", "Removed Wisteria"));
            look(0);
            host.undo("b");
            look(1);
            crate::sleep_ms(499).await;
            look(2);
            crate::sleep_ms(2).await;
            look(3);
            // The timer ends the older one.
            crate::sleep_ms(4_600).await;
            look(4);
            crate::sleep_ms(500).await;
            look(5);
            host.offer(UndoOffer::new("c", "Removed Lantern").group("queue"));
            host.withdraw_group("queue");
            look(6);
        });
        assert_eq!(
            *shots.borrow(),
            [
                (0, true, false),
                (1, true, true),
                (2, true, true),
                (3, true, false),
                (4, false, true),
                (5, false, false),
                (6, false, true),
            ]
        );
    }

    #[tokio::test]
    async fn one_place_shows_the_notice_and_every_place_can_announce_it() {
        let page = html(false);
        assert_eq!(page.matches("Removed Cold Frame</span></p>").count(), 1);
        assert!(page.contains("--beet-countdown-duration:5000ms"));
        assert!(!page.contains("modal.dismiss"));

        let both = html(true);
        assert_eq!(both.matches("Removed Cold Frame</span></p>").count(), 1);
        assert_eq!(both.matches("aria-live=\"polite\"").count(), 2);
        let drawer = both.split("class=\"pointer-events-none drawer\"").nth(1).unwrap();
        assert!(drawer.contains("Removed Cold Frame"), "the drawer lies in front of the page");

        // Undone: the place catches presses, and there is nothing left to press.
        let resting = rendered(ShellProps { drawer: false, undone: true });
        assert_eq!(resting.matches("data-undo-rest").count(), 1, "{resting}");
        assert!(resting.contains("pointer-events-auto opacity-0"), "{resting}");
        assert!(!resting.contains("<button"), "{resting}");
    }

    /// What stands before Undo.
    fn words(message: &'static str, name: &'static str) -> String {
        #[component]
        fn Named(message: &'static str, name: &'static str) -> Element {
            let host = use_undo_host();
            use_hook(move || host.offer(UndoOffer::new("a", message).naming(name)));
            rsx! { UndoNotices { place: UndoPlace::Page } }
        }
        let mut dom = VirtualDom::new_with_props(Named, NamedProps { message, name });
        dom.rebuild_in_place();
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        dioxus_ssr::render(&dom).split("</p>").next().unwrap().to_string()
    }

    #[tokio::test]
    async fn only_the_name_gives_way() {
        let german = words("„Cold Frame“ wird gelöscht", "Cold Frame");
        assert!(german.contains("truncate\">Cold Frame</span>“</span></span> wird gelöscht"), "{german}");
        assert!(!german.contains("line-clamp"), "{german}");

        let last = words("Removed Cold Frame", "Cold Frame");
        assert!(last.contains("line-clamp-2\">Removed Cold Frame"), "{last}");
        let none = words("128 titres retirés de la suite", "");
        assert!(none.contains("128 titres") && !none.contains("line-clamp"), "{none}");
    }

    #[tokio::test]
    async fn a_place_counts_only_while_it_is_on_screen() {
        let mut dom = VirtualDom::new_with_props(Shell, ShellProps { drawer: true, undone: false });
        let places = listeners(&mut dom, "resize");
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        let in_drawer = |dom: &VirtualDom| {
            let html = dioxus_ssr::render(dom);
            assert_eq!(html.matches("Removed Cold Frame</span></p>").count(), 1, "{html}");
            html.find("drawer").unwrap() < html.find("Removed Cold Frame").unwrap()
        };
        assert!(in_drawer(&dom));
        // Every place has one that measures it and one that measures the notice.
        resize(&mut dom, places[2], 0.0);
        assert!(!in_drawer(&dom));
        resize(&mut dom, places[2], 288.0);
        assert!(in_drawer(&dom));
    }

    #[tokio::test]
    async fn the_last_report_of_a_removed_element_does_not_hide_the_notice() {
        let mut dom = VirtualDom::new_with_props(Shell, ShellProps { drawer: false, undone: false });
        let undo = listeners(&mut dom, "click")[0];
        resize(&mut dom, undo, 0.0);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Removed Cold Frame</span></p>"), "{html}");
    }
}
