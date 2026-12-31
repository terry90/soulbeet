//! Custom frameless Midnight Studio window chrome for Soulbeet Desktop.
//!
//! Replaces the default OS titlebar and GTK/native menu bar with a sleek 34px integrated
//! dark titlebar (drag region, double-click maximize/restore, minimize/maximize/close
//! controls) and invisible edge/corner resize handles so the undecorated window resizes
//! natively on Linux (X11/XWayland/Wayland) and Windows.

use dioxus::html::input_data::MouseButton;
use dioxus::prelude::*;
use dioxus_desktop::tao::event::{Event as TaoEvent, WindowEvent};
use dioxus_desktop::tao::window::ResizeDirection;
use ui::Logo;

const DRAG_THRESHOLD_PX: f64 = 4.0;

/// Triggers a short async reconciliation after maximize/restore since both GTK (Linux)
/// and Win32 (Windows) apply `set_maximized` asynchronously.
fn sync_maximized_soon(mut is_maximized: Signal<bool>) {
    spawn(async move {
        for delay_ms in [80_u64, 220_u64] {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let actual = dioxus_desktop::window().is_maximized();
            if *is_maximized.peek() != actual {
                is_maximized.set(actual);
            }
        }
    });
}

/// Wraps the entire desktop viewport (`SetupView` or `DesktopShell`) with the frameless
/// Midnight Studio titlebar, crisp 1px unmaximized window edge, and native resize borders.
#[component]
pub fn DesktopWindowFrame(
    oled_mode: bool,
    #[props(default)] show_brand_logo: bool,
    children: Element,
) -> Element {
    let t = ui::use_i18n();
    let clips = use_context::<ui::ClipHost>();
    let win = dioxus_desktop::window();
    let win_id = win.id();
    let mut is_maximized = use_signal(move || win.is_maximized());
    // Deferred drag origin `(x, y)` so clicks and double-clicks never lose mouse-up to WM drag.
    let mut drag_origin = use_signal(|| None::<(f64, f64)>);

    // Keep the Maximize/Restore glyph and resize borders synchronized when the OS window
    // manager snaps, tiles, or maximizes the window (e.g., Super+Up or screen-edge drag).
    dioxus_desktop::use_wry_event_handler(move |event, _| {
        if let TaoEvent::WindowEvent {
            window_id,
            event: WindowEvent::Resized(_) | WindowEvent::Moved(_) | WindowEvent::Focused(_),
            ..
        } = event
        {
            if *window_id == win_id {
                let next = dioxus_desktop::window().is_maximized();
                if *is_maximized.peek() != next {
                    is_maximized.set(next);
                }
            }
        }
    });

    let maximized = is_maximized();

    rsx! {
        div {
            "data-oled": if oled_mode { "true" } else { "false" },
            style: if maximized {
                "--beet-window-top: 34px; --beet-window-edge: 0px;"
            } else {
                "--beet-window-top: 35px; --beet-window-edge: 1px;"
            },
            class: if maximized {
                "relative h-screen w-screen bg-beet-canvas text-beet-text-primary flex flex-col overflow-clip"
            } else {
                "relative h-screen w-screen bg-beet-canvas text-beet-text-primary flex flex-col overflow-clip border border-beet-border-strong/60"
            },

            // Sleek 34px Midnight Studio titlebar
            div {
                class: "h-[34px] shrink-0 bg-beet-sunken border-b border-beet-border-subtle flex items-center justify-between select-none z-[70]",
                onmousedown: move |evt| {
                    if evt.trigger_button() == Some(MouseButton::Primary) {
                        let coords = evt.client_coordinates();
                        drag_origin.set(Some((coords.x, coords.y)));
                    }
                },
                onmousemove: move |evt| {
                    let origin = *drag_origin.peek();
                    if let Some((ox, oy)) = origin {
                        if !evt.held_buttons().contains(MouseButton::Primary) {
                            drag_origin.set(None);
                            return;
                        }
                        let coords = evt.client_coordinates();
                        if (coords.x - ox).abs() >= DRAG_THRESHOLD_PX
                            || (coords.y - oy).abs() >= DRAG_THRESHOLD_PX
                        {
                            drag_origin.set(None);
                            dioxus_desktop::window().drag();
                        }
                    }
                },
                onmouseup: move |_| {
                    drag_origin.set(None);
                },
                onmouseleave: move |_| {
                    drag_origin.set(None);
                },
                ondoubleclick: move |_| {
                    drag_origin.set(None);
                    let w = dioxus_desktop::window();
                    let next = !w.is_maximized();
                    w.toggle_maximized();
                    is_maximized.set(next);
                    sync_maximized_soon(is_maximized);
                },

                // Left: Subtle titlebar wordmark (avoids duplicating the 32px sidebar logo once configured)
                div { class: "pl-3.5 pr-2 flex items-center gap-2 min-w-0 pointer-events-none",
                    if show_brand_logo {
                        span { "aria-hidden": "true", class: "inline-flex shrink-0",
                            Logo { size: 16, class: "w-4 h-4 shrink-0 block".to_string() }
                        }
                    }
                    span { class: "text-[12px] font-medium tracking-[-0.01em] text-beet-text-tertiary truncate",
                        "Soulbeet"
                    }
                }

                // Center: Flexible drag spacer
                div { class: "flex-1 h-full min-w-[24px]" }

                // Right: Window controls (stop propagation so buttons never initiate a drag)
                div {
                    class: "flex items-center h-full shrink-0",
                    onmousedown: move |evt| evt.stop_propagation(),
                    ondoubleclick: move |evt| evt.stop_propagation(),

                    button {
                        r#type: "button",
                        aria_label: "{t.window_minimize_aria()}",
                        title: "{t.window_minimize()}",
                        class: "w-[42px] h-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)] transition-colors cursor-pointer",
                        onclick: move |_| {
                            // Under Wayland the page never hears that it is out of sight.
                            clips.leave();
                            dioxus_desktop::window().set_minimized(true);
                        },
                        svg {
                            "aria-hidden": "true",
                            width: "10",
                            height: "10",
                            view_box: "0 0 10 10",
                            fill: "none",
                            stroke: "currentColor",
                            stroke_width: "1.25",
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                            line { x1: "1", y1: "5", x2: "9", y2: "5" }
                        }
                    }

                    button {
                        r#type: "button",
                        aria_label: if maximized { t.window_restore_aria() } else { t.window_maximize_aria() },
                        title: if maximized { t.window_restore() } else { t.window_maximize() },
                        class: "w-[42px] h-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)] transition-colors cursor-pointer",
                        onclick: move |_| {
                            let w = dioxus_desktop::window();
                            let next = !w.is_maximized();
                            w.toggle_maximized();
                            is_maximized.set(next);
                            sync_maximized_soon(is_maximized);
                        },
                        if maximized {
                            svg {
                                "aria-hidden": "true",
                                width: "10",
                                height: "10",
                                view_box: "0 0 10 10",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.25",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                rect { x: "1.5", y: "3", width: "5.5", height: "5.5", rx: "0.8" }
                                path { d: "M3 3V2a.8.8 0 0 1 .8-.8h4.4a.8.8 0 0 1 .8.8v4.4a.8.8 0 0 1-.8.8H7" }
                            }
                        } else {
                            svg {
                                "aria-hidden": "true",
                                width: "10",
                                height: "10",
                                view_box: "0 0 10 10",
                                fill: "none",
                                stroke: "currentColor",
                                stroke_width: "1.25",
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                rect { x: "1.5", y: "1.5", width: "7", height: "7", rx: "0.8" }
                            }
                        }
                    }

                    button {
                        r#type: "button",
                        aria_label: "{t.window_close_aria()}",
                        title: "{t.window_close()}",
                        class: "w-[44px] h-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-crimson-solid focus-visible:outline-none focus-visible:shadow-[inset_0_0_0_2px_var(--beet-leaf-solid)] transition-colors cursor-pointer",
                        onclick: move |_| {
                            dioxus_desktop::window().close();
                        },
                        svg {
                            "aria-hidden": "true",
                            width: "10",
                            height: "10",
                            view_box: "0 0 10 10",
                            fill: "none",
                            stroke: "currentColor",
                            stroke_width: "1.25",
                            stroke_linecap: "round",
                            stroke_linejoin: "round",
                            line { x1: "1.8", y1: "1.8", x2: "8.2", y2: "8.2" }
                            line { x1: "8.2", y1: "1.8", x2: "1.8", y2: "8.2" }
                        }
                    }
                }
            }

            // Main content viewport below the custom titlebar
            div { class: "relative flex-1 min-h-0 w-full flex flex-col overflow-hidden",
                {children}
            }

            // Native frameless resize edges & corners (active only when not maximized)
            if !maximized {
                ResizeBorders {}
            }
        }
    }
}

