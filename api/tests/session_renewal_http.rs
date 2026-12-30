//! Exercise the real Dioxus extractors and response headers in a separate
//! test binary because the database and signing key are process-wide.
#![cfg(feature = "server")]

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use dioxus::server::{DioxusRouterExt, FullstackState};
use tower::ServiceExt;

#[test]
fn an_enrolled_device_can_refresh_and_sign_out_after_its_cookie_expires() {
    let dir = tempfile::tempdir().unwrap();
    std::env::set_var(
        "DATABASE_URL",
        format!("sqlite:{}", dir.path().join("auth.db").display()),
    );
    std::env::remove_var("PUBLIC_URL");
    std::env::remove_var("SECRET_KEY");
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
        .block_on(renewal_http());
}

async fn renewal_http() {
    api::secret_key::load().unwrap();
    let user = api::models::user::User::create("listener", "test-user-password")
        .await
        .unwrap();
    let key = api::secret_key::current();
    let access = api::auth::create_token(key, &user.id, 0).unwrap();
    let app = Router::new()
        .register_server_functions()
        .layer(tower_cookies::CookieManagerLayer::new())
        .with_state(FullstackState::headless());
    let enrollment = "ab".repeat(32);
    let post = |path: &str, access: &str, secret: Option<&str>| {
        let mut req = Request::post(path)
            .header("host", "music.example.test")
            .header("authorization", format!("Bearer {access}"))
            .header("content-type", "application/json")
            .header("x-soulbeet-session", "renewable");
        if let Some(value) = secret {
            req = req.header("x-soulbeet-renewal", value);
        } else {
            req = req.header("x-soulbeet-enrollment", &enrollment);
        }
        app.clone().oneshot(req.body(Body::from("{}")).unwrap())
    };
    let get = |access: &str| {
        app.clone().oneshot(
            Request::get("/api/auth/me")
                .header("cookie", format!("auth_token={access}"))
                .body(Body::empty())
                .unwrap(),
        )
    };
    let mut claims = api::auth::verify_token(key, &access).unwrap();
    claims.iat = 1;
    claims.exp = 2;
    let expired = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(),
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(key.as_bytes()),
    )
    .unwrap();
    let cast = |token: &str| {
        app.clone().oneshot(
            Request::post("/api/client/cast")
                .header("host", "music.example.test")
                .header("cookie", format!("auth_token={token}"))
                .header("content-type", "application/json")
                .body(Body::from(r#"{"song_id":"a","raw":false}"#))
                .unwrap(),
        )
    };
    assert_eq!(
        cast(&expired).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let response = cast(&access).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (parts, body) = response.into_parts();
    let bytes = axum::body::to_bytes(body, 4096).await.unwrap();
    let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 1);
    assert_eq!(value["ticket"].as_str().unwrap().len(), 43);
    assert_eq!(parts.headers["cache-control"], "no-store");

    let rejected = get(&expired).await.unwrap();
    assert_eq!(rejected.status(), StatusCode::UNAUTHORIZED);
    let body = axum::body::to_bytes(rejected.into_body(), 4096)
        .await
        .unwrap();
    assert_eq!(body, api::server_fns::guard::SESSION_STALE);
    let malformed = get("malformed").await.unwrap();
    assert_eq!(malformed.status(), StatusCode::UNAUTHORIZED);
    let malformed = axum::body::to_bytes(malformed.into_body(), 4096)
        .await
        .unwrap();
    assert!(malformed.starts_with(b"Invalid token:"));
    assert_eq!(
        post("/api/auth/refresh", &expired, None)
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    // The device lost the first response before saving the grant.
    let lost = post("/api/auth/refresh", &access, None).await.unwrap();
    assert_eq!(lost.status(), StatusCode::OK);
    // When it comes back weeks later, the matching pending secret is
    // sufficient proof only because that first request reached the server.
    let response = post("/api/auth/refresh", &expired, None).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["cache-control"], "no-store");
    let secret = response
        .headers()
        .get("x-soulbeet-renewal")
        .expect("missing renewal grant")
        .to_str()
        .unwrap();
    assert!(secret == enrollment);
    let response = post("/api/auth/refresh", &expired, Some(secret))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cookie = response
        .headers()
        .get("set-cookie")
        .unwrap()
        .to_str()
        .unwrap();
    assert!(cookie.contains("HttpOnly"));
    let refreshed = cookie
        .strip_prefix("auth_token=")
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    assert_eq!(get(refreshed).await.unwrap().status(), StatusCode::OK);
    let web = app
        .clone()
        .oneshot(
            Request::post("/api/auth/refresh")
                .header("host", "music.example.test")
                .header("cookie", format!("auth_token={refreshed}"))
                .header("content-type", "application/json")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(web.status(), StatusCode::OK);
    assert!(!web.headers().contains_key("x-soulbeet-renewal"));
    assert_eq!(
        post("/api/auth/logout", &expired, Some(secret))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        get(refreshed).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post("/api/auth/refresh", &expired, Some(secret))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    api::db::DB.close().await;
}
