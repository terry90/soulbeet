//! What stands in the place of the list of shared music while it has nothing to show.

pub use api::models::track_share::ShareDirection;
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconAlertTriangle, IconCloudOff, IconShare2, ListHint, ListMessage};

/// Says why no shared music is listed, at one height for every reason.
#[component]
pub fn SharedMusicMessage(
    /// Whose shares the list would show.
    direction: ShareDirection,
    /// A desktop app without a server.
    #[props(default)]
    no_server: bool,
    /// Nothing is loaded in this mode, so nothing fails either.
    offline_only: bool,
    loading: bool,
    /// Why it could not be loaded. Keep it while it is tried again, so that Retry stays.
    failure: Option<String>,
    on_retry: EventHandler<()>,
    /// Ends Offline Only.
    #[props(default)]
    on_go_online: Option<EventHandler<()>>,
    /// The id of what takes the keyboard focus when a list comes in its place.
    #[props(default)]
    then_focus: Option<&'static str>,
) -> Element {
    let t = use_i18n();
    let failure = failure.filter(|_| !no_server && !offline_only);
    let failed = failure.is_some();
    let busy = loading && !no_server && !offline_only;
    let (title, line) = if no_server {
        let hint = t.settings_desktop_activity_connect_shares_hint();
        (t.activity_shares_no_server(), Some(hint.to_string()))
    } else if offline_only {
        let hint = t.activity_shares_offline_hint();
        (t.modal_offline_only(), Some(hint.to_string()))
    } else if failed {
        (t.activity_err_load_shares(), failure)
    } else if loading {
        (t.activity_loading_shares(), None)
    } else {
        match direction {
            ShareDirection::All => {
                let hint = t.activity_no_shares_all_hint();
                (t.activity_no_shares_all(), Some(hint.to_string()))
            }
            ShareDirection::Incoming => (t.activity_no_shares_received(), None),
            ShareDirection::Outgoing => (t.activity_no_shares_sent(), None),
        }
    };
    let offline = offline_only && !no_server;
    let action = if failed {
        Some(t.modal_retry().to_string())
    } else {
        on_go_online
            .filter(|_| offline)
            .map(|_| t.player_go_online().to_string())
    };
    let icon = if failed {
        rsx! { IconAlertTriangle { size: 28 } }
    } else if offline {
        rsx! { IconCloudOff { size: 28 } }
    } else {
        rsx! { IconShare2 { size: 28 } }
    };
    rsx! {
        ListMessage {
            icon,
            title,
            line,
            action,
            on_action: move |_| {
                if failed {
                    on_retry.call(());
                } else if let Some(on_go_online) = on_go_online {
                    on_go_online.call(());
                }
            },
            busy,
            failed,
            room_for: t.activity_err_load_shares(),
            room_for_hints: vec![
                ListHint {
                    title: t.modal_offline_only().to_string(),
                    line: t.activity_shares_offline_hint().to_string(),
                    has_button: true,
                },
                ListHint {
                    title: t.activity_no_shares_all().to_string(),
                    line: t.activity_no_shares_all_hint().to_string(),
                    has_button: false,
                },
            ],
            then_focus,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners};
    use std::{cell::RefCell, rc::Rc};

    const CLOUD_OFF: &str = "m2 2 20 20";
    const FAILURE: &str = "Could not load shared music history";

    #[derive(Clone, Default, PartialEq)]
    struct Shown {
        direction: ShareDirection,
        no_server: bool,
        offline_only: bool,
        loading: bool,
        failure: Option<String>,
    }

    type Asked = Rc<RefCell<Vec<&'static str>>>;

    fn message(shown: Shown, asked: Asked) -> VirtualDom {
        VirtualDom::new_with_props(
            |(shown, asked): (Shown, Asked)| {
                let online = asked.clone();
                rsx! {
                    SharedMusicMessage {
                        direction: shown.direction,
                        no_server: shown.no_server,
                        offline_only: shown.offline_only,
                        loading: shown.loading,
                        failure: shown.failure,
                        on_retry: move |_| asked.borrow_mut().push("again"),
                        on_go_online: move |_| online.borrow_mut().push("online"),
                    }
                }
            },
            (shown, asked),
        )
    }

    /// Everything but the hidden room.
    fn seen(shown: Shown) -> String {
        let mut dom = message(shown, Rc::default());
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.matches(FAILURE).count() > 0 && html.matches("Turn this mode off").count() > 0
        );
        crate::seen(&html)
    }

    #[test]
    fn a_failure_stays_with_its_retry_while_it_is_tried_again() {
        for loading in [false, true] {
            let html = seen(Shown {
                loading,
                failure: Some("Timed out".into()),
                ..Shown::default()
            });
            for part in [FAILURE, "Timed out", "Retry</button>", "text-beet-gold"] {
                assert!(html.contains(part), "{part} in {html}");
            }
            assert_eq!(html.contains("animate-spin"), loading, "{html}");
        }
    }

    #[test]
    fn the_button_asks_for_what_helps() {
        for (offline_only, loading, answer) in [
            (false, false, vec!["again"]),
            (false, true, vec![]),
            (true, true, vec!["online"]),
        ] {
            let asked = Asked::default();
            let shown = Shown {
                offline_only,
                loading,
                failure: Some("Timed out".into()),
                ..Shown::default()
            };
            let mut dom = message(shown, asked.clone());
            let button = listeners(&mut dom, "click")[0];
            click(&mut dom, button);
            assert_eq!(asked.take(), answer);
        }
    }

    #[test]
    fn offline_only_shows_the_cloud_and_no_failure() {
        let html = seen(Shown {
            offline_only: true,
            loading: true,
            failure: Some("Timed out".into()),
            ..Shown::default()
        });
        for part in [
            "Offline only",
            "Turn this mode off",
            CLOUD_OFF,
            "Go online</button>",
        ] {
            assert!(html.contains(part), "{part} in {html}");
        }
        for part in [
            FAILURE,
            "Timed out",
            "Retry",
            "text-beet-gold",
            "animate-spin",
        ] {
            assert!(!html.contains(part), "{part} in {html}");
        }
    }

    #[test]
    fn an_app_without_a_server_says_how_to_get_one() {
        let html = seen(Shown {
            no_server: true,
            offline_only: true,
            ..Shown::default()
        });
        assert!(html.contains("No server connected"), "{html}");
        assert!(html.contains("Connect a Soulbeet server"), "{html}");
        assert!(
            !html.contains(CLOUD_OFF) && !html.contains("<button"),
            "{html}"
        );
    }

    #[test]
    fn a_list_that_loads_or_is_empty_has_no_button() {
        let empty = |direction| Shown {
            direction,
            ..Shown::default()
        };
        let loading = Shown {
            loading: true,
            ..Shown::default()
        };
        for (shown, title, ring) in [
            (loading, "Loading share history", true),
            (empty(ShareDirection::All), "No shared tracks yet", false),
            (
                empty(ShareDirection::Incoming),
                "shared with you yet",
                false,
            ),
            (
                empty(ShareDirection::Outgoing),
                "not shared any tracks",
                false,
            ),
        ] {
            let html = seen(shown);
            assert!(html.contains(title), "{title} in {html}");
            assert_eq!(html.contains("animate-spin"), ring, "{html}");
            assert!(!html.contains("<button"), "{html}");
        }
    }
}
