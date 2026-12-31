use dioxus::prelude::*;
use shared::clips::{ClipAnswer, ClipAsk, ClipSettings};

#[cfg(feature = "server")]
use crate::server_fns::{failure_error, server_error};
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};

/// Where the device can hear half a minute of each of these songs, for the rows that are seen now.
#[post("/api/clips", _: AuthSession)]
pub async fn find_clips(ask: ClipAsk) -> Result<ClipAnswer, ServerFnError> {
    use axum::http::{header, HeaderValue};
    use dioxus::fullstack::FullstackContext;

    let response =
        FullstackContext::current().ok_or_else(|| server_error("No response context"))?;
    response.add_response_header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    crate::core::clips::clips(&ask).await.map_err(failure_error)
}

#[get("/api/system/clips", _: AdminSession)]
pub async fn get_clip_settings() -> Result<ClipSettings, ServerFnError> {
    crate::core::clips::settings().await.map_err(failure_error)
}

#[post("/api/system/clips", _: AdminSession)]
pub async fn change_clip_settings(settings: ClipSettings) -> Result<ClipSettings, ServerFnError> {
    let changed = crate::core::clips::change_settings(settings).await;
    changed.map_err(failure_error)
}
