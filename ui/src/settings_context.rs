use crate::Auth;
use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;

#[derive(PartialEq, Clone, Copy, Debug, Default)]
pub enum SearchType {
    #[default]
    Album,
    Track,
}

impl SearchType {
    pub fn as_str(&self) -> &'static str {
        match self {
            SearchType::Album => "album",
            SearchType::Track => "track",
        }
    }
}

impl From<&str> for SearchType {
    fn from(s: &str) -> Self {
        match s {
            "track" => SearchType::Track,
            _ => SearchType::Album,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SettingsLoadState {
    Idle,
    Loading(String),
    Loaded(String),
}

/// Shared live discovery progress pushed over WebSocket so `ui` components (like
/// `DiscoveryOverview`) consume pushed progress and skip polling while WS is connected.
#[derive(Clone, Copy, Debug)]
pub struct LiveDiscoverySync {
    pub progress: Signal<Option<shared::navidrome::DiscoveryProgress>>,
    pub ws_connected: Signal<bool>,
}

/// Settings context that provides access to user settings throughout the app.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    state: Signal<Option<UserSettings>>,
    loaded: Signal<bool>,
    auth: Option<Auth>,
    load_state: Option<Signal<SettingsLoadState>>,
    fetch_generation: Option<Signal<u64>>,
}

impl Settings {
    pub fn new(state: Signal<Option<UserSettings>>, loaded: Signal<bool>) -> Self {
        Self {
            state,
            loaded,
            auth: None,
            load_state: None,
            fetch_generation: None,
        }
    }

    pub fn with_auth(mut self, auth: Option<Auth>) -> Self {
        self.auth = auth;
        self
    }

    fn with_load_state(mut self, load_state: Signal<SettingsLoadState>) -> Self {
        self.load_state = Some(load_state);
        self
    }

    fn with_fetch_generation(mut self, fetch_generation: Signal<u64>) -> Self {
        self.fetch_generation = Some(fetch_generation);
        self
    }

    /// Silently revalidates settings from the server without resetting `loaded` or clearing
    /// current state, and writes only when the fetched settings differ.
    pub fn refresh_silently(&self) {
        let auth = self.auth;
        let expected_user = auth.and_then(|a| a.peek_user_id());
        if auth.is_some() && expected_user.is_none() {
            return;
        }
        let generation = self.fetch_generation.map(|mut fg| {
            let next = fg.peek().wrapping_add(1);
            fg.set(next);
            next
        });
        let mut state_sig = self.state;
        let fetch_gen_sig = self.fetch_generation;
        spawn(async move {
            let result = match auth {
                Some(a) => a.call(api::get_user_settings()).await,
                None => api::get_user_settings().await,
            };
            if let (Some(fg), Some(expected_gen)) = (fetch_gen_sig, generation) {
                if *fg.peek() != expected_gen {
                    return;
                }
            }
            if let (Some(a), Some(ref uid)) = (auth, expected_user) {
                if a.peek_user_id().as_deref() != Some(uid.as_str()) {
                    return;
                }
            }
            if let Ok(settings) = result {
                if state_sig.peek().as_ref() != Some(&settings) {
                    state_sig.set(Some(settings));
                }
            }
        });
    }

    /// Get the current user settings, if loaded.
    pub fn get(&self) -> Option<UserSettings> {
        self.state.read().clone()
    }

    /// Check if settings have finished loading.
    ///
    /// When an `Auth` context is attached, this returns `false` while logged out
    /// or while the authenticated user's settings fetch is still in flight, and
    /// returns `true` once the fetch completes (either with settings or a terminal
    /// non-401 error).
    pub fn is_loaded(&self) -> bool {
        if !*self.loaded.read() {
            return false;
        }
        if let Some(auth) = self.auth {
            let Some(current_user) = auth.user_id() else {
                return false;
            };
            if let Some(load_state) = self.load_state {
                return matches!(
                    &*load_state.read(),
                    SettingsLoadState::Loaded(uid) if uid == &current_user
                );
            }
        }
        true
    }

    /// Check if settings are still loading (inverse of is_loaded for convenience).
    pub fn is_loading(&self) -> bool {
        !self.is_loaded()
    }

    /// Get the last used search type.
    pub fn last_search_type(&self) -> SearchType {
        self.state
            .read()
            .as_ref()
            .and_then(|s| s.last_search_type.as_deref())
            .map(SearchType::from)
            .unwrap_or_default()
    }

    /// Update settings (call after successful API update).
    pub fn set(&mut self, settings: UserSettings) {
        self.state.set(Some(settings));
    }

    /// Update settings on the server and refresh local state.
    pub async fn update(
        &mut self,
        update: UpdateUserSettings,
    ) -> Result<UserSettings, ServerFnError> {
        let result = match self.auth {
            Some(auth) => auth.call(api::update_user_settings(update)).await?,
            None => api::update_user_settings(update).await?,
        };
        self.state.set(Some(result.clone()));
        Ok(result)
    }

    /// Convenience method to update just the last search type.
    pub async fn set_last_search_type(
        &mut self,
        search_type: SearchType,
    ) -> Result<(), ServerFnError> {
        let update = UpdateUserSettings {
            last_search_type: Some(search_type.as_str().to_string()),
            ..Default::default()
        };
        self.update(update).await?;
        Ok(())
    }
}

/// Hook to access the settings context.
pub fn use_settings() -> Settings {
    use_context::<Settings>()
}

/// Provider component that loads settings and makes them available via context.
/// Tracks the authenticated user so logout resets cleanly and logging back in
/// never exposes a stale `loaded == true` state while settings are still loading.
#[component]
pub fn SettingsProvider(children: Element) -> Element {
    let auth = try_use_context::<Auth>();

    let mut settings_state = use_signal(|| None::<UserSettings>);
    let mut loaded_signal = use_signal(|| false);
    let mut load_state = use_signal(|| SettingsLoadState::Idle);
    let mut fetch_generation = use_signal(|| 0u64);

    use_effect(move || {
        let Some(auth) = auth else {
            settings_state.set(None);
            load_state.set(SettingsLoadState::Idle);
            loaded_signal.set(true);
            return;
        };

        let Some(user_id) = auth.user_id() else {
            fetch_generation.with_mut(|g| *g = g.wrapping_add(1));
            settings_state.set(None);
            load_state.set(SettingsLoadState::Idle);
            loaded_signal.set(false);
            return;
        };

        let already_active = matches!(
            &*load_state.peek(),
            SettingsLoadState::Loading(uid) | SettingsLoadState::Loaded(uid) if uid == &user_id
        );
        if already_active {
            return;
        }

        let generation = {
            let mut g = fetch_generation.write();
            *g = g.wrapping_add(1);
            *g
        };
        settings_state.set(None);
        loaded_signal.set(false);
        load_state.set(SettingsLoadState::Loading(user_id.clone()));

        spawn(async move {
            let result = auth.call(api::get_user_settings()).await;
            if *fetch_generation.peek() != generation {
                return;
            }
            if auth.peek_user_id().as_deref() != Some(user_id.as_str()) {
                return;
            }
            match result {
                Ok(settings) => {
                    settings_state.set(Some(settings));
                }
                Err(_) => {
                    settings_state.set(None);
                }
            }
            load_state.set(SettingsLoadState::Loaded(user_id));
            loaded_signal.set(true);
        });
    });

    use_context_provider(|| {
        Settings::new(settings_state, loaded_signal)
            .with_auth(auth)
            .with_load_state(load_state)
            .with_fetch_generation(fetch_generation)
    });

    rsx! { {children} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use api::auth::AuthResponse;

    fn auth_response(user_id: &str) -> AuthResponse {
        AuthResponse {
            username: format!("user-{user_id}"),
            user_id: user_id.to_string(),
            navidrome_status: Default::default(),
            role: Default::default(),
            rename_allowed: false,
            password_change_required: false,
        }
    }

    #[test]
    fn settings_provider_mounts_safely_without_auth_context() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                SettingsProvider {
                    span { "ok" }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("ok"), "{html}");
    }

    #[test]
    fn settings_is_loaded_stays_false_across_logout_and_relogin_until_user_fetch_completes() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let mut auth_signal = Signal::new(None::<AuthResponse>);
            let mut auth = Auth::new(auth_signal);
            let mut state = Signal::new(None::<UserSettings>);
            let mut loaded = Signal::new(false);
            let mut load_state = Signal::new(SettingsLoadState::Idle);

            let settings = Settings::new(state, loaded)
                .with_auth(Some(auth))
                .with_load_state(load_state);

            // Logged out: not loaded.
            assert!(!settings.is_loaded());

            // Login starts: fetch in flight for u1 -> still not loaded.
            auth.login(auth_response("u1"));
            load_state.set(SettingsLoadState::Loading("u1".to_string()));
            assert!(!settings.is_loaded());

            // Fetch completes for u1 -> loaded.
            state.set(Some(UserSettings::default()));
            load_state.set(SettingsLoadState::Loaded("u1".to_string()));
            loaded.set(true);
            assert!(settings.is_loaded());

            // Non-user auth mutation (e.g. navidrome status) keeps u1 loaded.
            auth.set_navidrome_status(shared::system::NavidromeStatus::Connected);
            assert!(settings.is_loaded());

            // Logout immediately makes is_loaded() false even before effect clears signals.
            auth_signal.set(None);
            assert!(!settings.is_loaded());

            // Logout effect resets state cleanly.
            state.set(None);
            load_state.set(SettingsLoadState::Idle);
            loaded.set(false);
            assert!(!settings.is_loaded());

            // Re-login as u1 while fetch is still in flight -> must NOT report loaded.
            auth.login(auth_response("u1"));
            load_state.set(SettingsLoadState::Loading("u1".to_string()));
            assert!(!settings.is_loaded());

            // Terminal error completion for u1 still marks loaded so UI does not hang.
            state.set(None);
            load_state.set(SettingsLoadState::Loaded("u1".to_string()));
            loaded.set(true);
            assert!(settings.is_loaded());

            // Direct user switch from u1 to u2 immediately reports not loaded.
            auth.login(auth_response("u2"));
            assert!(!settings.is_loaded());

            // Once u2 finishes loading, is_loaded() becomes true again.
            load_state.set(SettingsLoadState::Loaded("u2".to_string()));
            assert!(settings.is_loaded());
        });
    }
}
