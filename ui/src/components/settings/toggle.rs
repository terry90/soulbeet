use std::future::Future;

use dioxus::prelude::*;

/// A sliding switch; `on_class` is the track colour while it is on.
/// Renders inside a 44x44px touch-safe button wrapper with `role="switch"` and `aria-checked`.
#[component]
pub fn Toggle(
    on: bool,
    on_class: &'static str,
    onclick: EventHandler<MouseEvent>,
    #[props(default, into)] aria_label: Option<String>,
    #[props(default)] disabled: bool,
) -> Element {
    let track_class = if on {
        format!("border border-transparent {on_class}")
    } else {
        "bg-beet-surface-highest border border-beet-border-default".to_string()
    };
    let knob_offset = if on { "translate-x-[20px]" } else { "" };

    rsx! {
        button {
            r#type: "button",
            role: "switch",
            aria_checked: if on { "true" } else { "false" },
            aria_label: aria_label,
            disabled,
            class: "group inline-flex items-center justify-center min-w-[44px] min-h-[44px] rounded-[8px] cursor-pointer shrink-0 disabled:opacity-50 disabled:cursor-not-allowed focus-visible:outline-none focus-visible:shadow-none",
            onclick: move |e| onclick.call(e),
            span {
                class: "relative inline-flex items-center w-[44px] h-[24px] rounded-full transition-colors group-focus-visible:ring-2 group-focus-visible:ring-beet-leaf-solid group-focus-visible:ring-offset-2 group-focus-visible:ring-offset-beet-surface {track_class}",
                span {
                    class: "absolute top-1/2 -translate-y-1/2 left-[1px] w-[20px] h-[20px] bg-beet-text-primary rounded-full transition-transform {knob_offset}",
                }
            }
        }
    }
}

/// Flips a switch and saves it. A failed save puts the switch back and shows
/// why, so the switch never shows a state the server does not act on.
/// Returns `true` when the save succeeded.
pub(super) async fn save_switch<T, F>(
    mut on: Signal<bool>,
    mut error: Signal<String>,
    save: impl FnOnce(bool) -> F,
) -> bool
where
    F: Future<Output = Result<T, ServerFnError>>,
{
    let new_val = !on();
    on.set(new_val);
    match save(new_val).await {
        Ok(_) => {
            error.set(String::new());
            true
        }
        Err(e) => {
            on.set(!new_val);
            error.set(crate::friendly_error(&e));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::ToggleDriver;

    fn render(app: fn() -> Element) -> String {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_toggle_shows_its_state() {
        let on = render(|| {
            rsx! { Toggle { on: true, on_class: "bg-beet-crimson-solid", onclick: |_| {} } }
        });
        assert!(on.contains("bg-beet-crimson-solid") && on.contains("translate-x-[20px]"));
        let off = render(|| {
            rsx! { Toggle { on: false, on_class: "bg-beet-crimson-solid", onclick: |_| {} } }
        });
        assert!(off.contains("bg-beet-surface-highest") && !off.contains("translate-x-[20px]"));
    }

    /// A switch that starts on, saved by a save that fails when `fails` says so.
    fn saved_switch(fails: bool) -> ToggleDriver {
        ToggleDriver::new(VirtualDom::new_with_props(
            |fails: bool| {
                let on = use_signal(|| true);
                let error = use_signal(|| "an old error".to_string());
                rsx! {
                    Toggle {
                        on: on(),
                        on_class: "bg-beet-crimson-solid",
                        onclick: move |_| async move {
                            let _ = save_switch(on, error, move |_| async move {
                                if fails {
                                    Err(ServerFnError::ServerError {
                                        message: "Session expired".into(),
                                        code: 401,
                                        details: None,
                                    })
                                } else {
                                    Ok(())
                                }
                            })
                            .await;
                        },
                    }
                    p { "{error}" }
                }
            },
            fails,
        ))
    }

    #[test]
    fn a_failed_save_puts_the_switch_back_and_shows_why() {
        let mut switch = saved_switch(true);
        switch.click();
        let html = switch.html();
        assert!(html.contains("bg-beet-crimson-solid"), "{html}");
        assert!(
            html.contains("Session expired. Please log in again."),
            "{html}"
        );
    }

    #[test]
    fn a_saved_switch_keeps_its_new_state_and_clears_the_error() {
        let mut switch = saved_switch(false);
        switch.click();
        let html = switch.html();
        assert!(html.contains("bg-beet-surface-highest"), "{html}");
        assert!(!html.contains("an old error"), "{html}");
    }
}
