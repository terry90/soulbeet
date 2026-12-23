//! Typed browser bridge for `window.SoulbeetPush` (`web/assets/push_client.js`).
//!
//! Coordinates Service Worker registration, Web Push VAPID subscriptions, and
//! non-hijacking `OPEN_SHARED_BATCH` messages from notification clicks.

#[cfg(any(feature = "web", test))]
use ui::AlertState;

/// Capability and subscription snapshot returned by `window.SoulbeetPush.getStatus()`.
#[cfg(any(feature = "web", test))]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PushBrowserStatus {
    pub supported: bool,
    pub secure_context: bool,
    pub ios_needs_home_screen: bool,
    /// `"default"`, `"granted"`, `"denied"`, or `"unsupported"`.
    pub permission: String,
    pub subscribed: bool,
    pub key_mismatch: bool,
    pub endpoint: Option<String>,
}

#[cfg(any(feature = "web", test))]
impl PushBrowserStatus {
    /// `owned` is the server's answer whether this account has this browser.
    pub fn alert_state(&self, owned: Option<bool>, opted_out: bool) -> AlertState {
        if !self.secure_context {
            return AlertState::Insecure;
        }
        if self.ios_needs_home_screen {
            return AlertState::Install;
        }
        if !self.supported || self.permission == "unsupported" {
            return AlertState::Unsupported;
        }
        if self.permission == "denied" {
            return AlertState::Blocked;
        }
        if self.key_mismatch {
            // Nothing stopped for a listener who had turned them off.
            return if opted_out {
                AlertState::Off
            } else {
                AlertState::KeyChanged
            };
        }
        if !self.subscribed {
            return AlertState::Off;
        }
        match owned {
            Some(true) if self.endpoint.is_none() => AlertState::Unverified,
            Some(true) if self.permission == "granted" => AlertState::Active,
            Some(_) => AlertState::Off,
            None => AlertState::Unverified,
        }
    }
}

/// Result of `window.SoulbeetPush.subscribe(vapidPublicKey)`.
#[cfg(feature = "web")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PushSubscribeResult {
    Subscribed {
        endpoint: String,
        p256dh: String,
        auth: String,
        user_agent: Option<String>,
    },
    /// One of `"insecure_context"`, `"ios_install_required"`, `"unsupported"`,
    /// `"denied"`, or `"aborted"`.
    Failed(String),
}

/// Payload delivered by `sw.js` `notificationclick` via `postMessage` or the
/// pre-WASM `window.__soulbeetPendingSharedBatch` buffer.
#[cfg(feature = "web")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedBatchMessage {
    pub batch_id: String,
    pub notification_id: Option<String>,
    pub recipient_user_id: Option<String>,
}

#[cfg(feature = "web")]
mod imp {
    use super::*;
    use js_sys::{Function, Object, Promise, Reflect};
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    /// Drop handle that detaches the `navigator.serviceWorker` `"message"` listener
    /// and keeps the underlying wasm-bindgen `Closure` alive only until unmount.
    pub struct SharedBatchMessageHandle {
        cleanup_fn: Option<Function>,
        _closure: Closure<dyn FnMut(JsValue)>,
    }

    impl Drop for SharedBatchMessageHandle {
        fn drop(&mut self) {
            if let Some(cleanup) = self.cleanup_fn.take() {
                let _ = cleanup.call0(&JsValue::NULL);
            }
        }
    }

    fn push_api() -> Option<Object> {
        let win = web_sys::window()?;
        let val = Reflect::get(&win, &JsValue::from_str("SoulbeetPush")).ok()?;
        val.dyn_into::<Object>().ok()
    }

