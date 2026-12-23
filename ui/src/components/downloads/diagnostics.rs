//! Expandable on-demand job decision audit trail and diagnostics panel.
//! Loads only when expanded (zero extra requests when closed).

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::download::{DiagnosticAttempt, DiagnosticEvent, JobDiagnostics, SearchStats};
use shared::failure::{Failure, RetryAdvice, Stage};
use soulbeet_i18n::{use_i18n, Translator};

use super::call_with_auth;
use crate::{friendly_error, friendly_failure_message, Auth, Disclosure, IconLoader};

/// Asks for what the server recorded about the job with this id.
pub type DiagnosticsLoader =
    Callback<String, Pin<Box<dyn Future<Output = Result<JobDiagnostics, String>>>>>;

fn reason_label(t: Translator, reason: &str) -> &str {
    match reason {
        "version_veto" => t.downloads_diag_reason_version(),
        "duration_delta" => t.downloads_diag_reason_duration(),
        "artist_gate" => t.downloads_diag_reason_artist(),
        "title_mismatch" => t.downloads_diag_reason_title(),
        "below_threshold" => t.downloads_diag_reason_not_close(),
        "format_filtered" => t.downloads_diag_reason_format(),
        "bitrate_filtered" => t.downloads_diag_reason_bitrate(),
        "queue_length" => t.downloads_diag_reason_queue(),
        "locked_only" => t.downloads_diag_reason_locked(),
        "excluded_source" => t.downloads_diag_reason_excluded(),
        other => other,
    }
}

fn stage_label(t: Translator, stage: Stage) -> &'static str {
    match stage {
        Stage::Input => t.downloads_diag_stage_request(),
        Stage::LibraryCheck => t.downloads_diag_stage_library(),
        Stage::Metadata => t.downloads_diag_stage_metadata(),
        Stage::SourceSearch => t.downloads_diag_stage_search(),
        Stage::Enqueue => t.downloads_diag_stage_queueing(),
        Stage::Transfer => t.downloads_diag_stage_download(),
        Stage::FileLookup => t.downloads_diag_stage_locating(),
        Stage::Verify => t.downloads_diag_stage_verifying(),
        Stage::Import => t.downloads_diag_stage_organizing(),
        Stage::Index => t.downloads_diag_stage_scan(),
        Stage::Delete => t.downloads_diag_stage_delete(),
        Stage::Playlist => t.downloads_diag_stage_playlist(),
        Stage::Share => t.downloads_diag_stage_share(),
        Stage::Retag => t.downloads_diag_stage_tags(),
    }
}

fn outcome_label(t: Translator, outcome: &str) -> &str {
    match outcome {
        "imported" => t.downloads_state_in_library(),
        "downloaded" => t.downloads_state_downloaded(),
        "completed" => t.downloads_state_completed(),
        "failed" | "dead_lettered" => t.downloads_state_failed(),
        "skipped" => t.downloads_state_needs_match(),
        "downloading" => t.downloads_state_downloading(),
        "importing" => t.downloads_state_organizing(),
        "in_progress" => t.downloads_state_in_progress(),
        "cancelled" => t.downloads_state_cancelled(),
        other => other,
    }
}

fn retry_advice_label(t: Translator, advice: RetryAdvice) -> &'static str {
    match advice {
        RetryAdvice::SameSourceLater => t.downloads_diag_advice_later(),
        RetryAdvice::OtherSource => t.downloads_diag_advice_source(),
        RetryAdvice::OtherQuery => t.downloads_diag_advice_query(),
        RetryAdvice::NeedsDecision => t.downloads_diag_advice_manual(),
        RetryAdvice::NeedsUser => t.downloads_diag_advice_config(),
        RetryAdvice::NotRetryable => t.downloads_diag_advice_no_retry(),
        RetryAdvice::PerItem => t.downloads_diag_advice_items(),
    }
}

