//! The buttons under the title of an album, a playlist or a mix.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use super::StudioMenuButton;
use crate::components::album_row::use_row_presses;
use crate::{IconPlay, IconShuffle, RowPresses};

const PILL: &str = "shrink-0 inline-flex items-center justify-center gap-[8px] h-[44px] md:h-[40px] rounded-full border text-[14px] leading-[20px] whitespace-nowrap transition-[color,background-color,border-color,filter]";
const PLAY: &str = "px-[15px] font-semibold border-transparent bg-beet-leaf-solid text-beet-leaf-ink";
/// The look of every button after Play.
const QUIET: &str = "border-beet-border-default bg-beet-surface-high hover:bg-beet-surface-highest hover:border-beet-border-strong";
const CIRCLE: &str = "w-[44px] h-[44px] md:w-[40px] md:h-[40px]";

/// For a button that stands between Shuffle and the dots: whether a press on it counts.
pub fn use_collection_presses() -> Option<RowPresses> {
    use_hook(try_consume_context)
}

/// A round button of the row. Its size never changes with what it shows.
#[component]
pub fn CollectionCircle(
    label: String,
    class: &'static str,
    #[props(default)] disabled: bool,
    on_click: EventHandler<()>,
    children: Element,
) -> Element {
    let presses = use_collection_presses();
    rsx! {
        button {
            r#type: "button",
            title: "{label}",
            aria_label: "{label}",
            disabled,
            class: "{CIRCLE} shrink-0 inline-flex items-center justify-center rounded-full border {QUIET} {class} transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
            onclick: move |_| {
                if presses.is_none_or(RowPresses::count) {
                    on_click.call(());
                }
            },
            {children}
        }
    }
}

