//! Modal for sharing a personal library track or album with other household users
//! via zero-copy hardlinks (or reflinks / copies across filesystems).

use std::collections::HashSet;

use api::{ShareResultEntryDto, ShareTracksInput, ShareTracksResponseDto};
use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Locale, Translator};

use crate::{
    friendly_error, use_auth, ChangingWords, IconCheck, IconDisc3, IconLoader, IconMusic,
    IconShare2, Modal,
};

/// What the user is sharing from the Studio UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShareModalTarget {
    Track {
        song_id: String,
        title: String,
        artist: String,
        album: Option<String>,
    },
    Album {
        album_id: String,
        title: String,
        artist: String,
        track_count: usize,
    },
}

/// Formats a single share entry into a human-friendly outcome message.
pub fn format_share_entry_summary(entry: &ShareResultEntryDto) -> String {
    format_share_entry_summary_localized(entry, Translator(Locale::En))
}

/// Locale-aware variant of [`format_share_entry_summary`].
pub fn format_share_entry_summary_localized(
    entry: &ShareResultEntryDto,
    t: Translator,
) -> String {
    match entry.status.as_str() {
        "shared" => {
            let mode_detail = match entry.link_mode.as_deref() {
                Some("hardlink") | Some("reflink") => t.share_mode_no_extra(),
                Some("copy") => t.share_mode_copy(),
                Some(other) => other,
                None => t.share_mode_linked(),
            };
            t.share_outcome_shared(&entry.recipient_username, mode_detail)
        }
        "would_share" => t.share_outcome_would_share(&entry.recipient_username),
        "already_in_library" => t.share_outcome_already(&entry.recipient_username),
        _ => {
            let reason = entry
                .error
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| t.share_outcome_failed_fallback());
            format!("{}: {reason}", entry.recipient_username)
        }
    }
}

/// Aggregated per-recipient summary when sharing multiple tracks (e.g. a whole album).
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecipientBatchSummary {
    username: String,
    shared: usize,
    already_in_library: usize,
    failed: usize,
    link_modes: Vec<String>,
    errors: Vec<String>,
    warnings: Vec<String>,
}

fn summarize_by_recipient(entries: &[ShareResultEntryDto]) -> Vec<RecipientBatchSummary> {
    let mut out: Vec<RecipientBatchSummary> = Vec::new();
    for entry in entries {
        let bucket = match out
            .iter_mut()
            .find(|b| b.username == entry.recipient_username)
        {
            Some(existing) => existing,
            None => {
                out.push(RecipientBatchSummary {
                    username: entry.recipient_username.clone(),
                    shared: 0,
                    already_in_library: 0,
                    failed: 0,
                    link_modes: Vec::new(),
                    errors: Vec::new(),
                    warnings: Vec::new(),
                });
                out.last_mut().expect("just pushed")
            }
        };
        match entry.status.as_str() {
            "shared" | "would_share" => {
                bucket.shared += 1;
                if let Some(ref mode) = entry.link_mode {
                    if !bucket.link_modes.iter().any(|m| m == mode) {
                        bucket.link_modes.push(mode.clone());
                    }
                }
            }
            "already_in_library" => bucket.already_in_library += 1,
            _ => {
                bucket.failed += 1;
                if let Some(ref err) = entry.error {
                    let msg = format!("{}: {err}", entry.title);
                    if !bucket.errors.iter().any(|e| e == &msg) {
                        bucket.errors.push(msg);
                    }
                }
            }
        }
        for w in &entry.warnings {
            if !bucket.warnings.iter().any(|existing| existing == w) {
                bucket.warnings.push(w.clone());
            }
        }
    }
    out
}

#[cfg(test)]
fn format_recipient_batch_line(summary: &RecipientBatchSummary) -> String {
    format_recipient_batch_line_localized(summary, Translator(Locale::En))
}

