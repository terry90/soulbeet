//! Studio Activity Hub: 4-tab view covering live Transfers & Acquire pipelines,
//! Existing Library & Playlist Imports, On-Keep Archival FLAC Upgrades,
//! Shared Music history, and Deletion Guard history.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;

use api::models::track_share::{LinkMode, ShareDirection, ShareHistoryEntry, ShareOrigin};
use api::PlaylistImportDecision;
use dioxus::prelude::*;
use shared::download::{
    ArchivalUpgradeJob, ArchivalUpgradeStatus, ImportChoice, MatchChoices,
    TriggerArchivalUpgradeRequest,
};
use shared::import_list::ImportsView;
use shared::playlist_import::ImportJobSummary;
use shared::transfers::{attention_count, is_active, transfer_cards, TransferProblem};
use soulbeet_i18n::{use_i18n, Translator};
use ui::{
    dashboard::DeletionHistoryTab, friendly_error, import_refusal, problem_text, source_refusal,
    transfer_refusal, use_player, ChoicesLoader, IconChevronRight, IconClock, IconDisc3,
    IconDownload, IconLibrary, IconLoader, IconRefreshCw, ImportHandler, ImportTarget,
    ImportsMessage, InlineTransfers, JobDiagnosticsPanel, LibraryImportModal, LibraryImports,
    ListHandlers, ListRow, LiveDetails, RefreshIcon, RowDetails, RowEnd, SharedMusicMessage,
    StripTab, TabBadge, TabBadgeTone, TabStrip, TransferAction, TransferList, TransferSection,
};

use crate::auth::use_auth;
use crate::views::studio_shell::acquire_transfer_rows;
use crate::web_player::use_studio;
use crate::Route;

const SHARE_HISTORY_PAGE_SIZE: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ActivityTab {
    #[default]
    Transfers,
    Imports,
    Upgrades,
    History,
}

impl ActivityTab {
    const ALL: [Self; 4] = [Self::Transfers, Self::Imports, Self::Upgrades, Self::History];

    fn from_slug(slug: &str) -> Option<Self> {
        let slug = slug.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|tab| tab.id() == slug)
    }
}

impl StripTab for ActivityTab {
    fn id(self) -> &'static str {
        match self {
            Self::Transfers => "transfers",
            Self::Imports => "imports",
            Self::Upgrades => "upgrades",
            Self::History => "history",
        }
    }

    fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Transfers => t.activity_tab_transfers(),
            Self::Imports => t.activity_tab_imports(),
            Self::Upgrades => t.activity_tab_upgrades(),
            Self::History => t.activity_tab_history(),
        }
    }

    fn icon(self) -> Element {
        match self {
            Self::Transfers => rsx! { IconDownload { size: 16 } },
            Self::Imports => rsx! { IconLibrary { size: 16 } },
            Self::Upgrades => rsx! { IconDisc3 { size: 16 } },
            Self::History => rsx! { IconClock { size: 16 } },
        }
    }
}

fn transfers_tab_badge(
    transfers_attention: usize,
    acquire_needs_attention: usize,
    transfers_processing: usize,
    active_acquires: usize,
) -> Option<TabBadge> {
    TabBadge::first([
        (
            transfers_attention.saturating_add(acquire_needs_attention),
            TabBadgeTone::Attention,
        ),
        (
            transfers_processing.saturating_add(active_acquires),
            TabBadgeTone::Active,
        ),
    ])
}

fn imports_tab_badge(library: &ImportsView, jobs: &[ImportJobSummary]) -> Option<TabBadge> {
    let playlist_attention = jobs
        .iter()
        .filter(|job| {
            matches!(
                job.state.as_str(),
                "needs_source_choice" | "needs_decision" | "failed"
            )
        })
        .count();
    let active_imports = (library.cards.iter())
        .filter(|card| !card.status.is_terminal())
        .count();
    let active_jobs = jobs
        .iter()
        .filter(|job| is_active_import_state(&job.state))
        .count();
    TabBadge::first([
        (
            playlist_attention.saturating_add(library.open_songs as usize),
            TabBadgeTone::Attention,
        ),
        (
            active_imports.saturating_add(active_jobs),
            TabBadgeTone::Active,
        ),
    ])
}

fn upgrades_tab_badge(upgrades: &[ArchivalUpgradeJob]) -> Option<TabBadge> {
    let failed = upgrades
        .iter()
        .filter(|job| job.status == ArchivalUpgradeStatus::Failed)
        .count();
    let active = upgrades
        .iter()
        .filter(|job| {
            matches!(
                job.status,
                ArchivalUpgradeStatus::Queued
                    | ArchivalUpgradeStatus::Searching
                    | ArchivalUpgradeStatus::Downloading
            )
        })
        .count();
    TabBadge::first([(failed, TabBadgeTone::Error), (active, TabBadgeTone::Active)])
}

fn next_share_offset(next_cursor: Option<&str>, loaded_len: usize) -> Option<usize> {
    next_cursor.map(|cursor| cursor.trim().parse::<usize>().unwrap_or(loaded_len))
}

fn is_outgoing_share(
    current_user_id: Option<&str>,
    current_username: Option<&str>,
    sender_user_id: &str,
    sender_username: &str,
) -> bool {
    if let Some(uid) = current_user_id.map(str::trim).filter(|s| !s.is_empty()) {
        let sender_id = sender_user_id.trim();
        if sender_id.is_empty() {
            return false;
        }
        return uid == sender_id;
    }
    current_username
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|u| u.eq_ignore_ascii_case(sender_username.trim()))
}

fn append_share_entries(
    existing: &mut Vec<ShareHistoryEntry>,
    incoming: Vec<ShareHistoryEntry>,
) {
    let seen: HashSet<String> = existing.iter().map(|entry| entry.id.clone()).collect();
    for entry in incoming {
        if !seen.contains(&entry.id) {
            existing.push(entry);
        }
    }
}

