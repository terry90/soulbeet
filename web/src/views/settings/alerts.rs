//! Alerts about shared music in this browser: what the browser and the server say, and the switch.

use dioxus::prelude::*;
use ui::{AlertState, AlertsWork, BrowserAlertsCard};

const CONTROL: &str = "shared-alerts-control";

#[component]
pub(super) fn BrowserAlertsPanel() -> Element {
    #[cfg(feature = "web")]
    {
        rsx! { Alerts {} }
    }
    // The server does not know the browser.
    #[cfg(not(feature = "web"))]
    {
        rsx! {
            BrowserAlertsCard {
                state: None::<AlertState>,
                work: Some(AlertsWork::Checking),
                trouble: None::<String>,
                control_id: CONTROL,
                on_change: |_| {},
                on_check: |()| {},
            }
        }
    }
}

#[cfg(feature = "web")]
#[component]
fn Alerts() -> Element {
    let t = ui::use_i18n();
    let auth = crate::auth::use_auth();
    let mut known = use_signal(|| None::<browser::Alerts>);
    let mut work = use_signal(|| Some(AlertsWork::Checking));
    let mut trouble = use_signal(|| None::<String>);

    // Never asks the listener anything.
    let check = use_callback(move |()| {
        trouble.set(None);
        work.set(Some(AlertsWork::Checking));
        spawn(async move {
            let found = browser::look(auth).await;
            browser::keep_focus(|| {
                known.set(Some(found));
                work.set(None);
            });
        });
    });
    use_effect(move || check.call(()));

    let change = use_callback(move |on: bool| {
        let Some(alerts) = known.peek().clone() else {
            return;
        };
        if work.peek().is_some() || !alerts.is_of(auth) {
            return;
        }
        trouble.set(None);
        let asks = on && alerts.asks;
        work.set(Some(if asks {
            AlertsWork::Asking
        } else {
            AlertsWork::Saving
        }));
        // The browser only asks while the press is still being handled.
        let answer = on.then(|| crate::push_bridge::subscribe(&alerts.key));
        spawn(async move {
            let failed = browser::change(auth, t, alerts, answer).await.err();
            // The switch follows what the browser and the server say now, not the press.
            let found = browser::look(auth).await;
            let failed = failed.and_then(|why| why.still_true(on, found.state));
            browser::keep_focus(|| {
                trouble.set(failed);
                known.set(Some(found));
                work.set(None);
            });
        });
    });

    rsx! {
        BrowserAlertsCard {
            state: known.read().as_ref().map(|alerts| alerts.state),
            work: work(),
            trouble: trouble(),
            control_id: CONTROL,
            on_change: change,
            on_check: check,
        }
    }
}

/// Why a change did not work.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
#[derive(Debug, Clone, PartialEq, Eq)]
enum Failure {
    Request(String),
    /// The alerts are off, but this browser could not keep the choice.
    Choice(String),
}

#[cfg_attr(not(feature = "web"), allow(dead_code))]
impl Failure {
    /// Without an answer it may have worked, and a state with words of its own says it better.
    fn still_true(self, on: bool, now: AlertState) -> Option<String> {
        match self {
            Self::Choice(why) => Some(why),
            Self::Request(why) => {
                let done = on == (now == AlertState::Active);
                (now.editable() && !done).then_some(why)
            }
        }
    }
}

#[cfg(feature = "web")]
mod browser {
    use std::future::Future;

    use dioxus::prelude::ServerFnError;
    use ui::{friendly_error, AlertState, Auth, Translator};

    use super::{Failure, CONTROL};
    use crate::push_bridge::{self as push, PushSubscribeResult};
    use crate::views::settings::navigation::focus_element;

    #[derive(Clone, PartialEq)]
    pub struct Alerts {
        user_id: String,
        pub key: String,
        endpoint: Option<String>,
        /// The browser has not asked the listener yet.
        pub asks: bool,
        pub state: AlertState,
    }

    impl Alerts {
        pub fn is_of(&self, auth: Auth) -> bool {
            auth.peek_user_id().as_ref() == Some(&self.user_id)
        }
    }

    /// What the browser and the server say now.
    pub async fn look(auth: Auth) -> Alerts {
        let user_id = auth.peek_user_id().unwrap_or_default();
        let unverified = Alerts {
            user_id,
            key: String::new(),
            endpoint: None,
            asks: false,
            state: AlertState::Unverified,
        };
        look_up(auth, &unverified).await.unwrap_or(unverified)
    }

