use std::rc::Rc;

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
    use_drop(move || {
        host.exit(place);
        if place == UndoPlace::NowPlaying {
            host.set_ends(None);
        }
    });
    let mut layer = use_hook(|| CopyValue::new(None::<Rc<MountedData>>));
    let mut marks = use_hook(|| CopyValue::new([None::<Rc<MountedData>>, None]));
    let shown = (host.place() == Some(place))
        .then(|| host.latest())
        .flatten();
    let in_player = place == UndoPlace::NowPlaying;
    let message = shown.as_ref().map(|notice| (notice.key.clone(), notice.deadline_ms));
    use_effect(use_reactive((&message,), move |(message,)| {
        let Some(layer) = layer.peek().clone().filter(|_| in_player) else {
            return;
        };
        spawn(async move {
            let ends = match message {
                Some(_) => layer.get_client_rect().await.ok().map(|rect| rect.max_y()),
                None => None,
            };
            host.set_ends(ends);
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
                div { onmounted: move |evt| marks.write()[1] = Some(evt.data()) }
            }
            // The rail is a CSS animation, so another action needs another element.
            for notice in shown {
                UndoSnackbar {
                    key: "{notice.key}-{notice.deadline_ms}",
                    notice,
                    marks,
                    in_player,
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
fn UndoSnackbar(
    notice: UndoNotice,
    marks: CopyValue<[Option<Rc<MountedData>>; 2]>,
    in_player: bool,
    on_undo: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let host = use_undo();
    let elapsed = use_hook(|| notice.elapsed_ms(monotonic_ms()));
    let mut stands_high = use_signal(|| false);

    rsx! {
        div {
            "data-high": stands_high().then_some("true"),
            onmounted: move |evt| {
                if let [Some(high), Some(low)] = marks.peek().clone() {
                    spawn(async move {
                        if host.stands_high(evt.data(), [high, low]).await {
                            stands_high.set(true);
                        }
                    });
                }
            },
            class: "beet-undo-in pointer-events-auto relative overflow-hidden flex items-center gap-[8px] min-h-[48px] pl-[14px] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-lg",
            // Over the cover of a phone on its side there is no room for the button beside the words.
            class: if in_player { "landscape:flex-col landscape:items-stretch landscape:gap-0 landscape:pr-[14px]" },
            div {
                class: "min-w-0 flex-1 py-[10px]",
                class: if in_player { "landscape:pb-[2px]" },
                p {
                    class: "line-clamp-2 break-words text-[14px] leading-[20px] font-medium text-beet-text-primary",
                    class: if in_player { "landscape:line-clamp-3" },
                    title: "{notice.message}",
                    "{notice.message}"
                }
            }
            button {
                r#type: "button",
                "data-undo": "true",
                class: "shrink-0 self-stretch min-h-[44px] px-[14px] text-[14px] leading-[20px] font-semibold text-beet-leaf-text hover:bg-beet-leaf-surface transition-colors duration-150 cursor-pointer",
                class: if in_player { "landscape:-mx-[14px] landscape:text-left" },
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
