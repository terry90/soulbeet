use crate::use_auth;
use dioxus::prelude::*;
use shared::system::{DownloaderHealth, ImporterHealth, SystemHealth};

/// Health context that provides live backend availability throughout the app.
/// Polled in one place so components can react to it without running their own loops.
#[derive(Clone, Copy, Debug)]
pub struct Health {
    state: Signal<SystemHealth>,
    loaded: Signal<bool>,
}

impl Health {
    pub fn new(state: Signal<SystemHealth>, loaded: Signal<bool>) -> Self {
        Self { state, loaded }
    }

    /// Get the latest polled health snapshot.
    pub fn get(&self) -> SystemHealth {
        self.state.read().clone()
    }

    /// Whether the first health snapshot has completed loading for the current session.
    pub fn is_loaded(&self) -> bool {
        (self.loaded)()
    }

    /// Fetch changed provider status before the next periodic poll.
    pub fn refresh(&self, auth: crate::Auth) {
        let user = auth.peek_user_id();
        let mut health = *self;
        dioxus::core::spawn_forever(async move {
            if let Ok(value) = auth.call(api::get_system_health()).await {
                if user.is_some() && user == auth.peek_user_id() {
                    health.state.set(value);
                    health.loaded.set(true);
                }
            }
        });
    }

    pub fn navidrome_online(&self) -> bool {
        self.state.read().navidrome_online
    }

    pub fn importer(&self) -> ImporterHealth {
        self.state.read().importer.clone()
    }

    /// The last health of the download backend `id`; None while it is off or not checked yet.
    pub fn downloader(&self, id: &str) -> Option<DownloaderHealth> {
        (self.state.read().downloaders.iter())
            .find(|d| d.id == id)
            .cloned()
    }
}

/// Hook to access the health context.
pub fn use_system_health() -> Health {
    use_context::<Health>()
}

pub(crate) fn is_document_hidden() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.document())
            .map(|d| d.hidden())
            .unwrap_or(false)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Provider component that polls system health while a user is logged in.
#[component]
pub fn HealthProvider(children: Element) -> Element {
    let auth = use_auth();
    let mut state = use_signal(SystemHealth::default);
    let mut loaded = use_signal(|| false);

    let mut last_user_id = use_signal(|| auth.peek_user_id());
    let mut last_navidrome_status = use_signal(|| auth.navidrome_status());

    let mut poll = use_future(move || async move {
        loop {
            if let Some(req_uid) = auth.peek_user_id() {
                if !*loaded.peek() || !is_document_hidden() {
                    if let Ok(health) = auth.call(api::get_system_health()).await {
                        if auth.peek_user_id().as_deref() == Some(req_uid.as_str()) {
                            state.set(health);
                            loaded.set(true);
                        }
                    }
                }
            }
            crate::sleep_ms(10_000).await;
        }
    });

    // React to login, logout, user switch, and Navidrome status transitions without
    // issuing a duplicate initial fetch on a logged-in mount.
    use_effect(move || {
        let current_uid = auth.user_id();
        let current_nav = auth.navidrome_status();
        let prev_uid = last_user_id.peek().clone();
        let prev_nav = *last_navidrome_status.peek();
        if current_uid == prev_uid && current_nav == prev_nav {
            return;
        }
        last_user_id.set(current_uid.clone());
        last_navidrome_status.set(current_nav);
        if current_uid != prev_uid {
            state.set(SystemHealth::default());
            loaded.set(false);
        }
        if current_uid.is_some() {
            poll.restart();
        }
    });

    use_context_provider(|| Health { state, loaded });

    rsx! { {children} }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn health_is_loaded_tracks_loaded_signal() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let state = Signal::new(SystemHealth::default());
            let mut loaded = Signal::new(false);
            let health = Health::new(state, loaded);

            assert!(!health.is_loaded());
            loaded.set(true);
            assert!(health.is_loaded());
            loaded.set(false);
            assert!(!health.is_loaded());
        });
    }
}
