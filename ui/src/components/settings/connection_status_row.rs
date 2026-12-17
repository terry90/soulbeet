use dioxus::prelude::*;
use shared::system::{HealthLevel, ImporterHealth};
use soulbeet_i18n::{use_i18n, Translator};

use super::panel::{BadgeTone, SettingBadge, COMPACT_SECONDARY_BUTTON_CLASS};
use crate::importer_chip;

#[derive(Props, Clone, PartialEq)]
pub(crate) struct ConnectionStatusRowProps {
    #[props(into)]
    pub label: String,
    pub dot_class: &'static str,
    #[props(into)]
    pub summary: String,
    #[props(default)]
    pub note: Option<String>,
    #[props(default)]
    pub details: Option<Element>,
    #[props(default)]
    pub default_open: bool,
}

/// Whether a status dot represents a Degraded warning state that should
/// auto-expand its diagnostic details for admins. Broken rows already render
/// their blocking title and detail in the row header, so they stay collapsed
/// until expanded to avoid duplicating the blocking message.
pub(crate) fn should_auto_expand(dot_class: &str) -> bool {
    dot_class.contains("bg-beet-gold")
}

/// One service under Settings > Config > Connections: status dot, summary, note and details.
/// Details auto-expand whenever the service is in a Degraded warning state.
#[component]
pub(crate) fn ConnectionStatusRow(props: ConnectionStatusRowProps) -> Element {
    let t = use_i18n();
    let auto_open = props.default_open || should_auto_expand(props.dot_class);
    let mut open = use_signal(|| auto_open);
    let mut last_auto_open = use_signal(|| auto_open);

    if auto_open != last_auto_open() {
        last_auto_open.set(auto_open);
        if auto_open {
            open.set(true);
        }
    }

    rsx! {
        div { class: "space-y-2",
            div { class: "flex items-center justify-between gap-3 flex-wrap",
                h3 { class: "text-[14px] font-semibold text-beet-text-primary", "{props.label}" }
                StatusLine { dot_class: props.dot_class, summary: props.summary }
            }
            if let Some(note) = &props.note {
                p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]", "{note}" }
            }
            if let Some(details) = props.details {
                div { class: "pt-1",
                    button {
                        r#type: "button",
                        class: COMPACT_SECONDARY_BUTTON_CLASS,
                        aria_expanded: open(),
                        onclick: move |_| open.toggle(),
                        if open() { "{t.settings_common_hide_details()}" } else { "{t.settings_common_show_details()}" }
                    }
                    if open() {
                        {details}
                    }
                }
            }
        }
    }
}

/// A status dot and its summary.
#[component]
pub(crate) fn StatusLine(dot_class: &'static str, summary: String) -> Element {
    rsx! {
        div { class: "flex items-center gap-2",
            span { class: "w-2 h-2 rounded-full shrink-0 {dot_class}" }
            span { class: "text-[13px] font-medium text-beet-text-primary", "{summary}" }
        }
    }
}

/// What the Beets row shows: the status dot, a summary that is never
/// "Connected", and when Broken, the blocking issue's detail, which says
/// what to fix.
#[derive(Debug, PartialEq)]
pub(crate) struct BeetsRow {
    pub dot_class: &'static str,
    pub summary: String,
    pub note: Option<String>,
}

#[cfg(test)]
pub(crate) fn beets_row(h: &ImporterHealth) -> BeetsRow {
    beets_row_in(h, crate::components::error_display::current_translator())
}

pub(crate) fn beets_row_in(h: &ImporterHealth, t: Translator) -> BeetsRow {
    let (dot_class, _) = importer_chip(h.level);
    let blocking = h.blocking_issue();
    let summary = match h.level {
        HealthLevel::Checking => t.settings_status_checking_dots().to_string(),
        HealthLevel::Ready => t.settings_status_ready().to_string(),
        HealthLevel::Degraded => t.settings_status_ready_warnings().to_string(),
        HealthLevel::Broken => blocking
            .map(|issue| issue.title.clone())
            .unwrap_or_else(|| t.settings_status_broken().to_string()),
    };
    let note = match h.level {
        HealthLevel::Broken => blocking
            .map(|issue| issue.detail.clone())
            .filter(|detail| !detail.is_empty()),
        _ => None,
    };
    BeetsRow {
        dot_class,
        summary,
        note,
    }
}