    fn get_bool(obj: &JsValue, key: &str) -> bool {
        Reflect::get(obj, &JsValue::from_str(key))
            .ok()
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    fn get_opt_string(obj: &JsValue, key: &str) -> Option<String> {
        Reflect::get(obj, &JsValue::from_str(key))
            .ok()
            .and_then(|v| v.as_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn parse_shared_batch_message(val: &JsValue) -> Option<SharedBatchMessage> {
        if val.is_null() || val.is_undefined() || !val.is_object() {
            return None;
        }
        let batch_id = get_opt_string(val, "batch_id")?;
        Some(SharedBatchMessage {
            batch_id,
            notification_id: get_opt_string(val, "notification_id"),
            recipient_user_id: get_opt_string(val, "recipient_user_id"),
        })
    }

    async fn call_async(api: &Object, method: &str, arg: Option<&JsValue>) -> Option<JsValue> {
        let func = Reflect::get(api, &JsValue::from_str(method))
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let ret = match arg {
            Some(a) => func.call1(api, a).ok()?,
            None => func.call0(api).ok()?,
        };
        let promise = ret.dyn_into::<Promise>().ok()?;
        JsFuture::from(promise).await.ok()
    }

    fn alert_preference_key(user_id: &str) -> String {
        format!("soulbeet.shared_alerts.off.{user_id}")
    }

    pub fn alerts_opted_out(user_id: &str) -> bool {
        web_sys::window()
            .and_then(|window| window.local_storage().ok().flatten())
            .and_then(|storage| storage.get_item(&alert_preference_key(user_id)).ok())
            .is_none_or(|value| value.is_some())
    }

    pub fn save_alert_opt_out(user_id: &str, off: bool) -> bool {
        let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) else {
            return false;
        };
        let key = alert_preference_key(user_id);
        if off {
            storage.set_item(&key, "1").is_ok()
        } else {
            storage.remove_item(&key).is_ok()
        }
    }

    pub async fn get_status(expected_vapid_key: Option<&str>) -> Option<PushBrowserStatus> {
        let api = push_api()?;
        let arg = expected_vapid_key.map(JsValue::from_str);
        let val = call_async(&api, "getStatus", arg.as_ref()).await?;
        if get_bool(&val, "lookupFailed") {
            return None;
        }
        Some(PushBrowserStatus {
            supported: get_bool(&val, "supported"),
            secure_context: get_bool(&val, "secureContext"),
            ios_needs_home_screen: get_bool(&val, "iosNeedsHomeScreen"),
            permission: get_opt_string(&val, "permission").unwrap_or_else(|| "default".to_string()),
            subscribed: get_bool(&val, "subscribed"),
            key_mismatch: get_bool(&val, "keyMismatch"),
            endpoint: get_opt_string(&val, "endpoint"),
        })
    }

    pub async fn register_service_worker() -> bool {
        let Some(api) = push_api() else {
            return false;
        };
        call_async(&api, "registerServiceWorker", None)
            .await
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    }

    /// Invokes `window.SoulbeetPush.subscribe(vapid_public_key)` synchronously so
    /// `Notification.requestPermission()` runs inside the active user gesture before
    /// yielding to the returned future.
    pub fn subscribe(
        vapid_public_key: &str,
    ) -> impl std::future::Future<Output = PushSubscribeResult> + 'static {
        let promise_res: Result<Promise, String> = (|| {
            let api = push_api().ok_or_else(|| "unsupported".to_string())?;
            let func = Reflect::get(&api, &JsValue::from_str("subscribe"))
                .ok()
                .and_then(|v| v.dyn_into::<Function>().ok())
                .ok_or_else(|| "unsupported".to_string())?;
            let arg = JsValue::from_str(vapid_public_key);
            let ret = func.call1(&api, &arg).map_err(|_| "aborted".to_string())?;
            ret.dyn_into::<Promise>().map_err(|_| "aborted".to_string())
        })();

        async move {
            let promise = match promise_res {
                Ok(p) => p,
                Err(code) => return PushSubscribeResult::Failed(code),
            };
            let Some(val) = JsFuture::from(promise).await.ok() else {
                return PushSubscribeResult::Failed("aborted".to_string());
            };
            if get_bool(&val, "ok") {
                let endpoint = get_opt_string(&val, "endpoint").unwrap_or_default();
                let p256dh = get_opt_string(&val, "p256dh").unwrap_or_default();
                let auth = get_opt_string(&val, "auth").unwrap_or_default();
                let user_agent = get_opt_string(&val, "userAgent");
                if !endpoint.is_empty() && !p256dh.is_empty() && !auth.is_empty() {
                    return PushSubscribeResult::Subscribed {
                        endpoint,
                        p256dh,
                        auth,
                        user_agent,
                    };
                }
                return PushSubscribeResult::Failed("aborted".to_string());
            }
            PushSubscribeResult::Failed(
                get_opt_string(&val, "error").unwrap_or_else(|| "aborted".to_string()),
            )
        }
    }

    pub async fn get_current_endpoint() -> Option<String> {
        let api = push_api()?;
        let val = call_async(&api, "getCurrentEndpoint", None).await?;
        val.as_string()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    pub async fn unsubscribe(endpoint: Option<&str>) -> bool {
        let Some(api) = push_api() else {
            return false;
        };
        let arg = endpoint.map(JsValue::from_str);
        call_async(&api, "unsubscribe", arg.as_ref())
            .await
            .is_some_and(|result| get_bool(&result, "unsubscribed"))
    }

    pub fn take_pending_shared_batch() -> Option<SharedBatchMessage> {
        let api = push_api()?;
        let func = Reflect::get(&api, &JsValue::from_str("takePendingSharedBatch"))
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let val = func.call0(&api).ok()?;
        parse_shared_batch_message(&val)
    }

    pub fn on_shared_batch_message<F>(mut cb: F) -> Option<SharedBatchMessageHandle>
    where
        F: FnMut(SharedBatchMessage) + 'static,
    {
        let api = push_api()?;
        let func = Reflect::get(&api, &JsValue::from_str("onSharedBatchMessage"))
            .ok()?
            .dyn_into::<Function>()
            .ok()?;
        let closure = Closure::<dyn FnMut(JsValue)>::new(move |val: JsValue| {
            if let Some(msg) = parse_shared_batch_message(&val) {
                cb(msg);
            }
        });
        let cleanup_val = func.call1(&api, closure.as_ref().unchecked_ref()).ok()?;
        let cleanup_fn = cleanup_val.dyn_into::<Function>().ok();
        Some(SharedBatchMessageHandle {
            cleanup_fn,
            _closure: closure,
        })
    }

    /// Best-effort server-side push unregistration before `auth.logout()`, bounded by
    /// `timeout_ms` so offline or flaky connections never delay sign-out. Leaves the local
    /// browser subscription intact until `auth.logout()` actually succeeds.
    pub async fn best_effort_unregister_push_on_server(timeout_ms: u32) {
        use futures::future::{select, Either};
        use futures::pin_mut;

        let work = async {
            if let Some(endpoint) = get_current_endpoint().await {
                let _ = api::unsubscribe_push(endpoint, None).await;
            }
        };
        let timer = gloo_timers::future::TimeoutFuture::new(timeout_ms);
        pin_mut!(work);
        pin_mut!(timer);
        let _ = matches!(select(work, timer).await, Either::Left(_));
    }

    /// Best-effort local-only browser `PushManager` unsubscribe without calling the server.
    /// Used after `auth.logout()` succeeds and on 401/signed-out transitions so push alerts
    /// for a previous account never leak to another user on the same browser.
    pub fn unsubscribe_local_best_effort() {
        wasm_bindgen_futures::spawn_local(async {
            let _ = unsubscribe(None).await;
        });
    }
}

#[cfg(feature = "web")]
pub use imp::*;

#[cfg(not(feature = "web"))]
#[allow(dead_code)]
pub async fn best_effort_unregister_push_on_server(_timeout_ms: u32) {}

#[cfg(not(feature = "web"))]
#[allow(dead_code)]
pub fn unsubscribe_local_best_effort() {}

#[cfg(test)]
mod tests {
    use super::*;

    fn browser(permission: &str) -> PushBrowserStatus {
        PushBrowserStatus {
            supported: true,
            secure_context: true,
            permission: permission.into(),
            ..Default::default()
        }
    }

    #[test]
    fn alerts_are_off_until_the_listener_turns_them_on() {
        for permission in ["default", "granted"] {
            for opted_out in [false, true] {
                let state = browser(permission).alert_state(None, opted_out);
                assert_eq!(state, AlertState::Off, "{permission} {opted_out}");
            }
        }
        assert_eq!(
            browser("denied").alert_state(None, false),
            AlertState::Blocked
        );
    }

    #[test]
    fn active_requires_verified_ownership_permission_and_the_current_key() {
        let mut status = browser("granted");
        status.subscribed = true;
        status.endpoint = Some("https://push.example/current".into());
        assert_eq!(status.alert_state(None, false), AlertState::Unverified);
        assert_eq!(status.alert_state(Some(false), false), AlertState::Off);
        assert_eq!(status.alert_state(Some(true), false), AlertState::Active);
        // The server still sends, whatever this browser remembers.
        assert_eq!(status.alert_state(Some(true), true), AlertState::Active);
        status.permission = "default".into();
        assert_eq!(status.alert_state(Some(true), false), AlertState::Off);
        status.permission = "denied".into();
        assert_eq!(status.alert_state(Some(true), false), AlertState::Blocked);
    }

    #[test]
    fn a_changed_key_matters_only_to_a_listener_who_had_alerts() {
        let mut status = browser("granted");
        status.key_mismatch = true;
        assert_eq!(status.alert_state(None, false), AlertState::KeyChanged);
        assert_eq!(status.alert_state(None, true), AlertState::Off);
    }

    #[test]
    fn a_permission_that_is_back_leaves_the_switch_to_the_listener() {
        let mut status = browser("denied");
        status.subscribed = true;
        status.endpoint = Some("https://push.example/current".into());
        assert_eq!(status.alert_state(Some(true), false), AlertState::Blocked);
        // Browsers end the subscription when the permission is taken away.
        status = browser("granted");
        assert_eq!(status.alert_state(None, false), AlertState::Off);
    }
}