/// A song of a playlist import on the shared list. Its download is a row of Transfers too, and
/// only there its files can be discarded.
fn import_job_row(t: Translator, job: &ImportJobSummary, is_asked: bool) -> ListRow {
    use TransferSection as Section;
    use TransferAction as Action;
    let (section, note, main, menu, end) = match job.state.as_str() {
        "needs_source_choice" => (
            Section::NeedsSource,
            None,
            Some(Action::PickSource),
            vec![Action::Details],
            RowEnd::None,
        ),
        "needs_decision" => (
            Section::NeedsMatch,
            None,
            Some(Action::ChooseMatch),
            vec![Action::MatchAgain, Action::CurrentTags, Action::Details],
            RowEnd::None,
        ),
        "failed" => (
            Section::Failed,
            Some(import_problem(t, job).to_string()),
            Some(Action::TryAgain),
            vec![Action::Details, Action::RemoveFromList],
            RowEnd::None,
        ),
        "done" => (Section::Completed, None, None, vec![], RowEnd::InLibrary),
        "cancelled" => (
            Section::Completed,
            None,
            None,
            vec![Action::TryAgain, Action::Details],
            RowEnd::Over(t.care_status_skipped()),
        ),
        "dismissed" => (
            Section::Completed,
            None,
            None,
            vec![],
            RowEnd::Over(t.activity_job_dismissed()),
        ),
        state => (
            Section::InProgress,
            Some(
                match state {
                    "searching" => t.activity_job_searching(),
                    "downloading" => t.downloads_state_downloading(),
                    "importing" | "indexing" => t.downloads_adding_to_library(),
                    _ => t.downloads_state_queued(),
                }
                .to_string(),
            ),
            None,
            vec![],
            RowEnd::Working,
        ),
    };
    ListRow {
        key: job.job_id.clone(),
        section,
        title: job.title.clone(),
        is_album: false,
        artist: job.artist.clone(),
        note: note.into_iter().collect(),
        lossy: None,
        end,
        main,
        menu,
        songs: vec![],
        import: (section == Section::NeedsMatch).then(|| ImportTarget {
            item: job.job_id.clone(),
            batch_label: None,
        }),
        busy: is_asked,
        stoppable: vec![],
        opens_details: matches!(section, Section::InProgress | Section::Completed),
    }
}

/// Why a song of a playlist import failed. The words of the server are for its details.
fn import_problem(t: Translator, job: &ImportJobSummary) -> &'static str {
    let problem = (job.failure.as_ref()).map_or(TransferProblem::DownloadFailed, TransferProblem::of);
    problem_text(t, problem)
}

fn import_details(job: &ImportJobSummary) -> RowDetails {
    RowDetails {
        title: job.title.clone(),
        results: job.error.clone().into_iter().collect(),
        job_id: Some(job.job_id.clone()),
        ..RowDetails::default()
    }
}

fn is_active_import_state(state: &str) -> bool {
    !matches!(state, "done" | "failed" | "cancelled" | "dismissed")
}

fn link_mode_badge(mode: LinkMode, t: Translator) -> (&'static str, &'static str, &'static str) {
    match mode {
        LinkMode::Hardlink => (
            "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
            t.activity_link_linked(),
            t.activity_link_linked_tip(),
        ),
        LinkMode::Reflink => (
            "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
            t.activity_link_instant(),
            t.activity_link_instant_tip(),
        ),
        LinkMode::Copy => (
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
            t.activity_link_copy(),
            t.activity_link_copy_tip(),
        ),
    }
}

fn friendly_trigger_label(reason: &str, t: Translator) -> &str {
    match reason {
        "keep" | "kept" => t.activity_trigger_kept(),
        "star" | "starred" => t.activity_trigger_starred(),
        "promote" | "promoted" => t.activity_trigger_promoted(),
        "auto_upgrade" => t.activity_trigger_auto(),
        "manual" => t.activity_trigger_manual(),
        other => other,
    }
}

fn format_share_timestamp(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(trimmed) {
        return dt
            .with_timezone(&chrono::Utc)
            .format("%Y-%m-%d %H:%M UTC")
            .to_string();
    }
    if let Ok(dt) = chrono::NaiveDateTime::parse_from_str(trimmed, "%Y-%m-%d %H:%M:%S") {
        return format!("{} UTC", dt.format("%Y-%m-%d %H:%M"));
    }
    trimmed.to_string()
}

