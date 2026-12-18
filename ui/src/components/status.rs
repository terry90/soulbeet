use dioxus::prelude::*;
use shared::backends::{BackendMeta, Delivery};
use shared::failure::FailureCode;
use shared::system::{DownloaderHealth, HealthLevel, NavidromeStatus, SystemHealth};
use soulbeet_i18n::{use_i18n, Locale, Translator};

use crate::{Chevron, FOCUS_RING};

/// The status dot class and chip text for an importer health level.
pub fn importer_chip(level: HealthLevel) -> (&'static str, &'static str) {
    importer_chip_localized(level, Translator(Locale::En))
}

/// Locale-aware status dot class and chip text for an importer health level.
pub fn importer_chip_localized(level: HealthLevel, t: Translator) -> (&'static str, &'static str) {
    match level {
        HealthLevel::Ready => ("bg-beet-leaf-solid", t.status_chip_ready()),
        HealthLevel::Degraded => ("bg-beet-gold", t.status_chip_warn()),
        HealthLevel::Broken => ("bg-beet-crimson-text", t.status_chip_broken()),
        HealthLevel::Checking => (
            "bg-beet-text-tertiary animate-pulse",
            t.status_chip_checking(),
        ),
    }
}

/// What to do about an account that has no Navidrome login yet.
pub const NOT_LINKED_HINT: &str = "Not connected yet: use Connect Navidrome in Settings > Account & Apps";

/// The Navidrome chip's hint: why Navidrome is offline when the health check
/// says so, else what the user's link status says.
pub fn navidrome_hint(health: &SystemHealth, status: NavidromeStatus) -> Option<String> {
    navidrome_hint_localized(health, status, Translator(Locale::En))
}

/// Locale-aware Navidrome chip hint.
pub fn navidrome_hint_localized(
    health: &SystemHealth,
    status: NavidromeStatus,
    t: Translator,
) -> Option<String> {
    if !health.navidrome_online {
        if let Some(failure) = &health.navidrome_failure {
            return Some(failure.message.clone());
        }
    }
    match status {
        NavidromeStatus::Connected => None,
        NavidromeStatus::InvalidCredentials => Some(t.status_navidrome_user_missing().to_string()),
        NavidromeStatus::Unknown => Some(t.status_navidrome_creds_missing().to_string()),
        NavidromeStatus::NotLinked => Some(t.status_not_linked_hint().to_string()),
        NavidromeStatus::Offline => None,
    }
}

/// One line of status: a status dot, a label (hidden on small screens), a
/// message and an action.
#[component]
pub fn StatusBanner(
    dot_class: &'static str,
    label: &'static str,
    message: String,
    children: Element,
) -> Element {
    rsx! {
        div { class: "mx-4 sm:mx-6 lg:mx-8 mt-2 px-3.5 py-2.5 bg-beet-surface-low border border-beet-border-subtle rounded-[12px] flex items-center gap-3 text-xs",
            span { class: "w-1.5 h-1.5 rounded-full {dot_class} motion-reduce:animate-none shrink-0" }
            span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-text-tertiary uppercase tracking-wider shrink-0 hidden sm:inline", "{label}" }
            span { class: "text-beet-text-secondary flex-1 min-w-0 line-clamp-2 sm:line-clamp-1 break-words", "{message}" }
            {children}
        }
    }
}

/// How a StatusBanner action looks, for an action that is a link.
pub const STATUS_ACTION_CLASS: &str =
    "shrink-0 text-xs font-medium text-beet-leaf-text hover:text-beet-text-primary underline decoration-dotted underline-offset-4 cursor-pointer transition-colors";

/// A StatusBanner action button.
#[component]
pub fn StatusAction(label: &'static str, onclick: EventHandler<MouseEvent>) -> Element {
    rsx! {
        button {
            r#type: "button",
            class: STATUS_ACTION_CLASS,
            onclick: move |event| onclick.call(event),
            "{label}"
        }
    }
}

/// How much a service's state asks of the user, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Fine,
    Checking,
    Warning,
    Down,
}

impl Severity {
    fn dot(self) -> &'static str {
        match self {
            Severity::Fine => "bg-beet-leaf-solid",
            Severity::Checking => "bg-beet-text-tertiary animate-pulse motion-reduce:animate-none",
            Severity::Warning => "bg-beet-gold",
            Severity::Down => "bg-beet-crimson-text",
        }
    }
}

/// One service in the status list.
struct Service {
    name: String,
    severity: Severity,
    dot: &'static str,
    label: String,
    reason: Option<String>,
}

