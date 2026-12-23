use api::auth::AuthResponse;
use dioxus::fullstack::RequestError;
use dioxus::prelude::*;

use crate::forget_transfers;

#[cfg(target_arch = "wasm32")]
const LOGGED_OUT_STORAGE_KEY: &str = "soulbeet_logged_out";

fn read_logged_out_flag() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.session_storage().ok().flatten())
            .and_then(|s| s.get_item(LOGGED_OUT_STORAGE_KEY).ok().flatten())
            .as_deref()
            == Some("1")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

fn write_logged_out_flag(logged_out: bool) {
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.session_storage().ok().flatten()) {
            if logged_out {
                let _ = storage.set_item(LOGGED_OUT_STORAGE_KEY, "1");
            } else {
                let _ = storage.remove_item(LOGGED_OUT_STORAGE_KEY);
            }
        }
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = logged_out;
    }
}

/// Every request names the account this page stands for, so that the server refuses one that would
/// land with whoever signed in since in another tab.
fn name_account_in_requests(user_id: Option<&str>) {
    #[cfg(target_arch = "wasm32")]
    {
        use dioxus::fullstack::{set_request_headers, HeaderMap, HeaderValue};
        let named = user_id.and_then(|id| HeaderValue::from_str(id).ok());
        let header = |value| (dioxus::fullstack::http::HeaderName::from_static(api::ACCOUNT_HEADER), value);
        set_request_headers(HeaderMap::from_iter(named.map(header)));
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = user_id;
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Auth {
    state: Signal<Option<AuthResponse>>,
    logged_out: Signal<bool>,
    /// The server stopped accepting a session that was in use here.
    ended: Signal<bool>,
    generation: Signal<u64>,
    /// Who was signed in last, also while nobody is.
    last_user: Signal<Option<String>>,
}

impl Auth {
    pub fn new(state: Signal<Option<AuthResponse>>) -> Self {
        Self {
            state,
            logged_out: Signal::new(read_logged_out_flag()),
            ended: Signal::new(false),
            generation: Signal::new(0),
            last_user: Signal::new(state.peek().as_ref().map(|user| user.user_id.clone())),
        }
    }

    fn set_logged_out(&mut self, value: bool) {
        self.logged_out.set(value);
        write_logged_out_flag(value);
    }

    fn replace_session(&mut self, response: Option<AuthResponse>) {
        self.generation.with_mut(|g| *g = g.wrapping_add(1));
        let user = response.as_ref().map(|user| user.user_id.clone());
        name_account_in_requests(user.as_deref());
        self.state.set(response);
        // Whoever comes back to a session that ended goes on where they were.
        if user.is_some() && *self.last_user.peek() != user {
            let had_another = self.last_user.replace(user).is_some();
            if had_another {
                forget_transfers();
            }
        }
    }

    pub(crate) fn session_generation(&self) -> u64 {
        *self.generation.read()
    }

    pub(crate) fn peek_session_generation(&self) -> u64 {
        *self.generation.peek()
    }

    /// Synchronizes the initial server session probe result on app boot.
    /// Clears any previous explicit sign-out flag if a valid session exists.
    pub fn sync_initial(&mut self, response: Option<AuthResponse>) {
        if response.is_some() {
            self.set_logged_out(false);
        }
        self.replace_session(response);
    }

    pub fn login(&mut self, response: AuthResponse) {
        self.set_logged_out(false);
        self.ended.set(false);
        self.replace_session(Some(response));
    }

    /// Follows a change of the account's Navidrome connection made while
    /// signed in.
    pub fn set_navidrome_status(&mut self, status: shared::system::NavidromeStatus) {
        if let Some(state) = self.state.write().as_mut() {
            state.navidrome_status = status;
        }
    }

    /// Follows a change of the account's role, so that nothing of the administration stays open
    /// for somebody who may no longer use it.
    pub fn set_role(&mut self, role: api::auth::Role) {
        if let Some(state) = self.state.write().as_mut() {
            state.role = role;
        }
    }

    /// Signs out on the server, then here. When the server could not end
    /// the session, its token still works, so the user stays signed in here
    /// too and the error is returned for display.
    pub async fn logout(&mut self) -> Result<(), ServerFnError> {
        let session = self.peek_session_generation();
        let result = self.call(api::logout()).await;
        if self.peek_session_generation() != session {
            return result;
        }
        self.signed_out(result)
    }

    fn signed_out(&mut self, server: Result<(), ServerFnError>) -> Result<(), ServerFnError> {
        server?;
        self.set_logged_out(true);
        self.ended.set(false);
        self.replace_session(None);
        forget_transfers();
        Ok(())
    }

    /// True after the user explicitly clicked Sign out until they sign back in,
    /// preventing automatic reverse-proxy login from creating a sign-out loop.
    pub fn explicitly_logged_out(&self) -> bool {
        *self.logged_out.read()
    }

    /// True once the server ended the session on its own, until the next
    /// sign-in. Never after Sign out.
    pub fn session_ended(&self) -> bool {
        *self.ended.read()
    }

    /// Check if a server error is an authentication error.
    /// If it is, logs the user out locally.
    /// Returns true if the error was handled (user logged out), false otherwise.
    pub fn handle_error(&mut self, error: &ServerFnError) -> bool {
        if matches!(
            error,
            ServerFnError::ServerError { code: 401, .. }
                | ServerFnError::Request(dioxus::fullstack::RequestError::Status(_, 401))
        ) {
            if self.state.peek().is_some() {
                self.ended.set(true);
            }
            self.replace_session(None);
            return true;
        }
        false
    }

    /// Asks whose browser this is, and becomes the page of that account. False when nobody told.
    pub async fn follow_browser(mut self) -> bool {
        let session = self.peek_session_generation();
        let answer = api::get_current_user().await;
        if self.peek_session_generation() == session {
            self.belongs_to(&answer);
        }
        answer.is_ok()
    }

    fn belongs_to(&mut self, answer: &Result<Option<AuthResponse>, ServerFnError>) {
        match answer {
            Ok(Some(user)) => {
                if self.peek_user_id().is_some_and(|here| here != user.user_id) {
                    self.login(user.clone());
                }
            }
            Ok(None) => {}
            Err(error) => {
                self.handle_error(error);
            }
        }
    }

    /// Wraps a server function call to automatically handle authentication errors. When the browser
    /// belongs to another account by now, whoever asked never hears of it: the page starts afresh,
    /// and no second step of theirs may go out in the name of the other account.
    pub async fn call<T>(
        mut self,
        fut: impl std::future::Future<Output = Result<T, ServerFnError>>,
    ) -> Result<T, ServerFnError> {
        let user = self.peek_user_id();
        let session = self.peek_session_generation();
        match fut.await {
            Ok(val) => Ok(val),
            Err(e) if api::is_account_changed(&e) => {
                if self.peek_session_generation() == session {
                    self.follow_browser().await;
                }
                if self.peek_user_id().is_some_and(|now| Some(now) != user) {
                    std::future::pending::<()>().await;
                }
                // Nobody answered this account, so nothing it asked for is settled.
                Err(RequestError::Request(e.to_string()).into())
            }
            Err(e) => {
                if self.peek_session_generation() == session {
                    self.handle_error(&e);
                }
                Err(e)
            }
        }
    }

    pub fn user_id(&self) -> Option<String> {
        self.state.read().as_ref().map(|a| a.user_id.clone())
    }

    pub fn peek_user_id(&self) -> Option<String> {
        self.state.peek().as_ref().map(|a| a.user_id.clone())
    }

    pub fn username(&self) -> Option<String> {
        self.state.read().as_ref().map(|a| a.username.clone())
    }

    pub fn is_admin(&self) -> bool {
        self.state
            .read()
            .as_ref()
            .is_some_and(|a| a.role.is_admin())
    }

    pub fn rename_allowed(&self) -> bool {
        self.state.read().as_ref().is_some_and(|a| a.rename_allowed)
    }

    pub fn is_logged_in(&self) -> bool {
        self.state.read().is_some()
    }

    /// Signed in to an account that still has the default password: the
    /// session can do nothing but choose a new one.
    pub fn password_change_required(&self) -> bool {
        self.state
            .read()
            .as_ref()
            .is_some_and(|a| a.password_change_required)
    }

    /// Follows the new password the session chose: it may do everything
    /// again.
    pub fn password_chosen(&mut self) {
        if let Some(state) = self.state.write().as_mut() {
            state.password_change_required = false;
        }
    }

    pub fn navidrome_status(&self) -> shared::system::NavidromeStatus {
        self.state
            .read()
            .as_ref()
            .map(|a| a.navidrome_status)
            .unwrap_or_default()
    }
}

pub fn use_auth() -> Auth {
    use_context::<Auth>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connecting_navidrome_updates_the_status_of_a_signed_in_user_only() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            use shared::system::NavidromeStatus;
            let mut auth = Auth::new(Signal::new(Some(AuthResponse {
                username: "ann".to_string(),
                user_id: "u1".to_string(),
                navidrome_status: NavidromeStatus::NotLinked,
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            })));
            auth.set_navidrome_status(NavidromeStatus::Connected);
            assert_eq!(auth.navidrome_status(), NavidromeStatus::Connected);

            let mut signed_out = Auth::new(Signal::new(None));
            signed_out.set_navidrome_status(NavidromeStatus::Connected);
            assert!(!signed_out.is_logged_in());
        });
    }

    fn user(id: &str) -> AuthResponse {
        AuthResponse {
            username: id.to_string(),
            user_id: id.to_string(),
            navidrome_status: Default::default(),
            role: Default::default(),
            rename_allowed: false,
            password_change_required: false,
        }
    }

    #[test]
    fn a_page_becomes_that_of_whoever_signed_in_since() {
        let dom = VirtualDom::new(|| rsx! {});
        let seen = dom.in_scope(ScopeId::ROOT, || {
            let mut auth = Auth::new(Signal::new(None));
            let mut asked = |answer| {
                auth.belongs_to(&answer);
                (auth.peek_user_id(), auth.peek_session_generation())
            };
            // Signing in is not a matter of asking.
            let nobody = asked(Ok(Some(user("ann"))));
            auth.login(user("ann"));
            let mut asked = |answer| {
                auth.belongs_to(&answer);
                (auth.peek_user_id(), auth.peek_session_generation())
            };
            let same = asked(Ok(Some(user("ann"))));
            let unheard = asked(Err(ServerFnError::new("off")));
            let other = asked(Ok(Some(user("ben"))));
            [nobody, same, unheard, other]
        });
        let [nobody, same, unheard, other] = seen;
        assert_eq!(nobody.0, None);
        assert_eq!(same.0.as_deref(), Some("ann"));
        assert_eq!(unheard, same);
        assert_eq!(other.0.as_deref(), Some("ben"));
        assert_ne!(other.1, same.1);
    }

    #[test]
    fn nobody_hears_of_a_request_that_was_refused_for_another_account() {
        let changed = || ServerFnError::ServerError {
            message: "HTTP 403: The signed-in account has changed.".into(),
            code: 403,
            details: None,
        };
        let dom = VirtualDom::new(|| rsx! {});
        let (moved_on, gone) = dom.in_scope(ScopeId::ROOT, || {
            let mut auth = Auth::new(Signal::new(None));
            auth.login(user("ann"));
            let answer_after = |mut meanwhile: Box<dyn FnMut()>| {
                let asked = auth.call(async move {
                    meanwhile();
                    Err::<(), _>(changed())
                });
                futures::FutureExt::now_or_never(asked)
            };
            let mut next = auth;
            let moved_on = answer_after(Box::new(move || next.login(user("ben"))));
            let gone = answer_after(Box::new(move || next.replace_session(None)));
            (moved_on, gone)
        });
        assert!(moved_on.is_none());
        assert!(matches!(gone, Some(Err(ServerFnError::Request(_)))));
    }

    #[test]
    fn what_was_typed_for_a_download_stays_with_the_account_that_typed_it() {
        let typed = || crate::edit_match_draft("a.flac", |draft| draft.link.clone());
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut auth = Auth::new(Signal::new(None));
            auth.login(user("ann"));
            crate::edit_match_draft("a.flac", |draft| draft.link = "typed".into());
            // A session that ends by itself takes nothing away from whoever signs in again.
            auth.replace_session(None);
            auth.login(user("ann"));
            assert_eq!(typed(), "typed");
            auth.replace_session(None);
            auth.login(user("ben"));
            assert_eq!(typed(), "");

            crate::edit_match_draft("a.flac", |draft| draft.link = "typed".into());
            auth.signed_out(Ok(())).unwrap();
            assert_eq!(typed(), "");
        });
    }

    #[test]
    fn a_failed_sign_out_keeps_the_user_signed_in() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut auth = Auth::new(Signal::new(Some(AuthResponse {
                username: "ann".to_string(),
                user_id: "u1".to_string(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            })));

            let failed = auth.signed_out(Err(ServerFnError::ServerError {
                message: "database is locked".to_string(),
                code: 500,
                details: None,
            }));
            assert!(failed.is_err());
            assert!(auth.is_logged_in());
            assert!(!auth.explicitly_logged_out());

            auth.signed_out(Ok(())).unwrap();
            assert!(!auth.is_logged_in());
            assert!(auth.explicitly_logged_out());

            // Signing back in clears the explicit sign-out flag.
            auth.login(AuthResponse {
                username: "ann".to_string(),
                user_id: "u1".to_string(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            });
            assert!(auth.is_logged_in());
            assert!(!auth.explicitly_logged_out());
        });
    }

    #[test]
    fn a_chosen_password_frees_the_session() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut auth = Auth::new(Signal::new(Some(AuthResponse {
                username: "admin".to_string(),
                user_id: "u1".to_string(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: true,
            })));
            assert!(auth.password_change_required());
            auth.password_chosen();
            assert!(!auth.password_change_required());
            assert!(auth.is_logged_in());
        });
    }

    #[test]
    fn delayed_unauthorized_reply_does_not_clear_a_new_login_for_the_same_user() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let user = AuthResponse {
                username: "ann".into(),
                user_id: "u1".into(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            };
            let mut auth = Auth::new(Signal::new(Some(user.clone())));
            let old_call = auth.call(async move {
                auth.login(user);
                Err::<(), _>(ServerFnError::ServerError {
                    message: "Unauthorized".into(),
                    code: 401,
                    details: None,
                })
            });
            assert!(futures::executor::block_on(old_call).is_err());
            assert!(auth.is_logged_in());
        });
    }

    #[test]
    fn only_a_session_the_server_ended_asks_to_continue() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let user = AuthResponse {
                username: "ann".into(),
                user_id: "u1".into(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            };
            let unauthorized = ServerFnError::ServerError {
                message: "Unauthorized".into(),
                code: 401,
                details: None,
            };
            let mut auth = Auth::new(Signal::new(None));
            auth.handle_error(&unauthorized);
            assert!(!auth.session_ended(), "nobody was signed in");

            auth.login(user.clone());
            auth.handle_error(&unauthorized);
            assert!(auth.session_ended());

            auth.login(user);
            assert!(!auth.session_ended());

            auth.signed_out(Ok(())).unwrap();
            // A late answer to a request from before the sign-out.
            auth.handle_error(&unauthorized);
            assert!(!auth.session_ended());
        });
    }

    #[test]
    fn handle_error_clears_session_on_server_and_request_401() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let sample_user = || AuthResponse {
                username: "ann".to_string(),
                user_id: "u1".to_string(),
                navidrome_status: Default::default(),
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            };

            let mut auth = Auth::new(Signal::new(Some(sample_user())));
            assert!(auth.handle_error(&ServerFnError::ServerError {
                message: "Unauthorized".to_string(),
                code: 401,
                details: None,
            }));
            assert!(!auth.is_logged_in());

            let mut auth = Auth::new(Signal::new(Some(sample_user())));
            assert!(auth.handle_error(&ServerFnError::Request(
                dioxus::fullstack::RequestError::Status("Unauthorized".to_string(), 401)
            )));
            assert!(!auth.is_logged_in());

            let mut auth = Auth::new(Signal::new(Some(sample_user())));
            assert!(!auth.handle_error(&ServerFnError::Request(
                dioxus::fullstack::RequestError::Status("Service Unavailable".to_string(), 503)
            )));
            assert!(auth.is_logged_in());
        });
    }
}
