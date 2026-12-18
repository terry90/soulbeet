use std::fmt::Display;
use std::future::Future;
use std::ops::RangeInclusive;
use std::str::FromStr;

use api::{UpdateUserSettings, UserSettings};
use dioxus::prelude::*;

use crate::auth::Auth;

/// Where a settings panel's inputs save: `stored` holds the settings the panel loaded, `error`
/// shows why a save failed, `saved` optionally displays non-blocking save confirmation, and
/// `auth` routes server calls so 401s log the user out cleanly.
#[derive(Clone, Copy)]
pub(super) struct SettingSaver {
    pub(super) stored: Resource<Result<UserSettings, ServerFnError>>,
    pub(super) error: Signal<String>,
    pub(super) saved: Option<Signal<String>>,
    pub(super) auth: Option<Auth>,
}

impl SettingSaver {
    /// Attach a status signal that shows `"Saved"` after a successful save and clears on failure.
    pub(super) fn with_saved(mut self, saved: Signal<String>) -> Self {
        self.saved = Some(saved);
        self
    }

    /// Route save/reload RPC calls through `Auth::call` so 401 session expiry logs out cleanly.
    pub(super) fn with_auth(mut self, auth: Auth) -> Self {
        self.auth = Some(auth);
        self
    }

    /// save_setting with the server's own save and load.
    pub(super) async fn save(
        self,
        change: Result<UpdateUserSettings, String>,
        show: impl FnOnce(&UserSettings),
    ) {
        self.save_with_callback(change, show, None).await;
    }

    /// Like [`Self::save`], but invokes `on_saved` ONLY when `api::update_user_settings` succeeds
    /// (never after a refusal/error reload).
    pub(super) async fn save_with_callback(
        self,
        change: Result<UpdateUserSettings, String>,
        show: impl FnOnce(&UserSettings),
        on_saved: Option<EventHandler<()>>,
    ) {
        let auth = self.auth;
        let ok = save_setting_with_feedback(
            self.stored,
            self.error,
            self.saved,
            change,
            move |req| async move {
                match auth {
                    Some(auth) => auth.call(api::update_user_settings(req)).await,
                    None => api::update_user_settings(req).await,
                }
            },
            move || async move {
                match auth {
                    Some(auth) => auth.call(api::get_user_settings()).await,
                    None => api::get_user_settings().await,
                }
            },
            show,
        )
        .await;
        if ok {
            if let Some(cb) = on_saved {
                cb.call(());
            }
        }
    }
}

/// Saves a change made in one settings input, then has `show` put what the server holds into
/// that input only: the saved settings, or after a refusal the stored ones loaded again, with the
/// reason in `error`. Only that input is refilled, so a reply never overwrites another field the
/// user is typing in. When the stored settings cannot be loaded, `stored` takes that error and
/// the panel shows its load error. A change that could not be read (`Err`) is not sent.
#[cfg(test)]
pub(super) async fn save_setting<S, L>(
    stored: Resource<Result<UserSettings, ServerFnError>>,
    error: Signal<String>,
    change: Result<UpdateUserSettings, String>,
    save: impl FnOnce(UpdateUserSettings) -> S,
    load: impl FnOnce() -> L,
    show: impl FnOnce(&UserSettings),
) where
    S: Future<Output = Result<UserSettings, ServerFnError>>,
    L: Future<Output = Result<UserSettings, ServerFnError>>,
{
    let _ = save_setting_with_feedback(stored, error, None, change, save, load, show).await;
}

/// Same as [`save_setting`], optionally updating `saved_notice` with `"Saved"` on success and
/// clearing it synchronously before saving and on failure. Returns `true` only when `save`
/// succeeded, so post-save callbacks never fire after a refusal or reload.
pub(super) async fn save_setting_with_feedback<S, L>(
    mut stored: Resource<Result<UserSettings, ServerFnError>>,
    mut error: Signal<String>,
    mut saved_notice: Option<Signal<String>>,
    change: Result<UpdateUserSettings, String>,
    save: impl FnOnce(UpdateUserSettings) -> S,
    load: impl FnOnce() -> L,
    show: impl FnOnce(&UserSettings),
) -> bool
where
    S: Future<Output = Result<UserSettings, ServerFnError>>,
    L: Future<Output = Result<UserSettings, ServerFnError>>,
{
    if let Some(ref mut notice) = saved_notice {
        notice.set(String::new());
    }
    let saved = match change {
        Ok(change) => save(change).await.map_err(|e| crate::friendly_error(&e)),
        Err(unreadable) => Err(unreadable),
    };
    match saved {
        Ok(settings) => {
            error.set(String::new());
            if let Some(ref mut notice) = saved_notice {
                notice.set(crate::components::error_display::current_translator().settings_saved().to_string());
            }
            show(&settings);
            true
        }
        Err(why) => {
            if let Some(ref mut notice) = saved_notice {
                notice.set(String::new());
            }
            error.set(why);
            match load().await {
                Ok(settings) => show(&settings),
                Err(e) => stored.set(Some(Err(e))),
            }
            false
        }
    }
}