fn format_duration_span(started: Option<i64>, ended: Option<i64>) -> Option<String> {
    let (s, e) = (started?, ended?);
    let secs = (e - s).max(0);
    if secs >= 60 {
        Some(format!("{}m {:02}s", secs / 60, secs % 60))
    } else {
        Some(format!("{secs}s"))
    }
}

fn outcome_badge_class(outcome: &str) -> &'static str {
    match outcome {
        "imported" | "downloaded" | "completed" => {
            "bg-beet-leaf-surface text-beet-leaf-text border-beet-leaf-solid/30"
        }
        "failed" | "dead_lettered" => {
            "bg-beet-crimson-surface text-beet-crimson-text border-beet-crimson-text/30"
        }
        "skipped" => "bg-beet-gold-surface text-beet-gold border-beet-gold/30",
        "downloading" | "importing" | "in_progress" => {
            "bg-beet-accent-surface text-beet-accent-text border-beet-accent-solid/30"
        }
        _ => "bg-beet-surface-high text-beet-text-tertiary border-beet-border-subtle",
    }
}

fn compact_event_detail(t: Translator, ev: &DiagnosticEvent) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(src) = ev.facts.get("source").and_then(|v| v.as_str()) {
        parts.push(src.to_string());
    }
    if let Some(code) = ev.facts.get("code").and_then(|v| v.as_str()) {
        parts.push(code.to_string());
    }
    if let Some(msg) = ev.facts.get("message").and_then(|v| v.as_str()) {
        parts.push(msg.to_string());
    }
    if ev.event == "search_diagnostics" {
        let responses = ev
            .facts
            .get("response_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        let files = ev
            .facts
            .get("file_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);
        parts.push(format!(
            "{}, {}",
            t.downloads_diag_responses(responses),
            t.downloads_diag_files(files)
        ));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

/// What the server recorded about a job, asked for only on `fetch`.
#[derive(Clone, Copy, PartialEq)]
struct Diagnostics {
    loading: Signal<bool>,
    data: Signal<Option<JobDiagnostics>>,
    error: Signal<Option<String>>,
    fetch: Callback<()>,
}

fn use_diagnostics(job_id: &str, load: Option<DiagnosticsLoader>) -> Diagnostics {
    let auth = try_use_context::<Auth>();
    let from_page = use_callback(
        move |job_id: String| -> Pin<Box<dyn Future<Output = Result<JobDiagnostics, String>>>> {
            Box::pin(async move {
                let answer = call_with_auth(auth, api::get_job_diagnostics(job_id)).await;
                answer.map_err(|error| friendly_error(&error))
            })
        },
    );
    let load = load.unwrap_or(from_page);
    let mut current_job_id = use_signal(|| job_id.to_string());
    let mut loading = use_signal(|| false);
    let mut data = use_signal(|| None::<JobDiagnostics>);
    let mut error = use_signal(|| None::<String>);

    use_effect(use_reactive(&job_id.to_string(), move |next_job_id| {
        if *current_job_id.peek() != next_job_id {
            current_job_id.set(next_job_id);
            loading.set(false);
            data.set(None);
            error.set(None);
        }
    }));

    let fetch = use_callback(move |()| {
        if *loading.peek() {
            return;
        }
        loading.set(true);
        error.set(None);
        let jid = current_job_id.peek().clone();
        let answer = load.call(jid.clone());
        spawn(async move {
            let result = answer.await;
            if *current_job_id.peek() != jid {
                return;
            }
            match result {
                Ok(diag) => data.set(Some(diag)),
                Err(reason) => error.set(Some(reason)),
            }
            loading.set(false);
        });
    });
    Diagnostics {
        loading,
        data,
        error,
        fetch,
    }
}

#[component]
fn DiagnosticsContent(
    diagnostics: Diagnostics,
    /// Reasons that stand above it already.
    #[props(default)]
    said: Vec<String>,
) -> Element {
    let t = use_i18n();
    let Diagnostics {
        loading,
        data,
        error,
        ..
    } = diagnostics;
    rsx! {
        if loading() && data.read().is_none() {
            div {
                role: "status",
                class: "flex items-center gap-2 text-[12px] text-beet-text-secondary tabular-nums-mono",
                IconLoader { size: 14 }
                span { "{t.downloads_diag_loading()}" }
            }
        } else if let Some(err_msg) = error() {
            div { class: "text-[12px] text-beet-crimson-text leading-relaxed break-words",
                "{err_msg}"
            }
        } else if let Some(diag) = data() {
            DiagnosticsBody { diag, said }
        }
    }
}

/// The diagnostics of a job, asked for as soon as they are shown.
#[component]
pub(super) fn JobDiagnosticsSection(
    job_id: String,
    said: Vec<String>,
    load: Option<DiagnosticsLoader>,
) -> Element {
    let diagnostics = use_diagnostics(&job_id, load);
    use_effect(move || diagnostics.fetch.call(()));
    rsx! { DiagnosticsContent { diagnostics, said } }
}

#[component]
pub fn JobDiagnosticsPanel(
    job_id: String,
    #[props(default)] failed: bool,
    #[props(default)] class: String,
) -> Element {
    let t = use_i18n();
    let mut open = use_signal(|| false);
    let diagnostics = use_diagnostics(&job_id, None);
    let Diagnostics {
        loading,
        data,
        fetch,
        ..
    } = diagnostics;

    use_effect(use_reactive(&job_id, move |_| open.set(false)));

    let toggle = move |evt: Event<MouseData>| {
        evt.stop_propagation();
        let next = !*open.peek();
        open.set(next);
        if next && data.read().is_none() && !*loading.peek() {
            fetch.call(());
        }
    };

    let refresh = move |evt: Event<MouseData>| {
        evt.stop_propagation();
        fetch.call(());
    };

    let toggle_label = if open() {
        t.downloads_diag_hide()
    } else if failed {
        t.downloads_diag_why()
    } else {
        t.downloads_diag_details()
    };

    let toggle_class = if failed {
        "inline-flex items-center gap-1.5 min-h-[32px] h-8 px-3 rounded-[8px] text-[12px] font-medium bg-beet-crimson-surface/80 text-beet-crimson-text border border-beet-crimson-text/30 hover:bg-beet-crimson-surface transition-colors cursor-pointer"
    } else {
        "inline-flex items-center gap-1.5 min-h-[32px] h-8 px-3 rounded-[8px] text-[12px] font-medium bg-beet-surface-high/60 text-beet-text-secondary border border-beet-border-subtle hover:text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-default transition-colors cursor-pointer"
    };

    rsx! {
        div { class: "mt-2 {class}",
            div { class: "flex flex-wrap items-center gap-2",
                button {
                    r#type: "button",
                    class: "{toggle_class}",
                    aria_expanded: open(),
                    onclick: toggle,
                    "{toggle_label}"
                }
                if open() && !loading() {
                    button {
                        r#type: "button",
                        class: "inline-flex items-center justify-center min-h-[32px] h-8 px-2.5 rounded-[8px] text-[12px] font-medium bg-beet-surface-high/60 border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-default transition-colors cursor-pointer",
                        onclick: refresh,
                        "{t.modal_refresh()}"
                    }
                }
            }

            if open() {
                div { class: "mt-2.5 bg-beet-canvas/60 border border-beet-border-default rounded-[10px] p-3 space-y-3 text-[12px]",
                    DiagnosticsContent { diagnostics }
                }
            }
        }
    }
}

#[component]
fn DiagnosticsBody(diag: JobDiagnostics, said: Vec<String>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "space-y-3",
            // 1. Plain-language failure summary
            if let Some(ref failure) = diag.failure {
                FailureSummary { failure: failure.clone(), said }
            }

            // 2. Tried sources / attempts
            if !diag.attempts.is_empty() {
                AttemptsSection { attempts: diag.attempts.clone() }
            }

            // 3. Search diagnostics
            if let Some(ref stats) = diag.search_stats {
                SearchDiagnosticsSection { stats: stats.clone() }
            }

            // 4. Compact collapsible stage timeline
            if !diag.timeline.is_empty() {
                TimelineSection { timeline: diag.timeline.clone() }
            }

            if diag.failure.is_none()
                && diag.attempts.is_empty()
                && diag.search_stats.is_none()
                && diag.timeline.is_empty()
            {
                p { class: "text-[12px] text-beet-text-tertiary",
                    "{t.downloads_diag_empty()}"
                }
            }
        }
    }
}

#[component]
fn FailureSummary(failure: Failure, said: Vec<String>) -> Element {
    let t = use_i18n();
    let reason = friendly_failure_message(&failure, t);
    let stage = stage_label(t, failure.stage);
    let advice = retry_advice_label(t, failure.retry);
    rsx! {
        div { class: "p-3 rounded-[10px] bg-beet-crimson-surface/40 border border-beet-crimson-text/25 space-y-2",
            div { class: "flex flex-wrap items-center gap-2",
                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-crimson-surface text-beet-crimson-text text-[11px] font-semibold uppercase tracking-wide tabular-nums-mono",
                    "{stage}"
                }
                span { class: "text-[11px] tabular-nums-mono text-beet-text-tertiary",
                    "{failure.code.as_str()}"
                }
                span { class: "text-[11px] text-beet-text-secondary",
                    "· {advice}"
                }
            }
            if !said.iter().any(|line| line.ends_with(&reason)) {
                p { class: "text-[12px] text-beet-crimson-text leading-relaxed break-words",
                    "{reason}"
                }
            }
            if let Some(ref action) = failure.user_action {
                p { class: "text-[12px] text-beet-gold leading-relaxed",
                    "{t.downloads_diag_action(&action.what, &action.where_)}"
                }
            }
        }
    }
}

