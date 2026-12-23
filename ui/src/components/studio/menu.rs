//! Overflow menus: the dots, the menu they open and its entries. `menu.js` places the open menu and
//! moves its focus.

use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconLoader, IconMoreHorizontal, IconX, RowPresses};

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

fn open_menu_script(menu_id: &str) -> String {
    format!("const id = \"{menu_id}\";\n{}", include_str!("menu.js"))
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

#[derive(Clone, Copy)]
struct OpenMenu {
    close: Callback<()>,
}

/// Closes the menu the calling component is in.
pub fn use_close_menu() -> Callback<()> {
    use_context::<OpenMenu>().close
}

/// The open menu of a button with `aria-haspopup="menu"`, which has to be next to it or around it.
///
/// It hangs 4 px under the button, or above it, ends where the dots do, and becomes a sheet where it
/// has no room. It lies over the whole page, so nothing cuts it off and only one is open. `header`
/// stays outside `role="menu"`, for controls such as the rating.
#[component]
pub fn StudioMenu(
    aria_label: String,
    /// Names what the entries act on, in the sheet.
    #[props(default)]
    title: Option<String>,
    #[props(default)] subtitle: Option<String>,
    #[props(default = "w-max".to_string())] popover_class: String,
    #[props(default)] header: Option<Element>,
    #[props(default)] trigger_el: Option<MenuTriggerRef>,
    on_close: EventHandler<()>,
    children: Element,
) -> Element {
    let id = use_hook(|| format!("studio-menu-{}", NEXT_MENU_ID.fetch_add(1, Ordering::Relaxed)));
    let close = use_callback(move |()| on_close.call(()));
    use_context_provider(|| OpenMenu { close });
    let dismiss = use_callback(move |()| {
        close.call(());
        restore_focus_to_trigger(trigger_el.clone());
    });
    let id_mount = id.clone();
    let title = title.unwrap_or_else(|| aria_label.clone());

    rsx! {
        div {
            id: "{id}",
            popover: "manual",
            // It stays in front where the row of its button takes no press.
            class: "group/menu fixed inset-0 z-50 pointer-events-auto w-full h-full max-w-none max-h-none m-0 border-0 overflow-hidden bg-transparent text-inherit text-left data-[form=sheet]:bg-beet-sunken/75 pt-[calc(var(--beet-window-top,0px)+env(safe-area-inset-top,0px))] pb-[calc(var(--beet-window-edge,0px)+env(safe-area-inset-bottom,0px))] pl-[calc(var(--beet-window-edge,0px)+env(safe-area-inset-left,0px))] pr-[calc(var(--beet-window-edge,0px)+env(safe-area-inset-right,0px))]",
            onmounted: move |_| {
                document::eval(&open_menu_script(&id_mount));
            },
            onclick: move |evt: MouseEvent| {
                evt.stop_propagation();
                dismiss.call(());
            },
            onkeydown: move |evt: KeyboardEvent| {
                if evt.key() == Key::Escape {
                    evt.prevent_default();
                    evt.stop_propagation();
                    dismiss.call(());
                }
            },
            div {
                "data-menu-surface": "",
                // A press beside the entries keeps the focus in the menu.
                tabindex: "-1",
                class: "absolute {popover_class} outline-none flex flex-col p-[6px] rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl group-data-[form=sheet]/menu:rounded-t-[16px] group-data-[form=sheet]/menu:rounded-b-none group-data-[form=sheet]/menu:border-x-0 group-data-[form=sheet]/menu:border-b-0 md:group-data-[form=sheet]/menu:border group-data-[form=sheet]/menu:pb-0 md:group-data-[form=sheet]/menu:rounded-b-[16px]",
                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                div { id: "{id}-title", class: "hidden group-data-[form=sheet]/menu:block shrink-0 mx-[10px] mb-[6px] pr-[40px] pt-[10px] pb-[12px] border-b border-beet-border-default",
                    if let Some(subtitle) = subtitle.filter(|s| !s.is_empty()) {
                        p { class: "text-[13px] leading-[18px] text-beet-text-secondary truncate", "{subtitle}" }
                    }
                    p { class: "text-[17px] leading-[24px] font-semibold text-beet-text-primary line-clamp-2 [overflow-wrap:anywhere]", "{title}" }
                }
                SheetClose {}
                {header}
                div {
                    role: "menu",
                    aria_label: "{aria_label}",
                    tabindex: "-1",
                    // The room under the last entry is as high as the fade that says there is more.
                    class: "min-h-0 outline-none [--menu-end:calc(16px+env(safe-area-inset-bottom,0px))] md:[--menu-end:16px] group-data-[form=sheet]/menu:pb-[var(--menu-end)] group-data-[form=sheet]/menu:scroll-pb-[var(--menu-end)] group-data-[form=sheet]/menu:[mask-image:linear-gradient(to_bottom,black_calc(100%-var(--menu-end)),transparent)] group-data-[form=sheet]/menu:overflow-y-auto studio-scrollbar",
                    {children}
                }
            }
        }
    }
}

#[component]
fn SheetClose() -> Element {
    let t = use_i18n();
    rsx! {
        // Its cross, not its target, ends on the margin.
        button {
            r#type: "button",
            aria_label: t.modal_close(),
            class: "hidden group-data-[form=sheet]/menu:inline-flex group/close absolute top-[10px] right-[-1px] w-[44px] h-[44px] items-center justify-center text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
            // The script that makes the sheet closes it.
            "data-menu-close": "",
            span { class: "w-[32px] h-[32px] rounded-full inline-flex items-center justify-center group-hover/close:bg-beet-surface-highest transition-colors",
                IconX { size: 18 }
            }
        }
    }
}

/// The dots that open a menu. Whoever has to know whether it is open passes `open`.
#[component]
pub fn StudioMenuButton(
    /// For whoever gives the focus back to the dots.
    #[props(default)]
    id: Option<&'static str>,
    label: String,
    class: String,
    #[props(default = 18)] size: u32,
    /// The dots sit in a circle, and the menu ends with it. Without one it ends where the dots do.
    #[props(default)]
    circle: bool,
    #[props(default)] disabled: bool,
    /// Something chosen in the menu is under way.
    #[props(default)]
    busy: bool,
    #[props(default)] title: Option<String>,
    #[props(default)] subtitle: Option<String>,
    #[props(default)] header: Option<Element>,
    #[props(default)] open: Option<Signal<bool>>,
    /// The row it stands in, when that may ignore a press.
    #[props(default)]
    presses: Option<RowPresses>,
    /// Gets the dots, for a drawer that gives the focus back to them.
    #[props(default)]
    on_mounted: Option<EventHandler<Rc<MountedData>>>,
    children: Element,
) -> Element {
    let own = use_signal(|| false);
    let mut open = open.unwrap_or(own);
    let mut trigger = use_signal(|| None::<MenuTriggerRef>);

    rsx! {
        div { class: "shrink-0 inline-flex",
            button {
                id,
                r#type: "button",
                disabled,
                aria_haspopup: "menu",
                aria_expanded: open(),
                aria_label: "{label}",
                aria_busy: busy,
                aria_disabled: busy,
                title: "{label}",
                "data-menu-circle": if circle { "" },
                class: "inline-flex items-center justify-center cursor-pointer aria-disabled:cursor-wait disabled:opacity-50 disabled:cursor-not-allowed transition-colors {class}",
                onmounted: move |evt| {
                    trigger.set(Some(MenuTriggerRef(evt.data())));
                    if let Some(mounted) = on_mounted {
                        mounted.call(evt.data());
                    }
                },
                onkeydown: move |evt: KeyboardEvent| {
                    if evt.key() == Key::ArrowDown && !busy {
                        evt.prevent_default();
                        evt.stop_propagation();
                        open.set(true);
                    }
                },
                onclick: move |evt: MouseEvent| {
                    evt.stop_propagation();
                    if !busy && presses.is_none_or(RowPresses::count) {
                        open.toggle();
                    }
                },
                if busy {
                    IconLoader { size }
                } else {
                    IconMoreHorizontal { size }
                }
            }
            if open() {
                StudioMenu {
                    aria_label: label.clone(),
                    title,
                    subtitle,
                    header,
                    trigger_el: trigger(),
                    on_close: move |_| open.set(false),
                    {children}
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuTone {
    #[default]
    Plain,
    Accent,
    /// Takes something away. Last in its menu, behind a [`StudioMenuDivider`].
    Danger,
}

#[component]
pub fn StudioMenuItem(
    icon: Element,
    #[props(into)] label: String,
    /// Under the label. Of an entry that is off it says why.
    #[props(default)]
    hint: Option<String>,
    /// Stands at the right end, where its place is kept while it is empty.
    #[props(default)]
    count: Option<String>,
    #[props(default)] tone: MenuTone,
    #[props(default)] disabled: bool,
    /// It is not offered any more. It does nothing, and keeps its place and the keyboard focus.
    #[props(default)]
    off: bool,
    /// Looks the same, but a press is handed on: the answer says why nothing happens.
    #[props(default)]
    says_why: bool,
    /// Why it is off, where that says nothing under the label.
    title: Option<&'static str>,
    /// Pointer and finger pass over it for now.
    #[props(default)]
    is_held: bool,
    on_pick: EventHandler<()>,
) -> Element {
    let close = use_close_menu();
    // An open menu keeps its size: the room of a hint that goes stays until the menu closes.
    let mut last_hint = use_hook(|| CopyValue::new(None::<String>));
    if hint.is_some() {
        last_hint.set(hint.clone());
    }
    let room = last_hint.read().clone();
    let (icon_tone, text_tone) = match tone {
        MenuTone::Plain => ("text-beet-text-secondary", "text-beet-text-primary"),
        MenuTone::Accent => ("text-beet-accent-text", "text-beet-accent-text"),
        MenuTone::Danger => ("text-beet-crimson-text", "text-beet-crimson-text"),
    };
    rsx! {
        button {
            r#type: "button",
            role: "menuitem",
            disabled,
            aria_disabled: (off || says_why).then_some(true),
            title,
            class: if is_held { "pointer-events-none" },
            class: "group/item w-full flex items-start gap-[12px] px-[10px] py-[12px] group-data-[form=sheet]/menu:py-[14px] rounded-[8px] text-left text-[14px] leading-[20px] font-medium {text_tone} hover:bg-beet-surface-highest focus-visible:bg-beet-surface-highest focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-beet-leaf-solid focus-visible:-outline-offset-2 transition-colors cursor-pointer disabled:cursor-not-allowed disabled:hover:bg-transparent aria-disabled:cursor-default",
            onclick: move |_| {
                if !off {
                    close.call(());
                    on_pick.call(());
                }
            },
            span { class: "h-[20px] inline-flex items-center shrink-0 group-disabled/item:opacity-50 group-aria-disabled/item:opacity-50 {icon_tone}", {icon} }
            span { class: "min-w-0 flex-1",
                span { class: "block group-disabled/item:opacity-50 group-aria-disabled/item:opacity-50", "{label}" }
                if let Some(room) = room {
                    span {
                        class: "block text-[12px] leading-[17px] font-normal text-beet-text-secondary",
                        class: if hint.is_none() { "invisible" },
                        "{room}"
                    }
                }
            }
            if let Some(count) = count {
                span { class: "min-w-[16px] shrink-0 text-right tabular-nums-mono text-[12px] font-normal", "{count}" }
            }
        }
    }
}

#[component]
pub fn StudioMenuDivider() -> Element {
    rsx! {
        div { role: "separator", class: "mx-[10px] my-[6px] border-t border-beet-border-default" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::{click, click_and_find, listeners, press_escape};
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
    fn a_menu_leaves_its_place_to_the_script_and_lies_over_the_page() {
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
            assert!(html.contains(r#"popover="manual""#), "{html}");
            let surface = crate::opening_tag(&html, "data-menu-surface");
            for position in ["top-full", "right-0", "left-0", "mt-"] {
                assert!(!surface.contains(position), "{position} in {surface}");
            }
        }
        assert!(open_menu_script("studio-menu-7").starts_with("const id = \"studio-menu-7\";"));
    }

    #[test]
    fn the_dots_open_a_menu_whose_entry_closes_it_before_it_acts() {
        thread_local! {
            static PICKED: Cell<u32> = const { Cell::new(0) };
        }
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioMenuButton { label: "Album actions", class: "",
                    StudioMenuItem {
                        icon: rsx! {},
                        label: "Add to Queue",
                        on_pick: |()| PICKED.set(PICKED.get() + 1),
                    }
                    StudioMenuDivider {}
                    StudioMenuItem {
                        icon: rsx! {},
                        label: "Delete Album",
                        tone: MenuTone::Danger,
                        disabled: true,
                        on_pick: |()| {},
                    }
                }
            }
        });
        let dots = listeners(&mut dom, "click")[0];
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains(r#"role="menu""#), "{html}");
        assert!(crate::opening_tag(&html, "aria-haspopup").contains("aria-expanded=false"));

        let clicks = click_and_find(&mut dom, dots, "click");
        let html = dioxus_ssr::render(&dom);
        assert!(crate::opening_tag(&html, "aria-haspopup").contains("aria-expanded=true"));
        assert!(html.contains("Add to Queue"), "{html}");
        // The layer, its box, then the entries.
        click(&mut dom, clicks[2]);
        assert_eq!(PICKED.get(), 1);
        assert!(!dioxus_ssr::render(&dom).contains("Add to Queue"));
    }

    #[test]
    fn busy_dots_keep_their_button_and_open_nothing() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioMenuButton { label: "Mix actions", class: "w-[44px]", busy: true, p { "Refresh" } }
            }
        });
        let dots = listeners(&mut dom, "click")[0];
        click(&mut dom, dots);
        let html = dioxus_ssr::render(&dom);
        let button = crate::opening_tag(&html, "aria-haspopup");
        assert!(button.contains("aria-busy=true") && button.contains("w-[44px]"), "{html}");
        assert!(html.contains("animate-spin") && !html.contains("Refresh"), "{html}");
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
