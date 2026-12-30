//! A receiver can read one song, including later range requests. It never gets a login.
use super::*;
use crate::{auth::Claims, server_fns::guard};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Instant;

pub(super) struct Grant {
    session: Claims,
    song: String,
    raw: bool,
    until: Instant,
}

const LIFETIME: Duration = Duration::from_secs(30 * 60);
static GRANTS: LazyLock<Mutex<HashMap<String, Arc<Grant>>>> = LazyLock::new(Default::default);

pub(crate) fn issue(session: Claims, song: String, raw: bool) -> String {
    let now = Instant::now();
    let mut grants = GRANTS.lock().unwrap_or_else(PoisonError::into_inner);
    grants.retain(|_, entry| entry.until > now);
    if grants.len() >= 4096 {
        if let Some(oldest) = grants
            .iter()
            .min_by_key(|(_, grant)| grant.until)
            .map(|(key, _)| key.clone())
        {
            grants.remove(&oldest);
        }
    }
    let ticket = crate::oauth::secrets::new_secret();
    grants.insert(
        ticket.clone(),
        Arc::new(Grant {
            session,
            song,
            raw,
            until: now + LIFETIME,
        }),
    );
    ticket
}

pub(super) fn lookup(ticket: &str, now: Instant) -> Option<Arc<Grant>> {
    GRANTS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(ticket)
        .filter(|entry| {
            entry.until > now && entry.session.exp > chrono::Utc::now().timestamp() as usize
        })
        .cloned()
}

async fn serve(
    state: ProxyState,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Result<Response, StatusCode> {
    let ticket = uri
        .query()
        .and_then(|query| query.strip_prefix("ticket="))
        .and_then(|key| lookup(key, Instant::now()))
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let db = match &state.upstream {
        UpstreamSource::Config => &*crate::db::DB,
        #[cfg(test)]
        UpstreamSource::Fixed {
            session_store: Some((db, _)),
            ..
        } => db,
        #[cfg(test)]
        _ => return Err(StatusCode::UNAUTHORIZED),
    };
    let user = guard::current_session(&ticket.session, db)
        .await
        .and_then(|user| {
            guard::require_password_set(user, crate::security::password_change_required)
        })
        .map_err(|(status, _)| status)?;

    let client = match &state.upstream {
        UpstreamSource::Config => crate::services::navidrome_client_for_user(&user.user_id).await,
        #[cfg(test)]
        UpstreamSource::Fixed {
            session_store: Some((_, key)),
            ..
        } => {
            let row = crate::models::user::User::find_by_id_in(db, &user.user_id)
                .await
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
                .ok_or(StatusCode::UNAUTHORIZED)?;
            crate::services::build_navidrome_client_in(
                db,
                key,
                &row,
                state.upstream.base_url(),
                state.upstream.proxy_user_header(),
            )
            .await
            .map(Arc::new)
        }
        #[cfg(test)]
        _ => return Err(StatusCode::UNAUTHORIZED),
    }
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let (bitrate, format) = if ticket.raw {
        (None, "raw")
    } else {
        (Some(320), "mp3")
    };
    let stream = client
        .stream_url(&ticket.song, bitrate, Some(format))
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let target = format!("{REST_PREFIX}stream?{}", stream.query().unwrap_or_default())
        .parse()
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let response = forward(
        state,
        OptionalCookies(None),
        method,
        target,
        headers,
        Some(user),
    )
    .await;
    if response.status().is_success() {
        if !is_audio(response.headers()) {
            return Err(StatusCode::BAD_GATEWAY);
        }
    } else if response.status() != StatusCode::RANGE_NOT_SATISFIABLE {
        return Err(StatusCode::BAD_GATEWAY);
    }
    Ok(response)
}

pub(super) async fn stream(
    State(state): State<ProxyState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    use axum::http::header::*;
    let mut response = if method == Method::OPTIONS {
        StatusCode::NO_CONTENT.into_response()
    } else {
        serve(state, method, uri, headers)
            .await
            .unwrap_or_else(error_response)
    };
    let headers = response.headers_mut();
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    headers.insert(
        ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, HEAD, OPTIONS"),
    );
    headers.insert(
        ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Range, If-Range"),
    );
    headers.insert(
        ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static("Content-Range, Content-Length, Accept-Ranges"),
    );
    response
}

fn is_audio(headers: &HeaderMap) -> bool {
    if audio_content_type(headers).is_some() {
        return true;
    }
    let kind = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim();
    kind.eq_ignore_ascii_case("application/octet-stream")
        || kind.eq_ignore_ascii_case("application/ogg")
}

#[test]
fn accepts_audio_with_parameters_and_rejects_error_documents() {
    for (value, allowed) in [
        ("Audio/FLAC", true),
        ("application/ogg; codecs=opus", true),
        ("application/octet-stream", true),
        ("application/ogg+xml", false),
        ("text/html", false),
        ("application/json", false),
        ("audio/", false),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_TYPE, value.parse().unwrap());
        assert_eq!(is_audio(&headers), allowed, "{value}");
    }
}