    async fn look_up(auth: Auth, unverified: &Alerts) -> Option<Alerts> {
        let user_id = unverified.user_id.clone();
        let key = (auth.call(api::get_vapid_public_key()).await.ok())
            .map(|reply| reply.public_key)
            .filter(|key| !key.trim().is_empty());
        let status = push::get_status(key.as_deref()).await?;
        let mut owned = None;
        if let Some(endpoint) = status.endpoint.as_ref().filter(|_| status.subscribed) {
            let check = api::check_push_subscription(endpoint.clone(), Some(user_id.clone()));
            owned = auth.call(check).await.ok();
            if owned == Some(false) && unverified.is_of(auth) {
                // A previous account's endpoint must not receive alerts on this browser.
                let _ = push::unsubscribe(Some(endpoint)).await;
            }
        }
        let state = status.alert_state(owned, push::alerts_opted_out(&user_id));
        if (key.is_none() && state.editable()) || !unverified.is_of(auth) {
            return None;
        }
        Some(Alerts {
            user_id,
            key: key.unwrap_or_default(),
            endpoint: status.endpoint,
            asks: status.permission == "default",
            state,
        })
    }

    /// Signs this browser up with `answer`, the browser's own, or takes it out without one.
    pub async fn change(
        auth: Auth,
        t: Translator,
        alerts: Alerts,
        answer: Option<impl Future<Output = PushSubscribeResult>>,
    ) -> Result<(), Failure> {
        let refused = |error| {
            Failure::Request(match error {
                ServerFnError::ServerError {
                    code: api::FORBIDDEN_CODE,
                    ..
                } => t.errors_permission_denied().to_owned(),
                _ => friendly_error(&error),
            })
        };
        let Some(answer) = answer else {
            if let Some(endpoint) = alerts.endpoint.clone() {
                let user_id = Some(alerts.user_id.clone());
                let removal = api::unsubscribe_push(endpoint.clone(), user_id);
                auth.call(removal).await.map_err(refused)?;
                if alerts.is_of(auth) {
                    let _ = push::unsubscribe(Some(&endpoint)).await;
                }
            }
            if !push::save_alert_opt_out(&alerts.user_id, true) {
                let why = t.settings_notifications_save_failed();
                return Err(Failure::Choice(why.to_owned()));
            }
            return Ok(());
        };
        match answer.await {
            PushSubscribeResult::Subscribed {
                endpoint,
                p256dh,
                auth: key,
                user_agent,
            } if alerts.is_of(auth) => {
                let user_id = Some(alerts.user_id.clone());
                let kind = "web".to_string();
                let entry = api::subscribe_push(kind, endpoint, p256dh, key, user_agent, user_id);
                auth.call(entry).await.map_err(refused)?;
                push::save_alert_opt_out(&alerts.user_id, false);
                Ok(())
            }
            PushSubscribeResult::Subscribed { .. } => Ok(()),
            PushSubscribeResult::Failed(_) => {
                let why = t.settings_notifications_permission_not_granted();
                Err(Failure::Request(why.to_owned()))
            }
        }
    }

    /// Check again can take the place of the switch, or the other way round. The keyboard focus
    /// goes with it.
    pub fn keep_focus(change: impl FnOnce()) {
        let focused = web_sys::window()
            .and_then(|window| window.document())
            .and_then(|document| document.active_element())
            .is_some_and(|element| element.id() == CONTROL);
        change();
        if focused {
            focus_element(CONTROL.to_string(), false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_is_told_only_while_it_is_true() {
        let lost = || Failure::Request("no answer".into());
        assert_eq!(
            lost().still_true(true, AlertState::Off).as_deref(),
            Some("no answer")
        );
        assert_eq!(
            lost().still_true(false, AlertState::Active).as_deref(),
            Some("no answer")
        );
        assert_eq!(
            lost().still_true(true, AlertState::Active),
            None,
            "it had worked"
        );
        assert_eq!(lost().still_true(false, AlertState::Off), None);
        assert_eq!(
            lost().still_true(true, AlertState::Blocked),
            None,
            "that says it already"
        );
        let choice = Failure::Choice("not kept".into());
        assert_eq!(
            choice.still_true(false, AlertState::Off).as_deref(),
            Some("not kept")
        );
    }
}