/// A download backend's row: `{NAME} ONLINE`, `OFFLINE` or `RATE-LIMITED`, ` · LOSSY` after it
/// for a backend that delivers lossy files only. `meta` is the backend's, None for one this build
/// does not know.
#[cfg(test)]
fn downloader(health: &DownloaderHealth, meta: Option<&BackendMeta>) -> Service {
    downloader_localized(health, meta, Translator(Locale::En))
}

fn downloader_localized(
    health: &DownloaderHealth,
    meta: Option<&BackendMeta>,
    t: Translator,
) -> Service {
    let name = health.name.to_uppercase();
    let lossy = if meta.is_some_and(|m| m.delivery == Delivery::LossyOnly) {
        t.status_chip_lossy_suffix()
    } else {
        ""
    };
    let rate_limited = health.failure.as_ref().is_some_and(|f| {
        matches!(
            f.code,
            FailureCode::RateLimited | FailureCode::SearchRateLimited
        )
    });
    let (severity, dot, state) = if health.online {
        (
            Severity::Fine,
            "bg-beet-leaf-solid animate-pulse motion-reduce:animate-none",
            t.status_chip_online(),
        )
    } else if rate_limited {
        (Severity::Warning, "bg-beet-gold", t.status_chip_rate_limited())
    } else {
        (Severity::Down, "bg-beet-crimson-text", t.status_chip_offline())
    };
    Service {
        name: health.name.clone(),
        severity,
        dot,
        label: format!("{name} {state}{lossy}"),
        reason: health.failure.as_ref().map(|f| f.message.clone()),
    }
}

/// Each download backend, beets and Navidrome as the status list shows them.
#[cfg(test)]
fn services(health: &SystemHealth, navidrome_status: NavidromeStatus, loaded: bool) -> Vec<Service> {
    services_localized(health, navidrome_status, loaded, Translator(Locale::En))
}

fn services_localized(
    health: &SystemHealth,
    navidrome_status: NavidromeStatus,
    loaded: bool,
    t: Translator,
) -> Vec<Service> {
    if !loaded {
        let mut services: Vec<Service> = if health.downloaders.is_empty() {
            vec![Service {
                name: t.status_downloaders().to_string(),
                severity: Severity::Checking,
                dot: Severity::Checking.dot(),
                label: t.status_downloaders_checking().to_string(),
                reason: None,
            }]
        } else {
            health
                .downloaders
                .iter()
                .map(|d| {
                    let name = d.name.to_uppercase();
                    let lossy = if shared::backends::meta(&d.id)
                        .is_some_and(|m| m.delivery == Delivery::LossyOnly)
                    {
                        t.status_chip_lossy_suffix()
                    } else {
                        ""
                    };
                    Service {
                        name: d.name.clone(),
                        severity: Severity::Checking,
                        dot: Severity::Checking.dot(),
                        label: format!("{name} {}{lossy}", t.status_chip_checking()),
                        reason: None,
                    }
                })
                .collect()
        };

        let (importer_dot, importer_chip_label) =
            importer_chip_localized(HealthLevel::Checking, t);
        services.extend([
            Service {
                name: t.status_library_importer().to_string(),
                severity: Severity::Checking,
                dot: importer_dot,
                label: t.status_importer_chip(importer_chip_label),
                reason: None,
            },
            Service {
                name: "Navidrome".to_string(),
                severity: Severity::Checking,
                dot: Severity::Checking.dot(),
                label: t.status_navidrome_chip(t.status_chip_checking()),
                reason: None,
            },
        ]);
        return services;
    }

    let mut services: Vec<Service> = (health.downloaders.iter())
        .map(|d| downloader_localized(d, shared::backends::meta(&d.id), t))
        .collect();

    let (importer_dot, importer_chip_label) = importer_chip_localized(health.importer.level, t);
    let beets = Service {
        name: t.status_library_importer().to_string(),
        severity: match health.importer.level {
            HealthLevel::Ready => Severity::Fine,
            HealthLevel::Checking => Severity::Checking,
            HealthLevel::Degraded => Severity::Warning,
            HealthLevel::Broken => Severity::Down,
        },
        dot: importer_dot,
        label: t.status_importer_chip(importer_chip_label),
        reason: health
            .importer
            .issues
            .first()
            .map(|issue| issue.title.clone()),
    };

    let nav_hint = navidrome_hint_localized(health, navidrome_status, t);
    let user_not_linked = matches!(
        navidrome_status,
        NavidromeStatus::InvalidCredentials | NavidromeStatus::Unknown | NavidromeStatus::NotLinked
    );
    let navidrome = Service {
        name: "Navidrome".to_string(),
        severity: if !health.navidrome_online {
            Severity::Down
        } else if nav_hint.is_some() {
            Severity::Warning
        } else {
            Severity::Fine
        },
        dot: if health.navidrome_online {
            "bg-beet-leaf-solid animate-pulse motion-reduce:animate-none"
        } else {
            "bg-beet-crimson-text"
        },
        label: if health.navidrome_online {
            t.status_navidrome_chip(t.status_chip_online())
        } else if user_not_linked {
            t.status_navidrome_chip(t.status_chip_not_linked())
        } else {
            t.status_navidrome_chip(t.status_chip_offline())
        },
        reason: nav_hint,
    };

    services.extend([beets, navidrome]);
    services
}