#[component]
fn ResizeBorders() -> Element {
    let start_resize = move |evt: Event<MouseData>, dir: ResizeDirection| {
        if evt.trigger_button() == Some(MouseButton::Primary) {
            evt.stop_propagation();
            let _ = dioxus_desktop::window().drag_resize_window(dir);
        }
    };

    rsx! {
        // Edges (top stops clear of the 128px control cluster + 1px border; east is 3px so 6px scrollbars stay grabbable)
        div {
            class: "fixed top-0 left-[8px] right-[130px] h-[4px] z-[75] cursor-n-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::North),
        }
        div {
            class: "fixed bottom-0 left-[8px] right-[8px] h-[5px] z-[75] cursor-s-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::South),
        }
        div {
            class: "fixed top-[8px] bottom-[8px] left-0 w-[5px] z-[75] cursor-w-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::West),
        }
        div {
            class: "fixed top-[35px] bottom-[8px] right-0 w-[3px] z-[75] cursor-e-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::East),
        }

        // Corners
        div {
            class: "fixed top-0 left-0 w-[8px] h-[8px] z-[80] cursor-nw-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::NorthWest),
        }
        div {
            class: "fixed top-0 right-0 w-[4px] h-[4px] z-[80] cursor-ne-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::NorthEast),
        }
        div {
            class: "fixed bottom-0 left-0 w-[8px] h-[8px] z-[80] cursor-sw-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::SouthWest),
        }
        div {
            class: "fixed bottom-0 right-0 w-[8px] h-[8px] z-[80] cursor-se-resize",
            onmousedown: move |evt| start_resize(evt, ResizeDirection::SouthEast),
        }
    }
}