/// The number typed in a field that takes `range`, or why it cannot be saved. An empty field or
/// one holding anything else is refused, never saved as some default.
pub(super) fn typed_number<T>(text: &str, what: &str, range: RangeInclusive<T>) -> Result<T, String>
where
    T: FromStr + PartialOrd + Display,
{
    match text.trim().parse::<T>() {
        Ok(n) if range.contains(&n) => Ok(n),
        _ => {
            let t = crate::components::error_display::current_translator();
            Err(t.settings_validation_whole_number_range(what, range.start(), range.end()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::ToggleDriver;

    fn settings(threshold: u8) -> UserSettings {
        UserSettings {
            discovery_promote_threshold: threshold,
            ..Default::default()
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Server {
        Saves,
        Refuses,
        RefusesAndCannotLoad,
    }

    /// A promote threshold field where a click types `typed` and saves it, next to another field
    /// the user is typing in meanwhile. The panel loaded 3; a later load finds 4, as if another
    /// tab changed it, so a reload shows.
    fn threshold_field(typed: &'static str, server: Server) -> ToggleDriver {
        ToggleDriver::new(VirtualDom::new_with_props(
            |(typed, server): (&'static str, Server)| {
                let stored = use_resource(|| async { Ok::<_, ServerFnError>(settings(3)) });
                let error = use_signal(|| "an old error".to_string());
                let mut shown = use_signal(String::new);
                let mut other = use_signal(String::new);
                let mut asked = use_signal(|| false);
                use_effect(move || {
                    if let Some(Ok(s)) = &*stored.read() {
                        shown.set(s.discovery_promote_threshold.to_string());
                        other.set(s.discovery_promote_threshold.to_string());
                    }
                });
                let loaded = match &*stored.read() {
                    Some(Ok(s)) => s.discovery_promote_threshold.to_string(),
                    Some(Err(_)) => "a load error".to_string(),
                    None => "loading".to_string(),
                };
                rsx! {
                    button {
                        onclick: move |_| {
                            shown.set(typed.to_string());
                            other.set("being typed".to_string());
                            let change = typed_number(typed, "The threshold", 1..=5u8).map(|n| {
                                UpdateUserSettings {
                                    discovery_promote_threshold: Some(n),
                                    ..Default::default()
                                }
                            });
                            save_setting(
                                stored,
                                error,
                                change,
                                move |update| {
                                    asked.set(true);
                                    async move {
                                        match server {
                                            Server::Saves => Ok(settings(
                                                update.discovery_promote_threshold.unwrap_or_default(),
                                            )),
                                            Server::Refuses | Server::RefusesAndCannotLoad => {
                                                Err(ServerFnError::ServerError {
                                                    message: "Folder not found".into(),
                                                    code: api::REFUSAL_CODE,
                                                    details: None,
                                                })
                                            }
                                        }
                                    }
                                },
                                move || async move {
                                    match server {
                                        Server::RefusesAndCannotLoad => {
                                            Err(ServerFnError::ServerError {
                                                message: "Database is locked".into(),
                                                code: 500,
                                                details: None,
                                            })
                                        }
                                        Server::Saves | Server::Refuses => Ok(settings(4)),
                                    }
                                },
                                move |s| shown.set(s.discovery_promote_threshold.to_string()),
                            )
                        },
                    }
                    p { "shown={shown}" }
                    p { "other={other}" }
                    p { "error={error}" }
                    p { "asked={asked}" }
                    p { "stored={loaded}" }
                }
            },
            (typed, server),
        ))
    }

    #[test]
    fn a_saved_value_shows_what_the_server_saved() {
        let mut field = threshold_field("5", Server::Saves);
        field.click();
        let html = field.html();
        assert!(html.contains("shown=5"), "{html}");
        assert!(!html.contains("an old error"), "{html}");
        assert!(html.contains("other=being typed"), "{html}");
    }

    #[test]
    fn a_refused_value_shows_why_and_the_stored_value_again() {
        let mut field = threshold_field("5", Server::Refuses);
        field.click();
        let html = field.html();
        assert!(html.contains("shown=4"), "{html}");
        assert!(html.contains("error=Folder not found"), "{html}");
        assert!(html.contains("other=being typed"), "{html}");
    }

    #[test]
    fn a_refusal_whose_reload_fails_shows_the_load_error() {
        let mut field = threshold_field("5", Server::RefusesAndCannotLoad);
        field.click();
        let html = field.html();
        assert!(html.contains("stored=a load error"), "{html}");
        assert!(html.contains("error=Folder not found"), "{html}");
    }

    #[test]
    fn a_number_that_cannot_be_read_is_not_sent() {
        for text in ["", "three", "300", "0"] {
            let mut field = threshold_field(text, Server::Saves);
            field.click();
            let html = field.html();
            assert!(html.contains("asked=false"), "{text}: {html}");
            assert!(html.contains("shown=4"), "{text}: {html}");
            assert!(
                html.contains("error=The threshold must be a whole number from 1 to 5"),
                "{text}: {html}"
            );
        }
    }

    #[test]
    fn typed_numbers_are_read_inside_their_range() {
        assert_eq!(typed_number(" 7 ", "The count", 1..=50i64), Ok(7));
        assert_eq!(
            typed_number("51", "The count", 1..=50i64),
            Err("The count must be a whole number from 1 to 50".to_string())
        );
    }

    fn threshold_field_with_feedback(typed: &'static str, server: Server) -> ToggleDriver {
        ToggleDriver::new(VirtualDom::new_with_props(
            |(typed, server): (&'static str, Server)| {
                let stored = use_resource(|| async { Ok::<_, ServerFnError>(settings(3)) });
                let error = use_signal(|| "an old error".to_string());
                let saved = use_signal(|| "old saved".to_string());
                let mut shown = use_signal(String::new);
                let mut notified = use_signal(|| false);
                use_effect(move || {
                    if let Some(Ok(s)) = &*stored.read() {
                        shown.set(s.discovery_promote_threshold.to_string());
                    }
                });
                rsx! {
                    button {
                        onclick: move |_| {
                            let change = typed_number(typed, "The threshold", 1..=5u8).map(|n| {
                                UpdateUserSettings {
                                    discovery_promote_threshold: Some(n),
                                    ..Default::default()
                                }
                            });
                            async move {
                                let ok = save_setting_with_feedback(
                                    stored,
                                    error,
                                    Some(saved),
                                    change,
                                    move |update| async move {
                                        match server {
                                            Server::Saves => Ok(settings(
                                                update.discovery_promote_threshold.unwrap_or_default(),
                                            )),
                                            Server::Refuses | Server::RefusesAndCannotLoad => {
                                                Err(ServerFnError::ServerError {
                                                    message: "Folder not found".into(),
                                                    code: api::REFUSAL_CODE,
                                                    details: None,
                                                })
                                            }
                                        }
                                    },
                                    move || async move { Ok(settings(4)) },
                                    move |s| shown.set(s.discovery_promote_threshold.to_string()),
                                )
                                .await;
                                if ok {
                                    notified.set(true);
                                }
                            }
                        },
                    }
                    p { "shown={shown}" }
                    p { "error={error}" }
                    p { "saved={saved}" }
                    p { "notified={notified}" }
                }
            },
            (typed, server),
        ))
    }

    #[test]
    fn saved_feedback_shows_on_success_and_clears_on_refusal() {
        let mut ok_field = threshold_field_with_feedback("5", Server::Saves);
        ok_field.click();
        let ok_html = ok_field.html();
        assert!(ok_html.contains("saved=Saved"), "{ok_html}");
        assert!(ok_html.contains("error=</p>"), "{ok_html}");
        assert!(ok_html.contains("notified=true"), "{ok_html}");

        let mut refused_field = threshold_field_with_feedback("5", Server::Refuses);
        refused_field.click();
        let refused_html = refused_field.html();
        assert!(refused_html.contains("saved=</p>"), "{refused_html}");
        assert!(refused_html.contains("notified=false"), "{refused_html}");
        assert!(
            refused_html.contains("error=Folder not found"),
            "{refused_html}"
        );
    }
}
