use crate::{Auth, OneStarDeletion};
use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;
use futures::channel::{mpsc, oneshot};
use futures::StreamExt;

#[derive(Clone, Copy, PartialEq, Debug)]
enum History {
    Confirmed,
    Saving,
    AwaitingRefresh,
}

/// Whether the server answered the last time the settings were read.
#[derive(Clone, Copy, PartialEq, Debug)]
enum LastRead {
    Pending,
    Confirmed,
    Failed,
}

type SaveResult = Result<UserSettings, ServerFnError>;

enum Request {
    Refresh(u64),
    Save(Box<UpdateUserSettings>, oneshot::Sender<SaveResult>),
}

#[derive(Clone, Debug)]
struct Session {
    user_id: String,
    generation: u64,
}

impl Session {
    fn current(&self, auth: Auth) -> bool {
        auth.peek_session_generation() == self.generation
            && auth.peek_user_id().as_ref() == Some(&self.user_id)
    }
}

fn rejected() -> ServerFnError {
    ServerFnError::ServerError {
        code: api::REFUSAL_CODE,
        message: crate::components::error_display::current_translator()
            .errors_try_again()
            .to_string(),
        details: None,
    }
}

/// Bind edits to the version the listener saw, before waiting for other saves.
fn bind_update(update: &mut UpdateUserSettings, base: &UserSettings) -> Result<(), ServerFnError> {
    if !base.supports_settings_preconditions
        || update
            .expected_user_id
            .as_ref()
            .is_some_and(|id| id != &base.user_id)
    {
        return Err(rejected());
    }
    update.expected_user_id = Some(base.user_id.clone());
    if update.scrobble_discovery_previews.is_some() {
        update
            .expected_scrobble_discovery_generation
            .get_or_insert(base.scrobble_discovery_generation);
    }
    if update.discovery_profiles.is_some() {
        update
            .expected_discovery_profiles
            .get_or_insert_with(|| base.discovery_profiles.clone());
    }
    if update.discovery_track_count.is_some() {
        update
            .expected_discovery_track_count
            .get_or_insert_with(|| base.discovery_track_count.clone());
    }
    if update.discovery_lifetime_days.is_some() {
        update
            .expected_discovery_lifetime_days
            .get_or_insert_with(|| base.discovery_lifetime_days.clone());
    }
    if update.discovery_playlist_name.is_some() {
        update
            .expected_discovery_playlist_name
            .get_or_insert_with(|| base.discovery_playlist_name.clone());
    }
    Ok(())
}

/// Confirmed account settings shared by the player and the settings panels.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    state: Signal<Option<UserSettings>>,
    loaded: Signal<bool>,
    auth: Option<Auth>,
    rendered_session: Option<u64>,
    session: Signal<Option<Session>>,
    requests: Signal<Option<mpsc::UnboundedSender<Request>>>,
    fetch_generation: Signal<u64>,
    history: Signal<History>,
    last_read: Signal<LastRead>,
    /// A change of one-star deletion was sent and what the server made of it is not known yet.
    deletion_in_doubt: Signal<bool>,
}

impl Settings {
    pub fn new(state: Signal<Option<UserSettings>>, loaded: Signal<bool>) -> Self {
        Self {
            state,
            loaded,
            auth: None,
            rendered_session: None,
            session: Signal::new(None),
            requests: Signal::new(None),
            fetch_generation: Signal::new(0),
            history: Signal::new(History::Confirmed),
            last_read: Signal::new(LastRead::Confirmed),
            deletion_in_doubt: Signal::new(false),
        }
    }

    pub fn with_auth(mut self, auth: Option<Auth>) -> Self {
        self.auth = auth;
        self
    }

    fn invalidate_reads(&self) -> u64 {
        let next = self.fetch_generation.peek().wrapping_add(1);
        let mut generation = self.fetch_generation;
        generation.set(next);
        next
    }

    /// Keep confirmed settings visible during refresh. A retry after a failed
    /// initial load returns to the loading state.
    pub fn refresh_silently(&self) {
        let Some(auth) = self.auth else { return };
        if !self
            .session
            .peek()
            .as_ref()
            .is_some_and(|s| s.current(auth))
        {
            return;
        }
        if self.state.peek().is_none() {
            let mut loaded = self.loaded;
            loaded.set(false);
        }
        if *self.last_read.peek() == LastRead::Failed {
            let mut last_read = self.last_read;
            last_read.set(LastRead::Pending);
        }
        if let Some(requests) = self.requests.peek().as_ref() {
            let _ = requests.unbounded_send(Request::Refresh(self.invalidate_reads()));
        }
    }

