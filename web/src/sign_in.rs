//! The requests that start a session. The browser keeps the cookie of any
//! answer it gets, also of one that comes after the page gave up, and a server
//! function's own request cannot be taken back. These can: dropping one aborts
//! it, so that no late answer signs somebody in or replaces who did since.

use api::auth::AuthResponse;
use dioxus::prelude::ServerFnError;

pub(crate) async fn with_password(
    username: String,
    password: String,
) -> Result<AuthResponse, ServerFnError> {
    #[cfg(feature = "web")]
    {
        let form = serde_json::json!({ "username": username, "password": password });
        browser::post("/api/auth/login", &form).await
    }
    #[cfg(not(feature = "web"))]
    api::login(username, password).await
}

/// The sign-in a trusted reverse proxy vouches for.
pub(crate) async fn with_proxy() -> Result<AuthResponse, ServerFnError> {
    #[cfg(feature = "web")]
    {
        browser::post("/api/auth/proxy-login", &serde_json::json!({})).await
    }
    #[cfg(not(feature = "web"))]
    api::proxy_login().await
}

/// What a server function's answer says, read as its own client does.
#[cfg(any(feature = "web", test))]
fn read_answer(status: u16, body: &str) -> Result<AuthResponse, ServerFnError> {
    #[derive(serde::Deserialize)]
    struct TurnedDown {
        code: u16,
        data: Option<ServerFnError>,
    }

    if (200..300).contains(&status) {
        return serde_json::from_str(body)
            .map_err(|e| ServerFnError::Deserialization(e.to_string()));
    }
    let (code, told) = match serde_json::from_str::<TurnedDown>(body) {
        Ok(TurnedDown { code, data }) => (code, data),
        // A proxy in front of the server answers with a page of its own.
        Err(_) => (status, None),
    };
    Err(told.unwrap_or_else(|| ServerFnError::ServerError {
        message: format!("HTTP {code}"),
        code,
        details: None,
    }))
}

#[cfg(feature = "web")]
mod browser {
    use super::*;
    use dioxus::fullstack::RequestError;
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::JsFuture;

    /// Aborts its request when nobody waits for the answer anymore.
    struct Abort(web_sys::AbortController);

    impl Drop for Abort {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    pub(super) async fn post(
        path: &str,
        body: &serde_json::Value,
    ) -> Result<AuthResponse, ServerFnError> {
        let (status, body) = send(path, body)
            .await
            .map_err(|_| ServerFnError::from(RequestError::Request("No answer".to_string())))?;
        read_answer(status, &body)
    }

    async fn send(path: &str, body: &serde_json::Value) -> Result<(u16, String), JsValue> {
        let window = web_sys::window().ok_or(JsValue::UNDEFINED)?;
        let abort = Abort(web_sys::AbortController::new()?);
        let headers = web_sys::Headers::new()?;
        headers.set("Accept", "application/json")?;
        headers.set("Content-Type", "application/json")?;
        let request = web_sys::RequestInit::new();
        request.set_method("POST");
        request.set_headers(&headers);
        request.set_body(&JsValue::from_str(&body.to_string()));
        request.set_signal(Some(&abort.0.signal()));
        let answer = JsFuture::from(window.fetch_with_str_and_init(path, &request)).await?;
        let answer: web_sys::Response = answer.dyn_into()?;
        let text = JsFuture::from(answer.text()?).await?;
        Ok((answer.status(), text.as_string().unwrap_or_default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::SignInFailure;

    fn failure(status: u16, body: &str) -> SignInFailure {
        SignInFailure::of(&read_answer(status, body).unwrap_err())
    }

    #[test]
    fn an_answer_reads_as_the_server_function_gives_it() {
        let user = read_answer(
            200,
            r#"{"username":"ann","user_id":"1","navidrome_status":"Offline","role":"user","rename_allowed":false,"password_change_required":true}"#,
        )
        .unwrap();
        assert_eq!(user.username, "ann");
        assert!(user.password_change_required);

        // As the server writes them.
        assert_eq!(
            failure(
                401,
                r#"{"message":"error running server function: Invalid username or password (details: None)","code":401,"data":{"ServerError":{"message":"Invalid username or password","code":401}}}"#
            ),
            SignInFailure::Credentials
        );
        assert_eq!(
            failure(
                429,
                r#"{"message":"error running server function","code":429,"data":{"ServerError":{"message":"Too many failed sign-ins for this account.","code":429,"details":{"reason":"wait","seconds":2}}}}"#
            ),
            SignInFailure::Wait(Some(2))
        );
        assert_eq!(
            failure(503, r#"{"message":"database is locked","code":503}"#),
            SignInFailure::Unavailable
        );
    }

    #[test]
    fn an_answer_that_is_not_soulbeets_keeps_its_status_and_none_of_its_words() {
        let page = "<html>upstream music.example.com</html>";
        assert_eq!(failure(429, page), SignInFailure::Wait(None));
        assert_eq!(failure(502, page), SignInFailure::Unavailable);
        assert_eq!(failure(200, page), SignInFailure::Unavailable);
        let error = read_answer(502, page).unwrap_err();
        assert!(!error.to_string().contains("upstream"), "{error}");
    }
}
