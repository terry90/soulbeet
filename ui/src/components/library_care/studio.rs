//! Library Care Studio (`Library > Care`, `/library?tab=care`).
//!
//! Surfaces Soulbeet's library maintenance tools with sane 1-click defaults,
//! live WebSocket backfill progress, Multi-Listener Delete Guard protection,
//! lossless upgrade queueing, and safe Track Retag / Rematch.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::download::{ArchivalUpgradeOutcome, TriggerArchivalUpgradeRequest};
use shared::library_care::{
    AuditedFolderSummary, BackfillItemStatus, BackfillJobState, BackfillJobStatus,
    BackfillPreviewReport, BackfillRequest, BatchDeleteConfirmation, BatchDeletePreview,
    CareTrackSelection, DuplicateSelection, DuplicatesReport, LibraryAuditReport, LowBitrateQuery,
    LowBitrateReport, LowBitrateTrackItem, DEFAULT_BACKFILL_LIMIT, MAX_DUPLICATE_DELETE_BATCH,
};
use shared::system::{ReadinessSeverity, SystemReadiness};
use soulbeet_i18n::format::format_bytes;
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    friendly_error, use_auth, IconArrowRight, IconCheck, IconCopy, IconDisc3, IconDownload,
    IconLibrary, IconLoader, IconMic2, IconMusic, IconPencil, IconRefreshCw, IconShieldAlert,
    IconShieldCheck, IconSparkles, IconTrash2, IconX,
};

use super::BatchDeleteGuardModal;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CareSection {
    Backfill,
    Duplicates,
    LowBitrate,
    SplitAndFiles,
    Unmatched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BackfillFocus {
    Artwork,
    Lyrics,
}

fn format_upgrade_status_label(t: Translator, raw: &str) -> &str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "queued" | "pending" | "scheduled" => t.care_upgrade_queued(),
        "in_progress" | "running" | "searching" | "downloading" | "importing" => {
            t.care_upgrade_upgrading()
        }
        "completed" | "done" | "upgraded" => t.care_upgrade_upgraded(),
        "failed" | "error" => t.care_upgrade_retry_needed(),
        "skipped" | "cancelled" => t.care_status_skipped(),
        "lossless" => t.player_lossless(),
        "needs_match" => t.care_upgrade_needs_match(),
        "discovery" => t.player_discovery_badge(),
        "unavailable" => t.share_unavailable(),
        _ => raw,
    }
}

fn join_artist_album(artist: &str, album: &str) -> String {
    match (artist.trim(), album.trim()) {
        ("", "") => String::new(),
        (a, "") => a.to_string(),
        ("", b) => b.to_string(),
        (a, b) => format!("{a} · {b}"),
    }
}

fn backfill_status_label(t: Translator, status: BackfillItemStatus) -> (&'static str, &'static str) {
    match status {
        BackfillItemStatus::AlreadyPresent => {
            ("text-beet-text-tertiary", t.care_status_already_complete())
        }
        BackfillItemStatus::WouldWrite => ("text-beet-leaf-text", t.care_status_ready_add()),
        BackfillItemStatus::Written => ("text-beet-leaf-text", t.care_status_added()),
        BackfillItemStatus::NotFound => ("text-beet-text-tertiary", t.care_status_not_found()),
        BackfillItemStatus::Skipped => ("text-beet-text-tertiary", t.care_status_skipped()),
        BackfillItemStatus::Error => ("text-beet-crimson-text", t.care_status_could_not_fetch()),
    }
}

