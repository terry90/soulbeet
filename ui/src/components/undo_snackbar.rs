use std::rc::Rc;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::undo_warning::WarningSnackbar;
use crate::{monotonic_ms, use_undo, NamedMessage, UndoNotice, UndoPlace, UNDO_MS};

// With large letters Undo goes below the words before it leaves them no room.
const BOX: &str = "min-h-[48px] px-[14px] border flex flex-wrap items-center gap-x-[8px] rounded-[12px]";
const WORDS: &str = "min-w-0 flex-[1_1_7em] my-[10px] break-words text-[14px] leading-[20px] font-medium";
// Its press area reaches the edge, its word keeps the margin of the box.
const UNDO: &str = "shrink-0 ml-auto -mr-[14px] min-h-[44px] flex items-center px-[14px] text-[14px] leading-[20px] font-semibold";

// Over the cover of a phone on its side there is no room for the button beside the words.
const BOX_IN_PLAYER: &str = "landscape:flex-col landscape:flex-nowrap landscape:items-stretch";
const WORDS_IN_PLAYER: &str = "landscape:flex-none landscape:mb-[2px]";
const UNDO_IN_PLAYER: &str = "landscape:-ml-[14px] landscape:text-left";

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
    let in_player = place == UndoPlace::NowPlaying;
    use_drop(move || {
        if *here.peek() {
            host.exit(place);
        }
        host.set_stands(place, None);
    });
    let mut layer = use_hook(|| CopyValue::new(None::<Rc<MountedData>>));
    let mut marks = use_hook(|| CopyValue::new([None::<Rc<MountedData>>, None]));
    let mut high = use_signal(|| None::<UndoNotice>);
    let in_front = host.place() == Some(place);
    let shown = in_front.then(|| host.latest()).flatten();
    let gone = in_front.then(|| host.gone()).flatten();
    // Its place rests where it stood.
    let is_high = shown.as_ref().or(gone.as_ref()).is_some_and(|notice| high.read().as_ref() == Some(notice));
    let is_low = !is_high && (shown.is_some() || gone.is_some());
    let message = shown.as_ref().map(|notice| (notice.key.clone(), notice.deadline_ms));
    use_effect(use_reactive((&message,), move |(message,)| {
        let layer = layer.peek().clone().filter(|_| in_player);
        // On a page it is known once the notice has its place.
        if message.is_some() && layer.is_none() {
            return;
        }
        spawn(async move {
            let stands = match (message, layer) {
                (Some(_), Some(layer)) => layer.get_client_rect().await.ok(),
                _ => None,
            };
            host.set_stands(place, stands);
        });
    }));

    rsx! {
        div {
            role: "status",
            aria_live: "polite",
            aria_atomic: "true",
            class: "pointer-events-none {class}",
            onmounted: move |evt| layer.set(Some(evt.data())),
            // The two places of a page.
            if place == UndoPlace::Page {
                div { class: "beet-undo-high", onmounted: move |evt| marks.write()[0] = Some(evt.data()) }
                div { class: "absolute inset-x-0 bottom-0", onmounted: move |evt| marks.write()[1] = Some(evt.data()) }
            }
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
                "data-high": is_high.then_some("true"),
                "data-low": is_low.then_some("true"),
                onresize: move |e: Event<ResizeData>| {
                    host.measured(e.get_border_box_size().map_or(0.0, |size| size.height));
                },
                if let Some(gone) = gone {
                    div {
                        aria_hidden: "true",
                        "data-undo-rest": "true",
                        class: format!(
                            "pointer-events-auto opacity-0 z-10 border-transparent {BOX} {} {}",
                            if shown.is_some() { "absolute inset-0" } else { "" },
                            if in_player { BOX_IN_PLAYER } else { "" },
                        ),
                        span {
                            class: "{WORDS}",
                            class: if in_player { "{WORDS_IN_PLAYER}" },
                            Message { notice: gone, in_player }
                        }
                        UndoWord { in_player }
                    }
                }
                // The rail is a CSS animation, so another action needs another element.
                for notice in shown {
                    UndoSnackbar {
                        key: "{notice.key}-{notice.deadline_ms}",
                        notice: notice.clone(),
                        in_player,
                        on_place: move |evt: MountedEvent| {
                            let notice = notice.clone();
                            if let [Some(top), Some(low)] = marks.peek().clone() {
                                spawn(async move {
                                    let stands = host.stands_high(evt.data(), [top, low]).await;
                                    // It may have been taken back meanwhile.
                                    let stays = host.peek(&notice.key).is_some();
                                    host.set_stands(place, stands.filter(|_| stays));
                                    if stands.is_some() {
                                        high.set(Some(notice));
                                    }
                                });
                            }
                        },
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
fn Message(notice: UndoNotice, in_player: bool) -> Element {
    let Some(NamedMessage { before, open, name, close, after }) = notice.named() else {
        let class = match (notice.name.is_empty(), in_player) {
            (true, _) => "",
            (_, true) => "line-clamp-2 landscape:line-clamp-3",
            (_, false) => "line-clamp-2",
        };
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
fn UndoWord(in_player: bool) -> Element {
    let t = use_i18n();
    rsx! {
        span { class: "{UNDO}", class: if in_player { "{UNDO_IN_PLAYER}" }, "{t.modal_undo()}" }
    }
}

#[component]
fn UndoSnackbar(
    notice: UndoNotice,
    in_player: bool,
    on_place: EventHandler<MountedEvent>,
    on_undo: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let elapsed = use_hook(|| notice.elapsed_ms(monotonic_ms()));
    let host = use_undo();
    if let Some(warning) = use_hook(|| host.warning(&notice.key)) {
        return rsx! { WarningSnackbar { notice, warning, elapsed, on_place, on_undo } };
    }

    rsx! {
        div {
            onmounted: move |evt| on_place.call(evt),
            class: "beet-undo-in pointer-events-auto relative overflow-hidden {BOX} bg-beet-surface-high border-beet-border-default shadow-lg",
            class: if in_player { "{BOX_IN_PLAYER}" },
            p {
                class: "{WORDS} text-beet-text-primary",
                class: if in_player { "{WORDS_IN_PLAYER}" },
                title: "{notice.message}",
                Message { notice: notice.clone(), in_player }
            }
            button {
                r#type: "button",
                "data-undo": "true",
                class: "{UNDO} self-stretch text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
                class: if in_player { "{UNDO_IN_PLAYER}" },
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