/// Play, Shuffle, `extra` and the dots with the entries in `children`, always on one line: Shuffle
/// becomes a circle where the words have no room.
#[component]
pub fn CollectionActions(
    /// Nothing can be played yet, or nothing is there to play.
    disabled: bool,
    on_play: EventHandler<()>,
    on_shuffle: EventHandler<()>,
    #[props(default)] extra: Option<Element>,
    /// Where `extra` is shown.
    #[props(default = "flex")]
    extra_class: &'static str,
    menu_label: String,
    /// The page is not there yet, so nothing in the menu can act.
    #[props(default)]
    menu_disabled: bool,
    /// Something chosen in the menu is under way.
    #[props(default)]
    busy: bool,
    #[props(default)] title: Option<String>,
    #[props(default)] subtitle: Option<String>,
    children: Element,
) -> Element {
    let t = use_i18n();
    let presses = use_row_presses();
    use_context_provider(|| presses);
    let mut room = use_signal(|| f64::INFINITY);
    let mut words = use_signal(|| 0.0);
    let mut extra_width = use_signal(|| 0.0);
    // The desktop app would hand the size on to the elements around it.
    let width = |e: &Event<ResizeData>| {
        e.stop_propagation();
        e.get_border_box_size().map(|size| size.width)
    };
    // Sizes are rounded to fractions of a pixel.
    let fits = use_memo(move || words() + extra_width() <= room() + 0.5);
    let button = "cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

    rsx! {
        div {
            class: "relative w-full min-w-0",
            onpointerdown: move |_| presses.began(true),
            onkeydown: move |_| presses.began(false),
            onresize: move |e: Event<ResizeData>| {
                if let Ok(width) = width(&e) {
                    room.set(width);
                }
            },
            // What the row takes with every word, measured and never shown.
            div { class: "absolute inset-x-0 h-0 overflow-hidden invisible", aria_hidden: "true",
                div {
                    class: "w-max flex gap-[8px]",
                    onresize: move |e: Event<ResizeData>| {
                        if let Ok(width) = width(&e) {
                            words.set(width);
                        }
                    },
                    span { class: "{PILL} {PLAY}",
                        IconPlay { size: 16, filled: true }
                        "{t.vibe_studio_play()}"
                    }
                    span { class: "{PILL} px-[15px] font-medium",
                        IconShuffle { size: 16 }
                        "{t.player_shuffle()}"
                    }
                    span { class: "{CIRCLE} shrink-0" }
                }
            }
            div { class: "flex items-center gap-[8px]",
                button {
                    r#type: "button",
                    disabled,
                    class: "{PILL} {PLAY} {button} hover:brightness-105",
                    onclick: move |_| {
                        if presses.count() {
                            on_play.call(());
                        }
                    },
                    IconPlay { size: 16, filled: true }
                    "{t.vibe_studio_play()}"
                }
                button {
                    r#type: "button",
                    disabled,
                    title: (!fits()).then(|| t.player_shuffle()),
                    class: "{PILL} {QUIET} {button} font-medium text-beet-text-primary",
                    class: if fits() { "px-[15px]" } else { "{CIRCLE}" },
                    onclick: move |_| {
                        if presses.count() {
                            on_shuffle.call(());
                        }
                    },
                    IconShuffle { size: 16 }
                    span { class: if !fits() { "sr-only" }, "{t.player_shuffle()}" }
                }
                if let Some(extra) = extra {
                    div {
                        class: "shrink-0 {extra_class}",
                        onresize: move |e: Event<ResizeData>| {
                            if let Ok(width) = width(&e) {
                                extra_width.set(if width > 0.0 { width + 8.0 } else { 0.0 });
                            }
                        },
                        {extra}
                    }
                }
                StudioMenuButton {
                    label: menu_label,
                    circle: true,
                    class: "{CIRCLE} rounded-full border {QUIET} text-beet-text-secondary hover:text-beet-text-primary",
                    disabled: menu_disabled,
                    busy,
                    title,
                    subtitle,
                    presses,
                    {children}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::testing::{finger_down, key_down};
    use crate::components::simple::{click, listeners, resize};
    use crate::{use_decisions_provider, Decisions, SongDecision};
    use dioxus::html::Code;
    use std::cell::RefCell;

    fn row() -> Element {
        rsx! {
            CollectionActions {
                disabled: false,
                on_play: |()| {},
                on_shuffle: |()| {},
                extra: rsx! { button { "Editions" } },
                menu_label: "Album actions",
                p { "Add to Queue" }
            }
        }
    }

    #[test]
    fn after_a_decision_the_buttons_take_no_pointer_for_a_moment_and_keys_at_once() {
        thread_local! {
            static DONE: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) };
        }
        fn card() -> Element {
            use_decisions_provider();
            let does = |what: &'static str| move |()| DONE.with_borrow_mut(|all| all.push(what));
            rsx! {
                CollectionActions {
                    disabled: false,
                    on_play: does("play"),
                    on_shuffle: does("shuffle"),
                    extra: rsx! {
                        CollectionCircle { label: "Keep offline", class: "", on_click: does("offline") }
                    },
                    menu_label: "Album actions",
                    p { "Add to Queue" }
                }
            }
        }
        for by_pointer in [true, false] {
            let mut dom = VirtualDom::new(card);
            let buttons = listeners(&mut dom, "click");
            assert_eq!(buttons.len(), 4);
            let decisions = dom.in_scope(ScopeId::APP, consume_context::<Decisions>);
            let song = ["a".to_string()];
            assert!(dom.in_scope(ScopeId::APP, || decisions.begin(&song, SongDecision::Drop)));
            for button in buttons {
                if by_pointer {
                    finger_down(&mut dom, button);
                } else {
                    key_down(&mut dom, button, Key::Enter, Code::Enter, false);
                }
                click(&mut dom, button);
            }
            let done = DONE.take();
            let has_menu = dioxus_ssr::render(&dom).contains("Add to Queue");
            if by_pointer {
                assert_eq!((done, has_menu), (vec![], false));
            } else {
                assert_eq!((done, has_menu), (vec!["play", "shuffle", "offline"], true));
            }
        }
    }

    /// From the last button before `name` to that name. The copy that is only measured has no buttons.
    fn button<'a>(html: &'a str, name: &str) -> &'a str {
        let end = html.rfind(name).unwrap();
        &html[html[..end].rfind("<button").unwrap()..end]
    }

    #[test]
    fn shuffle_becomes_a_circle_where_the_words_have_no_room_and_play_keeps_its_word() {
        let mut dom = VirtualDom::new(row);
        let sizes = listeners(&mut dom, "resize");
        let [room, words, extra] = sizes[..] else {
            panic!("the row, its copy and what stands between")
        };
        resize(&mut dom, words, 252.0);
        resize(&mut dom, extra, 100.0);
        for (width, fits) in [(360.0, true), (359.0, false), (400.0, true)] {
            resize(&mut dom, room, width);
            let html = dioxus_ssr::render(&dom);
            let shuffle = button(&html, "Shuffle</span>");
            assert_eq!(!shuffle.contains("sr-only"), fits, "{width}: {shuffle}");
            assert_eq!(shuffle.contains(r#"title="Shuffle""#), !fits, "{width}: {shuffle}");
            assert!(!button(&html, "Play").contains("sr-only"), "{html}");
        }
    }

    /// The desktop app hands every event on to the elements around it.
    #[test]
    fn the_room_of_the_row_is_not_mistaken_for_the_size_of_what_is_in_it() {
        let mut dom = VirtualDom::new(row);
        let sizes = listeners(&mut dom, "resize");
        for (target, width) in [(0, 600.0), (1, 252.0), (2, 100.0)] {
            resize(&mut dom, sizes[target], width);
        }
        assert!(!button(&dioxus_ssr::render(&dom), "Shuffle</span>").contains("sr-only"));
    }

    #[test]
    fn what_is_hidden_between_shuffle_and_the_dots_takes_no_room() {
        let mut dom = VirtualDom::new(row);
        let sizes = listeners(&mut dom, "resize");
        resize(&mut dom, sizes[1], 252.0);
        resize(&mut dom, sizes[2], 0.0);
        resize(&mut dom, sizes[0], 252.0);
        assert!(!button(&dioxus_ssr::render(&dom), "Shuffle</span>").contains("sr-only"));
    }
}