/// Interactive Library Care Studio embedded in `Library > Care`.
#[component]
pub fn LibraryCareStudio(
    /// Live backfill job status streamed from WebSocket (`DownloadEvent::LibraryCareProgress`).
    #[props(default)]
    live_backfill: Option<BackfillJobStatus>,
    /// Callback to sync locally initiated/cancelled backfill status back into shell state.
    #[props(default)]
    on_backfill_update: Option<EventHandler<Option<BackfillJobStatus>>>,
    /// Opens the shared Track Retag / Fix Metadata modal for a given `song_id`.
    on_open_retag: EventHandler<String>,
    /// Navigates to an internal app route (e.g. `"/settings?tab=system"`, `"/activity?tab=upgrades"`).
    #[props(default)]
    on_navigate_route: Option<EventHandler<String>>,
    /// Shows a calm shell toast when an action finishes.
    #[props(default)]
    on_toast: Option<EventHandler<String>>,
    /// Incremented by the shell whenever a library mutation completes (retag, delete, etc.).
    #[props(default)]
    refresh_rev: u64,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();

    let mut active_section = use_signal(|| CareSection::Backfill);
    let mut backfill_focus = use_signal(|| BackfillFocus::Artwork);
    let mut selected_folder_id = use_signal(|| Option::<String>::None);
    let mut all_folders = use_signal(Vec::<AuditedFolderSummary>::new);
    let mut scan_tick = use_signal(|| 0u64);

    // Monotonic request IDs to discard stale async responses on rapid filter/folder switches
    let mut audit_req_id = use_signal(|| 0u64);
    let mut dups_req_id = use_signal(|| 0u64);
    let mut low_bitrate_req_id = use_signal(|| 0u64);
    let mut backfill_user_acted = use_signal(|| false);

    // Core data signals
    let mut audit_report = use_signal(|| None::<LibraryAuditReport>);
    let mut audit_loading = use_signal(|| true);
    let mut audit_error = use_signal(|| None::<String>);

    let mut duplicates_report = use_signal(|| None::<DuplicatesReport>);
    let mut duplicates_loading = use_signal(|| true);
    let mut duplicates_error = use_signal(|| None::<String>);

    let mut low_bitrate_report = use_signal(|| None::<LowBitrateReport>);
    let mut low_bitrate_loading = use_signal(|| true);
    let mut low_bitrate_error = use_signal(|| None::<String>);
    let mut low_bitrate_max_kbps = use_signal(|| Some(256u32));
    let mut low_bitrate_format = use_signal(|| Option::<String>::None);

    let mut readiness_summary = use_signal(|| None::<SystemReadiness>);

    // Backfill controls & preview
    let mut backfill_artwork = use_signal(|| true);
    let mut backfill_lyrics = use_signal(|| true);
    let mut backfill_overwrite = use_signal(|| false);
    let mut backfill_preview = use_signal(|| None::<BackfillPreviewReport>);
    let mut backfill_preview_loading = use_signal(|| false);
    let mut backfill_starting = use_signal(|| false);
    let mut backfill_cancelling = use_signal(|| false);
    let mut backfill_error = use_signal(|| None::<String>);
    let mut local_backfill = use_signal(|| None::<BackfillJobStatus>);

    // Duplicates selection & Batch Delete Guard modal
    // Each automatic selection remembers the specific copy to keep. Manual choices have none.
    let mut selected_duplicates = use_signal(HashMap::<String, Option<String>>::new);
    let mut delete_preview = use_signal(|| None::<BatchDeletePreview>);
    let mut delete_preview_loading = use_signal(|| false);
    let mut delete_executing = use_signal(|| false);
    let mut delete_error = use_signal(|| None::<String>);

    // Low-bitrate per-track upgrade queueing state
    let mut upgrading_songs = use_signal(HashSet::<String>::new);
    let mut upgrade_status_overrides = use_signal(HashMap::<String, String>::new);

    let live_backfill_present = use_signal(|| false);
    {
        let mut present = live_backfill_present;
        if live_backfill.is_some() && !*present.peek() {
            present.set(true);
        }
    }

    // Hydrate current backfill status + readiness once on mount (never clobbering live WS or user clicks)
    use_effect(move || {
        spawn(async move {
            if let Ok(status) = auth.call(api::library_care_backfill_status()).await {
                if !*backfill_user_acted.peek() && !*live_backfill_present.peek() {
                    local_backfill.set(status.clone());
                    if let Some(cb) = on_backfill_update {
                        cb.call(status);
                    }
                }
            }
            if let Ok(r) = auth.call(api::get_system_readiness()).await {
                readiness_summary.set(Some(r));
            }
        });
    });

    // Load audit + duplicates whenever folder filter, manual rescan, or external refresh_rev changes
    use_effect(use_reactive(&refresh_rev, move |_| {
        let _ = scan_tick();
        let fid = selected_folder_id();
        let next_audit_id = *audit_req_id.peek() + 1;
        audit_req_id.set(next_audit_id);
        let next_dups_id = *dups_req_id.peek() + 1;
        dups_req_id.set(next_dups_id);

        audit_loading.set(true);
        audit_error.set(None);
        duplicates_loading.set(true);
        duplicates_error.set(None);
        selected_duplicates.write().clear();

        let fid_audit = fid.clone();
        let is_unfiltered = fid_audit.is_none();
        spawn(async move {
            match auth
                .call(api::library_care_audit(fid_audit, Some(50)))
                .await
            {
                Ok(report) => {
                    if *audit_req_id.peek() == next_audit_id {
                        if is_unfiltered || all_folders.peek().is_empty() {
                            all_folders.set(report.folders_audited.clone());
                        }
                        audit_report.set(Some(report));
                    }
                }
                Err(e) => {
                    if *audit_req_id.peek() == next_audit_id {
                        audit_error.set(Some(friendly_error(&e)));
                    }
                }
            }
            if *audit_req_id.peek() == next_audit_id {
                audit_loading.set(false);
            }
        });

        spawn(async move {
            match auth.call(api::library_care_duplicates(fid)).await {
                Ok(report) => {
                    if *dups_req_id.peek() == next_dups_id {
                        duplicates_report.set(Some(report));
                    }
                }
                Err(e) => {
                    if *dups_req_id.peek() == next_dups_id {
                        duplicates_report.set(None);
                        duplicates_error.set(Some(friendly_error(&e)));
                    }
                }
            }
            if *dups_req_id.peek() == next_dups_id {
                duplicates_loading.set(false);
            }
        });
    }));

    // Load low-bitrate list when folder or format/bitrate filters change
    use_effect(use_reactive(&refresh_rev, move |_| {
        let _ = scan_tick();
        let query = LowBitrateQuery {
            folder_id: selected_folder_id(),
            format: low_bitrate_format(),
            max_bitrate_kbps: low_bitrate_max_kbps(),
            offset: 0,
            limit: Some(50),
        };
        let next_low_id = *low_bitrate_req_id.peek() + 1;
        low_bitrate_req_id.set(next_low_id);
        low_bitrate_loading.set(true);
        low_bitrate_error.set(None);
        upgrade_status_overrides.write().clear();
        spawn(async move {
            match auth.call(api::library_care_low_bitrate(query)).await {
                Ok(report) => {
                    if *low_bitrate_req_id.peek() == next_low_id {
                        low_bitrate_report.set(Some(report));
                    }
                }
                Err(e) => {
                    if *low_bitrate_req_id.peek() == next_low_id {
                        low_bitrate_error.set(Some(friendly_error(&e)));
                    }
                }
            }
            if *low_bitrate_req_id.peek() == next_low_id {
                low_bitrate_loading.set(false);
            }
        });
    }));

    let effective_backfill = live_backfill.or_else(|| local_backfill.read().clone());
    let backfill_is_active = effective_backfill
        .as_ref()
        .is_some_and(|st| !st.state.is_terminal());

    let build_backfill_request = move || BackfillRequest {
        selection: CareTrackSelection::AllMissingFromAudit {
            folder_id: selected_folder_id(),
            limit: DEFAULT_BACKFILL_LIMIT,
        },
        artwork: backfill_artwork(),
        lyrics: backfill_lyrics(),
        overwrite: backfill_overwrite(),
    };

    let run_backfill_preview = move |_| {
        if !backfill_artwork() && !backfill_lyrics() {
            backfill_error.set(Some(t.care_choose_art_or_lyrics().to_string()));
            return;
        }
        let req = build_backfill_request();
        backfill_error.set(None);
        backfill_preview_loading.set(true);
        spawn(async move {
            match auth.call(api::library_care_backfill_preview(req)).await {
                Ok(preview) => backfill_preview.set(Some(preview)),
                Err(e) => backfill_error.set(Some(friendly_error(&e))),
            }
            backfill_preview_loading.set(false);
        });
    };

    let start_backfill = move |_| {
        if !backfill_artwork() && !backfill_lyrics() {
            backfill_error.set(Some(t.care_choose_art_or_lyrics().to_string()));
            return;
        }
        backfill_user_acted.set(true);
        let req = build_backfill_request();
        backfill_error.set(None);
        backfill_starting.set(true);
        spawn(async move {
            match auth.call(api::library_care_backfill_start(req)).await {
                Ok(status) => {
                    local_backfill.set(Some(status.clone()));
                    if let Some(cb) = on_backfill_update {
                        cb.call(Some(status));
                    }
                    if let Some(toast) = on_toast {
                        toast.call(t.care_started_backfill_toast().to_string());
                    }
                }
                Err(e) => backfill_error.set(Some(friendly_error(&e))),
            }
            backfill_starting.set(false);
        });
    };

    let cancel_backfill = move |_| {
        backfill_user_acted.set(true);
        backfill_cancelling.set(true);
        spawn(async move {
            match auth.call(api::library_care_backfill_cancel()).await {
                Ok(status) => {
                    local_backfill.set(status.clone());
                    if let Some(cb) = on_backfill_update {
                        cb.call(status);
                    }
                }
                Err(e) => backfill_error.set(Some(friendly_error(&e))),
            }
            backfill_cancelling.set(false);
        });
    };

    let open_duplicate_delete_preview = move |_| {
        if delete_preview_loading() || delete_executing() || duplicates_loading() {
            return;
        }
        let scan = dups_req_id();
        let selections: Vec<_> = selected_duplicates
            .read()
            .iter()
            .take(MAX_DUPLICATE_DELETE_BATCH)
            .map(|(song_id, keep_song_id)| DuplicateSelection {
                song_id: song_id.clone(),
                keep_song_id: keep_song_id.clone(),
            })
            .collect();
        if selections.is_empty() {
            return;
        }
        delete_error.set(None);
        delete_preview_loading.set(true);
        spawn(async move {
            let result = auth
                .call(api::library_care_duplicates_preview_delete(selections))
                .await;
            if dups_req_id() == scan {
                match result {
                    Ok(preview) => delete_preview.set(Some(preview)),
                    Err(e) => delete_error.set(Some(friendly_error(&e))),
                }
            }
            delete_preview_loading.set(false);
        });
    };

    let execute_duplicate_delete = move |confirmation: BatchDeleteConfirmation| {
        if delete_executing()
            || delete_preview.read().as_ref().and_then(|p| p.confirmation.as_ref())
                != Some(&confirmation)
        {
            return;
        }
        delete_error.set(None);
        delete_executing.set(true);
        spawn(async move {
            match auth
                .call(api::library_care_duplicates_execute_delete(confirmation))
                .await
            {
                Ok(result) => {
                    delete_preview.set(None);
                    selected_duplicates.write().clear();
                    scan_tick += 1;
                    if let Some(toast) = on_toast {
                        toast.call(result.message);
                    }
                }
                Err(e) => delete_error.set(Some(friendly_error(&e))),
            }
            delete_executing.set(false);
        });
    };

    let mut trigger_upgrade_for_item = move |item: LowBitrateTrackItem| {
        let sid = item.song_id.clone();
        upgrading_songs.write().insert(sid.clone());
        let req = TriggerArchivalUpgradeRequest {
            navidrome_song_id: Some(item.song_id),
            discovery_track_id: None,
            artist: item.artist,
            title: item.title,
            album: Some(item.album),
            recording_mbid: item.recording_mbid,
            folder_id: item.folder_id,
            codec: Some(item.format),
            duration_s: item.duration_secs,
            trigger_reason: "manual".to_string(),
        };
        spawn(async move {
            match auth.call(api::trigger_archival_upgrade(req)).await {
                Ok(outcome) => {
                    let (badge, toast_msg) = match outcome {
                        ArchivalUpgradeOutcome::Enqueued { .. } => {
                            ("queued", t.care_upgrade_toast_queued().to_string())
                        }
                        ArchivalUpgradeOutcome::AlreadyScheduled { .. } => (
                            "queued",
                            t.care_upgrade_toast_already_queued().to_string(),
                        ),
                        ArchivalUpgradeOutcome::AlreadyLossless { .. } => (
                            "lossless",
                            t.care_upgrade_toast_already_lossless().to_string(),
                        ),
                        ArchivalUpgradeOutcome::SkippedUnmatched => (
                            "needs_match",
                            t.care_upgrade_toast_needs_match().to_string(),
                        ),
                        ArchivalUpgradeOutcome::SkippedNotKept => (
                            "discovery",
                            t.care_upgrade_toast_discovery().to_string(),
                        ),
                        ArchivalUpgradeOutcome::Disabled | ArchivalUpgradeOutcome::NotFastAcquired => (
                            "unavailable",
                            t.care_upgrade_toast_unavailable().to_string(),
                        ),
                    };
                    upgrade_status_overrides
                        .write()
                        .insert(sid.clone(), badge.to_string());
                    if let Some(toast) = on_toast {
                        toast.call(toast_msg);
                    }
                }
                Err(e) => {
                    if let Some(toast) = on_toast {
                        toast.call(friendly_error(&e));
                    }
                }
            }
            upgrading_songs.write().remove(&sid);
        });
    };

    let audit = audit_report();
    let duplicates = duplicates_report();
    let low_bitrate = low_bitrate_report();
    let folders = all_folders();
    let show_folder_selector = folders.len() > 1 || selected_folder_id().is_some();

    let missing_art_count = audit.as_ref().map_or(0, |a| a.summary.missing_cover_art);
    let missing_lyrics_count = audit.as_ref().map_or(0, |a| a.summary.missing_lyrics);
    let duplicate_groups_count = duplicates.as_ref().map_or(0, |d| d.total_groups);
    let low_bitrate_count = low_bitrate.as_ref().map_or(0, |l| l.total);
    let split_and_files_count = audit.as_ref().map_or(0, |a| {
        a.summary.split_albums + a.summary.untracked_on_disk + a.summary.missing_in_navidrome
    });
    let unmatched_count = audit.as_ref().map_or(0, |a| a.summary.missing_mbids);

    let readiness_needs_attention = readiness_summary.read().as_ref().is_some_and(|r| {
        matches!(
            r.overall,
            ReadinessSeverity::Attention | ReadinessSeverity::ActionNeeded
        )
    });

    let selected_dup_count = selected_duplicates.read().len();
    let duplicate_selection_busy =
        duplicates_loading() || delete_preview_loading() || delete_executing();
    let scope = selected_folder_id();
    let lower_quality_ids: HashMap<_, _> = duplicates
        .iter()
        .flat_map(|report| &report.groups)
        .flat_map(|group| group.lower_quality_copies().map(move |copy| (copy, group)))
        .filter(|(copy, _)| scope.is_none() || copy.folder_id == scope)
        .take(MAX_DUPLICATE_DELETE_BATCH)
        .map(|(copy, group)| (copy.song_id.clone(), group.recommended_keep_song_id.clone()))
        .collect();

    rsx! {
        div { class: "space-y-6",
            // Header row
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "min-w-0 space-y-1",
                    h2 { class: "text-[20px] font-bold tracking-[-0.02em] text-beet-text-primary",
                        "{t.care_title()}"
                    }
                    p { class: "text-[13px] text-beet-text-secondary",
                        "{t.care_subtitle()}"
                    }
                }
                div { class: "flex flex-wrap items-center gap-2 min-w-0 max-w-full",
                    if show_folder_selector {
                        select {
                            aria_label: "{t.care_filter_folder_aria()}",
                            value: selected_folder_id().unwrap_or_default(),
                            onchange: move |e| {
                                let v = e.value();
                                selected_folder_id.set(if v.is_empty() { None } else { Some(v) });
                                backfill_preview.set(None);
                                scan_tick += 1;
                            },
                            class: "min-h-[44px] sm:min-h-0 sm:h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] text-beet-text-primary cursor-pointer max-w-full",
                            option { value: "", "{t.care_all_my_folders()}" }
                            for f in folders.iter() {
                                option { key: "{f.folder_id}", value: "{f.folder_id}", "{f.name}" }
                            }
                        }
                    }
                    button {
                        r#type: "button",
                        disabled: audit_loading() || duplicates_loading(),
                        class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary disabled:opacity-50 transition-colors cursor-pointer",
                        onclick: move |_| scan_tick += 1,
                        if audit_loading() {
                            IconLoader { size: 13 }
                            span { "{t.care_scanning()}" }
                        } else {
                            IconRefreshCw { size: 13 }
                            span { "{t.care_run_health_scan()}" }
                        }
                    }
                }
            }

            // Calm readiness nudge if something like Automatic Library Refresh needs attention
            if readiness_needs_attention {
                if let Some(nav_cb) = on_navigate_route {
                    div { class: "rounded-[12px] bg-beet-gold-surface border border-beet-gold/30 px-4 py-3 flex flex-wrap items-center justify-between gap-3",
                        div { class: "flex items-center gap-2.5 min-w-0 flex-1 text-[13px] text-beet-gold",
                            IconShieldAlert { size: 16, class: "shrink-0".to_string() }
                            span { "{t.care_readiness_banner()}" }
                        }
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-1 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface border border-beet-gold/35 text-[12px] font-semibold text-beet-gold hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                            onclick: move |_| nav_cb.call("/settings?tab=system".to_string()),
                            span { "{t.care_open_readiness()}" }
                            IconArrowRight { size: 12 }
                        }
                    }
                }
            }

            if let Some(err) = audit_error() {
                div { class: "rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3.5 text-[13px] text-beet-crimson-text",
                    "{err}"
                }
            }

            // 6 Clickable Health Summary Cards
            div { class: "grid grid-cols-2 md:grid-cols-3 gap-3",
                SummaryCard {
                    label: t.care_metric_missing_art(),
                    count: missing_art_count,
                    loading: audit_loading() && audit.is_none(),
                    active: active_section() == CareSection::Backfill && backfill_focus() == BackfillFocus::Artwork,
                    accent_when_nonzero: "text-beet-accent-text",
                    onclick: move |_| {
                        backfill_artwork.set(true);
                        backfill_focus.set(BackfillFocus::Artwork);
                        active_section.set(CareSection::Backfill);
                    },
                    icon: rsx! { IconDisc3 { size: 15 } },
                }
                SummaryCard {
                    label: t.care_metric_missing_lyrics(),
                    count: missing_lyrics_count,
                    loading: audit_loading() && audit.is_none(),
                    active: active_section() == CareSection::Backfill && backfill_focus() == BackfillFocus::Lyrics,
                    accent_when_nonzero: "text-beet-accent-text",
                    onclick: move |_| {
                        backfill_lyrics.set(true);
                        backfill_focus.set(BackfillFocus::Lyrics);
                        active_section.set(CareSection::Backfill);
                    },
                    icon: rsx! { IconMic2 { size: 15 } },
                }
                SummaryCard {
                    label: t.care_metric_duplicates(),
                    count: duplicate_groups_count,
                    loading: duplicates_loading() && duplicates.is_none(),
                    active: active_section() == CareSection::Duplicates,
                    accent_when_nonzero: "text-beet-gold",
                    onclick: move |_| active_section.set(CareSection::Duplicates),
                    icon: rsx! { IconCopy { size: 15 } },
                }
                SummaryCard {
                    label: t.care_metric_low_bitrate(),
                    count: low_bitrate_count,
                    loading: low_bitrate_loading() && low_bitrate.is_none(),
                    active: active_section() == CareSection::LowBitrate,
                    accent_when_nonzero: "text-beet-gold",
                    onclick: move |_| active_section.set(CareSection::LowBitrate),
                    icon: rsx! { IconSparkles { size: 15 } },
                }
                SummaryCard {
                    label: t.care_metric_split_unindexed(),
                    count: split_and_files_count,
                    loading: audit_loading() && audit.is_none(),
                    active: active_section() == CareSection::SplitAndFiles,
                    accent_when_nonzero: "text-beet-gold",
                    onclick: move |_| active_section.set(CareSection::SplitAndFiles),
                    icon: rsx! { IconLibrary { size: 15 } },
                }
                SummaryCard {
                    label: t.care_metric_unmatched(),
                    count: unmatched_count,
                    loading: audit_loading() && audit.is_none(),
                    active: active_section() == CareSection::Unmatched,
                    accent_when_nonzero: "text-beet-gold",
                    onclick: move |_| active_section.set(CareSection::Unmatched),
                    icon: rsx! { IconMusic { size: 15 } },
                }
            }

            // Active Tool Section
            match active_section() {
                CareSection::Backfill => rsx! {
                    div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-4",
                        div { class: "flex flex-wrap items-start justify-between gap-3",
                            div { class: "space-y-1 min-w-0",
                                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                    "{t.care_backfill_title()}"
                                }
                                p { class: "text-[13px] text-beet-text-secondary",
                                    "{t.care_backfill_desc()}"
                                }
                            }
                            div { class: "flex flex-wrap items-center gap-2 min-w-0 max-w-full",
                                button {
                                    r#type: "button",
                                    disabled: backfill_preview_loading() || backfill_is_active,
                                    class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary disabled:opacity-50 transition-colors cursor-pointer",
                                    onclick: run_backfill_preview,
                                    if backfill_preview_loading() {
                                        IconLoader { size: 13 }
                                        span { "{t.care_previewing()}" }
                                    } else {
                                        span { "{t.care_preview_changes()}" }
                                    }
                                }
                                button {
                                    r#type: "button",
                                    disabled: backfill_starting() || backfill_is_active,
                                    class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold disabled:opacity-50 transition-[filter] cursor-pointer",
                                    onclick: start_backfill,
                                    if backfill_starting() {
                                        IconLoader { size: 13 }
                                        span { "{t.care_starting()}" }
                                    } else {
                                        IconSparkles { size: 13 }
                                        span { "{t.care_fill_missing_btn()}" }
                                    }
                                }
                            }
                        }

                        // Simple sane-default checkboxes
                        div { class: "flex flex-wrap items-center gap-x-4 gap-y-2 pt-1 text-[13px]",
                            label { class: "inline-flex items-center gap-2 min-h-[36px] sm:min-h-0 text-beet-text-primary cursor-pointer",
                                input {
                                    r#type: "checkbox",
                                    checked: backfill_artwork(),
                                    disabled: backfill_is_active,
                                    onchange: move |e| {
                                        let checked = e.checked();
                                        backfill_artwork.set(checked);
                                        backfill_preview.set(None);
                                        if checked && !*backfill_lyrics.peek() {
                                            backfill_focus.set(BackfillFocus::Artwork);
                                        } else if !checked && *backfill_lyrics.peek() {
                                            backfill_focus.set(BackfillFocus::Lyrics);
                                        }
                                    },
                                }
                                span { "{t.care_cover_art_missing(missing_art_count)}" }
                            }
                            label { class: "inline-flex items-center gap-2 min-h-[36px] sm:min-h-0 text-beet-text-primary cursor-pointer",
                                input {
                                    r#type: "checkbox",
                                    checked: backfill_lyrics(),
                                    disabled: backfill_is_active,
                                    onchange: move |e| {
                                        let checked = e.checked();
                                        backfill_lyrics.set(checked);
                                        backfill_preview.set(None);
                                        if checked && !*backfill_artwork.peek() {
                                            backfill_focus.set(BackfillFocus::Lyrics);
                                        } else if !checked && *backfill_artwork.peek() {
                                            backfill_focus.set(BackfillFocus::Artwork);
                                        }
                                    },
                                }
                                span { "{t.care_synced_lyrics_missing(missing_lyrics_count)}" }
                            }
                            label { class: "inline-flex items-center gap-2 min-h-[36px] sm:min-h-0 text-beet-text-tertiary hover:text-beet-text-secondary cursor-pointer sm:ml-auto text-[12px]",
                                input {
                                    r#type: "checkbox",
                                    checked: backfill_overwrite(),
                                    disabled: backfill_is_active,
                                    onchange: move |e| {
                                        backfill_overwrite.set(e.checked());
                                        backfill_preview.set(None);
                                    },
                                }
                                span { "{t.care_replace_existing()}" }
                            }
                        }

                        if let Some(err) = backfill_error() {
                            div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[12px] text-beet-crimson-text",
                                "{err}"
                            }
                        }

                        // Live WebSocket Backfill Progress Card
                        if let Some(job) = effective_backfill {
                            {
                                let pct = if job.total > 0 {
                                    ((job.processed.min(job.total) as f64 / job.total as f64) * 100.0).round() as u32
                                } else {
                                    0
                                };
                                let state_label = match job.state {
                                    BackfillJobState::Running => t.care_backfill_working(),
                                    BackfillJobState::Scanning => t.care_backfill_refreshing(),
                                    BackfillJobState::Completed => t.care_backfill_complete(),
                                    BackfillJobState::Cancelled => t.care_backfill_cancelled(),
                                    BackfillJobState::Failed => t.care_backfill_stopped(),
                                };
                                let bar_cls = match job.state {
                                    BackfillJobState::Completed => "bg-beet-leaf-solid",
                                    BackfillJobState::Failed => "bg-beet-crimson-solid",
                                    BackfillJobState::Cancelled => "bg-beet-gold",
                                    _ => "bg-beet-accent-solid",
                                };
                                rsx! {
                                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-default p-4 space-y-3",
                                        div { class: "flex flex-wrap items-center justify-between gap-2",
                                            div { class: "min-w-0",
                                                p { class: "text-[13px] font-semibold text-beet-text-primary flex items-center gap-2",
                                                    if !job.state.is_terminal() {
                                                        IconLoader { size: 13, class: "text-beet-accent-text".to_string() }
                                                    } else if job.state == BackfillJobState::Completed {
                                                        IconCheck { size: 13, class: "text-beet-leaf-text".to_string() }
                                                    }
                                                    span { "{state_label}" }
                                                }
                                                if let Some(cur) = job.current_label.as_deref() {
                                                    p { class: "text-[12px] text-beet-text-secondary truncate mt-0.5",
                                                        "{cur}"
                                                    }
                                                }
                                            }
                                            div { class: "flex items-center gap-2 shrink-0",
                                                span { class: "tabular-nums-mono text-[12px] font-semibold text-beet-text-primary",
                                                    "{job.processed} / {job.total} ({pct}%)"
                                                }
                                                if !job.state.is_terminal() {
                                                    button {
                                                        r#type: "button",
                                                        disabled: backfill_cancelling(),
                                                        class: "inline-flex items-center gap-1 min-h-[44px] sm:min-h-0 sm:h-8 px-2.5 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
                                                        onclick: cancel_backfill,
                                                        IconX { size: 12 }
                                                        span { "{t.modal_cancel()}" }
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "h-2 rounded-full bg-beet-sunken overflow-hidden",
                                            div {
                                                class: "h-full rounded-full transition-[width] duration-300 {bar_cls}",
                                                style: "width: {pct}%",
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-3 text-[11px] tabular-nums-mono text-beet-text-secondary",
                                            span { class: "text-beet-leaf-text", "{t.care_backfill_art_added(job.artwork_written)}" }
                                            span { class: "text-beet-leaf-text", "{t.care_backfill_lyrics_added(job.lyrics_written)}" }
                                            if job.not_found > 0 {
                                                span { "{t.care_backfill_not_found(job.not_found)}" }
                                            }
                                            if job.errors > 0 {
                                                span { class: "text-beet-crimson-text", "{t.care_backfill_errors(job.errors as u64)}" }
                                            }
                                        }
                                        if let Some(err_msg) = job.error_message.as_deref() {
                                            p { class: "text-[12px] text-beet-crimson-text", "{err_msg}" }
                                        }
                                    }
                                }
                            }
                        }

                        // Dry-Run Preview Table
                        if let Some(prev) = backfill_preview() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3",
                                div { class: "flex flex-wrap items-center justify-between gap-2",
                                    p { class: "text-[13px] font-semibold text-beet-text-primary",
                                        "{t.care_dry_run_preview(prev.previewed_count, prev.total_matching)}"
                                    }
                                    div { class: "flex flex-wrap items-center gap-2 text-[11px] tabular-nums-mono",
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface text-beet-leaf-text",
                                            "{t.care_art_ready(prev.would_write_artwork)}"
                                        }
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface text-beet-leaf-text",
                                            "{t.care_lyrics_ready(prev.would_write_lyrics)}"
                                        }
                                        if prev.not_found > 0 {
                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high text-beet-text-secondary",
                                                "{t.care_backfill_not_found(prev.not_found)}"
                                            }
                                        }
                                    }
                                }
                                if prev.entries.is_empty() {
                                    p { class: "text-[12px] text-beet-text-secondary",
                                        "{t.care_nothing_to_add()}"
                                    }
                                } else {
                                    div { class: "divide-y divide-beet-border-subtle max-h-72 overflow-y-auto studio-scrollbar",
                                        for row in prev.entries.iter() {
                                            {
                                                let meta_line = join_artist_album(&row.artist, &row.album);
                                                rsx! {
                                                    div {
                                                        key: "{row.song_id}",
                                                        class: "py-2 flex flex-wrap items-center justify-between gap-2 text-[12px] min-w-0",
                                                        div { class: "min-w-[180px] flex-1",
                                                            p { class: "font-medium text-beet-text-primary truncate", "{row.title}" }
                                                            if !meta_line.is_empty() {
                                                                p { class: "text-[11px] text-beet-text-secondary truncate", "{meta_line}" }
                                                            }
                                                        }
                                                        div { class: "flex flex-wrap items-center gap-2 max-w-full tabular-nums-mono text-[11px]",
                                                            if let Some(st) = row.artwork_status {
                                                                {
                                                                    let (cls, label) = backfill_status_label(t, st);
                                                                    rsx! { span { class: "whitespace-nowrap {cls}", "{t.care_art_prefix(label)}" } }
                                                                }
                                                            }
                                                            if let Some(st) = row.lyrics_status {
                                                                {
                                                                    let (cls, label) = backfill_status_label(t, st);
                                                                    rsx! { span { class: "whitespace-nowrap {cls}", "{t.care_lyrics_prefix(label)}" } }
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
                },

                CareSection::Duplicates => rsx! {
                    div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-4",
                        div { class: "flex flex-wrap items-start justify-between gap-3",
                            div { class: "space-y-1 min-w-0",
                                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                    "{t.care_duplicates_title()}"
                                }
                                p { class: "text-[13px] text-beet-text-secondary",
                                    "{t.care_duplicates_desc(MAX_DUPLICATE_DELETE_BATCH)}"
                                }
                            }
                            if let Some(rep) = duplicates.as_ref() {
                                if !rep.groups.is_empty() {
                                    div { class: "flex flex-wrap items-center gap-2 min-w-0 max-w-full",
                                        if !lower_quality_ids.is_empty() {
                                            button {
                                                r#type: "button",
                                                class: "min-h-[44px] sm:min-h-0 sm:h-9 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer",
                                                disabled: duplicate_selection_busy,
                                                onclick: move |_| selected_duplicates.set(lower_quality_ids.clone()),
                                                "{t.care_select_lower_quality()}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            disabled: selected_dup_count == 0 || duplicate_selection_busy,
                                            class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-crimson-solid text-beet-text-primary hover:brightness-110 disabled:opacity-45 text-[12px] font-semibold transition-[filter] cursor-pointer",
                                            onclick: open_duplicate_delete_preview,
                                            if delete_preview_loading() {
                                                IconLoader { size: 13 }
                                                span { "{t.care_checking_protection()}" }
                                            } else {
                                                IconTrash2 { size: 13 }
                                                span { "{t.care_review_remove_n(selected_dup_count)}" }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(err) = duplicates_error().or_else(|| delete_error.read().clone()) {
                            div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[12px] text-beet-crimson-text",
                                "{err}"
                            }
                        }
                        if duplicates_loading() && duplicates.is_none() {
                            div { class: "py-8 flex items-center justify-center gap-2 text-[13px] text-beet-text-secondary",
                                IconLoader { size: 15 }
                                span { "{t.care_scanning_duplicates()}" }
                            }
                        } else if let Some(rep) = duplicates {
                            if rep.groups.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-1.5",
                                    IconShieldCheck { size: 24, class: "mx-auto text-beet-leaf-text".to_string() }
                                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                                        "{t.care_no_duplicates_title()}"
                                    }
                                    p { class: "text-[12px] text-beet-text-secondary",
                                        "{t.care_no_duplicates_body()}"
                                    }
                                }
                            } else {
                                div { class: "space-y-3",
                                    for group in rep.groups.iter() {
                                        div {
                                            key: "{group.group_key}",
                                            class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3",
                                            div { class: "flex flex-wrap items-center justify-between gap-2 min-w-0",
                                                div { class: "min-w-0",
                                                    p { class: "text-[14px] font-semibold text-beet-text-primary truncate",
                                                        "{group.title}"
                                                    }
                                                    p { class: "text-[12px] text-beet-text-secondary truncate",
                                                        "{group.artist}"
                                                    }
                                                }
                                                if group.same_recording != Some(true) {
                                                    span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 text-beet-gold text-[11px] font-medium shrink-0",
                                                        if group.same_recording == Some(false) {
                                                            "{t.care_different_recordings()}"
                                                        } else {
                                                            "{t.care_check_versions()}"
                                                        }
                                                    }
                                                }
                                            }
                                            div { class: "grid grid-cols-1 md:grid-cols-2 gap-2.5",
                                                for copy in group.copies.iter() {
                                                    {
                                                        let is_keep = group.same_recording == Some(true)
                                                            && copy.is_own_folder
                                                            && group.recommended_keep_song_id.as_deref() == Some(copy.song_id.as_str());
                                                        let outside_scope = scope.is_some() && copy.folder_id != scope;
                                                        let is_checked = selected_duplicates.read().contains_key(&copy.song_id);
                                                        let sid = copy.song_id.clone();
                                                        let fmt_text = match (copy.format.as_deref(), copy.bitrate_kbps) {
                                                            (Some(f), Some(br)) if br > 0 => format!("{} · {br} kbps", f.to_ascii_uppercase()),
                                                            (Some(f), _) => f.to_ascii_uppercase(),
                                                            _ => t.care_audio_fallback().to_string(),
                                                        };
                                                        let card_cls = if is_checked {
                                                            "rounded-[10px] bg-beet-crimson-surface/50 border border-beet-crimson-text/45 p-3 space-y-1.5"
                                                        } else if is_keep {
                                                            "rounded-[10px] bg-beet-surface-low border border-beet-leaf-solid/35 p-3 space-y-1.5"
                                                        } else {
                                                            "rounded-[10px] bg-beet-surface-low border border-beet-border-subtle p-3 space-y-1.5"
                                                        };
                                                        rsx! {
                                                            div {
                                                                key: "{copy.song_id}",
                                                                class: "{card_cls}",
                                                                div { class: "flex flex-wrap items-start justify-between gap-2 min-w-0",
                                                                    label { class: "inline-flex items-start gap-2 min-w-[160px] flex-1 cursor-pointer",
                                                                        input {
                                                                            r#type: "checkbox",
                                                                            disabled: !copy.is_own_folder || outside_scope || duplicate_selection_busy
                                                                                || (!is_checked && selected_dup_count >= MAX_DUPLICATE_DELETE_BATCH),
                                                                            checked: is_checked,
                                                                            class: "mt-0.5 shrink-0",
                                                                            onchange: move |e| {
                                                                                let mut set = selected_duplicates.write();
                                                                                if e.checked() {
                                                                                    if set.len() < MAX_DUPLICATE_DELETE_BATCH {
                                                                                        // Selecting the keeper cancels suggestions that relied on it.
                                                                                        set.retain(|_, keep| keep.as_ref() != Some(&sid));
                                                                                        set.insert(sid.clone(), None);
                                                                                    }
                                                                                } else {
                                                                                    set.remove(&sid);
                                                                                }
                                                                            },
                                                                        }
                                                                        div { class: "min-w-0 flex-1",
                                                                            p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                                "{copy.album}"
                                                                            }
                                                                            p { class: "tabular-nums-mono text-[11px] text-beet-text-secondary flex flex-wrap items-center gap-x-1.5 gap-y-0.5",
                                                                                span { class: "whitespace-nowrap", "{fmt_text}" }
                                                                                if let Some(sz) = copy.file_size_bytes {
                                                                                    span { class: "whitespace-nowrap", "· {format_bytes(t.0, sz)}" }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    if is_keep {
                                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[10px] font-semibold whitespace-nowrap shrink-0",
                                                                            "{t.care_your_best_copy()}"
                                                                        }
                                                                    } else if !copy.is_own_folder || outside_scope {
                                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high text-beet-text-tertiary text-[10px] font-semibold whitespace-nowrap shrink-0",
                                                                            "{t.care_other_folder()}"
                                                                        }
                                                                    }
                                                                }
                                                                div { class: "flex flex-wrap items-center gap-2 pl-6 text-[11px] text-beet-text-tertiary",
                                                                    if let Some(fl) = copy.folder_label.as_deref() {
                                                                        span { "{fl}" }
                                                                    }
                                                                    if copy.starred {
                                                                        span { class: "text-beet-gold", "{t.care_favorited()}" }
                                                                    }
                                                                    if copy.rating > 0 {
                                                                        span { class: "text-beet-gold tabular-nums-mono", "{t.care_n_stars(copy.rating as u64)}" }
                                                                    }
                                                                    if copy.play_count > 0 {
                                                                        span { class: "tabular-nums-mono", "{t.care_n_plays(copy.play_count as u64)}" }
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
                    }
                },

                CareSection::LowBitrate => rsx! {
                    div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-4",
                        div { class: "flex flex-wrap items-start justify-between gap-3",
                            div { class: "space-y-1 min-w-0",
                                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                    "{t.care_low_bitrate_title()}"
                                }
                                p { class: "text-[13px] text-beet-text-secondary",
                                    "{t.care_low_bitrate_desc()}"
                                }
                            }
                            if let Some(nav_cb) = on_navigate_route {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-9 px-3.5 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary transition-colors cursor-pointer shrink-0",
                                    onclick: move |_| nav_cb.call("/activity?tab=upgrades".to_string()),
                                    span { "{t.care_view_upgrade_queue()}" }
                                    IconArrowRight { size: 13 }
                                }
                            }
                        }

                        // Filter chips
                        div { class: "flex flex-wrap items-center gap-2",
                            for (key, label, max_kbps, fmt) in [
                                ("u256", t.care_filter_under_256(), Some(256u32), None),
                                ("u192", t.care_filter_under_192(), Some(192u32), None),
                                ("lossy", t.care_filter_all_lossy(), Some(320u32), None),
                                ("mp3", "MP3", None, Some("mp3")),
                                ("m4a", "M4A", None, Some("m4a")),
                                ("ogg", "OGG", None, Some("ogg")),
                            ] {
                                {
                                    let fmt_opt = fmt.map(str::to_string);
                                    let is_active = low_bitrate_max_kbps() == max_kbps && low_bitrate_format() == fmt_opt;
                                    let cls = if is_active {
                                        "min-h-[38px] sm:min-h-0 sm:h-8 px-3 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[12px] font-semibold cursor-pointer"
                                    } else {
                                        "min-h-[38px] sm:min-h-0 sm:h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:bg-beet-surface-high text-beet-text-secondary text-[12px] font-medium cursor-pointer"
                                    };
                                    rsx! {
                                        button {
                                            key: "{key}",
                                            r#type: "button",
                                            class: "{cls}",
                                            onclick: move |_| {
                                                low_bitrate_max_kbps.set(max_kbps);
                                                low_bitrate_format.set(fmt_opt.clone());
                                            },
                                            "{label}"
                                        }
                                    }
                                }
                            }
                        }

                        if let Some(err) = low_bitrate_error() {
                            div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 p-3 text-[12px] text-beet-crimson-text",
                                "{err}"
                            }
                        } else if low_bitrate_loading() && low_bitrate.is_none() {
                            div { class: "py-8 flex items-center justify-center gap-2 text-[13px] text-beet-text-secondary",
                                IconLoader { size: 15 }
                                span { "{t.care_checking_formats()}" }
                            }
                        } else if let Some(rep) = low_bitrate {
                            if rep.items.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-1.5",
                                    IconShieldCheck { size: 24, class: "mx-auto text-beet-leaf-text".to_string() }
                                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                                        "{t.care_no_low_bitrate_title()}"
                                    }
                                    p { class: "text-[12px] text-beet-text-secondary",
                                        "{t.care_no_low_bitrate_body()}"
                                    }
                                }
                            } else {
                                div { class: "divide-y divide-beet-border-subtle rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                                    for item in rep.items.iter() {
                                        {
                                            let is_busy = upgrading_songs.read().contains(&item.song_id);
                                            let override_status = upgrade_status_overrides.read().get(&item.song_id).cloned();
                                            let active_status = override_status.or_else(|| item.active_upgrade_status.clone());
                                            let item_for_upgrade = item.clone();
                                            let sid_for_retag = item.song_id.clone();
                                            let codec_badge = format!("{} {} kbps", item.format.to_ascii_uppercase(), item.bitrate_kbps);
                                            let meta_line = join_artist_album(&item.artist, &item.album);
                                            rsx! {
                                                div {
                                                    key: "{item.song_id}",
                                                    class: "px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                                    div { class: "min-w-[180px] flex-1",
                                                        p { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                            "{item.title}"
                                                        }
                                                        if !meta_line.is_empty() {
                                                            p { class: "text-[12px] text-beet-text-secondary truncate",
                                                                "{meta_line}"
                                                            }
                                                        }
                                                    }
                                                    div { class: "flex flex-wrap items-center gap-2 max-w-full",
                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold whitespace-nowrap",
                                                            "{codec_badge}"
                                                        }
                                                        if let Some(st) = active_status {
                                                            span { class: "px-2.5 py-1 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold whitespace-nowrap",
                                                                "{format_upgrade_status_label(t, &st)}"
                                                            }
                                                        } else if item.archival_eligible {
                                                            button {
                                                                r#type: "button",
                                                                disabled: is_busy,
                                                                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 disabled:opacity-50 text-[12px] font-semibold cursor-pointer transition-[filter]",
                                                                onclick: move |_| trigger_upgrade_for_item(item_for_upgrade.clone()),
                                                                if is_busy {
                                                                    IconLoader { size: 12 }
                                                                    span { "{t.care_queueing()}" }
                                                                } else {
                                                                    IconDownload { size: 12 }
                                                                    span { "{t.care_upgrade_to_flac()}" }
                                                                }
                                                            }
                                                        } else if !item.has_musicbrainz_match && item.is_own_folder {
                                                            button {
                                                                r#type: "button",
                                                                class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[12px] font-medium text-beet-text-primary cursor-pointer transition-colors",
                                                                onclick: move |_| on_open_retag.call(sid_for_retag.clone()),
                                                                IconPencil { size: 12 }
                                                                span { "{t.care_fix_match_first()}" }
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
                },

                CareSection::SplitAndFiles => rsx! {
                    div { class: "space-y-4",
                        // Split albums card
                        div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-3",
                            div { class: "space-y-1",
                                h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                    "{t.care_split_title()}"
                                }
                                p { class: "text-[13px] text-beet-text-secondary",
                                    "{t.care_split_desc()}"
                                }
                            }
                            if let Some(a) = audit.as_ref() {
                                if a.split_albums.is_empty() {
                                    p { class: "text-[13px] text-beet-text-tertiary",
                                        "{t.care_no_split()}"
                                    }
                                } else {
                                    div { class: "divide-y divide-beet-border-subtle rounded-[10px] bg-beet-surface border border-beet-border-subtle",
                                        for item in a.split_albums.iter() {
                                            div {
                                                key: "{item.artist}-{item.album}",
                                                class: "px-4 py-3 flex flex-wrap items-center justify-between gap-2 min-w-0",
                                                div { class: "min-w-[180px] flex-1",
                                                    p { class: "text-[13px] font-semibold text-beet-text-primary truncate", "{item.album}" }
                                                    p { class: "text-[12px] text-beet-text-secondary truncate", "{item.artist}" }
                                                }
                                                div { class: "flex flex-wrap items-center gap-1.5 min-w-0 max-w-full",
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary whitespace-nowrap",
                                                        "{t.player_track_count(item.track_count as u64)}"
                                                    }
                                                    for folder_name in item.folder_names.iter() {
                                                        span {
                                                            key: "{folder_name}",
                                                            class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-[11px] text-beet-text-secondary max-w-full truncate",
                                                            "{folder_name}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Untracked audio files on disk
                        div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-3",
                            div { class: "flex flex-wrap items-start justify-between gap-3",
                                div { class: "space-y-1 min-w-0",
                                    h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                        "{t.care_unindexed_title()}"
                                    }
                                    p { class: "text-[13px] text-beet-text-secondary",
                                        "{t.care_unindexed_desc()}"
                                    }
                                }
                                if let Some(nav_cb) = on_navigate_route {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface border border-beet-border-default hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-primary cursor-pointer shrink-0",
                                        onclick: move |_| nav_cb.call("/activity?tab=imports".to_string()),
                                        span { "{t.care_open_imports()}" }
                                        IconArrowRight { size: 12 }
                                    }
                                }
                            }
                            if let Some(a) = audit.as_ref() {
                                if a.untracked_on_disk.is_empty() && a.missing_in_navidrome.is_empty() {
                                    p { class: "text-[13px] text-beet-text-tertiary",
                                        "{t.care_all_indexed()}"
                                    }
                                } else {
                                    div { class: "divide-y divide-beet-border-subtle rounded-[10px] bg-beet-surface border border-beet-border-subtle max-h-72 overflow-y-auto studio-scrollbar",
                                        for f in a.untracked_on_disk.iter() {
                                            div {
                                                key: "{f.folder_id}-{f.relative_path}",
                                                class: "px-4 py-2.5 flex items-center justify-between gap-2 text-[12px] min-w-0",
                                                div { class: "min-w-0 flex-1",
                                                    p { class: "font-medium text-beet-text-primary truncate", "{f.filename}" }
                                                    p { class: "text-[11px] text-beet-text-tertiary truncate", "{f.folder_name} · {f.relative_path}" }
                                                }
                                                span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface text-beet-gold text-[10px] font-semibold shrink-0",
                                                    "{t.care_not_indexed()}"
                                                }
                                            }
                                        }
                                        for m in a.missing_in_navidrome.iter() {
                                            div {
                                                key: "missing-{m.song_id}",
                                                class: "px-4 py-2.5 flex items-center justify-between gap-2 text-[12px] min-w-0",
                                                div { class: "min-w-0 flex-1",
                                                    p { class: "font-medium text-beet-text-primary truncate", "{m.title}" }
                                                    p { class: "text-[11px] text-beet-text-secondary truncate", "{m.artist} · {m.album}" }
                                                }
                                                span { class: "px-2 py-0.5 rounded-full bg-beet-crimson-surface text-beet-crimson-text text-[10px] font-semibold shrink-0",
                                                    "{t.care_file_missing()}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },

                CareSection::Unmatched => rsx! {
                    div { class: "rounded-[14px] bg-beet-surface-low border border-beet-border-subtle p-5 space-y-4",
                        div { class: "space-y-1",
                            h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                "{t.care_unmatched_title()}"
                            }
                            p { class: "text-[13px] text-beet-text-secondary",
                                "{t.care_unmatched_desc()}"
                            }
                        }
                        if let Some(a) = audit.as_ref() {
                            if a.missing_mbids.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-1.5",
                                    IconShieldCheck { size: 24, class: "mx-auto text-beet-leaf-text".to_string() }
                                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                                        "{t.care_all_verified()}"
                                    }
                                }
                            } else {
                                div { class: "divide-y divide-beet-border-subtle rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                                    for item in a.missing_mbids.iter() {
                                        {
                                            let sid = item.song_id.clone();
                                            let meta_line = join_artist_album(&item.artist, &item.album);
                                            rsx! {
                                                div {
                                                    key: "{item.song_id}",
                                                    class: "px-4 py-3 flex flex-wrap items-center justify-between gap-3 min-w-0",
                                                    div { class: "min-w-[180px] flex-1",
                                                        p { class: "text-[13px] font-semibold text-beet-text-primary truncate", "{item.title}" }
                                                        if !meta_line.is_empty() {
                                                            p { class: "text-[12px] text-beet-text-secondary truncate", "{meta_line}" }
                                                        }
                                                    }
                                                    button {
                                                        r#type: "button",
                                                        class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-0 sm:h-8 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[12px] font-medium text-beet-text-primary cursor-pointer transition-colors shrink-0",
                                                        onclick: move |_| on_open_retag.call(sid.clone()),
                                                        IconPencil { size: 12 }
                                                        span { "{t.care_fix_match()}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                },
            }

            // Batch Delete Guard Modal
            if let Some(prev) = delete_preview() {
                BatchDeleteGuardModal {
                    preview: prev,
                    busy: delete_executing(),
                    error: delete_error(),
                    on_confirm: execute_duplicate_delete,
                    on_cancel: move |_| {
                        delete_preview.set(None);
                        delete_error.set(None);
                    },
                }
            }
        }
    }
}

#[component]
fn SummaryCard(
    label: &'static str,
    count: usize,
    loading: bool,
    active: bool,
    accent_when_nonzero: &'static str,
    onclick: EventHandler<()>,
    icon: Element,
) -> Element {
    let card_cls = if active {
        "text-left rounded-[12px] bg-beet-surface-high border border-beet-leaf-solid/50 p-3.5 space-y-2 transition-colors cursor-pointer"
    } else {
        "text-left rounded-[12px] bg-beet-surface border border-beet-border-subtle hover:bg-beet-surface-high hover:border-beet-border-default p-3.5 space-y-2 transition-colors cursor-pointer"
    };
    let count_cls = if count == 0 {
        "text-beet-leaf-text"
    } else {
        accent_when_nonzero
    };
    rsx! {
        button {
            r#type: "button",
            class: "{card_cls}",
            onclick: move |_| onclick.call(()),
            div { class: "flex items-center justify-between gap-2 text-beet-text-tertiary",
                span { class: "text-[12px] font-medium truncate", "{label}" }
                span { class: "shrink-0", {icon} }
            }
            if loading {
                div { class: "h-7 w-12 rounded-[6px] bg-beet-surface-high animate-pulse" }
            } else {
                p { class: "tabular-nums-mono text-[22px] font-bold leading-none {count_cls}",
                    "{count}"
                }
            }
        }
    }
}
