use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::{use_press_place, IconX};

/// Gives each open modal its own element ids.
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    /// Called by the close button, a click outside and Escape. The second half of the double click
    /// that opened the window does not count as a click outside.
    pub on_close: EventHandler,
    /// The content to be displayed inside the modal
    pub children: Element,
    /// The header of the modal, which also names the dialog
    pub header: Element,
    /// Actions kept below the scrolling body, always in view.
    #[props(default)]
    pub footer: Option<Element>,
    /// Optional Tailwind max-width override for wider modal panels (defaults to `max-w-lg`).
    #[props(default)]
    pub max_width_class: Option<String>,
    /// For content that gets longer in steps: opens high in the window and never gets shorter.
    #[props(default)]
    pub grows: bool,
    /// For a window with a short and a long step: opens high too, has its own height while false
    /// and all the height it can get while true.
    #[props(default)]
    pub tall: Option<bool>,
    /// Tells the steps of a window apart: a new one starts at its top.
    #[props(default)]
    pub step: u8,
}

/// Builds the open-modal JS snippet: opens the native `<dialog>`, saves the return focus element
/// with its place among the `[data-focus-row]`s of a `[data-focus-list]`, and focuses the first
/// `[autofocus]` descendant if present before falling back to the scrollable modal body.
/// The panel then keeps its top, whatever happens to its height.
fn modal_open_script(id: &str) -> String {
    format!(
        r#"const dialog = document.getElementById("{id}");
        if (dialog && !dialog.open) {{
            const held = new AbortController();
            const back = document.activeElement;
            const list = back?.closest("[data-focus-list]");
            const at = list ? [...list.querySelectorAll("[data-focus-row]")].findIndex((row) => row.contains(back)) : -1;
            window["{id}-return"] = {{ back, list, at, held }};
            dialog.showModal();
            // The browser closes it at the second Escape, also while its work goes on.
            dialog.addEventListener("close", () => {{
                if (!dialog.isConnected || held.signal.aborted) return;
                dialog.showModal();
                document.getElementById(`${{dialog.id}}-body`)?.focus({{ preventScroll: true }});
            }}, {{ signal: held.signal }});
            const panel = document.getElementById("{id}-panel");
            const area = panel.parentElement;
            if ("grows" in panel.dataset) {{
                new ResizeObserver(() => area.style.setProperty("--modal-height", `${{panel.offsetHeight}}px`)).observe(panel);
            }} else if (!("tall" in panel.dataset)) {{
                const hold = () => {{
                    // Measure from the center again, without the previous window's offset.
                    area.style.removeProperty("--modal-top");
                    area.style.removeProperty("--modal-room");
                    const top = panel.getBoundingClientRect().top - area.getBoundingClientRect().top - parseFloat(getComputedStyle(area).paddingTop);
                    area.style.setProperty("--modal-top", `${{top}}px`);
                    area.style.setProperty("--modal-room", "0");
                }};
                hold();
                window.addEventListener("resize", hold, {{ signal: held.signal }});
            }}
            const autoTarget = dialog.querySelector("[autofocus]");
            if (autoTarget && typeof autoTarget.focus === "function") {{
                autoTarget.focus({{ preventScroll: true }});
            }} else {{
                document.getElementById("{id}-body")?.focus({{ preventScroll: true }});
            }}
        }}"#
    )
}

/// Shows the head and the top of the body, whichever of the two scrolled.
fn modal_top_script(id: &str) -> String {
    format!(
        r#"for (const part of ["panel", "body"]) document.getElementById("{id}-" + part)?.scrollTo(0, 0);"#
    )
}

/// Gives focus back to where it was before opening. If the dialog's action took that row off its
/// list, focus goes to the one now in its place.
fn modal_close_script(id: &str) -> String {
    format!(
        r#"const dialog = document.getElementById("{id}");
        if (dialog && dialog.open) dialog.close();
        const {{ back, list, at, held }} = window["{id}-return"] ?? {{}};
        delete window["{id}-return"];
        held?.abort();
        back?.focus({{ preventScroll: true }});
        if (list) setTimeout(() => {{
            if (document.activeElement !== document.body) return;
            const rows = list.querySelectorAll("[data-focus-row]");
            const row = rows[Math.min(at, rows.length - 1)];
            const next = row?.querySelector("button:not([disabled]), a[href]") ?? list;
            next.focus({{ preventScroll: true }});
        }}, 50);"#
    )
}

