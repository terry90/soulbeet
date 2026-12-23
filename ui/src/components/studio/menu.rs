//! Accessible WAI-ARIA overflow menu popover with roving keyboard navigation
//! (`ArrowDown`, `ArrowUp`, `Home`, `End`) and `Escape` focus return to the trigger button.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;

static NEXT_MENU_ID: AtomicUsize = AtomicUsize::new(0);

/// Pointer-comparable wrapper around `Rc<MountedData>` so Dioxus components can
/// pass a menu trigger reference as a `PartialEq + Clone` prop.
#[derive(Clone)]
pub struct MenuTriggerRef(pub Rc<MountedData>);

impl PartialEq for MenuTriggerRef {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Moves focus to a visible, enabled entry inside `menu_id`.
/// `action` is one of `"first"`, `"last"`, `"next"`, or `"prev"`.
pub fn focus_studio_menu_item(menu_id: &str, action: &str) {
    let script = format!(
        r#"(() => {{
            const root = document.getElementById("{menu_id}");
            if (!root) return;
            const items = Array.from(
                root.querySelectorAll('[role^="menuitem"]:not([disabled]):not([aria-disabled="true"])')
            ).filter((el) => el.offsetParent !== null);
            if (!items.length) return;
            const idx = items.indexOf(document.activeElement);
            let next = 0;
            const act = "{action}";
            if (act === "first") next = 0;
            else if (act === "last") next = items.length - 1;
            else if (act === "next") next = idx >= 0 ? (idx + 1) % items.length : 0;
            else if (act === "prev") next = idx >= 0 ? (idx - 1 + items.length) % items.length : items.length - 1;
            items[next]?.focus({{ preventScroll: true }});
        }})()"#
    );
    document::eval(&script);
}

/// Opens the menu upwards when its end would be cut off or covered and there is room above, and
/// otherwise scrolls it into view.
fn menu_placement_script(menu_id: &str) -> String {
    format!(
        r#"(() => {{
            const box = document.getElementById("{menu_id}")?.closest("[data-menu-surface]");
            if (!box) return;
            const shows = (edge) => {{
                const {{ left, width, top, bottom }} = box.getBoundingClientRect();
                const y = edge === "top" ? top + 2 : bottom - 2;
                return box.contains(document.elementFromPoint(left + width / 2, y));
            }};
            if (shows("bottom")) return;
            const {{ top, bottom, marginTop, marginBottom }} = box.style;
            Object.assign(box.style, {{ top: "auto", bottom: "100%", marginTop: "0", marginBottom: "0.25rem" }});
            if (shows("top")) return;
            Object.assign(box.style, {{ top, bottom, marginTop, marginBottom }});
            box.scrollIntoView({{ block: "nearest" }});
        }})()"#
    )
}

fn open_studio_menu(menu_id: &str) {
    document::eval(&menu_placement_script(menu_id));
    focus_studio_menu_item(menu_id, "first");
}

/// Restores keyboard focus to a previously mounted menu trigger element.
pub fn restore_focus_to_trigger(trigger_el: Option<MenuTriggerRef>) {
    if let Some(MenuTriggerRef(el)) = trigger_el {
        // The menu that asks is gone before the focus moves.
        spawn_forever(async move {
            let _ = el.set_focus(true).await;
        });
    }
}

