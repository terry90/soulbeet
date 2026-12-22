//! What stands in the place of the list of shared music while it has nothing to show.

pub use api::models::track_share::ShareDirection;
use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconAlertTriangle, IconCloudOff, IconShare2, ListMessage};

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
    let icon = if failed {
        rsx! { IconAlertTriangle { size: 28 } }
    } else if offline_only && !no_server {
        rsx! { IconCloudOff { size: 28 } }
    } else {
        rsx! { IconShare2 { size: 28 } }
    };
    rsx! {
        ListMessage {
            icon,
            title,
            line,
            action: failed.then(|| t.modal_retry().to_string()),
            on_action: on_retry,
            busy,
            failed,
            room_for: t.activity_err_load_shares(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners};
    use std::{cell::Cell, rc::Rc};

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

    fn message(shown: Shown, retries: Rc<Cell<u32>>) -> VirtualDom {
        VirtualDom::new_with_props(
            |(shown, retries): (Shown, Rc<Cell<u32>>)| {
                rsx! {
                    SharedMusicMessage {
                        direction: shown.direction,
                        no_server: shown.no_server,
                        offline_only: shown.offline_only,
                        loading: shown.loading,
                        failure: shown.failure,
                        on_retry: move |_| retries.set(retries.get() + 1),
                    }
                }
            },
            (shown, retries),
        )
    }

    /// Everything but the hidden room for the failure.
    fn seen(shown: Shown) -> String {
        let mut dom = message(shown, Rc::default());
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let (before, rest) = html.split_once("<p class=\"invisible").unwrap();
        let (room, after) = rest.split_once("</p>").unwrap();
        assert!(room.ends_with(FAILURE), "{room}");
        format!("{before}{after}")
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
    fn retry_loads_the_list_again_once() {
        for (loading, asked) in [(false, 1), (true, 0)] {
            let retries = Rc::new(Cell::new(0));
            let shown = Shown {
                loading,
                failure: Some("Timed out".into()),
                ..Shown::default()
            };
            let mut dom = message(shown, retries.clone());
            let button = listeners(&mut dom, "click")[0];
            click(&mut dom, button);
            assert_eq!(retries.get(), asked);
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
        for part in ["Offline Only", "Turn this mode off", CLOUD_OFF] {
            assert!(html.contains(part), "{part} in {html}");
        }
        for part in [
            FAILURE,
            "Timed out",
            "<button",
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