/// A native modal `dialog`: the browser keeps focus inside it, makes the page
/// behind inert and turns Escape into `cancel`. The parent closes it by no
/// longer rendering it; focus then returns to where it was before opening.
#[component]
pub fn Modal(props: Props) -> Element {
    let t = use_i18n();
    let notices = try_use_context::<crate::Notices>();
    let id = use_hook(|| format!("modal-{}", NEXT_ID.fetch_add(1, Ordering::Relaxed)));
    // Set once the browser shows the dialog, which never happens on the server.
    let shown = use_hook(|| Rc::new(Cell::new(false)));
    let mut outside = use_press_place();
    use_hook(move || outside.changed());

    let width = props.max_width_class.as_deref().unwrap_or("max-w-lg");
    let open = {
        let (id, shown) = (id.clone(), shown.clone());
        move |_| {
            shown.set(true);
            if let Some(notices) = notices {
                notices.open_dialog(id.clone());
            }
            document::eval(&modal_open_script(&id));
        }
    };
    {
        let (id, shown) = (id.clone(), shown.clone());
        // Runs before the dialog leaves the DOM, while the page behind is
        // still inert: close it first so focus can go back.
        use_drop(move || {
            if shown.get() {
                if let Some(notices) = notices {
                    notices.close_dialog(&id);
                }
                document::eval(&modal_close_script(&id));
            }
        });
    }

    {
        let id = id.clone();
        use_effect(use_reactive(&props.step, move |_| {
            if shown.get() {
                document::eval(&modal_top_script(&id));
            }
        }));
    }

    rsx! {
      dialog {
        id: "{id}",
        class: "m-0 h-full w-full max-h-none max-w-none bg-transparent text-beet-text-primary backdrop:bg-beet-sunken/75 backdrop:backdrop-blur-md",
        role: "dialog",
        aria_modal: "true",
        aria_labelledby: "{id}-title",
        onmounted: open,
        // Escape. The parent decides, so the browser does not close it.
        oncancel: move |event| {
            event.prevent_default();
            props.on_close.call(());
        },

        if let Some(notices) = notices {
            crate::FloatingNotice { notices, dialog: id.clone() }
        }

        // The area around the panel
        div {
          class: "modal-area flex flex-col h-full w-full items-center [--modal-inset:calc(1rem+var(--beet-window-top,0px)+env(safe-area-inset-top,0px))] pt-[var(--modal-inset)] pb-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-bottom,0px))] pl-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-left,0px))] pr-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-right,0px))]",
          class: if props.grows || props.tall.is_some() { "[--modal-room:0] [--modal-top:max(0px,calc(7.5dvh-var(--modal-inset)))]" },
          onclick: move |_| {
              if outside.press() {
                  props.on_close.call(());
              }
          },

          // Content
          div {
            id: "{id}-panel",
            class: "bg-beet-surface-low border border-beet-border-subtle min-h-[min(var(--modal-height,0px),85dvh,100%)] max-h-[min(85dvh,100%)] overflow-hidden flex flex-col rounded-[16px] shadow-2xl {width} w-full",
            class: if props.tall == Some(true) { "[--modal-height:100%]" },
            // Too low for a list between head and foot, so all of it scrolls.
            class: if props.tall.is_some() { "[@media(max-height:480px)]:overflow-y-auto" },
            "data-grows": props.grows.then_some("true"),
            "data-tall": props.tall.map(|tall| tall.to_string()),
            onclick: move |event| event.stop_propagation(),
            // Header Container
            div { class: "flex items-start gap-[12px] px-[16px] md:px-[20px] py-[16px] border-b border-beet-border-subtle bg-beet-sunken/40 shrink-0",
              div { id: "{id}-title", class: "flex-1 min-w-0 [&_h2]:text-[18px] [&_h2]:leading-[24px] [&_h2]:font-semibold", {props.header} }
              // The cross, not its target, ends on the margin.
              button {
                r#type: "button",
                class: "group/close relative z-10 -my-[10px] -mr-[16px] md:-mr-[17px] w-[44px] h-[44px] shrink-0 rounded-full flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                aria_label: t.modal_close(),
                onclick: move |_| props.on_close.call(()),
                span { class: "w-[32px] h-[32px] rounded-full flex items-center justify-center group-hover/close:bg-beet-surface-high transition-colors",
                  IconX { size: 18 }
                }
              }
            }
            // Scrollable Body. Focus starts here, so the keys scroll it.
            div {
              id: "{id}-body",
              class: "flex-1 min-h-0 overflow-y-auto px-[16px] md:px-[20px] pb-[16px] md:pb-[20px] fade-bottom outline-none studio-scrollbar",
              class: if props.tall == Some(true) { "fade-top" } else { "pt-[16px] md:pt-[20px]" },
              class: if props.tall.is_some() { "[@media(max-height:480px)]:flex-none [@media(max-height:480px)]:overflow-visible [@media(max-height:480px)]:[mask-image:none]" },
              tabindex: "-1",
              {props.children}
            }
            if let Some(footer) = props.footer {
              div { class: "px-[16px] md:px-[20px] py-[12px] border-t border-beet-border-subtle bg-beet-sunken/40 shrink-0 [&>button]:min-h-[44px] [&_:not(p)>button]:min-h-[44px]", {footer} }
            }
          }
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::core::{ElementId, Mutation};
    use dioxus::html::{PlatformEventData, SerializedCancelData, SerializedMouseData};
    use std::{any::Any, cell::Cell, rc::Rc};

    thread_local! {
        static CLOSED: Cell<u32> = const { Cell::new(0) };
    }

    /// A rendered modal and the elements listening for `click` and `cancel`,
    /// in document order.
    fn modal() -> (VirtualDom, Vec<ElementId>, Vec<ElementId>) {
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        CLOSED.with(|c| c.set(0));
        let mut dom = VirtualDom::new(|| {
            rsx! {
                Modal {
                    on_close: |_| CLOSED.with(|c| c.set(c.get() + 1)),
                    header: rsx! { h2 { "Title" } },
                    footer: rsx! { p { "Actions" } },
                    p { "Body" }
                }
            }
        });
        let mut clicks = Vec::new();
        let mut cancels = Vec::new();
        for edit in dom.rebuild_to_vec().edits {
            if let Mutation::NewEventListener { name, id } = edit {
                match name.as_str() {
                    "click" => clicks.push(id),
                    "cancel" => cancels.push(id),
                    _ => {}
                }
            }
        }
        (dom, clicks, cancels)
    }

    /// Fires an event and tells whether its default action is still on.
    fn fire(dom: &mut VirtualDom, name: &str, data: PlatformEventData, target: ElementId) -> bool {
        let event = Event::new(Rc::new(data) as Rc<dyn Any>, true);
        dom.runtime().handle_event(name, event.clone(), target);
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        event.default_action_enabled()
    }

    fn click(dom: &mut VirtualDom, target: ElementId) {
        let data = PlatformEventData::new(Box::<SerializedMouseData>::default());
        fire(dom, "click", data, target);
    }

    fn closed() -> u32 {
        CLOSED.with(Cell::get)
    }

    #[test]
    fn escape_closes_through_the_parent_not_the_browser() {
        let (mut dom, _, cancels) = modal();
        assert_eq!(cancels.len(), 1);
        let data = PlatformEventData::new(Box::new(SerializedCancelData {}));
        let browser_closes = fire(&mut dom, "cancel", data, cancels[0]);
        assert_eq!(closed(), 1);
        assert!(!browser_closes);
    }

    #[test]
    fn the_area_around_and_the_close_button_close_and_the_panel_does_not() {
        let (mut dom, clicks, _) = modal();
        // The area around the panel, the panel, the close button.
        assert_eq!(clicks.len(), 3);
        click(&mut dom, clicks[1]);
        assert_eq!(closed(), 0);
        click(&mut dom, clicks[0]);
        assert_eq!(closed(), 0, "the second half of a double click");
        crate::components::simple::later(600);
        click(&mut dom, clicks[0]);
        assert_eq!(closed(), 1);
        click(&mut dom, clicks[2]);
        assert_eq!(closed(), 2);
    }

    #[test]
    fn a_native_dialog_named_by_its_header_starts_focus_in_its_body() {
        let (dom, _, _) = modal();
        let html = dioxus_ssr::render(&dom);
        assert!(html.starts_with("<dialog id=\"modal-"), "{html}");
        let id = &html["<dialog id=\"".len()..html.find("\" class").unwrap()];
        assert!(
            html.contains(&format!("aria-labelledby=\"{id}-title\"")),
            "{html}"
        );
        let title = &html[html.find(&format!("<div id=\"{id}-title\"")).unwrap()..];
        assert!(title.find("Title").unwrap() < title.find("</div>").unwrap());
        assert!(html.contains("aria-modal=\"true\""), "{html}");
        // The scrolling body is what the open script focuses.
        let body = &html[html.find(&format!("id=\"{id}-body\"")).unwrap()..];
        assert!(body.contains("tabindex=\"-1\""), "{html}");
        assert!(body.find("tabindex").unwrap() < body.find("Body").unwrap());
    }

    #[test]
    fn the_footer_stays_out_of_the_scrolling_body() {
        let (dom, _, _) = modal();
        let html = dioxus_ssr::render(&dom);
        let between = &html[html.find("Body").unwrap()..html.find("Actions").unwrap()];
        assert!(between.contains("</div><div class=\"px-"), "{html}");
        assert!(html.contains("aria-label=\"Close\""), "{html}");
    }

    /// The classes of the elements around `Title`, `Body` and `Actions`: head, close, body, foot.
    fn parts(html: &str) -> [Vec<String>; 4] {
        let classes = |from: usize| {
            let tail = &html[from..];
            let start = tail.find("class=\"").unwrap() + "class=\"".len();
            let end = start + tail[start..].find('"').unwrap();
            tail[start..end].split(' ').map(str::to_string).collect()
        };
        let title = html.find("-title\" class=").unwrap();
        let head = html[..title].rfind("<div class=").unwrap();
        let body = html.find("-body\"").unwrap();
        let foot = html[..html.find("Actions").unwrap()].rfind("<div").unwrap();
        let close = html.find("<button").unwrap();
        [classes(head), classes(close), classes(body), classes(foot)]
    }

    #[test]
    fn head_body_and_foot_share_one_margin() {
        let (dom, _, _) = modal();
        let html = dioxus_ssr::render(&dom);
        let [head, close, body, foot] = parts(&html);
        for part in [&head, &body, &foot] {
            assert!(part.contains(&"px-[16px]".to_string()), "{part:?}");
            assert!(part.contains(&"md:px-[20px]".to_string()), "{part:?}");
        }
        assert!(foot.contains(&"py-[12px]".to_string()), "{foot:?}");
        assert!(
            foot.iter().any(|c| c.ends_with(";button]:min-h-[44px]")),
            "{foot:?}"
        );
        // The cross, not its target, ends on that margin, level with the first line of the title.
        for class in [
            "w-[44px]",
            "h-[44px]",
            "-my-[10px]",
            "-mr-[16px]",
            "md:-mr-[17px]",
        ] {
            assert!(close.contains(&class.to_string()), "{class}: {close:?}");
        }
        assert!(head.contains(&"items-start".to_string()), "{head:?}");
    }

    #[test]
    fn a_window_holds_the_top_it_opened_with() {
        let script = modal_open_script("modal-42");
        let shown = script.find("dialog.showModal()").unwrap();
        let held = script.find("setProperty(\"--modal-top\"").unwrap();
        assert!(shown < held, "{script}");
        // A new window size places it again, until it closes.
        assert!(
            script.contains("addEventListener(\"resize\", hold"),
            "{script}"
        );
        assert!(modal_close_script("modal-42").contains("held?.abort()"));
    }

    #[test]
    fn a_window_that_grows_opens_high_and_never_gets_shorter() {
        let render = |grows| {
            let mut dom = VirtualDom::new_with_props(
                |grows: bool| {
                    rsx! {
                        Modal { on_close: |_| {}, header: rsx! { h2 { "Title" } }, grows, p { "Body" } }
                    }
                },
                grows,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let (centred, high) = (render(false), render(true));
        assert!(high.contains("7.5dvh"), "{high}");
        assert!(high.contains("data-grows=\"true\""), "{high}");
        assert!(!centred.contains("7.5dvh"), "{centred}");
        assert!(!centred.contains("data-grows"), "{centred}");
        let script = modal_open_script("modal-42");
        assert!(script.contains("\"grows\" in panel.dataset"), "{script}");
        assert!(script.contains("\"--modal-height\""), "{script}");
    }

    #[test]
    fn a_window_with_a_short_and_a_long_step_opens_high_and_has_its_own_height_in_the_short_one() {
        let render = |tall| {
            let mut dom = VirtualDom::new_with_props(
                |tall: bool| {
                    rsx! {
                        Modal { on_close: |_| {}, header: rsx! { h2 { "Title" } }, tall, p { "Body" } }
                    }
                },
                tall,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let (short, long) = (render(false), render(true));
        for html in [&short, &long] {
            assert!(html.contains("7.5dvh"), "{html}");
            assert!(!html.contains("data-grows"), "{html}");
        }
        assert!(!short.contains("[--modal-height:100%]"), "{short}");
        assert!(long.contains("[--modal-height:100%]"), "{long}");
        // Nothing measured while open may hold the short step at the height of the long one.
        assert!(short.contains("data-tall=\"false\""), "{short}");
        assert!(modal_open_script("modal-42").contains("\"tall\" in panel.dataset"));
    }

    #[test]
    fn focus_goes_to_the_next_row_when_the_dialog_took_its_own_off_the_list() {
        let open = modal_open_script("modal-42");
        assert!(open.contains(r#"closest("[data-focus-list]")"#), "{open}");
        let close = modal_close_script("modal-42");
        assert!([&open, &close]
            .iter()
            .all(|script| script.contains(r#"querySelectorAll("[data-focus-row]")"#)));
        let back = close.find("back?.focus(").unwrap();
        let next = close.find("next.focus(").unwrap();
        assert!(back < next, "{close}");
        assert!(
            close.contains("document.activeElement !== document.body"),
            "{close}"
        );
    }

    #[test]
    fn open_script_prefers_autofocus_descendant_before_modal_body() {
        let script = modal_open_script("modal-42");
        let auto_pos = script
            .find("dialog.querySelector(\"[autofocus]\")")
            .expect("should check for autofocus target");
        let body_pos = script
            .find("document.getElementById(\"modal-42-body\")")
            .expect("should fall back to modal body");
        assert!(auto_pos < body_pos, "{script}");
    }
}