    /// A remote change invalidates consent until this account is read again.
    pub fn refresh_history(mut self) {
        if *self.history.peek() != History::Saving {
            self.history.set(History::AwaitingRefresh);
        }
        self.refresh_silently();
    }

    pub fn get(&self) -> Option<UserSettings> {
        if !self.is_loaded() {
            return None;
        }
        self.state.read().clone()
    }

    /// A failed initial load completes with no snapshot. Callers must offer retry.
    pub fn is_loaded(&self) -> bool {
        if let Some(auth) = self.auth {
            let generation = auth.session_generation();
            let user_id = auth.user_id();
            if !self
                .session
                .read()
                .as_ref()
                .is_some_and(|s| s.generation == generation && Some(&s.user_id) == user_id.as_ref())
            {
                return false;
            }
        }
        *self.loaded.read()
    }

    pub fn is_loading(&self) -> bool {
        !self.is_loaded()
    }

    /// What the server last said about the deletion of songs rated one star.
    pub fn one_star_deletion(&self) -> OneStarDeletion {
        if !self.is_loaded() || *self.last_read.read() == LastRead::Pending {
            return OneStarDeletion::Checking;
        }
        match self.state.read().as_ref() {
            Some(s)
                if s.supports_settings_preconditions
                    && *self.last_read.read() == LastRead::Confirmed =>
            {
                OneStarDeletion::known(s.auto_delete_enabled)
            }
            _ => OneStarDeletion::Unknown,
        }
    }

    /// The same for a song that is rated now, where a change on its way may already count.
    pub fn deletion_for_rating(&self) -> OneStarDeletion {
        if *self.deletion_in_doubt.read() {
            return OneStarDeletion::Unknown;
        }
        self.one_star_deletion()
    }

    /// Playback may use only the confirmed generation for this login.
    pub fn preview_history(&self) -> Option<i64> {
        if self.auth.is_none() || !self.is_loaded() || *self.history.read() != History::Confirmed {
            return None;
        }
        let state = self.state.read();
        let s = state.as_ref()?;
        (s.supports_settings_preconditions
            && s.scrobble_discovery_previews
            && s.scrobble_discovery_generation > 0)
            .then_some(s.scrobble_discovery_generation)
    }

    fn install(
        &mut self,
        session: &Session,
        mut settings: UserSettings,
    ) -> Result<(), ServerFnError> {
        if !self.auth.is_some_and(|auth| session.current(auth)) {
            return Err(rejected());
        }
        if settings.user_id != session.user_id {
            self.state.set(None);
            return Err(rejected());
        }
        if settings.supports_settings_preconditions
            && self.state.peek().as_ref().is_some_and(|s| {
                settings.scrobble_discovery_generation < s.scrobble_discovery_generation
            })
        {
            return Err(rejected());
        }
        if *self.history.peek() == History::AwaitingRefresh {
            self.history.set(History::Confirmed);
        }
        self.last_read.set(LastRead::Confirmed);
        self.deletion_in_doubt.set(false);
        settings.playlist_repairs.clear();
        if self.state.peek().as_ref() != Some(&settings) {
            self.state.set(Some(settings));
        }
        Ok(())
    }

    fn fetch(mut self, auth: Auth, session: Session, generation: u64) {
        spawn(async move {
            if !session.current(auth) || *self.fetch_generation.peek() != generation {
                return;
            }
            let result = auth.call(api::get_user_settings()).await;
            if !session.current(auth) || *self.fetch_generation.peek() != generation {
                return;
            }
            let read = result.and_then(|settings| self.install(&session, settings));
            if read.is_err() {
                self.last_read.set(LastRead::Failed);
            }
            if !*self.loaded.peek() {
                self.loaded.set(true);
            }
        });
    }

