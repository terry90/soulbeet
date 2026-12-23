use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::settings::{SettingList, SettingRow, SettingsSection};
use crate::{IconLoader, IconRefreshCw, Toggle};

/// Whether this browser tells its listener about shared music.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertState {
    /// The browser or the server gave no answer.
    Unverified,
    Insecure,
    Install,
    Unsupported,
    Blocked,
    /// It is signed up with a key that the server no longer uses.
    KeyChanged,
    Off,
    /// The server confirmed this account, this browser and this key.
    Active,
}

impl AlertState {
    pub fn editable(self) -> bool {
        matches!(self, Self::Active | Self::Off | Self::KeyChanged)
    }

    /// Only the listener can change it, outside of Soulbeet, or it may just work the next time.
    fn wants_another_check(self) -> bool {
        matches!(self, Self::Blocked | Self::Unverified)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertsWork {
    Checking,
    /// The browser asks the listener.
    Asking,
    Saving,
}

/// The switch, its spinner and Check again share one place, and so do their words.
#[component]
pub fn BrowserAlertsCard(
    /// `None` before the first answer.
    state: Option<AlertState>,
    work: Option<AlertsWork>,
    /// Why the last change did not work.
    trouble: Option<String>,
    /// The switch or Check again, whichever is shown.
    control_id: &'static str,
    on_change: EventHandler<bool>,
    on_check: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let always = [
        t.settings_notifications_status_ready(),
        t.settings_notifications_status_pending(),
        t.settings_notifications_status_denied(),
        t.settings_notifications_status_failed(),
        t.settings_notifications_status_refreshed(),
    ];
    let [ready, asking, denied, failed, refreshed] = always;
    let wrong =
        trouble.is_some() || matches!(state, Some(AlertState::Unverified | AlertState::KeyChanged));
    let wrong = wrong && work != Some(AlertsWork::Asking);
    let shown = match (work, trouble, state) {
        (Some(AlertsWork::Asking), ..) => asking.to_string(),
        (None, Some(trouble), _) => trouble,
        (_, _, None | Some(AlertState::Active | AlertState::Off)) => ready.to_string(),
        (_, _, Some(AlertState::KeyChanged)) => refreshed.to_string(),
        (_, _, Some(AlertState::Blocked)) => denied.to_string(),
        (_, _, Some(AlertState::Unverified)) => failed.to_string(),
        (_, _, Some(AlertState::Insecure)) => t.settings_notifications_status_https().to_string(),
        (_, _, Some(AlertState::Install)) => t.settings_notifications_status_ios().to_string(),
        (_, _, Some(AlertState::Unsupported)) => {
            t.settings_notifications_status_unsupported().to_string()
        }
    };
    let on = state == Some(AlertState::Active);
    let busy = work.is_some();
    let again = t.settings_link_device_check_again();

    rsx! {
        SettingsSection { title: t.settings_notifications_section(),
            SettingList {
                SettingRow { stack: true,
                    div { class: "flex items-center gap-[12px]",
                        div { class: "min-w-0 flex-1",
                            p { class: "text-[14px] font-medium leading-snug text-beet-text-primary",
                                "{t.settings_notifications_shared_title()}"
                            }
                            // As high as the longest of them, so the card never changes its height.
                            div { class: "mt-[4px] grid max-w-[58ch] text-[13px] leading-[1.45] text-beet-text-secondary",
                                p {
                                    id: "shared-alert-status",
                                    role: "status",
                                    class: "[grid-area:1/1]",
                                    class: if wrong { "text-beet-gold" },
                                    "{shown}"
                                }
                                for words in always {
                                    p { class: "[grid-area:1/1] invisible", aria_hidden: "true", "{words}" }
                                }
                            }
                        }
                        div { class: "relative shrink-0 min-w-[44px] h-[44px] flex items-center justify-end", aria_busy: busy,
                            if state.is_some_and(AlertState::wants_another_check) {
                                button {
                                    id: control_id,
                                    r#type: "button",
                                    aria_label: again,
                                    title: again,
                                    aria_disabled: busy,
                                    // The arrow, not its target, ends where the switch does.
                                    class: "h-[44px] min-w-[44px] -mr-[13px] sm:mr-0 inline-flex items-center justify-center gap-[6px] text-[13px] font-semibold text-beet-leaf-text hover:brightness-110 cursor-pointer aria-disabled:cursor-wait [&>svg]:size-[18px] sm:[&>svg]:size-[16px]",
                                    onclick: move |_| {
                                        if !busy {
                                            on_check.call(());
                                        }
                                    },
                                    if busy {
                                        IconLoader {}
                                    } else {
                                        IconRefreshCw {}
                                    }
                                    span { class: "hidden sm:inline whitespace-nowrap", "{again}" }
                                }
                            } else {
                                if let Some(state) = state {
                                    // It keeps the keyboard focus under the spinner.
                                    div { class: if busy { "opacity-0" },
                                        Toggle {
                                            id: control_id,
                                            on,
                                            on_class: "bg-beet-leaf-solid",
                                            aria_label: t.settings_notifications_shared_aria(),
                                            aria_describedby: "shared-alert-status",
                                            disabled: !state.editable(),
                                            onclick: move |_| {
                                                if !busy {
                                                    on_change.call(!on);
                                                }
                                            },
                                        }
                                    }
                                }
                                if busy {
                                    span { class: "absolute inset-0 grid place-items-center text-beet-text-secondary pointer-events-none",
                                        IconLoader { size: 16 }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners};
    use std::cell::RefCell;

    thread_local! {
        static ASKED: RefCell<Vec<Option<bool>>> = const { RefCell::new(Vec::new()) };
    }

    type Shown = (Option<AlertState>, Option<AlertsWork>, Option<&'static str>);

    fn card(shown: Shown) -> VirtualDom {
        ASKED.take();
        VirtualDom::new_with_props(
            |(state, work, trouble): Shown| {
                rsx! {
                    BrowserAlertsCard {
                        state,
                        work,
                        trouble: trouble.map(str::to_string),
                        control_id: "control",
                        on_change: |on| ASKED.with_borrow_mut(|asked| asked.push(Some(on))),
                        on_check: |()| ASKED.with_borrow_mut(|asked| asked.push(None)),
                    }
                }
            },
            shown,
        )
    }

    fn html(shown: Shown) -> String {
        let mut dom = card(shown);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// Where the explanation begins, and whether it is gold.
    fn said(html: &str) -> (&str, bool) {
        let (_, status) = html.split_once("role=\"status\"").unwrap();
        let (classes, rest) = status.split_once('>').unwrap();
        (rest, classes.contains("text-beet-gold"))
    }

    fn press(shown: Shown) -> Vec<Option<bool>> {
        let mut dom = card(shown);
        let control = listeners(&mut dom, "click");
        click(&mut dom, control[0]);
        ASKED.take()
    }

    #[test]
    fn the_switch_is_on_only_once_the_server_confirmed_it() {
        for (state, on) in [
            (AlertState::Active, true),
            (AlertState::Off, false),
            (AlertState::KeyChanged, false),
            (AlertState::Insecure, false),
        ] {
            let html = html((Some(state), None, None));
            assert_eq!(html.contains("aria-checked=\"true\""), on, "{state:?}");
            assert_eq!(
                html.contains("disabled=true"),
                !state.editable(),
                "{state:?}"
            );
        }
        let first = html((None, Some(AlertsWork::Checking), None));
        assert!(
            !first.contains("switch") && first.contains("aria-busy=true"),
            "{first}"
        );
    }

    #[test]
    fn a_press_asks_once_and_not_while_it_waits() {
        assert_eq!(press((Some(AlertState::Off), None, None)), vec![Some(true)]);
        assert_eq!(
            press((Some(AlertState::KeyChanged), None, None)),
            vec![Some(true)]
        );
        assert_eq!(
            press((Some(AlertState::Active), None, None)),
            vec![Some(false)]
        );
        assert_eq!(
            press((Some(AlertState::Off), Some(AlertsWork::Asking), None)),
            vec![]
        );
        assert_eq!(press((Some(AlertState::Blocked), None, None)), vec![None]);
        assert_eq!(
            press((Some(AlertState::Blocked), Some(AlertsWork::Checking), None)),
            vec![]
        );
    }

    #[test]
    fn check_again_takes_the_place_of_the_switch() {
        for (state, words, is_wrong) in [
            (
                AlertState::Blocked,
                "Allow notifications for this site in your browser settings.",
                false,
            ),
            (
                AlertState::Unverified,
                "Couldn’t check alerts in this browser.",
                true,
            ),
        ] {
            let html = html((Some(state), None, None));
            let (text, gold) = said(&html);
            assert!(text.starts_with(words) && gold == is_wrong, "{html}");
            assert!(
                html.contains("Check again") && !html.contains("switch"),
                "{html}"
            );
        }
    }

    #[test]
    fn a_failure_stands_in_the_place_of_the_explanation() {
        let html = html((Some(AlertState::Off), None, Some("No answer")));
        let (text, gold) = said(&html);
        assert!(text.starts_with("No answer") && gold, "{html}");
    }
}
