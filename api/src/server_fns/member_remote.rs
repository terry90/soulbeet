//! Sharing controls for a single player. Each request uses the listener's own session.

use dioxus::prelude::*;
use shared::member_remote::{MemberAccess, MemberAction, MemberPlayer};

#[cfg(feature = "server")]
use crate::{
    auth::UserId,
    core::connect::CONNECT_HUB,
    db::DB,
    models::member_remote as grants,
    server_fns::{check_account, refusal_error, server_error, AuthSession},
};

#[cfg(feature = "server")]
fn private_account(auth: AuthSession, account: &str) -> Result<UserId, ServerFnError> {
    use axum::http::{header, HeaderValue};
    use dioxus::fullstack::FullstackContext;

    check_account(&auth.0.user_id, Some(account))?;
    let response =
        FullstackContext::current().ok_or_else(|| server_error("No response context"))?;
    response.add_response_header(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(auth.0.id())
}

#[cfg(feature = "server")]
const ACCESS_FAILED: &str = "Could not update access to this device.";
#[cfg(feature = "server")]
const UNAVAILABLE: &str = "Shared player unavailable.";

/// Include grants for offline devices so the owner can always remove access.
#[get("/api/connect/access?account", auth: AuthSession)]
pub async fn member_access(account: String) -> Result<MemberAccess, ServerFnError> {
    let owner = private_account(auth, &account)?;
    grants::access(&DB, owner.as_str())
        .await
        .map_err(|_| server_error("Could not read access to your devices."))
}

#[post("/api/connect/grant", auth: AuthSession)]
pub async fn grant_member(
    account: String,
    revision: String,
    device_id: String,
    username: String,
) -> Result<MemberAccess, ServerFnError> {
    let owner = private_account(auth, &account)?;
    let name = CONNECT_HUB
        .member_device(&owner, &device_id)
        .await
        .ok_or_else(|| refusal_error(ACCESS_FAILED))?;
    grants::grant(
        &DB,
        owner.as_str(),
        &revision,
        &device_id,
        &name,
        username.trim(),
    )
    .await
    .map_err(|_| refusal_error(ACCESS_FAILED))
}

#[post("/api/connect/revoke", auth: AuthSession)]
pub async fn revoke_member(
    account: String,
    revision: String,
    grant_id: String,
) -> Result<MemberAccess, ServerFnError> {
    let owner = private_account(auth, &account)?;
    grants::revoke(&DB, owner.as_str(), &revision, &grant_id)
        .await
        .map_err(|_| refusal_error(ACCESS_FAILED))
}

#[get("/api/connect/players?account", auth: AuthSession)]
pub async fn member_players(account: String) -> Result<Vec<MemberPlayer>, ServerFnError> {
    let member = private_account(auth, &account)?;
    let allowed = grants::shared_with(&DB, member.as_str())
        .await
        .map_err(|_| server_error(UNAVAILABLE))?;
    CONNECT_HUB
        .member_players(&DB, member.as_str(), allowed)
        .await
        .map_err(|_| server_error(UNAVAILABLE))
}

#[post("/api/connect/control", auth: AuthSession)]
pub async fn control_member(
    account: String,
    grant_id: String,
    session: String,
    action: MemberAction,
) -> Result<(), ServerFnError> {
    let member = private_account(auth, &account)?;
    let grant = grants::lookup(&DB, member.as_str(), &grant_id)
        .await
        .map_err(|_| server_error(UNAVAILABLE))?
        .ok_or_else(|| refusal_error(UNAVAILABLE))?;
    if !CONNECT_HUB.control_member(&grant, &session, action).await {
        return Err(refusal_error(UNAVAILABLE));
    }
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::auth::{Role, UserCtx};
    use axum::{
        body::Body,
        http::{header, Request, StatusCode},
        Router,
    };
    use dioxus::{
        fullstack::FullstackContext,
        server::{DioxusRouterExt, FullstackState},
    };
    use tower::ServiceExt;

    #[tokio::test]
    async fn private_responses_require_the_current_account_and_cannot_be_cached() {
        let context = FullstackContext::new(Request::new(()).into_parts().0);
        context
            .clone()
            .scope(async {
                let session = || {
                    AuthSession(UserCtx {
                        user_id: "id-1".into(),
                        username: "Alex".into(),
                        role: Role::Admin,
                    })
                };
                for stale in ["", "Alex", "id-2"] {
                    let error = private_account(session(), stale).unwrap_err();
                    assert!(crate::is_account_changed(&error));
                }
                assert_eq!(private_account(session(), "id-1").unwrap().as_str(), "id-1");
            })
            .await;
        assert_eq!(
            context.take_response_headers().unwrap()[header::CACHE_CONTROL],
            "no-store"
        );
    }

    #[tokio::test]
    async fn all_member_remote_routes_require_a_session() {
        let app = Router::new()
            .register_server_functions()
            .with_state(FullstackState::headless());
        for request in [
            Request::get("/api/connect/access?account=id-1"),
            Request::get("/api/connect/players?account=id-1"),
            Request::post("/api/connect/grant"),
            Request::post("/api/connect/revoke"),
            Request::post("/api/connect/control"),
        ] {
            let request = request.body(Body::empty()).unwrap();
            let route = request.uri().clone();
            let response = app.clone().oneshot(request).await.unwrap();
            assert_eq!(response.status(), StatusCode::UNAUTHORIZED, "{route}");
        }
    }
}