    async fn save<F: std::future::Future<Output = SaveResult>>(
        &mut self,
        session: &Session,
        mut update: UpdateUserSettings,
        submit: impl FnOnce(UpdateUserSettings) -> F,
    ) -> SaveResult {
        let base = self.state.peek().clone().ok_or_else(rejected)?;
        if !base.supports_settings_preconditions || base.user_id != session.user_id {
            return Err(rejected());
        }
        if update.scrobble_discovery_previews.is_some()
            && update.expected_scrobble_discovery_generation
                != Some(base.scrobble_discovery_generation)
        {
            return Err(rejected());
        }
        if !update.retain_changes(&base) {
            return Ok(base);
        }
        if update.endless_enabled.is_some() {
            update
                .expected_endless_enabled
                .get_or_insert(base.endless_enabled);
        }
        if update.endless_feel.is_some() {
            update
                .expected_endless_feel
                .get_or_insert_with(|| base.endless_feel.clone());
        }
        if update.endless_batch_size.is_some() {
            update
                .expected_endless_batch_size
                .get_or_insert(base.endless_batch_size);
        }
        if update.endless_trigger_remaining.is_some() {
            update
                .expected_endless_trigger_remaining
                .get_or_insert(base.endless_trigger_remaining);
        }
        if update.endless_include_discovery.is_some() {
            update
                .expected_endless_include_discovery
                .get_or_insert(base.endless_include_discovery);
        }
        self.invalidate_reads();
        let history = update.scrobble_discovery_previews;
        if update.auto_delete_enabled.is_some() {
            self.deletion_in_doubt.set(true);
        }
        let saved = submit(update).await?;
        if history.is_some_and(|enabled| {
            !saved.supports_settings_preconditions
                || saved.scrobble_discovery_previews != enabled
                || base.scrobble_discovery_generation.checked_add(1)
                    != Some(saved.scrobble_discovery_generation)
        }) {
            return Err(rejected());
        }
        self.install(session, saved.clone())?;
        Ok(saved)
    }

    /// Writes belong to the provider, so closing the editor cannot cancel a save.
    fn start_session(mut self, auth: Auth, user_id: String, generation: u64) {
        let (requests, mut queue) = mpsc::unbounded();
        let session = Session {
            user_id,
            generation,
        };
        self.session.set(Some(session.clone()));
        self.requests.set(Some(requests));
        self.refresh_silently();
        spawn(async move {
            while let Some(request) = queue.next().await {
                if !session.current(auth) {
                    break;
                }
                match request {
                    Request::Refresh(generation) => self.fetch(auth, session.clone(), generation),
                    Request::Save(update, reply) => {
                        let history = update.scrobble_discovery_previews.is_some();
                        let result = self
                            .save(&session, *update, move |update| async move {
                                auth.call(api::update_user_settings(update)).await
                            })
                            .await;
                        if !session.current(auth) {
                            break;
                        }
                        if history {
                            self.history.set(if result.is_ok() {
                                History::Confirmed
                            } else {
                                History::AwaitingRefresh
                            });
                        }
                        if result.is_err() {
                            self.refresh_silently();
                        }
                        let _ = reply.send(result);
                    }
                }
            }
        });
    }

    pub async fn update(&mut self, mut update: UpdateUserSettings) -> SaveResult {
        let auth = self.auth.ok_or_else(rejected)?;
        let session = self
            .session
            .peek()
            .clone()
            .filter(|s| {
                s.current(auth)
                    && self
                        .rendered_session
                        .is_none_or(|generation| generation == s.generation)
            })
            .ok_or_else(rejected)?;
        let base = self.state.peek().clone().ok_or_else(rejected)?;
        bind_update(&mut update, &base)?;
        let history = update.scrobble_discovery_previews.is_some();
        if history && *self.history.peek() == History::Saving {
            return Err(rejected());
        }
        let (reply, result) = oneshot::channel();
        self.requests
            .peek()
            .as_ref()
            .ok_or_else(rejected)?
            .unbounded_send(Request::Save(Box::new(update), reply))
            .map_err(|_| rejected())?;
        if history {
            self.history.set(History::Saving);
        }
        let saved = result.await.map_err(|_| rejected())?;
        if !session.current(auth) {
            return Err(rejected());
        }
        saved
    }
}

pub fn use_settings() -> Settings {
    let mut settings = use_context::<Settings>();
    // A callback that first runs after a login change still belongs to the old screen.
    settings.rendered_session = settings.auth.map(|auth| auth.session_generation());
    settings
}