/// The importer's issues and facts, shown under the Beets row.
#[component]
pub(crate) fn ImporterDetails(health: ImporterHealth) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "mt-3 pt-3 border-t border-beet-border-subtle space-y-3 text-[13px]",
            if !health.issues.is_empty() {
                ul { class: "space-y-2.5",
                    for issue in health.issues.iter() {
                        li { class: "space-y-1",
                            div { class: "flex items-center gap-2 flex-wrap",
                                SettingBadge {
                                    label: issue_label(issue.severity, t),
                                    tone: issue_tone(issue.severity),
                                    mono: true,
                                }
                                span { class: "text-[13px] font-medium text-beet-text-primary", "{issue.title}" }
                            }
                            if !issue.detail.is_empty() {
                                p { class: "text-[12.5px] text-beet-text-secondary whitespace-pre-wrap break-words leading-[1.45]", "{issue.detail}" }
                            }
                        }
                    }
                }
            }
            if !health.facts.is_empty() {
                dl { class: "grid grid-cols-[auto_1fr] gap-x-4 gap-y-2 text-[12px] tabular-nums-mono",
                    for (name, value) in health.facts.iter() {
                        dt { class: "text-beet-text-tertiary", "{name}" }
                        dd { class: "text-beet-text-secondary break-all", "{value}" }
                    }
                }
            }
        }
    }
}

fn issue_tone(severity: HealthLevel) -> BadgeTone {
    match severity {
        HealthLevel::Broken => BadgeTone::Crimson,
        HealthLevel::Degraded => BadgeTone::Gold,
        HealthLevel::Ready => BadgeTone::Leaf,
        HealthLevel::Checking => BadgeTone::Muted,
    }
}