#[component]
fn AttemptsSection(attempts: Vec<DiagnosticAttempt>) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "space-y-2",
            div { class: "text-[11px] uppercase tracking-wider font-semibold text-beet-text-tertiary tabular-nums-mono",
                "{t.downloads_diag_tried_sources(attempts.len())}"
            }
            div { class: "space-y-2",
                for att in attempts.iter() {
                    {
                        let badge_cls = outcome_badge_class(&att.outcome);
                        let src = att
                            .source
                            .as_deref()
                            .unwrap_or_else(|| t.downloads_diag_unknown_source());
                        let span = format_duration_span(att.started_at, att.ended_at);
                        rsx! {
                            div {
                                key: "att-{att.slot}-{att.attempt}",
                                class: "p-2.5 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle space-y-1.5",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    div { class: "flex items-center gap-2 min-w-0",
                                        span { class: "text-[11px] tabular-nums-mono text-beet-text-tertiary shrink-0",
                                            "#{att.attempt}"
                                        }
                                        span { class: "text-[12px] font-medium text-beet-text-primary truncate",
                                            "{src}"
                                        }
                                        if let Some(ref backend) = att.backend {
                                            span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface-high text-[11px] text-beet-text-secondary shrink-0",
                                                "{shared::backends::name(backend)}"
                                            }
                                        }
                                    }
                                    div { class: "flex items-center gap-2 shrink-0",
                                        if let Some(dur) = span {
                                            span { class: "text-[11px] tabular-nums-mono text-beet-text-tertiary",
                                                "{dur}"
                                            }
                                        }
                                        span { class: "px-2 py-0.5 rounded-full border text-[11px] font-semibold {badge_cls}",
                                            "{outcome_label(t, &att.outcome)}"
                                        }
                                    }
                                }
                                if let Some(ref f) = att.failure {
                                    div { class: "text-[12px] text-beet-crimson-text leading-snug break-words",
                                        "{f.message}"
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

#[component]
fn SearchDiagnosticsSection(stats: SearchStats) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "space-y-2",
            div { class: "text-[11px] uppercase tracking-wider font-semibold text-beet-text-tertiary tabular-nums-mono",
                "{t.downloads_diag_search_heading()}"
            }
            div { class: "flex flex-wrap items-center gap-x-3 gap-y-1 tabular-nums-mono text-[12px] text-beet-text-secondary",
                span { "{t.downloads_diag_responses(stats.response_count as u64)}" }
                span { "{t.downloads_diag_files(stats.file_count as u64)}" }
                if stats.locked_file_count > 0 {
                    span { class: "text-beet-gold", "{t.downloads_diag_locked(stats.locked_file_count)}" }
                }
                if stats.below_floor > 0 {
                    span { "{t.downloads_diag_below_floor(stats.below_floor)}" }
                }
                if stats.not_audio > 0 {
                    span { "{t.downloads_diag_non_audio(stats.not_audio)}" }
                }
            }
            if !stats.query_text.is_empty() {
                div { class: "text-[12px] text-beet-text-tertiary truncate",
                    title: "{stats.query_text}",
                    "{t.downloads_diag_query(&stats.query_text)}"
                }
            }
            if !stats.rejection_counts.is_empty() {
                div { class: "flex flex-wrap gap-1.5",
                    for (reason, count) in stats.rejection_counts.iter() {
                        span {
                            key: "rej-{reason}",
                            class: "inline-flex items-center gap-1 px-2.5 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] tabular-nums-mono text-beet-text-secondary",
                            "{reason_label(t, reason)}: {count}"
                        }
                    }
                }
            }
            if !stats.top_rejected.is_empty() {
                div { class: "space-y-1.5",
                    div { class: "text-[11px] font-medium text-beet-text-tertiary",
                        "{t.downloads_diag_closest_skipped()}"
                    }
                    for (idx, item) in stats.top_rejected.iter().enumerate() {
                        {
                            let score_text = item
                                .score
                                .map(|s| format!("{:.0}%", (s * 100.0).clamp(0.0, 100.0)));
                            rsx! {
                                div {
                                    key: "top-rej-{idx}",
                                    class: "p-2.5 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle space-y-1",
                                    div { class: "flex items-center justify-between gap-2",
                                        span {
                                            class: "text-[12px] text-beet-text-primary truncate min-w-0",
                                            title: "{item.label}",
                                            "{item.label}"
                                        }
                                        span { class: "px-2 py-0.5 rounded-[6px] bg-beet-gold-surface text-beet-gold text-[11px] font-medium shrink-0",
                                            "{reason_label(t, &item.reason)}"
                                        }
                                    }
                                    div { class: "flex items-center gap-2 text-[11px] tabular-nums-mono text-beet-text-tertiary",
                                        span { class: "truncate", "{item.source}" }
                                        if let Some(_score) = score_text {
                                            span { "" }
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
}

#[component]
fn TimelineSection(timeline: Vec<DiagnosticEvent>) -> Element {
    let t = use_i18n();
    let label = t.downloads_diag_stage_timeline(timeline.len());
    rsx! {
        Disclosure { label,
            div { class: "mt-2 space-y-1.5 max-h-52 overflow-y-auto studio-scrollbar",
                for ev in timeline.iter() {
                    {
                        let detail = compact_event_detail(t, ev);
                        let stage = stage_label(t, ev.stage);
                        rsx! {
                            div {
                                key: "ev-{ev.seq}",
                                class: "flex items-start gap-2 text-[12px] leading-snug",
                                span { class: "px-2 py-0.5 rounded-[6px] bg-beet-surface-high text-beet-text-tertiary text-[11px] uppercase tabular-nums-mono shrink-0",
                                    "{stage}"
                                }
                                div { class: "min-w-0 flex-1",
                                    span { class: "font-medium text-beet-text-secondary",
                                        "{ev.event}"
                                    }
                                    if let Some(detail) = detail {
                                        span { class: "text-beet-text-tertiary break-words",
                                            " · {detail}"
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::FailureCode;

    fn render_panel(failed: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |failed: bool| {
                rsx! {
                    JobDiagnosticsPanel { job_id: "job-42".to_string(), failed }
                }
            },
            failed,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn initial_closed_state_uses_why_for_failed_and_details_for_active() {
        let failed_html = render_panel(true);
        assert!(failed_html.contains(">Why?<"), "{failed_html}");
        assert!(failed_html.contains("aria-expanded=false"), "{failed_html}");
        assert!(!failed_html.contains("Hide details"), "{failed_html}");
        assert!(!failed_html.contains("Refresh"), "{failed_html}");

        let active_html = render_panel(false);
        assert!(active_html.contains(">Details<"), "{active_html}");
        assert!(active_html.contains("aria-expanded=false"), "{active_html}");
        assert!(!active_html.contains(">Why?<"), "{active_html}");
        assert!(!active_html.contains("Refresh"), "{active_html}");
    }

    #[test]
    fn diagnostics_body_renders_failure_and_empty_states_cleanly() {
        let empty = JobDiagnostics {
            job_id: "job-empty".to_string(),
            state: "completed".to_string(),
            continued_by: None,
            failure: None,
            attempts: vec![],
            search_stats: None,
            timeline: vec![],
        };
        let mut empty_dom = VirtualDom::new_with_props(
            |diag: JobDiagnostics| rsx! { DiagnosticsBody { diag, said: vec![] } },
            empty,
        );
        empty_dom.rebuild_in_place();
        let empty_html = dioxus_ssr::render(&empty_dom);
        assert!(
            empty_html.contains("No additional diagnostics recorded for this job."),
            "{empty_html}"
        );

        let failed = JobDiagnostics {
            job_id: "job-fail".to_string(),
            state: "failed".to_string(),
            continued_by: None,
            failure: Some(Failure::new(
                FailureCode::TransferTimedOut,
                Stage::Transfer,
                RetryAdvice::OtherSource,
                "Peer stopped responding before transfer completed.",
            )),
            attempts: vec![DiagnosticAttempt {
                slot: 0,
                attempt: 1,
                backend: Some("slskd".to_string()),
                source: Some("peer_alpha".to_string()),
                item: None,
                outcome: "failed".to_string(),
                started_at: Some(100),
                ended_at: Some(125),
                failure: None,
            }],
            search_stats: None,
            timeline: vec![],
        };
        let message = "Peer stopped responding before transfer completed.";
        let body = |said: Vec<String>| {
            let mut dom = VirtualDom::new_with_props(
                |(diag, said): (JobDiagnostics, Vec<String>)| {
                    rsx! { DiagnosticsBody { diag, said } }
                },
                (failed.clone(), said),
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let html = body(vec![]);
        assert!(html.contains("Tried sources (1)"), "{html}");
        assert!(html.contains("peer_alpha"), "{html}");
        assert!(html.contains("25s"), "{html}");
        assert!(html.contains(message), "{html}");
        // The details dialog says it above, under the name of its song in an album.
        for said in [message.to_string(), format!("Cold Frame: {message}")] {
            let html = body(vec![said]);
            assert!(!html.contains(message), "{html}");
            assert!(html.contains("Try another source"), "{html}");
        }
    }

    #[test]
    fn a_reason_is_said_once_and_in_the_language_of_the_listener() {
        let german = "Zeitüberschreitung bei der Dateiübertragung.";
        let failure = Failure::new(
            FailureCode::TransferTimedOut,
            Stage::Transfer,
            RetryAdvice::OtherSource,
            "Peer stopped responding",
        );
        for (said, times) in [(vec![], 1), (vec![german.to_string()], 0)] {
            let mut dom = VirtualDom::new_with_props(
                |(failure, said): (Failure, Vec<String>)| {
                    use_context_provider(|| Signal::new(soulbeet_i18n::Locale::De));
                    rsx! { FailureSummary { failure, said } }
                },
                (failure.clone(), said),
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.matches(german).count(), times, "{html}");
            assert!(!html.contains("Peer stopped"), "{html}");
        }
    }
}