#[component]
pub fn SettingsProvider(children: Element) -> Element {
    let auth = try_use_context::<Auth>();
    let mut settings = use_context_provider(|| {
        Settings::new(Signal::new(None), Signal::new(auth.is_none())).with_auth(auth)
    });
    use_effect(move || {
        let Some(auth) = auth else { return };
        let generation = auth.session_generation();
        let user_id = auth.user_id();
        if settings
            .session
            .peek()
            .as_ref()
            .is_some_and(|s| s.current(auth))
        {
            return;
        }
        settings.session.set(None);
        settings.requests.set(None);
        settings.state.set(None);
        settings.loaded.set(false);
        settings.history.set(History::Confirmed);
        settings.last_read.set(LastRead::Confirmed);
        settings.deletion_in_doubt.set(false);
        if let Some(user_id) = user_id {
            settings.start_session(auth, user_id, generation);
        }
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

    fn signed_in() -> (Settings, Auth, Session) {
        let auth = Auth::new(Signal::new(Some(auth_response("u1"))));
        let session = Session {
            user_id: "u1".into(),
            generation: auth.peek_session_generation(),
        };
        let mut settings = Settings::new(
            Signal::new(Some(UserSettings::defaults("u1"))),
            Signal::new(true),
        )
        .with_auth(Some(auth));
        settings.session.set(Some(session.clone()));
        (settings, auth, session)
    }

    #[test]
    fn settings_is_loaded_stays_false_across_logout_and_relogin_until_user_fetch_completes() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, mut auth, mut session) = signed_in();
            auth.set_navidrome_status(shared::system::NavidromeStatus::Connected);
            assert!(settings.is_loaded());
            auth.sync_initial(None);
            assert!(settings.is_loading());
            assert!(settings.get().is_none());

            auth.login(auth_response("u1"));
            assert!(settings.is_loading());
            assert!(settings
                .install(&session, UserSettings::defaults("u1"))
                .is_err());
            session.generation = auth.peek_session_generation();
            settings.loaded.set(false);
            settings.state.set(None);
            settings.session.set(Some(session));
            assert!(settings.is_loading());
            // A terminal load failure lets the screen show retry, with no editable defaults.
            settings.loaded.set(true);
            assert!(settings.is_loaded());
            assert!(settings.get().is_none());

            auth.login(auth_response("u2"));
            assert!(!settings.is_loaded());
        });
    }

    #[test]
    fn only_a_confirmed_current_generation_can_count_plays() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, mut auth, session) = signed_in();
            let mut user = UserSettings::defaults("u1");
            user.scrobble_discovery_previews = true;
            settings.install(&session, user.clone()).unwrap();
            assert_eq!(settings.preview_history(), None);
            user.scrobble_discovery_generation = 3;
            settings.install(&session, user.clone()).unwrap();
            assert_eq!(settings.preview_history(), Some(3));
            settings.refresh_history();
            assert_eq!(settings.preview_history(), None);
            let mut stale = user.clone();
            stale.scrobble_discovery_generation = 1;
            assert!(settings.install(&session, stale).is_err());
            assert_eq!(settings.preview_history(), None);
            settings.install(&session, user).unwrap();
            assert_eq!(settings.preview_history(), Some(3));
            auth.login(auth_response("u2"));
            assert_eq!(settings.preview_history(), None);
            assert!(settings.get().is_none());
        });
    }

    #[test]
    fn stale_owner_unsupported_server_and_changed_cookie_fail_closed() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, _, session) = signed_in();
            let mut change = UpdateUserSettings {
                scrobble_discovery_previews: Some(true),
                expected_user_id: Some("u2".into()),
                ..Default::default()
            };
            assert!(bind_update(&mut change, &settings.get().unwrap()).is_err());
            change.expected_user_id = None;
            assert!(bind_update(&mut change, &UserSettings::default()).is_err());
            assert!(settings
                .install(&session, UserSettings::defaults("u2"))
                .is_err());
            assert!(settings.get().is_none());
        });
    }

    #[test]
    fn saves_are_sparse_and_invalidate_old_reads_only_for_real_changes() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, _, session) = signed_in();
            let mut change = UpdateUserSettings {
                endless_enabled: Some(true),
                endless_batch_size: Some(9),
                ..Default::default()
            };
            bind_update(&mut change, &settings.get().unwrap()).unwrap();
            let old_read = settings.invalidate_reads();
            let result = futures::executor::block_on(settings.save(
                &session,
                change.clone(),
                |sent| async move {
                    assert_eq!(sent.expected_user_id.as_deref(), Some("u1"));
                    assert_eq!(sent.endless_enabled, None);
                    assert_eq!(sent.expected_endless_enabled, None);
                    assert_eq!(sent.expected_endless_batch_size, Some(5));
                    assert_eq!(sent.endless_batch_size, Some(9));
                    Ok(UserSettings {
                        endless_batch_size: 9,
                        ..UserSettings::defaults("u1")
                    })
                },
            ))
            .unwrap();
            let next_read = *settings.fetch_generation.peek();
            assert_ne!(old_read, next_read);
            let repeated =
                futures::executor::block_on(settings.save(&session, change, |_| async {
                    panic!("an unchanged setting must not be sent")
                }))
                .unwrap();
            assert_eq!(repeated, result);
            assert_eq!(*settings.fetch_generation.peek(), next_read);
        });
    }

    #[test]
    fn one_star_deletion_is_off_only_while_the_server_says_so() {
        use OneStarDeletion::*;
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, _, session) = signed_in();
            let user = |on| UserSettings {
                auto_delete_enabled: on,
                ..UserSettings::defaults("u1")
            };
            settings.loaded.set(false);
            assert_eq!(settings.one_star_deletion(), Checking);
            settings.loaded.set(true);
            assert_eq!(settings.one_star_deletion(), Off);
            settings.install(&session, user(true)).unwrap();
            assert_eq!(settings.one_star_deletion(), On);

            settings.install(&session, user(false)).unwrap();
            settings.last_read.set(LastRead::Failed);
            assert_eq!(settings.one_star_deletion(), Unknown, "a failed read");
            settings.refresh_silently();
            assert_eq!(settings.one_star_deletion(), Checking, "asked again");
            settings.install(&session, user(false)).unwrap();
            assert_eq!(settings.one_star_deletion(), Off);

            let mut old = user(false);
            old.supports_settings_preconditions = false;
            settings.install(&session, old).unwrap();
            assert_eq!(settings.one_star_deletion(), Unknown, "an old server");
            settings.state.set(None);
            assert_eq!(settings.one_star_deletion(), Unknown, "never read");
        });
    }

    #[test]
    fn a_song_rated_while_the_switch_is_saved_counts_with_both_answers() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, _, session) = signed_in();
            let change = UpdateUserSettings {
                auto_delete_enabled: Some(true),
                ..Default::default()
            };
            let seen = settings;
            let refused = futures::executor::block_on(settings.save(
                &session,
                change.clone(),
                |sent| async move {
                    assert_eq!(
                        serde_json::to_value(&sent)
                            .unwrap()
                            .as_object()
                            .unwrap()
                            .iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, _)| k.as_str())
                            .collect::<Vec<_>>(),
                        ["auto_delete_enabled"],
                        "nothing else is written"
                    );
                    assert_eq!(seen.one_star_deletion(), OneStarDeletion::Off);
                    assert_eq!(seen.deletion_for_rating(), OneStarDeletion::Unknown);
                    Err(rejected())
                },
            ));
            assert!(refused.is_err());
            assert_eq!(settings.one_star_deletion(), OneStarDeletion::Off);
            assert_eq!(
                settings.deletion_for_rating(),
                OneStarDeletion::Unknown,
                "the server may have saved it before the connection was lost"
            );
            settings
                .install(&session, UserSettings::defaults("u1"))
                .unwrap();
            assert_eq!(settings.deletion_for_rating(), OneStarDeletion::Off);
        });
    }

    #[test]
    fn late_save_reply_cannot_cross_a_relogin_or_send_stale_consent() {
        let dom = VirtualDom::new(|| rsx! {});
        dom.in_scope(ScopeId::ROOT, || {
            let (mut settings, mut auth, session) = signed_in();
            let mut change = UpdateUserSettings {
                scrobble_discovery_previews: Some(true),
                ..Default::default()
            };
            bind_update(&mut change, &settings.get().unwrap()).unwrap();
            assert_eq!(change.expected_scrobble_discovery_generation, Some(0));
            let mut current = UserSettings::defaults("u1");
            current.scrobble_discovery_generation = 2;
            settings.install(&session, current).unwrap();
            let stale =
                futures::executor::block_on(settings.save(&session, change.clone(), |_| async {
                    panic!("a stale opt-in must not be retried")
                }));
            assert!(stale.is_err());
            change.expected_scrobble_discovery_generation = Some(2);
            let late =
                futures::executor::block_on(settings.save(&session, change, |_| async move {
                    auth.login(auth_response("u1"));
                    Ok(UserSettings {
                        scrobble_discovery_previews: true,
                        scrobble_discovery_generation: 3,
                        ..UserSettings::defaults("u1")
                    })
                }));
            assert!(late.is_err());
            assert!(settings.get().is_none());
        });
    }
}