/// Reusable overflow menu popover backing all Midnight Studio `...` menus.
///
/// Supports `ArrowDown` / `ArrowUp` / `Home` / `End` roving focus across enabled
/// `menuitem` and `menuitemradio` descendants and closes on `Escape` while returning focus to
/// `trigger_el`. When `header` is provided (for example, `TrackRow`'s rating
/// `StarStrip`), it renders as a sibling above `role="menu"` inside the visual
/// popover container so interactive widgets like `role="radiogroup"` are never
/// nested inside `role="menu"`.
#[component]
pub fn StudioMenu(
    aria_label: String,
    #[props(default = "absolute right-0 top-full mt-1 z-50 min-w-52 max-w-[min(18rem,90vw)]".to_string())]
    popover_class: String,
    #[props(default)] header: Option<Element>,
    #[props(default)] trigger_el: Option<MenuTriggerRef>,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    let menu_id = use_hook(|| format!("studio-menu-{}", NEXT_MENU_ID.fetch_add(1, Ordering::Relaxed)));
    let menu_id_mount = menu_id.clone();
    let menu_id_key = menu_id.clone();
    let trigger_for_menu = trigger_el.clone();
    let trigger_for_outer = trigger_el.clone();

    let handle_menu_keydown = move |evt: KeyboardEvent| {
        match evt.key() {
            Key::ArrowDown => {
                evt.prevent_default();
                evt.stop_propagation();
                focus_studio_menu_item(&menu_id_key, "next");
            }
            Key::ArrowUp => {
                evt.prevent_default();
                evt.stop_propagation();
                focus_studio_menu_item(&menu_id_key, "prev");
            }
            Key::Home => {
                evt.prevent_default();
                evt.stop_propagation();
                focus_studio_menu_item(&menu_id_key, "first");
            }
            Key::End => {
                evt.prevent_default();
                evt.stop_propagation();
                focus_studio_menu_item(&menu_id_key, "last");
            }
            Key::Escape => {
                evt.prevent_default();
                evt.stop_propagation();
                on_close.call(());
                restore_focus_to_trigger(trigger_for_menu.clone());
            }
            Key::Enter => {
                evt.stop_propagation();
            }
            Key::Character(ref s) if s == " " => {
                evt.stop_propagation();
            }
            _ => {}
        }
    };

    let surface_class = format!(
        "{popover_class} pointer-events-auto rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-1.5"
    );

    rsx! {
        div {
            // The menu stays in front where what it belongs to takes no press.
            class: "fixed inset-0 z-40 pointer-events-auto",
            aria_hidden: "true",
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();
                on_close.call(());
            },
        }
        if let Some(header_el) = header {
            div {
                class: "{surface_class}",
                "data-menu-surface": "",
                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::Escape {
                        evt.prevent_default();
                        evt.stop_propagation();
                        on_close.call(());
                        restore_focus_to_trigger(trigger_for_outer.clone());
                    }
                },
                {header_el}
                div {
                    id: "{menu_id}",
                    role: "menu",
                    aria_label: "{aria_label}",
                    class: "space-y-0.5",
                    onmounted: move |_| open_studio_menu(&menu_id_mount),
                    onkeydown: handle_menu_keydown,
                    {children}
                }
            }
        } else {
            div {
                id: "{menu_id}",
                role: "menu",
                aria_label: "{aria_label}",
                class: "{surface_class} space-y-0.5",
                "data-menu-surface": "",
                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                onmounted: move |_| open_studio_menu(&menu_id_mount),
                onkeydown: handle_menu_keydown,
                {children}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{listeners, press_escape};
    use std::cell::Cell;

    /// A trigger that is focused once the page answers, as the desktop webview does.
    struct Trigger(Rc<Cell<bool>>);

    impl dioxus::html::RenderedElementBacking for Trigger {
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }

        fn set_focus(
            &self,
            focus: bool,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = dioxus::html::MountedResult<()>>>>
        {
            let focused = self.0.clone();
            Box::pin(async move {
                let mut asked = false;
                std::future::poll_fn(|cx| {
                    if std::mem::replace(&mut asked, true) {
                        return std::task::Poll::Ready(());
                    }
                    cx.waker().wake_by_ref();
                    std::task::Poll::Pending
                })
                .await;
                focused.set(focus);
                Ok(())
            })
        }
    }

    #[test]
    fn escape_closes_the_menu_and_gives_focus_back_to_its_trigger() {
        #[component]
        fn Menu(trigger: MenuTriggerRef) -> Element {
            let mut open = use_signal(|| true);
            rsx! {
                if open() {
                    StudioMenu {
                        aria_label: "Track actions",
                        trigger_el: trigger,
                        on_close: move |_| open.set(false),
                        button { role: "menuitem", "Play Next" }
                    }
                }
            }
        }

        let focused = Rc::new(Cell::new(false));
        let trigger = MenuTriggerRef(Rc::new(MountedData::new(Trigger(focused.clone()))));
        let mut dom = VirtualDom::new_with_props(Menu, MenuProps { trigger });
        let menu = listeners(&mut dom, "keydown")[0];
        press_escape(&mut dom, menu);
        assert!(!dioxus_ssr::render(&dom).contains("Play Next"));
        assert!(focused.get());
    }

    #[test]
    fn a_menu_without_room_below_is_placed_by_its_whole_surface() {
        let html = |header: Option<Element>| {
            let mut dom = VirtualDom::new_with_props(
                |header: Option<Element>| {
                    rsx! {
                        StudioMenu { aria_label: "Actions", header, on_close: |_| {},
                            button { role: "menuitem", "Play Next" }
                        }
                    }
                },
                header,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        for html in [html(None), html(Some(rsx! { p { "Rating" } }))] {
            let surface = crate::opening_tag(&html, "data-menu-surface");
            assert!(surface.contains("absolute right-0 top-full"), "{surface}");
        }
        let script = menu_placement_script("studio-menu-7");
        let flips = script.find(r#"bottom: "100%""#).unwrap();
        assert!(
            script.find(r#"shows("bottom")"#).unwrap() < flips,
            "{script}"
        );
        assert!(flips < script.find("scrollIntoView").unwrap(), "{script}");
    }

    #[test]
    fn studio_menu_renders_header_as_sibling_outside_role_menu() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioMenu {
                    aria_label: "Track actions".to_string(),
                    header: Some(rsx! {
                        div {
                            role: "group",
                            aria_label: "Rate track",
                            div { role: "radiogroup", "stars" }
                        }
                    }),
                    on_close: |_| {},
                    button { r#type: "button", role: "menuitem", "Play Next" }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let group_idx = html.find("role=\"group\"").expect("group header present");
        let rg_idx = html.find("role=\"radiogroup\"").expect("radiogroup present");
        let menu_idx = html.find("role=\"menu\"").expect("role=menu present");
        let item_idx = html.find("role=\"menuitem\"").expect("menuitem present");
        assert!(group_idx < rg_idx && rg_idx < menu_idx && menu_idx < item_idx, "{html}");
    }
}