#[component]
pub fn ActivityPage(#[props(default)] tab: Option<String>) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let player = use_player();
    let offline_only = player.offline_only();
    let mut studio = use_studio();
    let nav = use_navigator();
    let mut active_tab = use_signal(|| {
        tab.as_deref()
            .and_then(ActivityTab::from_slug)
            .unwrap_or_default()
    });
    use_effect(use_reactive(&tab, move |next_param| {
        let resolved = next_param
            .as_deref()
            .and_then(ActivityTab::from_slug)
            .unwrap_or_default();
        if *active_tab.peek() != resolved {
            active_tab.set(resolved);
        }
    }));
    let select_activity_tab = use_callback(move |next_tab: ActivityTab| {
        if *active_tab.peek() != next_tab {
            active_tab.set(next_tab);
        }
        nav.replace(Route::ActivityPage {
            tab: Some(next_tab.id().to_string()),
        });
    });
    let mut refreshing_upgrades = use_signal(|| false);

    let imports = studio.library_imports;
    let import_handlers = imports.use_handlers(t);
    use_effect(move || imports.show(active_tab() == ActivityTab::Imports));
    use_drop(move || imports.show(false));
    let mut import_modal_open = use_signal(|| false);

    let mut import_jobs = use_signal(Vec::<ImportJobSummary>::new);
    let mut import_jobs_loaded = use_signal(|| false);
    // The songs whose request is on its way.
    let mut asked_jobs = use_signal(HashSet::<String>::new);
    let mut clearing_imports = use_signal(|| false);
    let mut retrying_upgrade_id = use_signal(|| None::<String>);

    // Shared Music history state
    let mut share_direction = use_signal(|| ShareDirection::All);
    let mut last_loaded_share_dir = use_signal(|| None::<ShareDirection>);
    let mut share_entries = use_signal(Vec::<ShareHistoryEntry>::new);
    let mut share_next_cursor = use_signal(|| None::<String>);
    let mut share_loading = use_signal(|| true);
    let mut share_loading_more = use_signal(|| false);
    let mut share_error = use_signal(|| None::<String>);
    let mut share_req_id = use_signal(|| 0u64);

    let load_share_history = use_callback(move |dir: ShareDirection| {
        let req_id = share_req_id.peek().wrapping_add(1);
        share_req_id.set(req_id);
        let switching_dir = *last_loaded_share_dir.peek() != Some(dir);
        if switching_dir {
            share_entries.set(Vec::new());
            share_error.set(None);
            last_loaded_share_dir.set(Some(dir));
        }
        share_loading.set(true);
        share_loading_more.set(false);
        share_next_cursor.set(None);
        spawn(async move {
            let res = auth
                .call(api::get_share_history(
                    Some(dir),
                    Some(SHARE_HISTORY_PAGE_SIZE),
                    Some(0),
                ))
                .await;
            if *share_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(page) => {
                    share_entries.set(page.entries);
                    share_next_cursor.set(page.next_cursor);
                    share_error.set(None);
                }
                Err(e) => share_error.set(Some(friendly_error(&e))),
            }
            share_loading.set(false);
        });
    });

    let load_more_shares = use_callback(move |()| {
        if *share_loading.peek() || *share_loading_more.peek() {
            return;
        }
        let cursor = share_next_cursor.peek().clone();
        let loaded_len = share_entries.peek().len();
        let Some(offset) = next_share_offset(cursor.as_deref(), loaded_len) else {
            return;
        };
        let dir = *share_direction.peek();
        let req_id = *share_req_id.peek();
        share_loading_more.set(true);
        spawn(async move {
            let res = auth
                .call(api::get_share_history(
                    Some(dir),
                    Some(SHARE_HISTORY_PAGE_SIZE),
                    Some(offset),
                ))
                .await;
            if *share_req_id.peek() != req_id {
                return;
            }
            match res {
                Ok(page) => {
                    append_share_entries(&mut share_entries.write(), page.entries);
                    share_next_cursor.set(page.next_cursor);
                }
                Err(e) => {
                    studio.show_toast(t.activity_err_load_more_shares(friendly_error(&e)));
                }
            }
            share_loading_more.set(false);
        });
    });

    use_effect(move || {
        let dir = share_direction();
        if !player.offline_only() {
            load_share_history.call(dir);
        }
    });

    // Restarting the request after a decision cancels any older poll.
    let mut load_import_jobs = use_resource(move || async move {
        if let Ok(list) = auth.call(api::list_import_jobs()).await {
            import_jobs.set(list);
        }
        import_jobs_loaded.set(true);
    });
    let refreshing_imports = *load_import_jobs.state().read() == UseResourceState::Pending;

    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(8000).await;
            #[cfg(feature = "web")]
            if web_sys::window()
                .and_then(|w| w.document())
                .map(|d| d.hidden())
                .unwrap_or(false)
            {
                continue;
            }
            let has_active = import_jobs
                .peek()
                .iter()
                .any(|j| is_active_import_state(&j.state));
            if has_active && !load_import_jobs.pending() {
                load_import_jobs.restart();
            }
        }
    });

    let load_matches: ChoicesLoader = use_callback(move |job_id: String| {
        Box::pin(async move {
            auth.call(api::playlist_import_choices(job_id))
                .await
                .map_err(|e| transfer_refusal(&e, t))
        }) as Pin<Box<dyn Future<Output = Result<MatchChoices, String>>>>
    });

    let mut set_import_state = move |job_id: &str, state: &str| {
        if let Some(job) = import_jobs
            .write()
            .iter_mut()
            .find(|job| job.job_id == job_id && job.state == "needs_decision")
        {
            job.state = state.into();
            job.error = None;
        }
    };
    let import_track: ImportHandler =
        use_callback(move |(job_id, choice): (String, ImportChoice)| {
            Box::pin(async move {
                if !asked_jobs.write().insert(job_id.clone()) {
                    return Ok(());
                }
                let decision = PlaylistImportDecision::Import(choice.clone());
                let result = auth
                    .call(api::decide_playlist_import(job_id.clone(), decision))
                    .await;
                if result.is_ok() {
                    set_import_state(&job_id, "importing");
                }
                asked_jobs.write().remove(&job_id);
                load_import_jobs.restart();
                result
                    .map(|_| ())
                    .map_err(|e| import_refusal(&e, &choice, t))
            }) as Pin<Box<dyn Future<Output = Result<(), String>>>>
        });
    let resolve_import_job =
        use_callback(move |(job_id, candidate_index): (String, Option<usize>)| {
            if !asked_jobs.write().insert(job_id.clone()) {
                return;
            }
            spawn(async move {
                match auth
                    .call(api::resolve_import_job_choice(job_id.clone(), candidate_index))
                    .await
                {
                    Ok(()) => {
                        load_import_jobs.restart();
                    }
                    Err(e) => {
                        studio.show_toast(t.activity_err_update_job(source_refusal(&e, t)));
                    }
                }
                asked_jobs.write().remove(&job_id);
            });
        });

    let mut shown_job = use_signal(|| None::<String>);
    let on_import_action =
        use_callback(
            move |(job_id, action): (String, TransferAction)| match action {
                TransferAction::Details => shown_job.set(Some(job_id)),
                TransferAction::TryAgain => {
                    if !asked_jobs.write().insert(job_id.clone()) {
                        return;
                    }
                    spawn(async move {
                        match auth.call(api::retry_import_job(job_id.clone())).await {
                            Ok(()) => {
                                load_import_jobs.restart();
                                studio.show_toast(t.activity_job_retry_queued());
                            }
                            Err(e) => {
                                studio.show_toast(t.activity_retry_failed(transfer_refusal(&e, t)));
                            }
                        }
                        asked_jobs.write().remove(&job_id);
                    });
                }
                TransferAction::RemoveFromList => {
                    spawn(async move {
                        if let Err(e) = auth.call(api::dismiss_import_job(job_id)).await {
                            studio.show_toast(t.activity_err_update_job(transfer_refusal(&e, t)));
                        }
                        load_import_jobs.restart();
                    });
                }
                _ => {}
            },
        );
    let import_sources = use_callback(move |job_id: String| {
        let jobs = import_jobs.read();
        let Some(job) = jobs.iter().find(|job| job.job_id == job_id) else {
            return rsx! {};
        };
        let busy = asked_jobs.read().contains(&job_id);
        rsx! {
            div { class: "mt-[14px] pt-[14px] border-t border-beet-border-subtle flex flex-wrap items-center gap-[8px]",
                for cand in job.candidates.iter() {
                    button {
                        key: "{cand.candidate_index}",
                        r#type: "button",
                        disabled: busy,
                        title: "{cand.label}",
                        class: "inline-flex flex-wrap items-center gap-x-[8px] min-h-[44px] px-[16px] py-[6px] rounded-[22px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest hover:border-beet-border-strong text-[13px] text-left text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                        onclick: {
                            let choice = (job_id.clone(), Some(cand.candidate_index));
                            move |_| resolve_import_job.call(choice.clone())
                        },
                        span { class: "font-medium [overflow-wrap:anywhere]", "{cand.source}" }
                        span { class: "tabular-nums-mono text-[12px] text-beet-text-secondary", "{cand.quality}" }
                        if cand.is_lossy {
                            span { class: "px-[8px] py-[2px] rounded-full bg-beet-gold-surface text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                                "{t.activity_lossy_badge()}"
                            }
                        }
                    }
                }
                button {
                    r#type: "button",
                    disabled: busy,
                    class: "inline-flex items-center min-h-[44px] px-[16px] rounded-full text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                    onclick: {
                        let job_id = job_id.clone();
                        move |_| resolve_import_job.call((job_id.clone(), None))
                    },
                    "{t.activity_skip()}"
                }
            }
        }
    });
    let clear_import_history = move |()| {
        if clearing_imports() {
            return;
        }
        clearing_imports.set(true);
        spawn(async move {
            match auth.call(api::clear_finished_import_jobs()).await {
                Ok(removed) => {
                    load_import_jobs.restart();
                    if removed > 0 {
                        studio.show_toast(t.activity_cleared_finished(removed));
                    }
                }
                Err(e) => {
                    studio.show_toast(t.activity_clear_failed(transfer_refusal(&e, t)));
                }
            }
            clearing_imports.set(false);
        });
    };

    // Snapshots and live badge computations
    let downloads_snapshot = studio.downloads.read().clone();
    let transfers_attention = attention_count(&transfer_cards(downloads_snapshot.values()));
    let transfers_processing = downloads_snapshot.values().filter(|d| is_active(d)).count();

    let acquire_needs_attention = studio.acquire_needs_attention_count();
    let active_acquires = (studio.acquire_states.read().values())
        .filter(|item| item.badge.is_in_flight())
        .count();

    let import_job_list = import_jobs.read().clone();
    let upgrades = studio.archival_upgrades.read().clone();

    let transfers_badge = transfers_tab_badge(
        transfers_attention,
        acquire_needs_attention,
        transfers_processing,
        active_acquires,
    );
    let imports_badge = imports_tab_badge(&imports.view().read(), &import_job_list);
    let upgrades_badge = upgrades_tab_badge(&upgrades);

    let current_tab = active_tab();

    let refresh_upgrades = move |_| {
        refreshing_upgrades.set(true);
        spawn(async move {
            if let Ok(list) = auth.call(api::list_archival_upgrades()).await {
                studio.archival_upgrades.set(list);
            }
            studio.upgrades_loaded.set(true);
            refreshing_upgrades.set(false);
        });
    };

    rsx! {
        // As far apart as the sections of the lists below.
        div { class: "w-full max-w-5xl mx-auto space-y-[28px] sm:space-y-[32px]",
            // Page header & Segmented Studio Tab Strip (matching Settings)
            header { class: "space-y-4",
                div { class: "space-y-1",
                    h1 { class: "text-[24px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary",
                        "{t.activity_title()}"
                    }
                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                        "{t.activity_subtitle()}"
                    }
                }

                TabStrip {
                    page: "activity",
                    aria_label: t.activity_sections_aria(),
                    tabs: (ActivityTab::ALL.into_iter())
                        .zip([transfers_badge, imports_badge, upgrades_badge, None])
                        .collect::<Vec<_>>(),
                    current: current_tab,
                    on_select: select_activity_tab,
                }
            }

            // Active tab panel
            div {
                id: "activity-panel-{current_tab.id()}",
                role: "tabpanel",
                aria_labelledby: "activity-tab-{current_tab.id()}",
                class: "space-y-[28px] sm:space-y-[32px]",
                match current_tab {
                    ActivityTab::Transfers => rsx! {
                        section {
                            h2 { class: "sr-only", "{t.activity_tab_transfers()}" }
                            InlineTransfers {
                                downloads: studio.downloads,
                                acquire_items: acquire_transfer_rows(&studio.acquire_states.read(), t),
                                on_pick_acquire_source: Some(EventHandler::new(move |key: String| {
                                    studio.open_acquire_picker(&key);
                                })),
                                on_retry_acquire: Some(EventHandler::new(move |key: String| {
                                    studio.retry_acquire(auth, player, &key);
                                })),
                                on_dismiss_acquire: Some(EventHandler::new(move |key: String| {
                                    studio.dismiss_acquire_state(&key);
                                })),
                                loaded: (studio.downloads_loaded)(),
                            }
                        }
                    },

                    ActivityTab::Imports => rsx! {
                        LibraryImports {
                            view: imports.view(),
                            handlers: import_handlers,
                            on_new: move |()| import_modal_open.set(true),
                        }

                        section { class: "space-y-[12px]",
                            div { class: "flex items-center justify-between gap-[12px]",
                                h2 { class: "min-w-0 text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary [overflow-wrap:anywhere]",
                                    "{t.activity_playlist_imports()}"
                                }
                                RefreshIcon {
                                    name: t.activity_refresh_playlist_imports(),
                                    busy: refreshing_imports,
                                    held: (imports.view().read().is_held).then(|| t.downloads_reconnecting()),
                                    onclick: move |()| load_import_jobs.restart(),
                                }
                            }

                            TransferList {
                                rows: import_job_list.iter()
                                    .map(|job| import_job_row(t, job, asked_jobs.read().contains(&job.job_id)))
                                    .collect::<Vec<_>>(),
                                empty: Some(match import_jobs_loaded() {
                                    true => rsx! {
                                        ImportsMessage { text: t.activity_no_playlist_imports() }
                                    },
                                    false => rsx! {
                                        ImportsMessage { text: t.activity_loading_playlist_imports(), loading: true }
                                    },
                                }),
                                handlers: ListHandlers {
                                    on_action: on_import_action,
                                    // Each of them is a song by itself.
                                    on_song: on_import_action,
                                    stop: None,
                                    load_choices: load_matches,
                                    import: import_track,
                                    sources: Some(import_sources),
                                },
                                on_clear: clear_import_history,
                                clearing: clearing_imports(),
                                nested: true,
                            }
                        }
                    },

                    ActivityTab::Upgrades => rsx! {
                        // On-Keep Background Archival FLAC Upgrades
                        section { class: "space-y-3",
                            div { class: "space-y-1",
                                div { class: "flex items-center justify-between gap-3",
                                    div { class: "flex items-center gap-2 min-w-0",
                                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary truncate",
                                            "{t.activity_archival_title()}"
                                        }
                                        if !upgrades.is_empty() {
                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary shrink-0",
                                                "{upgrades.len()}"
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: refreshing_upgrades(),
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest disabled:opacity-50 disabled:cursor-not-allowed cursor-pointer transition-colors shrink-0",
                                        onclick: refresh_upgrades,
                                        IconRefreshCw {
                                            size: 14,
                                            class: if refreshing_upgrades() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                                p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_archival_desc()}"
                                }
                            }

                            if !(studio.upgrades_loaded)() && upgrades.is_empty() {
                                div {
                                    role: "status",
                                    aria_busy: "true",
                                    class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 flex items-center gap-2 text-[13px] text-beet-text-tertiary",
                                    IconLoader { size: 14 }
                                    span { "{t.activity_loading_upgrades()}" }
                                }
                            } else if upgrades.is_empty() {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 text-[13px] leading-[1.4] text-beet-text-secondary",
                                    "{t.activity_no_upgrades()}"
                                }
                            } else {
                                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle divide-y divide-beet-border-subtle",
                                    for job in upgrades.iter() {
                                        {
                                            let (badge_cls, status_text) = match job.status {
                                                ArchivalUpgradeStatus::Completed => (
                                                    "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                                    t.care_upgrade_upgraded(),
                                                ),
                                                ArchivalUpgradeStatus::SkippedAlreadyLossless => (
                                                    "bg-beet-leaf-surface border-beet-leaf-solid/25 text-beet-leaf-text",
                                                    t.activity_already_lossless(),
                                                ),
                                                ArchivalUpgradeStatus::Searching | ArchivalUpgradeStatus::Downloading => (
                                                    "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                                    t.care_upgrade_upgrading(),
                                                ),
                                                ArchivalUpgradeStatus::Queued => (
                                                    "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
                                                    t.downloads_state_queued(),
                                                ),
                                                ArchivalUpgradeStatus::Failed => (
                                                    "bg-beet-crimson-surface border-beet-crimson-text/30 text-beet-crimson-text",
                                                    t.downloads_state_failed(),
                                                ),
                                            };
                                            let upgrade_failed = job.status == ArchivalUpgradeStatus::Failed;
                                            let is_retrying_upgrade = retrying_upgrade_id().is_some();
                                            let upgrade_id = job.id.clone();
                                            let upgrade_req = TriggerArchivalUpgradeRequest {
                                                navidrome_song_id: job.navidrome_song_id.clone(),
                                                discovery_track_id: None,
                                                artist: job.artist.clone(),
                                                title: job.title.clone(),
                                                album: job.album.clone(),
                                                recording_mbid: job.recording_mbid.clone(),
                                                folder_id: Some(job.folder_id.clone()),
                                                codec: Some(job.original_codec.clone()),
                                                duration_s: job.original_duration_s,
                                                trigger_reason: "manual".to_string(),
                                            };
                                            rsx! {
                                                div {
                                                    key: "arch-{job.id}",
                                                    class: "p-4 space-y-2 hover:bg-beet-surface/50 transition-colors",
                                                    div { class: "flex items-start justify-between gap-3",
                                                        div { class: "min-w-0 flex-1 space-y-1",
                                                            p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate",
                                                                "{job.title}"
                                                            }
                                                            p { class: "text-[13px] leading-[1.4] text-beet-text-secondary truncate",
                                                                "{job.artist} · {job.original_codec.to_ascii_uppercase()} -> FLAC · {friendly_trigger_label(&job.trigger_reason, t)}"
                                                            }
                                                        }
                                                        span { class: "px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {badge_cls}",
                                                            "{status_text}"
                                                        }
                                                    }
                                                    if let Some(ref err) = job.last_error {
                                                        p { class: "text-[13px] leading-[1.4] text-beet-crimson-text break-words",
                                                            "{err}"
                                                        }
                                                    }
                                                    if upgrade_failed {
                                                        div { class: "pt-1",
                                                            button {
                                                                r#type: "button",
                                                                disabled: is_retrying_upgrade,
                                                                class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high hover:bg-beet-leaf-surface border border-beet-border-default hover:border-beet-leaf-solid/35 text-[13px] font-medium text-beet-text-primary hover:text-beet-leaf-text cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                                onclick: move |_| {
                                                                    if retrying_upgrade_id.peek().is_some() {
                                                                        return;
                                                                    }
                                                                    retrying_upgrade_id.set(Some(upgrade_id.clone()));
                                                                    let req = upgrade_req.clone();
                                                                    spawn(async move {
                                                                        match auth.call(api::trigger_archival_upgrade(req)).await {
                                                                            Ok(outcome) => {
                                                                                if let Ok(list) = auth.call(api::list_archival_upgrades()).await {
                                                                                    studio.archival_upgrades.set(list);
                                                                                }
                                                                                let msg = match outcome {
                                                                                    shared::download::ArchivalUpgradeOutcome::Enqueued { .. } => {
                                                                                        t.activity_toast_upgrade_queued()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::AlreadyScheduled { .. } => {
                                                                                        t.activity_toast_upgrade_already()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::AlreadyLossless { .. } => {
                                                                                        t.activity_toast_upgrade_lossless()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::SkippedUnmatched => {
                                                                                        t.activity_toast_upgrade_no_match()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::SkippedNotKept => {
                                                                                        t.activity_toast_upgrade_discovery()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::NotFastAcquired => {
                                                                                        t.activity_toast_upgrade_ineligible()
                                                                                    }
                                                                                    shared::download::ArchivalUpgradeOutcome::Disabled => {
                                                                                        t.activity_toast_upgrade_disabled()
                                                                                    }
                                                                                };
                                                                                studio.show_toast(msg);
                                                                            }
                                                                            Err(e) => {
                                                                                studio.show_toast(t.activity_retry_failed(friendly_error(&e)));
                                                                            }
                                                                        }
                                                                        retrying_upgrade_id.set(None);
                                                                    });
                                                                },
                                                                IconRefreshCw { size: 14 }
                                                                span { "{t.modal_retry()}" }
                                                            }
                                                        }
                                                    }
                                                    if let Some(ref job_id) = job.job_id {
                                                        JobDiagnosticsPanel {
                                                            key: "{job_id}",
                                                            job_id: job_id.clone(),
                                                            failed: upgrade_failed,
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

                    ActivityTab::History => rsx! {
                        // 1. Shared Music History
                        section { class: "space-y-3",
                            div { class: "flex flex-col sm:flex-row sm:items-end sm:justify-between gap-3",
                                div { class: "space-y-1",
                                    div { class: "flex items-center gap-2",
                                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] text-beet-text-primary",
                                            "{t.share_shared_music()}"
                                        }
                                        if !share_entries.read().is_empty() {
                                            span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold text-beet-text-secondary",
                                                if share_next_cursor().is_some() {
                                                    "{share_entries.read().len()}+"
                                                } else {
                                                    "{share_entries.read().len()}"
                                                }
                                            }
                                        }
                                    }
                                    p { class: "text-[13px] leading-[1.4] text-beet-text-secondary",
                                        "{t.activity_shares_desc()}"
                                    }
                                }
                                div { class: "flex items-center justify-between sm:justify-end gap-2",
                                    div {
                                        role: "group",
                                        aria_label: t.activity_share_filter_aria(),
                                        class: "inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                                        for (dir, dir_key, label) in [
                                            (ShareDirection::All, "all", t.search_filter_all()),
                                            (ShareDirection::Incoming, "incoming", t.activity_share_received()),
                                            (ShareDirection::Outgoing, "outgoing", t.activity_share_sent()),
                                        ] {
                                            {
                                                let active = share_direction() == dir;
                                                let cls = if active {
                                                    "bg-beet-surface-high border-beet-border-default text-beet-text-primary"
                                                } else {
                                                    "border-transparent text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface/60"
                                                };
                                                rsx! {
                                                    button {
                                                        key: "share-dir-{dir_key}",
                                                        r#type: "button",
                                                        aria_pressed: if active { "true" } else { "false" },
                                                        class: "inline-flex items-center justify-center min-h-[36px] h-9 px-3 rounded-[8px] border text-[12px] font-medium transition-colors cursor-pointer {cls}",
                                                        onclick: move |_| share_direction.set(dir),
                                                        "{label}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        disabled: share_loading() || offline_only,
                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors shrink-0",
                                        // What stands in the place of the list has Retry then.
                                        class: if !offline_only && share_error.read().is_some() { "invisible" },
                                        onclick: move |_| load_share_history.call(share_direction()),
                                        IconRefreshCw {
                                            size: 14,
                                            class: if share_loading() && !share_entries.read().is_empty() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                        }
                                        span { "{t.modal_refresh()}" }
                                    }
                                }
                            }

                            if offline_only || share_error.read().is_some() || share_entries.read().is_empty() {
                                SharedMusicMessage {
                                    direction: share_direction(),
                                    offline_only,
                                    loading: share_loading(),
                                    failure: share_error(),
                                    on_retry: move |_| load_share_history.call(share_direction()),
                                }
                            } else {
                                {
                                    let current_user_id = auth.user_id();
                                    let current_username = auth.username();
                                    let entries = share_entries.read().clone();
                                    rsx! {
                                        div { class: "space-y-3",
                                            div { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle divide-y divide-beet-border-subtle overflow-hidden",
                                                for entry in entries.iter() {
                                                    {
                                                        let is_migration = entry.origin == ShareOrigin::Migration;
                                                        let is_outgoing = is_outgoing_share(
                                                            current_user_id.as_deref(),
                                                            current_username.as_deref(),
                                                            &entry.sender_user_id,
                                                            &entry.sender_username,
                                                        );
                                                        let (direction_label, dir_cls, detail_text) = if is_migration {
                                                            (
                                                                t.activity_migrated().to_string(),
                                                                "bg-beet-surface-high border-beet-border-default text-beet-text-primary",
                                                                Some(t.activity_migrated_from_legacy()),
                                                            )
                                                        } else if is_outgoing {
                                                            (
                                                                t.activity_sent_to(&entry.recipient_username),
                                                                "bg-beet-accent-surface border-beet-accent/35 text-beet-accent-text",
                                                                None,
                                                            )
                                                        } else {
                                                            (
                                                                t.activity_received_from(&entry.sender_username),
                                                                "bg-beet-leaf-surface border-beet-leaf-solid/35 text-beet-leaf-text",
                                                                None,
                                                            )
                                                        };
                                                        let (_mode_cls, mode_label, mode_tip) = link_mode_badge(entry.link_mode, t);
                                                        let timestamp = format_share_timestamp(&entry.created_at);
                                                        let subtitle = match (entry.artist.trim(), entry.album.trim()) {
                                                            ("", "") => None,
                                                            (artist, "") => Some(artist.to_string()),
                                                            ("", album) => Some(album.to_string()),
                                                            (artist, album) => Some(format!("{artist} · {album}")),
                                                        };
                                                        let can_open_batch = !is_migration
                                                            && !entry.batch_id.trim().is_empty();
                                                        let open_batch_id = entry.batch_id.clone();
                                                        let open_recipient_id = if is_outgoing {
                                                            Some(entry.recipient_user_id.clone())
                                                        } else {
                                                            None
                                                        };
                                                        let row_cls = if can_open_batch {
                                                            "w-full text-left p-4 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 hover:bg-beet-surface/60 transition-colors cursor-pointer focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-beet-leaf-solid"
                                                        } else {
                                                            "p-4 flex flex-col sm:flex-row sm:items-center sm:justify-between gap-2 hover:bg-beet-surface/50 transition-colors"
                                                        };
                                                        let open_batch_id_key = open_batch_id.clone();
                                                        let open_recipient_id_key = open_recipient_id.clone();
                                                        rsx! {
                                                            div {
                                                                key: "share-{entry.id}",
                                                                role: can_open_batch.then_some("button"),
                                                                tabindex: can_open_batch.then_some("0"),
                                                                class: "{row_cls}",
                                                                onclick: move |_| {
                                                                    if can_open_batch {
                                                                        studio.open_shared_batch(
                                                                            open_batch_id.clone(),
                                                                            None,
                                                                            open_recipient_id.clone(),
                                                                        );
                                                                    }
                                                                },
                                                                onkeydown: move |evt: KeyboardEvent| {
                                                                    if can_open_batch
                                                                        && matches!(
                                                                            evt.key(),
                                                                            Key::Enter | Key::Character(_)
                                                                        )
                                                                    {
                                                                        let is_space = matches!(
                                                                            evt.key(),
                                                                            Key::Character(ref s) if s == " "
                                                                        );
                                                                        if evt.key() == Key::Enter || is_space {
                                                                            evt.prevent_default();
                                                                            studio.open_shared_batch(
                                                                                open_batch_id_key.clone(),
                                                                                None,
                                                                                open_recipient_id_key.clone(),
                                                                            );
                                                                        }
                                                                    }
                                                                },
                                                                div { class: "min-w-0 flex-1 space-y-1",
                                                                    div { class: "flex items-start justify-between gap-3",
                                                                        p { class: "text-[15px] font-medium leading-[1.45] text-beet-text-primary truncate min-w-0",
                                                                            "{entry.title}"
                                                                        }
                                                                        div { class: "sm:hidden flex items-center gap-1.5 max-w-[55%] shrink-0",
                                                                            span {
                                                                                class: "truncate px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] {dir_cls}",
                                                                                title: "{direction_label}",
                                                                                "{direction_label}"
                                                                            }
                                                                            if can_open_batch {
                                                                                IconChevronRight { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                                            }
                                                                        }
                                                                    }
                                                                    if let Some(sub) = subtitle {
                                                                        p { class: "text-[13px] leading-[1.4] text-beet-text-secondary truncate",
                                                                            "{sub}"
                                                                        }
                                                                    }
                                                                    if let Some(detail) = detail_text {
                                                                        p { class: "text-[12px] text-beet-text-tertiary",
                                                                            "{detail}"
                                                                        }
                                                                    }
                                                                    div { class: "sm:hidden flex flex-wrap items-center gap-2",
                                                                        p {
                                                                            class: "tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-tertiary",
                                                                            title: "{mode_tip}",
                                                                            "{mode_label} · {timestamp}"
                                                                        }
                                                                        if !is_migration && entry.origin != ShareOrigin::Ui {
                                                                            span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold",
                                                                                "{entry.origin.as_str()}"
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                div { class: "hidden sm:flex items-center gap-3 shrink-0",
                                                                    span {
                                                                        class: "tabular-nums-mono text-[12px] font-medium tracking-[0.02em] text-beet-text-tertiary",
                                                                        title: "{mode_tip}",
                                                                        "{mode_label} · {timestamp}"
                                                                    }
                                                                    span { class: "px-2.5 py-1 rounded-full border tabular-nums-mono text-[11px] font-semibold tracking-[0.02em] leading-[1.2] shrink-0 {dir_cls}",
                                                                        "{direction_label}"
                                                                    }
                                                                    if !is_migration && entry.origin != ShareOrigin::Ui {
                                                                        span { class: "px-2 py-0.5 rounded-full border bg-beet-surface-high border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold",
                                                                            "{entry.origin.as_str()}"
                                                                        }
                                                                    }
                                                                    if can_open_batch {
                                                                        IconChevronRight { size: 15, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }

                                            if share_next_cursor().is_some() {
                                                div { class: "flex justify-start",
                                                    button {
                                                        r#type: "button",
                                                        disabled: share_loading_more() || share_loading(),
                                                        class: "inline-flex items-center gap-2 h-9 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed transition-colors",
                                                        onclick: move |_| load_more_shares.call(()),
                                                        if share_loading_more() {
                                                            IconLoader { size: 14 }
                                                            span { "{t.modal_loading()}" }
                                                        } else {
                                                            span { "{t.activity_load_more_shares()}" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // 2. Multi-Listener Delete Guard Audit History
                        DeletionHistoryTab {}
                    },
                }
            }

            // Library Import modal mounted once at the bottom of ActivityPage
            LibraryImportModal {
                open: import_modal_open,
                on_started: move |batch| imports.started(batch),
            }
            if let Some(job_id) = shown_job() {
                LiveDetails {
                    key: "{job_id}",
                    details: (import_job_list.iter())
                        .find(|job| job.job_id == job_id)
                        .map(import_details),
                    load_diagnostics: None,
                    on_close: move |_| shown_job.set(None),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

    fn sample_import_job(id: &str, state: &str) -> ImportJobSummary {
        ImportJobSummary {
            job_id: id.to_string(),
            batch_id: "pl-batch-1".to_string(),
            artist: "Artist".to_string(),
            title: "Track".to_string(),
            state: state.to_string(),
            error: None,
            failure: None,
            candidates: vec![],
        }
    }

    fn sample_upgrade(id: &str, status: ArchivalUpgradeStatus) -> ArchivalUpgradeJob {
        ArchivalUpgradeJob {
            id: id.to_string(),
            user_id: "u1".to_string(),
            folder_id: "f1".to_string(),
            navidrome_song_id: Some("s1".to_string()),
            artist: "Artist".to_string(),
            title: "Track".to_string(),
            album: None,
            recording_mbid: None,
            original_codec: "opus".to_string(),
            original_backend: "ytdlp".to_string(),
            original_duration_s: Some(210),
            trigger_reason: "kept".to_string(),
            status,
            job_id: None,
            attempts: 1,
            last_error: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    fn sample_share(id: &str) -> ShareHistoryEntry {
        ShareHistoryEntry {
            id: id.to_string(),
            batch_id: "sb1".to_string(),
            sender_user_id: "u1".to_string(),
            sender_username: "alice".to_string(),
            recipient_user_id: "u2".to_string(),
            recipient_username: "bob".to_string(),
            source_song_id: "s1".to_string(),
            target_song_id: Some("s2".to_string()),
            source_path: String::new(),
            target_path: String::new(),
            artist: "Artist".to_string(),
            album: "Album".to_string(),
            title: format!("Title {id}"),
            link_mode: LinkMode::Hardlink,
            origin: ShareOrigin::Ui,
            created_at: "2026-01-01T00:00:00Z".to_string(),
        }
    }

    #[test]
    fn transfers_badge_prioritizes_attention_over_active() {
        assert_eq!(transfers_tab_badge(0, 0, 0, 0), None);
        assert_eq!(
            transfers_tab_badge(0, 0, 2, 1),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Active,
            })
        );
        assert_eq!(
            transfers_tab_badge(2, 1, 5, 3),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Attention,
            })
        );
    }

    #[test]
    fn imports_badge_combines_library_and_playlist_attention_and_active() {
        use shared::import_card::ImportCard;
        use shared::library_import::{
            LibraryImportBatch, LibraryImportBatchStatus as Status, LibraryImportMode,
            LibraryImportOrigin,
        };

        let view = |imports: &[(Status, u64, u64)]| {
            let batches: Vec<_> = (imports.iter())
                .map(|(status, needs_match, failed)| LibraryImportBatch {
                    id: "b1".into(),
                    user_id: "u1".into(),
                    target_folder_id: "f1".into(),
                    target_path: "/music/u1".into(),
                    source_path: "/music/u1".into(),
                    mode: LibraryImportMode::TagAndOrganize,
                    status: *status,
                    total_units: 10,
                    total_files: 10,
                    completed_units: 5,
                    imported_units: 5,
                    needs_decision_units: *needs_match,
                    skipped_units: 0,
                    failed_units: *failed,
                    already_indexed_files: 0,
                    origin: LibraryImportOrigin::Ui,
                    error: None,
                    created_at: "2026-01-01 00:00:00".into(),
                    updated_at: "2026-01-01 00:00:00".into(),
                    finished_at: None,
                })
                .collect();
            ImportsView {
                cards: batches
                    .iter()
                    .map(|batch| ImportCard::new(batch, &[]))
                    .collect(),
                open_songs: shared::import_card::open_songs(&batches),
                ..ImportsView::default()
            }
        };
        assert_eq!(imports_tab_badge(&view(&[]), &[]), None);

        let active = view(&[
            (Status::Running, 0, 0),
            (Status::Paused, 0, 0),
            (Status::Completed, 0, 0),
        ]);
        let active_jobs = vec![
            sample_import_job("j1", "downloading"),
            sample_import_job("j2", "done"),
        ];
        assert_eq!(
            imports_tab_badge(&active, &active_jobs),
            Some(TabBadge {
                count: 3,
                tone: TabBadgeTone::Active,
            })
        );

        let attention = view(&[(Status::Running, 2, 1), (Status::Completed, 0, 3)]);
        let attention_jobs = vec![
            sample_import_job("j1", "needs_source_choice"),
            sample_import_job("j2", "needs_decision"),
            sample_import_job("j3", "failed"),
            sample_import_job("j4", "searching"),
        ];
        assert_eq!(
            imports_tab_badge(&attention, &attention_jobs),
            Some(TabBadge {
                count: 9,
                tone: TabBadgeTone::Attention,
            })
        );
    }

    #[test]
    fn a_playlist_import_is_one_row_of_the_shared_list() {
        use shared::playlist_import::HISTORY_STATES;
        use TransferSection as Section;
        use TransferAction::*;

        let t = Translator(soulbeet_i18n::Locale::En);
        let row = |state: &str| {
            let mut job = sample_import_job("j1", state);
            job.error = Some("raw words".into());
            job.failure = Some(Failure::new(
                FailureCode::SearchNoResults,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "raw words of a service",
            ));
            import_job_row(t, &job, false)
        };
        for (state, section, main, menu) in [
            (
                "needs_source_choice",
                Section::NeedsSource,
                Some(PickSource),
                vec![Details],
            ),
            (
                "needs_decision",
                Section::NeedsMatch,
                Some(ChooseMatch),
                vec![MatchAgain, CurrentTags, Details],
            ),
            (
                "failed",
                Section::Failed,
                Some(TryAgain),
                vec![Details, RemoveFromList],
            ),
            (
                "cancelled",
                Section::Completed,
                None,
                vec![TryAgain, Details],
            ),
            ("done", Section::Completed, None, vec![]),
        ] {
            let row = row(state);
            assert_eq!(
                (row.section, row.main, row.menu),
                (section, main, menu),
                "{state}"
            );
        }
        // "Clear history" takes exactly what is listed as over.
        for state in HISTORY_STATES {
            assert_eq!(row(state).section, Section::Completed, "{state}");
        }
        for (state, note) in [
            ("queued", "Queued"),
            ("searching", "Searching"),
            ("downloading", "Downloading"),
            ("importing", "Adding to library"),
            ("indexing", "Adding to library"),
        ] {
            let row = row(state);
            assert_eq!(row.section, Section::InProgress, "{state}");
            assert_eq!(row.note, [note]);
            assert_eq!(row.end, RowEnd::Working);
        }
    }

    #[test]
    fn why_a_playlist_song_failed_is_plain_on_its_card_and_exact_in_its_details() {
        let t = Translator(soulbeet_i18n::Locale::De);
        let mut job = sample_import_job("j1", "failed");
        job.error = Some("raw words".into());
        // A failure this server does not know the kind of.
        assert_eq!(
            import_job_row(t, &job, false).note,
            [t.downloads_problem_download_failed()]
        );
        assert_eq!(import_details(&job).results, ["raw words"]);
        job.failure = Some(Failure::new(
            FailureCode::SearchNoResults,
            Stage::SourceSearch,
            RetryAdvice::SameSourceLater,
            "raw words",
        ));
        let row = import_job_row(t, &job, false);
        assert_eq!(row.note, [t.downloads_problem_not_found()]);
        assert!(!row.busy);
        // Only the song that was asked for waits.
        assert!(import_job_row(t, &job, true).busy);
    }

    #[test]
    fn upgrades_badge_prioritizes_failed_over_active() {
        assert_eq!(upgrades_tab_badge(&[]), None);

        let completed = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Completed),
            sample_upgrade("u2", ArchivalUpgradeStatus::SkippedAlreadyLossless),
        ];
        assert_eq!(upgrades_tab_badge(&completed), None);

        let active = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Queued),
            sample_upgrade("u2", ArchivalUpgradeStatus::Downloading),
            sample_upgrade("u3", ArchivalUpgradeStatus::Completed),
        ];
        assert_eq!(
            upgrades_tab_badge(&active),
            Some(TabBadge {
                count: 2,
                tone: TabBadgeTone::Active,
            })
        );

        let mixed = vec![
            sample_upgrade("u1", ArchivalUpgradeStatus::Searching),
            sample_upgrade("u2", ArchivalUpgradeStatus::Failed),
            sample_upgrade("u3", ArchivalUpgradeStatus::Failed),
        ];
        assert_eq!(
            upgrades_tab_badge(&mixed),
            Some(TabBadge {
                count: 2,
                tone: TabBadgeTone::Error,
            })
        );
    }

    #[test]
    fn share_cursor_offset_and_dedup_append() {
        assert_eq!(next_share_offset(None, 50), None);
        assert_eq!(next_share_offset(Some("50"), 50), Some(50));
        assert_eq!(next_share_offset(Some(" 100 "), 50), Some(100));
        assert_eq!(next_share_offset(Some("opaque"), 50), Some(50));

        let mut entries = vec![sample_share("s1"), sample_share("s2")];
        append_share_entries(&mut entries, vec![sample_share("s2"), sample_share("s3")]);
        let ids: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["s1", "s2", "s3"]);
    }

    #[test]
    fn format_share_timestamp_handles_rfc3339_sqlite_and_empty() {
        assert_eq!(format_share_timestamp(""), "");
        assert_eq!(
            format_share_timestamp("2026-11-30T07:33:29Z"),
            "2026-11-30 07:33 UTC"
        );
        assert_eq!(
            format_share_timestamp("2026-11-30 07:33:29"),
            "2026-11-30 07:33 UTC"
        );
        assert_eq!(format_share_timestamp("raw"), "raw");
    }

    #[test]
    fn outgoing_share_prefers_user_id_with_username_fallback() {
        assert!(is_outgoing_share(Some("u1"), Some("alice-renamed"), "u1", "alice"));
        assert!(!is_outgoing_share(Some("u2"), Some("alice"), "u1", "alice"));
        assert!(is_outgoing_share(None, Some("Alice"), "u1", "alice"));
        assert!(!is_outgoing_share(Some("u1"), Some("Former user"), "", "Former user"));
        assert!(!is_outgoing_share(None, Some("bob"), "u1", "alice"));
    }
}