fn format_recipient_batch_line_localized(
    summary: &RecipientBatchSummary,
    t: Translator,
) -> String {
    let mut parts = Vec::new();
    if summary.shared > 0 {
        let mode_label = match summary.link_modes.as_slice() {
            [only] if only == "hardlink" || only == "reflink" => {
                format!(" ({})", t.share_mode_no_extra())
            }
            [only] if only == "copy" => format!(" ({})", t.share_mode_copy()),
            [] => String::new(),
            modes => format!(" ({})", modes.join(", ")),
        };
        parts.push(t.share_batch_shared(summary.shared as u64, &mode_label));
    }
    if summary.already_in_library > 0 {
        parts.push(t.share_batch_already(summary.already_in_library));
    }
    if summary.failed > 0 {
        parts.push(t.share_batch_failed(summary.failed));
    }
    if parts.is_empty() {
        t.share_batch_no_changes(&summary.username)
    } else {
        format!("{}: {}", summary.username, parts.join(", "))
    }
}

/// Formats a Navidrome `scan_status` wire token into human-friendly copy and a text color class.
pub fn format_scan_status(scan: &str) -> (&'static str, String) {
    format_scan_status_localized(scan, Translator(Locale::En))
}

/// Locale-aware variant of [`format_scan_status`].
pub fn format_scan_status_localized(scan: &str, t: Translator) -> (&'static str, String) {
    match scan.trim() {
        "completed" => ("text-beet-leaf-text", t.share_scan_updated().to_string()),
        "no_scan_account" => ("text-beet-gold", t.share_scan_scheduled().to_string()),
        "timed_out" => ("text-beet-gold", t.share_scan_running().to_string()),
        "failed" => ("text-beet-crimson-text", t.share_scan_failed().to_string()),
        other => ("text-beet-text-tertiary", t.share_scan_other(other)),
    }
}

