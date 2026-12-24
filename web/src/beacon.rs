//! Requests that have to leave while the page closes, when no answer can be awaited any more.

use serde::Serialize;

/// Posts to a server function whose only argument is called `req`, for the account `user_id` and no
/// other. False if the browser did not take the request. True does not say that it arrived.
pub(crate) fn send(path: &str, user_id: &str, req: &impl Serialize) -> bool {
    #[cfg(feature = "web")]
    {
        let Ok(body) = serde_json::to_string(&serde_json::json!({ "req": req })) else {
            return false;
        };
        let options = web_sys::BlobPropertyBag::new();
        options.set_type("application/json");
        let parts = js_sys::Array::of1(&body.into());
        let Some((window, blob)) = web_sys::window()
            .zip(web_sys::Blob::new_with_str_sequence_and_options(&parts, &options).ok())
        else {
            return false;
        };
        window
            .navigator()
            .send_beacon_with_opt_blob(&format!("{path}?account={user_id}"), Some(&blob))
            .unwrap_or(false)
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (path, user_id, req);
        false
    }
}

/// Runs when the tab closes, reloads or goes to another site.
#[cfg(feature = "web")]
pub(crate) fn use_page_leave(leave: impl Fn() + 'static) {
    use dioxus::prelude::*;
    use wasm_bindgen::{closure::Closure, JsCast};

    struct Listener(Closure<dyn FnMut()>);
    impl Drop for Listener {
        fn drop(&mut self) {
            if let Some(window) = web_sys::window() {
                let _ = window.remove_event_listener_with_callback(
                    "pagehide",
                    self.0.as_ref().unchecked_ref(),
                );
            }
        }
    }
    use_hook(move || {
        let runtime = dioxus::core::Runtime::current();
        let scope = dioxus::core::current_scope_id();
        let callback = Closure::<dyn FnMut()>::new(move || runtime.in_scope(scope, &leave));
        if let Some(window) = web_sys::window() {
            let _ = window
                .add_event_listener_with_callback("pagehide", callback.as_ref().unchecked_ref());
        }
        std::rc::Rc::new(Listener(callback))
    });
}