fn issue_label(severity: HealthLevel, t: Translator) -> &'static str {
    match severity {
        HealthLevel::Broken => t.settings_status_broken(),
        HealthLevel::Degraded => t.settings_status_warning(),
        HealthLevel::Ready => t.settings_status_ready(),
        HealthLevel::Checking => t.settings_status_checking(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::system::{HealthIssue, HealthLevel, ImporterHealth};

    fn health(level: HealthLevel, issues: Vec<HealthIssue>) -> ImporterHealth {
        ImporterHealth {
            level,
            issues,
            facts: vec![],
        }
    }

    #[test]
    fn beets_row_never_says_connected() {
        let row = |dot_class, summary: &str, note: Option<&str>| BeetsRow {
            dot_class,
            summary: summary.to_string(),
            note: note.map(str::to_string),
        };
        assert_eq!(
            beets_row(&health(HealthLevel::Checking, vec![])),
            row("bg-beet-text-tertiary animate-pulse", "Checking...", None)
        );
        assert_eq!(
            beets_row(&health(HealthLevel::Ready, vec![])),
            row("bg-beet-leaf-solid", "Ready", None)
        );
        let warning = HealthIssue {
            severity: HealthLevel::Degraded,
            title: "import.autotag is off".into(),
            detail: "Imports will not be tagged.".into(),
        };
        assert_eq!(
            beets_row(&health(HealthLevel::Degraded, vec![warning.clone()])),
            row("bg-beet-gold", "Ready with warnings", None)
        );
        let blocking = HealthIssue {
            severity: HealthLevel::Broken,
            title: "No metadata source plugin loaded".into(),
            detail: "Add musicbrainz to plugins:.".into(),
        };
        assert_eq!(
            beets_row(&health(HealthLevel::Broken, vec![warning, blocking])),
            row(
                "bg-beet-crimson-text",
                "No metadata source plugin loaded",
                Some("Add musicbrainz to plugins:.")
            )
        );
    }

    fn render_beets_row(h: ImporterHealth) -> VirtualDom {
        let mut dom = VirtualDom::new_with_props(
            |health: ImporterHealth| {
                let row = beets_row(&health);
                let has_details = !health.issues.is_empty() || !health.facts.is_empty();
                rsx! {
                    ConnectionStatusRow {
                        label: "Beets",
                        dot_class: row.dot_class,
                        summary: row.summary,
                        note: row.note,
                        details: has_details.then(|| rsx! { ImporterDetails { health: health.clone() } }),
                    }
                }
            },
            h,
        );
        dom.rebuild_in_place();
        dom
    }

    #[test]
    fn degraded_rows_auto_expand_while_ready_and_broken_stay_collapsed() {
        let warning = HealthIssue {
            severity: HealthLevel::Degraded,
            title: "import.autotag is off".into(),
            detail: "Imports will not be tagged.".into(),
        };

        // Ready starts collapsed.
        let ready_dom = render_beets_row(ImporterHealth {
            level: HealthLevel::Ready,
            issues: vec![],
            facts: vec![("config".into(), "/app/beets_config.yaml".into())],
        });
        let ready_html = dioxus_ssr::render(&ready_dom);
        assert!(ready_html.contains("Show details"), "{ready_html}");
        assert!(ready_html.contains("aria-expanded=\"false\"") || ready_html.contains("aria-expanded=false"), "{ready_html}");
        assert!(!ready_html.contains("/app/beets_config.yaml"), "{ready_html}");

        // Degraded auto-expands immediately so warnings are visible without clicking.
        let mut degraded_dom = render_beets_row(health(HealthLevel::Degraded, vec![warning.clone()]));
        let degraded_html = dioxus_ssr::render(&degraded_dom);
        assert!(degraded_html.contains("Hide details"), "{degraded_html}");
        assert!(degraded_html.contains("import.autotag is off"), "{degraded_html}");
        assert!(degraded_html.contains("Imports will not be tagged."), "{degraded_html}");

        // Admin can still collapse an auto-expanded warning row.
        let toggle = crate::listeners(&mut degraded_dom, "click");
        assert_eq!(toggle.len(), 1);
        crate::click(&mut degraded_dom, toggle[0]);
        let collapsed_html = dioxus_ssr::render(&degraded_dom);
        assert!(collapsed_html.contains("Show details"), "{collapsed_html}");
        assert!(!collapsed_html.contains("Imports will not be tagged."), "{collapsed_html}");

        // Broken renders its blocking title and detail once in the header and stays collapsed
        // by default so the blocking message is not duplicated until expanded.
        let blocking = HealthIssue {
            severity: HealthLevel::Broken,
            title: "Plugin init failed".into(),
            detail: "Install ffmpeg for replaygain.".into(),
        };
        let mut broken_dom = render_beets_row(health(HealthLevel::Broken, vec![warning, blocking]));
        let broken_html = dioxus_ssr::render(&broken_dom);
        assert!(broken_html.contains("Show details"), "{broken_html}");
        assert_eq!(broken_html.matches("Plugin init failed").count(), 1, "{broken_html}");
        assert!(broken_html.contains("Install ffmpeg for replaygain."), "{broken_html}");
        assert!(!broken_html.contains("import.autotag is off"), "{broken_html}");

        // Clicking Show details on Broken reveals all issues.
        let broken_toggle = crate::listeners(&mut broken_dom, "click");
        assert_eq!(broken_toggle.len(), 1);
        crate::click(&mut broken_dom, broken_toggle[0]);
        let broken_expanded_html = dioxus_ssr::render(&broken_dom);
        assert!(broken_expanded_html.contains("Hide details"), "{broken_expanded_html}");
        assert!(broken_expanded_html.contains("import.autotag is off"), "{broken_expanded_html}");
    }
}
