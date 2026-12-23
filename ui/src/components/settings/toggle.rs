use std::future::Future;

use dioxus::prelude::*;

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
    use crate::Toggle;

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
