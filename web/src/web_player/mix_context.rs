//! Browser clock, coarse geolocation, contextual mix fetching, and validity boundary scheduler.

#[cfg(feature = "web")]
use std::cell::Cell;
#[cfg(feature = "web")]
use std::rc::Rc;

#[cfg(feature = "web")]
use dioxus::prelude::*;
#[cfg(not(feature = "web"))]
use dioxus::prelude::ServerFnError;
use shared::recommendation::ContextualMixSummary;
use ui::Auth;

#[cfg(feature = "web")]
use super::studio_context::WebStudioContext;

#[cfg(any(target_arch = "wasm32", test))]
pub(super) fn js_day_to_iso_weekday(js_day: u32) -> u8 {
    if js_day == 0 {
        7
    } else {
        js_day as u8
    }
}

/// Returns the browser's current local hour (`0..=23`) on WASM, or `None` on non-WASM targets.
pub fn local_browser_hour() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_sys::Date::new_0().get_hours() as u8)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

/// Returns the browser's current local ISO weekday (`1` = Monday .. `7` = Sunday) on WASM,
/// or `None` on non-WASM targets.
pub fn local_browser_weekday() -> Option<u8> {
    #[cfg(target_arch = "wasm32")]
    {
        Some(js_day_to_iso_weekday(js_sys::Date::new_0().get_day()))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        None
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) const LIVE_WEATHER_LOCATION_KEY: &str = "soulbeet_live_weather_location";

pub(super) fn load_live_weather_location() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(LIVE_WEATHER_LOCATION_KEY).ok().flatten())
            .is_some_and(|v| v == "1")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Rounds a coordinate to `0.1` degrees (~11 km city-scale accuracy) and normalizes `-0.0` to `0.0`.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn round_coord_tenth(v: f64) -> f64 {
    let rounded = (v * 10.0).round() / 10.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Validates raw browser coordinates (rejecting NaN, Infinity, out-of-range, and Null Island
/// `(0.0, 0.0)`) and rounds them to `0.1` degrees before network transmission.
#[cfg_attr(not(any(target_arch = "wasm32", test)), allow(dead_code))]
pub fn sanitize_browser_coords(lat: f64, lon: f64) -> Option<(f64, f64)> {
    if !lat.is_finite()
        || !lon.is_finite()
        || !(-90.0..=90.0).contains(&lat)
        || !(-180.0..=180.0).contains(&lon)
        || (lat == 0.0 && lon == 0.0)
    {
        return None;
    }
    Some((round_coord_tenth(lat), round_coord_tenth(lon)))
}

/// Result of a coarse browser geolocation request.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
pub enum BrowserGeoResult {
    Coords(f64, f64),
    PermissionDenied,
    Unavailable,
}

/// Requests coarse (`0.1` degree) browser coordinates via `navigator.geolocation`.
///
/// Closure lifetimes are retained in a self-releasing `Rc<RefCell<...>>` holder until the browser
/// actually invokes either callback (then dropped on the next microtask via `spawn_local`), so a
/// timeout or cancelled future while the user reads the permission prompt NEVER causes a
/// `wasm-bindgen` dropped-closure JS exception.
pub async fn fetch_browser_coarse_coords(interactive_prompt: bool) -> BrowserGeoResult {
    #[cfg(target_arch = "wasm32")]
    {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;

        struct GeoWatchGuard {
            geolocation: web_sys::Geolocation,
            watch_id: i32,
            _on_success: Closure<dyn FnMut(web_sys::Position)>,
            _on_error: Closure<dyn FnMut(web_sys::PositionError)>,
        }

        impl Drop for GeoWatchGuard {
            fn drop(&mut self) {
                // Cancel the browser watch BEFORE dropping the JS closures so late
                // callbacks cannot fire after timeout, completion, or unmount.
                self.geolocation.clear_watch(self.watch_id);
            }
        }

        let Some(window) = web_sys::window() else {
            return BrowserGeoResult::Unavailable;
        };
        let Ok(geolocation) = window.navigator().geolocation() else {
            return BrowserGeoResult::Unavailable;
        };
        let options = web_sys::PositionOptions::new();
        options.set_enable_high_accuracy(false);
        options.set_maximum_age(600_000);
        let geo_timeout_ms: u32 = if interactive_prompt { 10_000 } else { 2_500 };
        options.set_timeout(geo_timeout_ms);

        let (tx, rx) = futures::channel::oneshot::channel::<BrowserGeoResult>();
        let tx_cell = Rc::new(std::cell::RefCell::new(Some(tx)));

        let tx_ok = Rc::clone(&tx_cell);
        let on_success =
            Closure::<dyn FnMut(web_sys::Position)>::new(move |pos: web_sys::Position| {
                let coords = pos.coords();
                let res = match sanitize_browser_coords(coords.latitude(), coords.longitude()) {
                    Some((lat, lon)) => BrowserGeoResult::Coords(lat, lon),
                    None => BrowserGeoResult::Unavailable,
                };
                if let Some(sender) = tx_ok.borrow_mut().take() {
                    let _ = sender.send(res);
                }
            });

        let tx_err = Rc::clone(&tx_cell);
        let on_error =
            Closure::<dyn FnMut(web_sys::PositionError)>::new(move |err: web_sys::PositionError| {
                let res = if err.code() == web_sys::PositionError::PERMISSION_DENIED {
                    BrowserGeoResult::PermissionDenied
                } else {
                    BrowserGeoResult::Unavailable
                };
                if let Some(sender) = tx_err.borrow_mut().take() {
                    let _ = sender.send(res);
                }
            });

        let Ok(watch_id) = geolocation.watch_position_with_error_callback_and_options(
            on_success.as_ref().unchecked_ref(),
            Some(on_error.as_ref().unchecked_ref()),
            &options,
        ) else {
            return BrowserGeoResult::Unavailable;
        };
        let _guard = GeoWatchGuard {
            geolocation,
            watch_id,
            _on_success: on_success,
            _on_error: on_error,
        };

        let wait_ms: u32 = if interactive_prompt { 30_000 } else { 2_500 };
        let timeout = gloo_timers::future::TimeoutFuture::new(wait_ms);
        futures::pin_mut!(rx);
        futures::pin_mut!(timeout);
        match futures::future::select(rx, timeout).await {
            futures::future::Either::Left((Ok(res), _)) => res,
            _ => {
                let _ = tx_cell.borrow_mut().take();
                BrowserGeoResult::Unavailable
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = interactive_prompt;
        BrowserGeoResult::Unavailable
    }
}

/// Fetches active contextual mixes with the browser's local clock and optional coarse location
/// when the user has opted into live weather location.
/// Returns `(result, permission_was_denied)` so callers can automatically clear the persisted
/// live-location preference if the user revoked browser geolocation permission.
pub async fn fetch_contextual_mixes_with_context(
    auth: &Auth,
    live_location: bool,
) -> (Result<Vec<ContextualMixSummary>, ServerFnError>, bool) {
    let (coords, perm_denied) = if live_location {
        match fetch_browser_coarse_coords(false).await {
            BrowserGeoResult::Coords(la, lo) => (Some((la, lo)), false),
            BrowserGeoResult::PermissionDenied => (None, true),
            BrowserGeoResult::Unavailable => (None, false),
        }
    } else {
        (None, false)
    };
    (fetch_contextual_mixes_at(auth, coords).await, perm_denied)
}

/// Read the clock after any geolocation prompt. JS reports UTC minus local time.
pub async fn fetch_contextual_mixes_at(
    auth: &Auth,
    coords: Option<(f64, f64)>,
) -> Result<Vec<ContextualMixSummary>, ServerFnError> {
    #[cfg(target_arch = "wasm32")]
    let offset_minutes = Some((-js_sys::Date::new_0().get_timezone_offset()) as i16);
    #[cfg(not(target_arch = "wasm32"))]
    let offset_minutes = None;
    let (lat, lon) = coords.unzip();
    auth.call(api::list_active_contextual_mixes(
        local_browser_hour(),
        local_browser_weekday(),
        offset_minutes,
        lat,
        lon,
    ))
    .await
}

/// Clock, weather validity boundary timer, and visibility/focus/online refresh scheduler
/// for contextual mixes.
#[cfg(feature = "web")]
pub(super) fn use_mix_boundary_scheduler(auth: Auth, studio: WebStudioContext) {
    // Clock + Weather + Visibility Boundary Scheduler:
    // Schedules a single generation-guarded timer to `mixes_valid_until_unix_ms` (+2s jitter,
    // minimum 60s to prevent clock-skew poll loops) with bounded retry backoff on transient
    // fetch failure, and bumps `mixes_rev` so open MixDetailPage views stay fresh.
    let mut boundary_timer_gen = use_signal(|| 0u64);
    use_effect(move || {
        let valid_until = (studio.mixes_valid_until_unix_ms)();
        let Some(target_ms) = valid_until else {
            return;
        };
        let Some(expected_user) = auth.peek_user_id() else {
            return;
        };
        let expected_session = *studio.session_gen.peek();
        let my_gen = boundary_timer_gen.peek().wrapping_add(1);
        boundary_timer_gen.set(my_gen);
        let now_ms = js_sys::Date::now() as i64;
        let initial_delay_ms = target_ms
            .saturating_sub(now_ms)
            .saturating_add(2_000)
            .clamp(60_000, 6 * 3_600 * 1_000) as u32;
        spawn(async move {
            let mut wait_ms = initial_delay_ms;
            let backoffs: [u32; 3] = [60_000, 120_000, 300_000];
            let mut attempt = 0usize;
            loop {
                gloo_timers::future::TimeoutFuture::new(wait_ms).await;
                if *boundary_timer_gen.peek() != my_gen
                    || *studio.session_gen.peek() != expected_session
                    || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                {
                    return;
                }
                let mut s = studio;
                let mix_gen = s.next_contextual_mixes_gen();
                let live_location = *s.live_weather_location.peek();
                let (res, perm_denied) =
                    fetch_contextual_mixes_with_context(&auth, live_location).await;
                if *boundary_timer_gen.peek() != my_gen
                    || *s.session_gen.peek() != expected_session
                    || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                {
                    return;
                }
                if perm_denied {
                    s.set_live_weather_location(false);
                }
                match res {
                    Ok(mixes) => {
                        let new_valid_until =
                            mixes.iter().filter_map(|m| m.valid_until_unix_ms).min();
                        if s.apply_contextual_mixes_if_current(mix_gen, mixes) {
                            let next_rev = s.mixes_rev.peek().wrapping_add(1);
                            s.mixes_rev.set(next_rev);
                        }
                        if new_valid_until != Some(target_ms) {
                            return;
                        }
                        // Clock skew kept the same target timestamp: back off cleanly instead
                        // of tight-looping.
                        wait_ms = backoffs[attempt.min(backoffs.len() - 1)];
                        attempt = attempt.saturating_add(1);
                    }
                    Err(_) => {
                        wait_ms = backoffs[attempt.min(backoffs.len() - 1)];
                        attempt = attempt.saturating_add(1);
                    }
                }
            }
        });
    });

    // Visibility, Focus, and Online listeners: silently refresh contextual mixes whenever the
    // user returns to an open tab after a validity boundary or local hour/weekday rollover.
    type EventCb = wasm_bindgen::closure::Closure<dyn FnMut(web_sys::Event)>;
    struct BoundaryListenerGuard {
        doc_cb: Option<(web_sys::Document, EventCb)>,
        win_focus_cb: Option<(web_sys::Window, EventCb)>,
        win_online_cb: Option<(web_sys::Window, EventCb)>,
    }
    impl Drop for BoundaryListenerGuard {
        fn drop(&mut self) {
            use wasm_bindgen::JsCast;
            if let Some((doc, cb)) = self.doc_cb.take() {
                let _ = doc.remove_event_listener_with_callback(
                    "visibilitychange",
                    cb.as_ref().unchecked_ref(),
                );
            }
            if let Some((win, cb)) = self.win_focus_cb.take() {
                let _ = win.remove_event_listener_with_callback(
                    "focus",
                    cb.as_ref().unchecked_ref(),
                );
            }
            if let Some((win, cb)) = self.win_online_cb.take() {
                let _ = win.remove_event_listener_with_callback(
                    "online",
                    cb.as_ref().unchecked_ref(),
                );
            }
        }
    }
    let _boundary_listeners = use_hook(move || {
        use wasm_bindgen::closure::Closure;
        use wasm_bindgen::JsCast;
        let rt = dioxus::core::Runtime::current();
        let scope = dioxus::core::current_scope_id();
        let last_resume_refresh_ms = Rc::new(Cell::new(0.0_f64));
        let check_stale_and_refresh = move || {
            let now_f64 = js_sys::Date::now();
            if now_f64 - last_resume_refresh_ms.get() < 10_000.0 {
                return;
            }
            rt.in_scope(scope, || {
                if !*studio.mixes_loaded.peek() || auth.peek_user_id().is_none() {
                    return;
                }
                let now_ms = now_f64 as i64;
                let expired = studio
                    .mixes_valid_until_unix_ms
                    .peek()
                    .is_some_and(|until| now_ms >= until);
                let clock_rolled =
                    match (local_browser_hour(), local_browser_weekday(), *studio.mixes_last_local_clock.peek()) {
                        (Some(h), Some(wd), Some((prev_h, prev_wd))) => h != prev_h || wd != prev_wd,
                        _ => false,
                    };
                if expired || clock_rolled {
                    last_resume_refresh_ms.set(now_f64);
                    let mut s = studio;
                    s.refresh_contextual_mixes();
                }
            });
        };
        let mut guard = BoundaryListenerGuard {
            doc_cb: None,
            win_focus_cb: None,
            win_online_cb: None,
        };
        if let Some(win) = web_sys::window() {
            if let Some(doc) = win.document() {
                let doc_clone = doc.clone();
                let check = check_stale_and_refresh.clone();
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    if !doc_clone.hidden() {
                        check();
                    }
                });
                let _ = doc.add_event_listener_with_callback(
                    "visibilitychange",
                    cb.as_ref().unchecked_ref(),
                );
                guard.doc_cb = Some((doc, cb));
            }
            {
                let check = check_stale_and_refresh.clone();
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    check();
                });
                let _ = win.add_event_listener_with_callback(
                    "focus",
                    cb.as_ref().unchecked_ref(),
                );
                guard.win_focus_cb = Some((win.clone(), cb));
            }
            {
                let check = check_stale_and_refresh;
                let cb = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| {
                    check();
                });
                let _ = win.add_event_listener_with_callback(
                    "online",
                    cb.as_ref().unchecked_ref(),
                );
                guard.win_online_cb = Some((win, cb));
            }
        }
        Rc::new(guard)
    });
}