/// Modal dialog for sharing a track or album with other Soulbeet users.
///
/// Callers should mount this with a `key` derived from `target` (e.g.
/// `"track-{song_id}"` / `"album-{album_id}"`) so switching targets resets
/// local selection state and re-queries recipient ownership cleanly.
#[component]
pub fn ShareModal(target: ShareModalTarget, on_close: EventHandler<()>) -> Element {
    let t = use_i18n();
    let auth = use_auth();

    let (query_song_id, query_album_id) = match &target {
        ShareModalTarget::Track { song_id, .. } => (Some(song_id.clone()), None),
        ShareModalTarget::Album { album_id, .. } => (None, Some(album_id.clone())),
    };
    let mut check_res = use_resource(move || {
        let song_id = query_song_id.clone();
        let album_id = query_album_id.clone();
        async move { auth.call(api::check_share_target(song_id, album_id)).await }
    });
    let mut selected_ids = use_signal(HashSet::<String>::new);
    let mut sharing = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    let mut response = use_signal(|| None::<ShareTracksResponseDto>);

    // Drop any selected IDs that are no longer shareable after pre-check reloads.
    use_effect(move || match &*check_res.read() {
        Some(Ok(check)) if check.shareable_track_count > 0 => {
            let valid_ids: HashSet<String> = check
                .recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect();
            let has_stale = selected_ids.peek().iter().any(|id| !valid_ids.contains(id));
            if has_stale {
                selected_ids.write().retain(|id| valid_ids.contains(id));
            }
        }
        Some(Ok(_)) | Some(Err(_)) if !selected_ids.peek().is_empty() => {
            selected_ids.write().clear();
        }
        _ => {}
    });

    let target_for_submit = target.clone();
    let is_album = matches!(target, ShareModalTarget::Album { .. });

    let (heading, subtitle) = match &target {
        ShareModalTarget::Track {
            title,
            artist,
            album,
            ..
        } => {
            let sub = match album.as_deref().filter(|a| !a.trim().is_empty()) {
                Some(alb) => format!("{artist} · {alb}"),
                None => artist.clone(),
            };
            (title.clone(), sub)
        }
        ShareModalTarget::Album {
            title,
            artist,
            track_count,
            ..
        } => (
            title.clone(),
            format!("{artist} · {}", t.player_track_count(*track_count as u64)),
        ),
    };

    let target_blocked = matches!(
        &*check_res.read(),
        Some(Ok(check)) if check.shareable_track_count == 0
    );
    let available_recipient_ids: Vec<String> = match &*check_res.read() {
        Some(Ok(check)) if check.shareable_track_count > 0 => check
            .recipients
            .iter()
            .filter(|r| !r.already_has_all())
            .map(|r| r.user_id.clone())
            .collect(),
        _ => Vec::new(),
    };
    let selected_count = {
        let sel = selected_ids.read();
        available_recipient_ids
            .iter()
            .filter(|id| sel.contains(*id))
            .count()
    };
    let can_share =
        !target_blocked && selected_count > 0 && !sharing() && response.read().is_none();

    let run_share = move |_| {
        let current_available: Vec<String> = match &*check_res.peek() {
            Some(Ok(check)) if check.shareable_track_count > 0 => check
                .recipients
                .iter()
                .filter(|r| !r.already_has_all())
                .map(|r| r.user_id.clone())
                .collect(),
            _ => Vec::new(),
        };
        let recipient_user_ids: Vec<String> = {
            let sel = selected_ids.peek();
            current_available
                .into_iter()
                .filter(|id| sel.contains(id))
                .collect()
        };
        if recipient_user_ids.is_empty() || *sharing.peek() {
            return;
        }
        let input = match target_for_submit.clone() {
            ShareModalTarget::Track { song_id, .. } => ShareTracksInput {
                song_ids: vec![song_id],
                album_id: None,
                recipient_user_ids,
                dry_run: false,
            },
            ShareModalTarget::Album { album_id, .. } => ShareTracksInput {
                song_ids: Vec::new(),
                album_id: Some(album_id),
                recipient_user_ids,
                dry_run: false,
            },
        };
        sharing.set(true);
        error.set(None);
        spawn(async move {
            match auth.call(api::share_tracks_fn(input)).await {
                Ok(resp) => response.set(Some(resp)),
                Err(e) => error.set(Some(friendly_error(&e))),
            }
            sharing.set(false);
        });
    };

    let footer = if response.read().is_some() {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: "inline-flex items-center justify-center min-h-[40px] h-10 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold cursor-pointer hover:brightness-105 transition-[filter]",
                    onclick: move |_| on_close.call(()),
                    "{t.modal_done()}"
                }
            }
        }
    } else if target_blocked {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: "inline-flex items-center justify-center min-h-[40px] h-10 px-4 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-[13px] text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                    onclick: move |_| on_close.call(()),
                    "{t.modal_close()}"
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex items-center justify-end gap-2",
                button {
                    r#type: "button",
                    disabled: sharing(),
                    class: "inline-flex items-center justify-center min-h-[40px] h-10 px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-subtle text-[13px] text-beet-text-secondary hover:text-beet-text-primary cursor-pointer disabled:opacity-45",
                    onclick: move |_| {
                        if !*sharing.peek() {
                            on_close.call(());
                        }
                    },
                    "{t.modal_cancel()}"
                }
                ShareButton {
                    class: "min-h-[40px] h-10 rounded-[8px]",
                    sharing: sharing(),
                    ready: can_share,
                    selected: selected_count,
                    available: available_recipient_ids.len(),
                    on_share: run_share,
                }
            }
        }
    };

    rsx! {
        Modal {
            grows: true,
            on_close: move |_| {
                if !*sharing.peek() {
                    on_close.call(());
                }
            },
            header: rsx! {
                div { class: "space-y-0.5",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary flex items-center gap-2",
                        IconShare2 { size: 16, class: "text-beet-leaf-text".to_string() }
                        span { if is_album { "{t.share_title_album()}" } else { "{t.share_title_track()}" } }
                    }
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.share_subtitle()}"
                    }
                }
            },
            footer: Some(footer),

            div { class: "space-y-4",
                // Target summary card
                div { class: "flex items-center gap-3 p-3 rounded-[8px] bg-beet-surface border border-beet-border-subtle",
                    div { class: "w-10 h-10 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle flex items-center justify-center shrink-0 text-beet-leaf-text",
                        if is_album {
                            IconDisc3 { size: 18 }
                        } else {
                            IconMusic { size: 18 }
                        }
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                            "{heading}"
                        }
                        p { class: "text-[12px] text-beet-text-secondary truncate",
                            "{subtitle}"
                        }
                    }
                }

                if let Some(err) = error() {
                    div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text break-words",
                        "{err}"
                    }
                }

                // Result view or recipient selector
                if let Some(resp) = response.read().clone() {
                    div { class: "space-y-3",
                        div { class: "flex flex-wrap items-center gap-2",
                            if resp.shared_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[11px] font-medium tabular-nums-mono",
                                    IconCheck { size: 12 }
                                    "{t.share_shared_pill(resp.shared_count)}"
                                }
                            }
                            if resp.already_in_library_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary text-[11px] font-medium tabular-nums-mono",
                                    "{t.share_batch_already(resp.already_in_library_count)}"
                                }
                            }
                            if resp.failed_count > 0 {
                                span { class: "inline-flex items-center gap-1 px-2.5 py-1 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text text-[11px] font-medium tabular-nums-mono",
                                    "{t.share_batch_failed(resp.failed_count)}"
                                }
                            }
                        }

                        if !is_album {
                            div { class: "space-y-1.5",
                                for entry in resp.entries.iter() {
                                    {
                                        let line = format_share_entry_summary_localized(entry, t);
                                        let row_cls = match entry.status.as_str() {
                                            "shared" => "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text",
                                            "already_in_library" => "bg-beet-surface border-beet-border-subtle text-beet-text-secondary",
                                            _ => "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text",
                                        };
                                        rsx! {
                                            div {
                                                key: "res-{entry.recipient_user_id}-{entry.song_id}",
                                                class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                p { class: "font-medium", "{line}" }
                                                for w in entry.warnings.iter() {
                                                    p { class: "text-[11px] text-beet-gold", "{w}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            {
                                let summaries = summarize_by_recipient(&resp.entries);
                                rsx! {
                                    div { class: "space-y-1.5 max-h-60 overflow-y-auto studio-scrollbar pr-1",
                                        for summary in summaries.iter() {
                                            {
                                                let line = format_recipient_batch_line_localized(summary, t);
                                                let row_cls = if summary.failed > 0 && summary.shared == 0 {
                                                    "bg-beet-crimson-surface/60 border-beet-crimson-text/30 text-beet-crimson-text"
                                                } else if summary.shared > 0 {
                                                    "bg-beet-leaf-surface/60 border-beet-leaf-solid/30 text-beet-leaf-text"
                                                } else {
                                                    "bg-beet-surface border-beet-border-subtle text-beet-text-secondary"
                                                };
                                                rsx! {
                                                    div {
                                                        key: "sum-{summary.username}",
                                                        class: "px-3 py-2 rounded-[8px] border text-[12px] space-y-1 {row_cls}",
                                                        p { class: "font-medium", "{line}" }
                                                        for err_line in summary.errors.iter() {
                                                            p { class: "text-[11px] text-beet-crimson-text", "{err_line}" }
                                                        }
                                                        for w in summary.warnings.iter() {
                                                            p { class: "text-[11px] text-beet-gold", "{w}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(scan) = resp.scan_status.as_deref() {
                            {
                                let (scan_cls, scan_text) = format_scan_status_localized(scan, t);
                                rsx! {
                                    p { class: "text-[11px] leading-relaxed {scan_cls}",
                                        "{scan_text}"
                                    }
                                }
                            }
                        }
                    }
                } else {
                    match &*check_res.read() {
                        None => rsx! {
                            div { class: "py-6 flex items-center justify-center gap-2 text-[13px] text-beet-text-tertiary",
                                IconLoader { size: 15 }
                                span { "{t.share_checking_recipients()}" }
                            }
                        },
                        Some(Err(e)) => rsx! {
                            div { class: "rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3.5 text-[12px] text-beet-crimson-text space-y-2",
                                p { "{friendly_error(e)}" }
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center justify-center min-h-[36px] py-1.5 px-3.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[12px] font-medium transition-colors cursor-pointer",
                                    onclick: move |_| check_res.restart(),
                                    "{t.modal_retry()}"
                                }
                            }
                        },
                        Some(Ok(check)) if check.shareable_track_count == 0 => {
                            let blocked_title = if is_album {
                                t.share_cannot_share_album()
                            } else {
                                t.share_cannot_share_track()
                            };
                            let blocked_detail = check
                                .blocked_message
                                .as_deref()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| t.share_not_eligible());
                            rsx! {
                                div { class: "rounded-[8px] bg-beet-gold-surface border border-beet-gold/40 p-4 space-y-1.5 text-beet-gold",
                                    p { class: "text-[13px] font-semibold", "{blocked_title}" }
                                    p { class: "text-[12px] leading-relaxed", "{blocked_detail}" }
                                }
                            }
                        }
                        Some(Ok(check)) if check.recipients.is_empty() => rsx! {
                            div { class: "rounded-[8px] bg-beet-surface border border-beet-border-subtle p-5 text-center space-y-1.5",
                                p { class: "text-[13px] font-medium text-beet-text-primary",
                                    "{t.share_no_recipients_title()}"
                                }
                                p { class: "text-[12px] text-beet-text-tertiary leading-relaxed",
                                    "{t.share_no_recipients_body()}"
                                }
                            }
                        },
                        Some(Ok(check)) => {
                            let recipients = &check.recipients;
                            let shareable_ids: Vec<String> = recipients
                                .iter()
                                .filter(|r| !r.already_has_all())
                                .map(|r| r.user_id.clone())
                                .collect();
                            let all_selected = !shareable_ids.is_empty()
                                && shareable_ids.iter().all(|id| selected_ids.read().contains(id));
                            let everyone_has_it = shareable_ids.is_empty();
                            let partial_notice = if check.unshareable_track_count > 0 {
                                let skipped = check.unshareable_track_count;
                                let detail = check
                                    .blocked_message
                                    .as_deref()
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(|| t.share_some_skipped_default());
                                Some(t.share_tracks_will_be_skipped(skipped as u64, detail))
                            } else {
                                None
                            };
                            rsx! {
                                div { class: "space-y-2.5",
                                    if let Some(notice) = partial_notice {
                                        div { class: "rounded-[8px] bg-beet-gold-surface border border-beet-gold/40 px-3 py-2 text-[12px] text-beet-gold leading-relaxed",
                                            "{notice}"
                                        }
                                    }
                                    div { class: "flex items-center justify-between text-[12px]",
                                        span { class: "font-medium text-beet-text-secondary",
                                            "{t.share_share_with_label()}"
                                        }
                                        if shareable_ids.len() > 1 {
                                            button {
                                                r#type: "button",
                                                disabled: sharing(),
                                                class: "inline-flex items-center min-h-[36px] px-2.5 rounded-[8px] text-[12px] font-medium text-beet-accent-text hover:bg-beet-accent-surface transition-colors cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                                                onclick: move |_| {
                                                    if *sharing.peek() {
                                                        return;
                                                    }
                                                    if all_selected {
                                                        selected_ids.write().clear();
                                                    } else {
                                                        selected_ids.set(shareable_ids.iter().cloned().collect());
                                                    }
                                                },
                                                if all_selected { "{t.modal_clear_all()}" } else { "{t.modal_select_all()}" }
                                            }
                                        }
                                    }

                                    div { class: "space-y-1.5 max-h-56 overflow-y-auto studio-scrollbar pr-1",
                                        for recip in recipients.iter() {
                                            {
                                                let uid = recip.user_id.clone();
                                                let already_has = recip.already_has_all();
                                                let partial_label = if recip.has_partial() {
                                                    recip
                                                        .owned_track_count
                                                        .zip(recip.total_track_count)
                                                        .map(|(o, tot)| t.share_has_of_total(o, tot))
                                                } else {
                                                    None
                                                };
                                                if already_has {
                                                    rsx! {
                                                        div {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[8px] border bg-beet-surface/60 border-beet-border-subtle text-beet-text-tertiary opacity-75 cursor-default",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-default text-[11px] font-medium text-beet-text-secondary shrink-0",
                                                                "{t.share_already_in_library()}"
                                                            }
                                                        }
                                                    }
                                                } else {
                                                    let is_checked = selected_ids.read().contains(&uid);
                                                    let row_cls = if is_checked {
                                                        "bg-beet-leaf-surface/50 border-beet-leaf-solid/40 text-beet-text-primary"
                                                    } else {
                                                        "bg-beet-surface hover:bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary"
                                                    };
                                                    rsx! {
                                                        label {
                                                            key: "share-recip-{recip.user_id}",
                                                            class: "flex items-center justify-between gap-3 px-3 py-2.5 rounded-[8px] border transition-colors cursor-pointer {row_cls}",
                                                            div { class: "flex items-center gap-2.5 min-w-0",
                                                                input {
                                                                    r#type: "checkbox",
                                                                    class: "rounded accent-beet-leaf-solid cursor-pointer shrink-0",
                                                                    checked: is_checked,
                                                                    disabled: sharing(),
                                                                    onchange: move |_| {
                                                                        let mut set = selected_ids.write();
                                                                        if set.contains(&uid) {
                                                                            set.remove(&uid);
                                                                        } else {
                                                                            set.insert(uid.clone());
                                                                        }
                                                                    },
                                                                }
                                                                span { class: "text-[13px] font-medium truncate",
                                                                    "{recip.username}"
                                                                }
                                                            }
                                                            div { class: "flex items-center gap-2 shrink-0",
                                                                if let Some(partial) = partial_label {
                                                                    span { class: "inline-flex items-center px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 text-[11px] font-medium text-beet-gold tabular-nums-mono",
                                                                        "{partial}"
                                                                    }
                                                                }
                                                                if is_checked {
                                                                    IconCheck { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }

                                    if everyone_has_it {
                                        p { class: "text-[12px] text-beet-text-tertiary",
                                            if is_album {
                                                "{t.share_everyone_has_album()}"
                                            } else {
                                                "{t.share_everyone_has_track()}"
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
}

/// The Share button of the dialog, as wide for every number of people it can name. Up to nine also
/// before it is known who there is, so that it does not grow under the pointer.
#[component]
pub fn ShareButton(
    /// Height and corners, those of the button beside it.
    class: &'static str,
    /// It keeps its strength and the keyboard focus while it waits, a second press does nothing.
    sharing: bool,
    /// Whether there is somebody to share with.
    ready: bool,
    selected: usize,
    available: usize,
    on_share: EventHandler<MouseEvent>,
) -> Element {
    let t = use_i18n();
    let share_with = |people: usize| match people {
        0 | 1 => t.share_share_btn().to_string(),
        _ => t.share_share_with_n(people as u64),
    };
    rsx! {
        button {
            r#type: "button",
            disabled: !ready && !sharing,
            aria_busy: sharing,
            aria_disabled: sharing,
            class: "inline-flex items-center justify-center px-4 bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold not-aria-disabled:hover:brightness-105 transition-[filter,opacity] cursor-pointer aria-disabled:cursor-wait disabled:opacity-45 disabled:cursor-not-allowed {class}",
            onclick: move |event| {
                if !sharing {
                    on_share.call(event);
                }
            },
            ChangingWords {
                words: (1..=available.max(9)).map(share_with).collect::<Vec<_>>(),
                working: t.share_sharing(),
                showing: if sharing { t.share_sharing().to_string() } else { share_with(selected) },
                icon: rsx! { IconShare2 { size: 16 } },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{click, listeners};
    use std::{cell::Cell, collections::BTreeSet, rc::Rc};

    /// The button, what it renders, and how often it shared.
    fn share_button(sharing: bool, selected: usize, available: usize) -> (String, u32) {
        let shares = Rc::new(Cell::new(0));
        let mut dom = VirtualDom::new_with_props(
            |(sharing, selected, available, shares): (bool, usize, usize, Rc<Cell<u32>>)| {
                rsx! {
                    ShareButton {
                        class: "h-10",
                        sharing,
                        ready: !sharing && selected > 0,
                        selected,
                        available,
                        on_share: move |_| shares.set(shares.get() + 1),
                    }
                }
            },
            (sharing, selected, available, shares.clone()),
        );
        let button = listeners(&mut dom, "click")[0];
        click(&mut dom, button);
        (dioxus_ssr::render(&dom), shares.get())
    }

    /// Every word the button has room for, the shown one too.
    fn room(html: &str) -> BTreeSet<&str> {
        html.split("</span>")
            .filter_map(|part| part.rsplit('>').next())
            .filter(|word| !word.is_empty())
            .collect()
    }

    #[test]
    fn the_share_button_keeps_room_for_every_number_of_people() {
        let (loading, _) = share_button(false, 0, 0);
        let (found, _) = share_button(false, 2, 3);
        let (sending, _) = share_button(true, 2, 3);
        let words = room(&loading);
        assert_eq!(words.len(), 10, "{words:?}");
        for word in ["Share", "Share with 9 users", "Sharing..."] {
            assert!(words.contains(word), "{word} in {words:?}");
        }
        assert_eq!(words, room(&found));
        assert_eq!(words, room(&sending));
        assert!(room(&share_button(false, 0, 12).0).contains("Share with 12 users"));
    }

    #[test]
    fn the_share_button_works_at_full_strength_and_shares_once() {
        let (nobody, _) = share_button(false, 0, 3);
        assert!(crate::opening_tag(&nobody, "type=\"button\"").contains(" disabled=true"));
        let (chosen, shares) = share_button(false, 2, 3);
        assert!(!crate::opening_tag(&chosen, "type=\"button\"").contains(" disabled="));
        assert!(!chosen.contains("animate-spin"), "{chosen}");
        assert_eq!(shares, 1);

        let (sending, shares) = share_button(true, 2, 3);
        let tag = crate::opening_tag(&sending, "type=\"button\"");
        assert!(tag.contains("aria-busy=true"), "{tag}");
        assert!(tag.contains("aria-disabled=true"), "{tag}");
        assert!(!tag.contains(" disabled="), "keeps the focus: {tag}");
        assert!(sending.contains("animate-spin"), "{sending}");
        assert_eq!(shares, 0);
    }

    fn sample_entry(
        recipient: &str,
        status: &str,
        link_mode: Option<&str>,
        error: Option<&str>,
    ) -> ShareResultEntryDto {
        ShareResultEntryDto {
            song_id: "s1".into(),
            title: "Song One".into(),
            artist: "Artist".into(),
            album: "Album".into(),
            recipient_user_id: format!("u-{recipient}"),
            recipient_username: recipient.into(),
            status: status.into(),
            link_mode: link_mode.map(str::to_string),
            target_path: None,
            target_song_id: None,
            error: error.map(str::to_string),
            warnings: Vec::new(),
        }
    }

    #[test]
    fn formats_single_share_outcomes_clearly() {
        assert_eq!(
            format_share_entry_summary(&sample_entry("bob", "shared", Some("hardlink"), None)),
            "Shared with bob (no extra storage used)"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "carol",
                "already_in_library",
                None,
                None
            )),
            "Already in carol's library"
        );
        assert_eq!(
            format_share_entry_summary(&sample_entry(
                "dave",
                "failed",
                None,
                Some("Recipient disabled sharing")
            )),
            "dave: Recipient disabled sharing"
        );
    }

    #[test]
    fn aggregates_album_share_entries_per_recipient() {
        let entries = vec![
            sample_entry("bob", "shared", Some("hardlink"), None),
            sample_entry("bob", "shared", Some("hardlink"), None),
            sample_entry("bob", "already_in_library", None, None),
            sample_entry("carol", "failed", None, Some("Disk full")),
        ];
        let sums = summarize_by_recipient(&entries);
        assert_eq!(sums.len(), 2);
        assert_eq!(
            format_recipient_batch_line(&sums[0]),
            "bob: 2 tracks shared (no extra storage used), 1 already in library"
        );
        assert_eq!(format_recipient_batch_line(&sums[1]), "carol: 1 failed");
    }

    #[test]
    fn formats_scan_status_into_human_friendly_copy() {
        let (cls, msg) = format_scan_status("completed");
        assert_eq!(cls, "text-beet-leaf-text");
        assert!(msg.contains("Library updated"));

        let (cls, msg) = format_scan_status("no_scan_account");
        assert_eq!(cls, "text-beet-gold");
        assert!(msg.contains("scheduled library refresh"));
        assert!(!msg.contains("no_scan_account"));

        let (cls, msg) = format_scan_status("timed_out");
        assert_eq!(cls, "text-beet-gold");
        assert!(msg.contains("still running"));

        let (cls, msg) = format_scan_status("failed");
        assert_eq!(cls, "text-beet-crimson-text");
        assert!(msg.contains("Service status in Settings > Account"));

        let (cls, msg) = format_scan_status("custom_state");
        assert_eq!(cls, "text-beet-text-tertiary");
        assert_eq!(msg, "Library refresh status: custom_state");
    }
}
