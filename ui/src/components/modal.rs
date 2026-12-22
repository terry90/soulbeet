use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::IconX;

/// Gives each open modal its own element ids.
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    /// Called by the close button, a click outside and Escape.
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
}

/// Builds the open-modal JS snippet: opens the native `<dialog>`, saves the return focus element
/// with its place among the `[data-focus-row]`s of a `[data-focus-list]`, and focuses the first
/// `[autofocus]` descendant if present before falling back to the scrollable modal body.
fn modal_open_script(id: &str) -> String {
    format!(
        r#"const dialog = document.getElementById("{id}");
        if (dialog && !dialog.open) {{
            const back = document.activeElement;
            const list = back?.closest("[data-focus-list]");
            const at = list ? [...list.querySelectorAll("[data-focus-row]")].findIndex((row) => row.contains(back)) : -1;
            window["{id}-return"] = {{ back, list, at }};
            dialog.showModal();
            const autoTarget = dialog.querySelector("[autofocus]");
            if (autoTarget && typeof autoTarget.focus === "function") {{
                autoTarget.focus({{ preventScroll: true }});
            }} else {{
                document.getElementById("{id}-body")?.focus({{ preventScroll: true }});
            }}
        }}"#
    )
}

/// Gives focus back to where it was before opening. If the dialog's action took that row off its
/// list, focus goes to the one now in its place.
fn modal_close_script(id: &str) -> String {
    format!(
        r#"const dialog = document.getElementById("{id}");
        if (dialog && dialog.open) dialog.close();
        const {{ back, list, at }} = window["{id}-return"] ?? {{}};
        delete window["{id}-return"];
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
        let id = id.clone();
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
          class: "flex h-full w-full items-center justify-center pt-[calc(1rem+var(--beet-window-top,0px)+env(safe-area-inset-top,0px))] pb-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-bottom,0px))] pl-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-left,0px))] pr-[calc(1rem+var(--beet-window-edge,0px)+env(safe-area-inset-right,0px))]",
          onclick: move |_| props.on_close.call(()),

          // Content
          div {
            class: format!(
                "bg-beet-surface-low border border-beet-border-subtle max-h-[min(85dvh,100%)] overflow-hidden flex flex-col rounded-[16px] shadow-2xl {} w-full",
                props.max_width_class.as_deref().unwrap_or("max-w-lg")
            ),
            onclick: move |event| event.stop_propagation(),
            // Header Container
            div { class: "flex items-center justify-between px-5 py-4 border-b border-beet-border-subtle bg-beet-sunken/40 shrink-0",
              div { id: "{id}-title", class: "flex-1 min-w-0", {props.header} }
              button {
                r#type: "button",
                class: "min-w-[44px] min-h-[44px] sm:min-w-[36px] sm:min-h-[36px] w-[44px] h-[44px] sm:w-[36px] sm:h-[36px] shrink-0 rounded-[8px] flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors ml-3 cursor-pointer",
                aria_label: t.modal_close(),
                onclick: move |_| props.on_close.call(()),
                IconX { size: 18 }
              }
            }
            // Scrollable Body. Focus starts here, so the keys scroll it.
            div {
              id: "{id}-body",
              class: "flex-1 min-h-0 overflow-y-auto p-5 pb-10 fade-bottom outline-none studio-scrollbar",
              tabindex: "-1",
              {props.children}
            }
            if let Some(footer) = props.footer {
              div { class: "p-4 border-t border-beet-border-subtle bg-beet-sunken/40 shrink-0", {footer} }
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
        assert!(
            html.contains(&format!(
                "<div id=\"{id}-title\" class=\"flex-1 min-w-0\"><h2>Title</h2>"
            )),
            "{html}"
        );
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
        assert!(
            between.contains("</div><div class=\"p-4 border-t"),
            "{html}"
        );
        assert!(html.contains("aria-label=\"Close\""), "{html}");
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