/// The one line for all of `services`: the worst state, and what needs
/// attention, or what is still being checked.
#[cfg(test)]
fn summary(services: &[Service]) -> (Severity, String) {
    summary_localized(services, Translator(Locale::En))
}

fn summary_localized(services: &[Service], t: Translator) -> (Severity, String) {
    let worst = services
        .iter()
        .map(|service| service.severity)
        .max()
        .unwrap_or(Severity::Fine);
    let names = |at: Severity| {
        services
            .iter()
            .filter(|service| service.severity >= at)
            .map(|service| service.name.as_str())
            .collect::<Vec<_>>()
    };
    let line = match worst {
        Severity::Fine => t.status_all_online().to_string(),
        Severity::Checking => {
            let checking = names(Severity::Checking);
            if checking.len() == services.len() && services.len() > 1 {
                t.status_checking_services().to_string()
            } else {
                t.status_checking_named(checking.join(", "))
            }
        }
        Severity::Warning | Severity::Down => {
            let names = names(Severity::Warning);
            t.status_needs_attention(names.len() as u64, names.join(", "))
        }
    };
    (worst, line)
}

/// One line saying which services need attention, which opens to each
/// service's state and the reason for it.
#[component]
pub fn SystemStatus(
    health: SystemHealth,
    navidrome_status: NavidromeStatus,
    #[props(into, default)] loaded: Option<bool>,
) -> Element {
    let t = use_i18n();
    let health_ctx = try_use_context::<crate::Health>();
    let loaded = loaded.unwrap_or_else(|| {
        health_ctx
            .map(|h| h.is_loaded())
            .unwrap_or(true)
    });
    let services = services_localized(&health, navidrome_status, loaded, t);
    let (worst, line) = summary_localized(&services, t);

    rsx! {
      details { class: "group/status mt-2.5 w-full text-xs text-beet-text-secondary",
        summary { class: "inline-flex items-center gap-2 min-h-[36px] px-3 py-1.5 max-w-full rounded-[8px] bg-beet-surface-low border border-beet-border-subtle cursor-pointer list-none hover:bg-beet-surface hover:border-beet-border-default hover:text-beet-text-primary transition-colors {FOCUS_RING} [&::-webkit-details-marker]:hidden",
          span { class: "size-[6px] flex-none rounded-full {worst.dot()} motion-reduce:animate-none", aria_hidden: "true" }
          span { class: "min-w-0", "{line}" }
          Chevron { class: "transition-transform duration-200 group-open/status:rotate-180 text-beet-text-tertiary" }
        }
        ul { class: "grid gap-2 mt-2 mb-1 px-3.5 py-2.5 leading-normal list-none bg-beet-surface-low border border-beet-border-subtle rounded-[12px]",
          for service in services {
            li { key: "{service.name}", class: "flex items-baseline gap-2.5",
              span {
                class: "size-[6px] flex-none rounded-full -translate-y-px {service.dot} motion-reduce:animate-none",
                aria_hidden: "true",
              }
              span { class: "min-w-0",
                span { class: "block tabular-nums-mono text-[11px] font-semibold tracking-wider text-beet-text-primary", "{service.label}" }
                if let Some(reason) = service.reason {
                  span { class: "block text-xs text-beet-text-secondary break-words mt-0.5", "{reason}" }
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

    #[test]
    fn a_banner_wraps_its_message_on_phones_next_to_its_action() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StatusBanner {
                    dot_class: "bg-beet-accent",
                    label: "WHAT'S NEW",
                    message: "Could not load the release notes.".to_string(),
                    StatusAction { label: "Try again", onclick: |_| {} }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains("line-clamp-2 sm:line-clamp-1 break-words\">Could not load"),
            "{html}"
        );
        assert!(
            html.contains(&format!(
                "<button type=\"button\" class=\"{STATUS_ACTION_CLASS}\">Try again</button>"
            )),
            "{html}"
        );
    }

    fn render_status(health: SystemHealth, navidrome_status: NavidromeStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(health, navidrome_status): (SystemHealth, NavidromeStatus)| {
                rsx! { SystemStatus { health, navidrome_status } }
            },
            (health, navidrome_status),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// The text of the status line, the part shown while it is closed.
    fn line(html: &str) -> &str {
        let start =
            html.find("<span class=\"min-w-0\">").unwrap() + "<span class=\"min-w-0\">".len();
        &html[start..start + html[start..].find("</span>").unwrap()]
    }

    fn soulseek(failure: Option<shared::failure::Failure>) -> DownloaderHealth {
        DownloaderHealth {
            id: "slskd".into(),
            name: "Soulseek".into(),
            online: failure.is_none(),
            failure,
        }
    }

    fn ready_importer() -> shared::system::ImporterHealth {
        shared::system::ImporterHealth {
            level: HealthLevel::Ready,
            ..Default::default()
        }
    }

    #[test]
    fn the_line_names_what_needs_attention_and_the_list_says_why() {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

        let health = SystemHealth {
            downloaders: vec![soulseek(Some(Failure::new(
                FailureCode::BackendUnreachable,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "slskd did not answer at http://slskd:5030",
            )))],
            importer: shared::system::ImporterHealth {
                level: HealthLevel::Broken,
                issues: vec![shared::system::HealthIssue {
                    severity: HealthLevel::Broken,
                    title: "Cannot determine the Python that runs beet".to_string(),
                    detail: String::new(),
                }],
                facts: vec![],
            },
            navidrome_online: false,
            ..SystemHealth::default()
        };
        let html = render_status(health, NavidromeStatus::NotLinked);
        assert!(html.starts_with("<details"), "{html}");
        // Closed until asked.
        assert!(
            !crate::opening_tag(&html, "group/status").contains("open"),
            "{html}"
        );
        assert_eq!(line(&html), "Soulseek, Library Importer, Navidrome need attention");
        for text in [
            "SOULSEEK OFFLINE",
            "slskd did not answer at http://slskd:5030",
            "IMPORTER BROKEN",
            "Cannot determine the Python that runs beet",
            "NAVIDROME NOT LINKED",
            NOT_LINKED_HINT,
        ] {
            let text = text.replace('&', "&#38;").replace('>', "&#62;");
            assert!(
                html.contains(&format!(">{text}</span>")),
                "{text} in {html}"
            );
        }
    }

    #[test]
    fn one_service_in_trouble_is_named_alone() {
        let health = SystemHealth {
            downloaders: vec![soulseek(None)],
            importer: shared::system::ImporterHealth {
                level: HealthLevel::Degraded,
                ..Default::default()
            },
            navidrome_online: true,
            ..SystemHealth::default()
        };
        let html = render_status(health, NavidromeStatus::Connected);
        assert_eq!(line(&html), "Library Importer needs attention");
        assert!(html.contains("bg-beet-gold"), "{html}");
    }

    #[test]
    fn a_linked_account_missing_from_navidrome_needs_attention_while_it_is_online() {
        let health = SystemHealth {
            downloaders: vec![soulseek(None)],
            importer: ready_importer(),
            navidrome_online: true,
            ..SystemHealth::default()
        };
        let html = render_status(health, NavidromeStatus::InvalidCredentials);
        assert_eq!(line(&html), "Navidrome needs attention");
        assert!(html.contains(">NAVIDROME ONLINE</span>"), "{html}");
        assert!(
            html.contains(">Your username was not found in Navidrome</span>"),
            "{html}"
        );
    }

    #[test]
    fn everything_up_reads_all_services_online_and_still_lists_them() {
        let health = SystemHealth {
            downloaders: vec![soulseek(None)],
            importer: ready_importer(),
            navidrome_online: true,
            ..SystemHealth::default()
        };
        let html = render_status(health.clone(), NavidromeStatus::Connected);
        assert_eq!(line(&html), "All services online");
        for label in ["SOULSEEK ONLINE", "IMPORTER READY", "NAVIDROME ONLINE"] {
            assert!(
                html.contains(&format!(">{label}</span>")),
                "{label} in {html}"
            );
        }

        let checking = SystemHealth {
            importer: Default::default(),
            ..health
        };
        let html = render_status(checking, NavidromeStatus::Connected);
        assert_eq!(line(&html), "Checking Library Importer");
    }

    #[test]
    fn each_download_backend_has_its_row_and_one_down_names_only_itself() {
        use shared::failure::{Failure, RetryAdvice, Stage};
        let health = SystemHealth {
            downloaders: vec![
                soulseek(None),
                DownloaderHealth {
                    id: "archive".into(),
                    name: "Internet Archive".into(),
                    online: false,
                    failure: Some(Failure::new(
                        FailureCode::BackendUnreachable,
                        Stage::SourceSearch,
                        RetryAdvice::SameSourceLater,
                        "archive.org did not answer",
                    )),
                },
            ],
            importer: ready_importer(),
            navidrome_online: true,
            ..SystemHealth::default()
        };
        let html = render_status(health, NavidromeStatus::Connected);
        assert_eq!(line(&html), "Internet Archive needs attention");
        for text in [
            "SOULSEEK ONLINE",
            "INTERNET ARCHIVE OFFLINE",
            "archive.org did not answer",
        ] {
            assert!(
                html.contains(&format!(">{text}</span>")),
                "{text} in {html}"
            );
        }
    }

    #[test]
    fn a_rate_limited_backend_is_a_warning_and_a_lossy_one_says_so() {
        use shared::backends::{Switch, SLSKD};
        use shared::failure::{Failure, RetryAdvice, Stage};
        const YOUTUBE: BackendMeta = BackendMeta {
            id: "ytdlp",
            name: "YouTube Music",
            delivery: Delivery::LossyOnly,
            switch: Switch::AdminToggle,
            ..SLSKD
        };
        let health = |failure: Option<Failure>| DownloaderHealth {
            id: "ytdlp".into(),
            name: "YouTube Music".into(),
            online: failure.is_none(),
            failure,
        };
        let limited = |code| {
            Some(Failure::new(
                code,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "YouTube asks to slow down",
            ))
        };
        let online = downloader(&health(None), Some(&YOUTUBE));
        assert_eq!(online.label, "YOUTUBE MUSIC ONLINE · LOSSY");
        assert_eq!(online.severity, Severity::Fine);
        for code in [FailureCode::RateLimited, FailureCode::SearchRateLimited] {
            let row = downloader(&health(limited(code)), Some(&YOUTUBE));
            assert_eq!(row.label, "YOUTUBE MUSIC RATE-LIMITED · LOSSY");
            assert_eq!(
                (row.severity, row.dot, row.reason.as_deref()),
                (
                    Severity::Warning,
                    "bg-beet-gold",
                    Some("YouTube asks to slow down")
                )
            );
        }
        let down = downloader(
            &health(limited(FailureCode::BackendUnreachable)),
            Some(&YOUTUBE),
        );
        assert_eq!(down.label, "YOUTUBE MUSIC OFFLINE · LOSSY");
        assert_eq!(down.severity, Severity::Down);
        let plain = downloader(&soulseek(None), Some(&SLSKD));
        assert_eq!(plain.label, "SOULSEEK ONLINE");
        assert_eq!(downloader(&soulseek(None), None).label, "SOULSEEK ONLINE");
    }

    #[test]
    fn importer_chip_texts() {
        assert_eq!(
            importer_chip(HealthLevel::Ready),
            ("bg-beet-leaf-solid", "READY")
        );
        assert_eq!(
            importer_chip(HealthLevel::Degraded),
            ("bg-beet-gold", "WARN")
        );
        assert_eq!(
            importer_chip(HealthLevel::Broken),
            ("bg-beet-crimson-text", "BROKEN")
        );
        assert_eq!(
            importer_chip(HealthLevel::Checking),
            ("bg-beet-text-tertiary animate-pulse", "CHECKING")
        );
    }

    #[test]
    fn the_navidrome_hint_says_why_it_is_offline() {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

        let message = "Navidrome appears unavailable (circuit breaker open)";
        let offline = SystemHealth {
            navidrome_failure: Some(Failure::new(
                FailureCode::NavidromeCircuitOpen,
                Stage::LibraryCheck,
                RetryAdvice::SameSourceLater,
                message,
            )),
            ..SystemHealth::default()
        };
        assert_eq!(
            navidrome_hint(&offline, NavidromeStatus::Connected).as_deref(),
            Some(message)
        );

        let online = SystemHealth {
            navidrome_online: true,
            ..offline.clone()
        };
        assert_eq!(navidrome_hint(&online, NavidromeStatus::Connected), None);

        // An account without a Navidrome login is pointed to the action that
        // connects it, whatever way it signs in.
        assert_eq!(
            navidrome_hint(&online, NavidromeStatus::NotLinked).as_deref(),
            Some(NOT_LINKED_HINT)
        );
        assert!(NOT_LINKED_HINT.contains("Connect Navidrome"));

        let unexplained = SystemHealth::default();
        assert_eq!(
            navidrome_hint(&unexplained, NavidromeStatus::Unknown).as_deref(),
            Some("Navidrome credentials not configured")
        );
    }

    #[test]
    fn unloaded_health_shows_checking_services_instead_of_navidrome_down() {
        let default_health = SystemHealth::default();
        let rows = services(&default_health, NavidromeStatus::Unknown, false);
        assert_eq!(rows.len(), 3);
        assert!(rows.iter().all(|s| s.severity == Severity::Checking));
        assert!(rows.iter().all(|s| s.reason.is_none()));
        assert_eq!(
            rows.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            vec!["DOWNLOADERS CHECKING", "IMPORTER CHECKING", "NAVIDROME CHECKING"]
        );

        let (worst, text) = summary(&rows);
        assert_eq!(worst, Severity::Checking);
        assert_eq!(text, "Checking services...");

        // Render component with explicit `loaded: false` (plain bool).
        let mut dom = VirtualDom::new_with_props(
            |(health, navidrome_status): (SystemHealth, NavidromeStatus)| {
                rsx! { SystemStatus { health, navidrome_status, loaded: false } }
            },
            (default_health, NavidromeStatus::NotLinked),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(line(&html), "Checking services...");
        assert!(!html.contains("bg-beet-crimson-text"), "{html}");
        assert!(!html.contains("NAVIDROME OFFLINE"), "{html}");
        assert!(!html.contains("NAVIDROME NOT LINKED"), "{html}");
        assert!(!html.contains("needs attention"), "{html}");
        for label in ["DOWNLOADERS CHECKING", "IMPORTER CHECKING", "NAVIDROME CHECKING"] {
            assert!(
                html.contains(&format!(">{label}</span>")),
                "{label} in {html}"
            );
        }
    }

    #[test]
    fn unloaded_health_with_known_downloaders_marks_them_checking() {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
        let health = SystemHealth {
            downloaders: vec![soulseek(Some(Failure::new(
                FailureCode::BackendUnreachable,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "slskd unreachable",
            )))],
            navidrome_online: false,
            ..SystemHealth::default()
        };
        let rows = services(&health, NavidromeStatus::Offline, false);
        assert!(rows.iter().all(|s| s.severity == Severity::Checking));
        assert_eq!(
            rows.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(),
            vec!["SOULSEEK CHECKING", "IMPORTER CHECKING", "NAVIDROME CHECKING"]
        );
        assert_eq!(
            summary(&rows),
            (Severity::Checking, "Checking services...".to_string())
        );
    }

    #[test]
    fn system_status_uses_health_context_loaded_state_when_prop_omitted() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(SystemHealth::default);
            let loaded = use_signal(|| false);
            use_context_provider(|| crate::Health::new(state, loaded));
            rsx! {
                SystemStatus {
                    health: state.read().clone(),
                    navidrome_status: NavidromeStatus::Connected,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert_eq!(line(&html), "Checking services...");
        assert!(!html.contains("bg-beet-crimson-text"), "{html}");
    }

    #[test]
    fn system_status_toggling_loaded_prop_preserves_hook_order() {
        let mut dom = VirtualDom::new(|| {
            let loaded_prop = use_context::<Signal<Option<bool>>>();
            let state = use_signal(SystemHealth::default);
            let ctx_loaded = use_signal(|| false);
            use_context_provider(|| crate::Health::new(state, ctx_loaded));
            rsx! {
                SystemStatus {
                    health: state.read().clone(),
                    navidrome_status: NavidromeStatus::Connected,
                    loaded: loaded_prop(),
                }
            }
        });
        let mut loaded_prop = dom.in_scope(ScopeId::ROOT, || Signal::new(Some(true)));
        dom.provide_root_context(loaded_prop);
        dom.rebuild_in_place();

        for next in [None, Some(false), None, Some(true)] {
            dom.in_scope(ScopeId::ROOT, || loaded_prop.set(next));
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
    }
}
