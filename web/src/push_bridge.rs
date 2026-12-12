//! Typed browser bridge for `window.SoulbeetPush` (`web/assets/push_client.js`).
//!
//! Coordinates Service Worker registration, Web Push VAPID subscriptions, and
//! non-hijacking `OPEN_SHARED_BATCH` messages from notification clicks.

/// Capability and subscription snapshot returned by `window.SoulbeetPush.getStatus()`.
#[cfg(feature = "web")]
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

/// Result of `window.SoulbeetPush.unsubscribe()`.
#[cfg(feature = "web")]
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PushUnsubscribeResult {
    pub unsubscribed: bool,
    pub endpoint: Option<String>,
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

    pub async fn get_status(expected_vapid_key: Option<&str>) -> PushBrowserStatus {
        let Some(api) = push_api() else {
            return PushBrowserStatus {
                supported: false,
                secure_context: web_sys::window().is_some_and(|w| w.is_secure_context()),
                ios_needs_home_screen: false,
                permission: "unsupported".to_string(),
                subscribed: false,
                key_mismatch: false,
                endpoint: None,
            };
        };
        let arg = expected_vapid_key
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(JsValue::from_str);
        let Some(val) = call_async(&api, "getStatus", arg.as_ref()).await else {
            return PushBrowserStatus {
                supported: false,
                secure_context: web_sys::window().is_some_and(|w| w.is_secure_context()),
                ios_needs_home_screen: false,
                permission: "unsupported".to_string(),
                subscribed: false,
                key_mismatch: false,
                endpoint: None,
            };
        };
        PushBrowserStatus {
            supported: get_bool(&val, "supported"),
            secure_context: get_bool(&val, "secureContext"),
            ios_needs_home_screen: get_bool(&val, "iosNeedsHomeScreen"),
            permission: get_opt_string(&val, "permission")
                .unwrap_or_else(|| "default".to_string()),
            subscribed: get_bool(&val, "subscribed"),
            key_mismatch: get_bool(&val, "keyMismatch"),
            endpoint: get_opt_string(&val, "endpoint"),
        }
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
            let ret = func
                .call1(&api, &arg)
                .map_err(|_| "aborted".to_string())?;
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

    pub async fn unsubscribe() -> PushUnsubscribeResult {
        let Some(api) = push_api() else {
            return PushUnsubscribeResult::default();
        };
        let Some(val) = call_async(&api, "unsubscribe", None).await else {
            return PushUnsubscribeResult::default();
        };
        PushUnsubscribeResult {
            unsubscribed: get_bool(&val, "unsubscribed"),
            endpoint: get_opt_string(&val, "endpoint"),
        }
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
                let _ = api::unsubscribe_push(endpoint).await;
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
            let _ = unsubscribe().await;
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
