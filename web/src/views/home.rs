//! Studio Home view: Quick-Resume grid, compact Right Now (max 3 active moments),
//! 1-line Discovery Triage banner, Core Daily Mixes preview row, and Starred Favorites.

use std::collections::{HashMap, HashSet};

use dioxus::prelude::*;
use shared::download::DownloadProgress;
use shared::library_import::{LibraryImportBatchStatus, LibraryImportMode};
use shared::system::{HealthLevel, NavidromeStatus, SystemHealth};
use ui::soulbeet_i18n::{use_locale_signal, RichSegment};
use ui::{
    normalize_mix_slug, partition_discover_mixes, resolve_playlist_mix_sleeve_slug, use_i18n,
    use_player, use_system_health, ArtFallbackKind, CoverImage, DiskImportRequest,
    DismissedOnboardingStrip, EmptyLibraryWorkbench, IconArrowRight, IconCheck, IconDiscover,
    IconLibrary, IconPlay, IconShieldAlert, IconX, LibraryImportModal, Locale,
    NavidromeOnboardingState, OnboardingTab, OnboardingWarmingRibbon, PlaylistArtwork,
    PlaylistImportModal, TrackRow, TrackRowState, Translator,
};

use super::discover_cards::{DailyMixCard, MomentSleeveCard, SeasonalSpotlightStrip};
use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_album_list, fetch_album_tracks, fetch_playlist_tracks, AlbumListSort,
    SubsonicAlbumSummary, SubsonicPlaylistSummary,
};
use crate::views::SettingsTab;
use crate::web_player::use_studio;
use crate::Route;

fn peek_translator(locale: Option<Signal<Locale>>) -> Translator {
    Translator(locale.map(|s| *s.peek()).unwrap_or(Locale::En))
}

#[cfg(feature = "web")]
const CHECKLIST_DISMISSED_KEY: &str = "soulbeet_admin_setup_checklist_dismissed";

fn load_checklist_dismissed() -> bool {
    #[cfg(feature = "web")]
    {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(CHECKLIST_DISMISSED_KEY).ok().flatten())
            .as_deref()
            == Some("true")
    }
    #[cfg(not(feature = "web"))]
    {
        false
    }
}

fn save_checklist_dismissed(dismissed: bool) {
    #[cfg(feature = "web")]
    {
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            let _ = storage.set_item(
                CHECKLIST_DISMISSED_KEY,
                if dismissed { "true" } else { "false" },
            );
        }
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = dismissed;
    }
}

#[cfg(any(feature = "web", test))]
pub(crate) fn onboarding_dismissed_storage_key(user_id: &str) -> Option<String> {
    let trimmed = user_id.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(format!("soulbeet_home_onboarding_dismissed:v1:{trimmed}"))
    }
}

fn load_onboarding_dismissed(user_id: &str) -> bool {
    #[cfg(feature = "web")]
    {
        let Some(key) = onboarding_dismissed_storage_key(user_id) else {
            return false;
        };
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(&key).ok().flatten())
            .as_deref()
            == Some("true")
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = user_id;
        false
    }
}

fn save_onboarding_dismissed(user_id: &str, dismissed: bool) {
    #[cfg(feature = "web")]
    {
        let Some(key) = onboarding_dismissed_storage_key(user_id) else {
            return;
        };
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if dismissed {
                let _ = storage.set_item(&key, "true");
            } else {
                let _ = storage.remove_item(&key);
            }
        }
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = (user_id, dismissed);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChecklistState {
    Ready,
    Optional,
    Checking,
    Attention,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupChecklistItem {
    pub id: &'static str,
    pub label: &'static str,
    pub state: ChecklistState,
    pub summary: String,
    pub detail: Option<String>,
    pub cta_label: &'static str,
    pub target_tab: SettingsTab,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SetupChecklist {
    pub items: Vec<SetupChecklistItem>,
}

impl SetupChecklist {
    pub(crate) fn ready_count(&self) -> usize {
        self.items
            .iter()
            .filter(|i| i.state == ChecklistState::Ready)
            .count()
    }

    pub(crate) fn should_show(&self) -> bool {
        let all_ready = self.ready_count() == self.items.len();
        if all_ready {
            return false;
        }
        self.items
            .iter()
            .any(|i| matches!(i.state, ChecklistState::Attention | ChecklistState::Broken))
    }
}

pub(crate) fn should_show_admin_checklist(
    is_admin: bool,
    health_loaded: bool,
    dismissed: bool,
    checklist: &SetupChecklist,
) -> bool {
    is_admin && health_loaded && !dismissed && checklist.should_show()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct HomeReadiness {
    pub bootstrap_loaded: bool,
    pub browse_loaded: bool,
    pub triage_loaded: bool,
    pub mixes_loaded: bool,
}

impl HomeReadiness {
    pub(crate) fn is_ready(self) -> bool {
        self.bootstrap_loaded && self.browse_loaded && self.triage_loaded && self.mixes_loaded
    }
}

pub(crate) fn has_playable_mixes(
    mixes: &[shared::recommendation::ContextualMixSummary],
) -> bool {
    mixes.iter().any(|m| m.track_count > 0)
}

pub(crate) fn has_playable_playlists(playlists: &[SubsonicPlaylistSummary]) -> bool {
    playlists.iter().any(|p| p.song_count > 0)
}

pub(crate) fn is_actively_importing_library(status: LibraryImportBatchStatus) -> bool {
    matches!(
        status,
        LibraryImportBatchStatus::Queued | LibraryImportBatchStatus::Running
    )
}

pub(crate) fn home_shelves_empty(
    readiness: HomeReadiness,
    recent_albums_empty: bool,
    playlists_empty: bool,
    visible_triage_empty: bool,
    mixes_empty: bool,
) -> bool {
    readiness.is_ready()
        && recent_albums_empty
        && playlists_empty
        && visible_triage_empty
        && mixes_empty
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HomeLibrary {
    Shelves,
    Checking,
    Unavailable,
    OfflineOnly,
    Onboarding,
    RecentlyAdded,
}

/// Recent albums are filtered by play history. Only a successful, unfiltered
/// read can confirm emptiness for a connected account. Standalone accounts
/// instead get a neutral set of setup actions, without an emptiness claim.
fn home_library(
    empty_shelves: bool,
    offline_only: bool,
    has_session: Option<bool>,
    navidrome: Option<NavidromeOnboardingState>,
    newest: Option<&Result<Vec<SubsonicAlbumSummary>, String>>,
) -> HomeLibrary {
    use NavidromeOnboardingState::*;
    if !empty_shelves {
        return HomeLibrary::Shelves;
    }
    if offline_only {
        return HomeLibrary::OfflineOnly;
    }
    match (has_session, navidrome) {
        (None, _) => HomeLibrary::Unavailable,
        (Some(true), None) if matches!(newest, Some(Ok(albums)) if !albums.is_empty()) => {
            HomeLibrary::RecentlyAdded
        }
        (_, None) => HomeLibrary::Checking,
        (Some(_), Some(NotLinked | Unconfigured)) => HomeLibrary::Onboarding,
        (Some(true), Some(Connected)) => match newest {
            None => HomeLibrary::Checking,
            Some(Err(_)) => HomeLibrary::Unavailable,
            Some(Ok(albums)) if albums.is_empty() => HomeLibrary::Onboarding,
            Some(Ok(_)) => HomeLibrary::RecentlyAdded,
        },
        _ => HomeLibrary::Unavailable,
    }
}

fn count_active_downloads(
    downloads: &HashMap<String, DownloadProgress>,
    playlist_job_ids: &[String],
) -> usize {
    // A playlist search can predate its first file, and several files can
    // belong to one ledger job. Untracked rows each represent a transfer.
    let mut jobs: HashSet<_> = playlist_job_ids.iter().map(String::as_str).collect();
    let mut untracked = 0;
    for row in downloads.values().filter(|row| row.in_flight()) {
        if let Some(id) = row.job_id.as_deref() {
            jobs.insert(id);
        } else {
            untracked += 1;
        }
    }
    jobs.len() + untracked
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HomeOnboardingDisplay {
    Hidden,
    Dismissed,
    Warming {
        active_downloads: usize,
        active_library_import: bool,
    },
    Full,
}

pub(crate) fn compute_home_onboarding_display(
    show_onboarding: bool,
    onboarding_dismissed: bool,
    active_downloads: usize,
    active_library_import: bool,
) -> HomeOnboardingDisplay {
    if !show_onboarding {
        HomeOnboardingDisplay::Hidden
    } else if active_downloads > 0 || active_library_import {
        HomeOnboardingDisplay::Warming {
            active_downloads,
            active_library_import,
        }
    } else if onboarding_dismissed {
        HomeOnboardingDisplay::Dismissed
    } else {
        HomeOnboardingDisplay::Full
    }
}

fn is_navidrome_unconfigured(health: &SystemHealth) -> bool {
    let Some(failure) = health.navidrome_failure.as_ref() else {
        return false;
    };
    failure
        .user_action
        .as_ref()
        .is_some_and(|a| a.code == shared::failure::UserActionCode::ConfigureNavidrome)
        || failure.message.contains("NAVIDROME_URL")
}

pub(crate) fn compute_navidrome_onboarding_state(
    status: NavidromeStatus,
    health: &SystemHealth,
) -> NavidromeOnboardingState {
    use shared::failure::FailureCode;

    if is_navidrome_unconfigured(health) {
        NavidromeOnboardingState::Unconfigured
    } else if health.navidrome_online {
        NavidromeOnboardingState::Connected
    } else if let Some(failure) = &health.navidrome_failure {
        match failure.code {
            FailureCode::NavidromeNotLinked | FailureCode::NavidromeAuthFailed => {
                NavidromeOnboardingState::NotLinked
            }
            _ => NavidromeOnboardingState::Offline,
        }
    } else if matches!(
        status,
        NavidromeStatus::Connected | NavidromeStatus::Offline
    ) {
        NavidromeOnboardingState::Offline
    } else {
        NavidromeOnboardingState::NotLinked
    }
}

pub(crate) fn compute_setup_checklist_localized(
    navidrome_status: NavidromeStatus,
    health: &SystemHealth,
    t: Translator,
) -> SetupChecklist {
    let navidrome_item = if health.navidrome_online {
        SetupChecklistItem {
            id: "navidrome",
            label: t.home_checklist_navidrome_label(),
            state: ChecklistState::Ready,
            summary: t.home_checklist_navidrome_ready().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_account_apps(),
            target_tab: SettingsTab::Account,
        }
    } else if is_navidrome_unconfigured(health) {
        SetupChecklistItem {
            id: "navidrome",
            label: t.home_checklist_navidrome_label(),
            state: ChecklistState::Optional,
            summary: t.home_checklist_navidrome_optional().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_open_connections(),
            target_tab: SettingsTab::Connections,
        }
    } else if health.navidrome_failure.is_none()
        && health.importer.level == HealthLevel::Checking
        && health.storage.level == HealthLevel::Checking
    {
        SetupChecklistItem {
            id: "navidrome",
            label: t.home_checklist_navidrome_label(),
            state: ChecklistState::Checking,
            summary: t.home_checklist_navidrome_checking().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_open_account(),
            target_tab: SettingsTab::Account,
        }
    } else {
        let summary = match navidrome_status {
            NavidromeStatus::NotLinked => t.home_checklist_navidrome_not_linked().to_string(),
            NavidromeStatus::InvalidCredentials => {
                t.home_checklist_navidrome_invalid_creds().to_string()
            }
            NavidromeStatus::Offline => health
                .navidrome_failure
                .as_ref()
                .map(|f| f.message.clone())
                .unwrap_or_else(|| t.home_checklist_navidrome_unreachable().to_string()),
            NavidromeStatus::Unknown => t.home_checklist_navidrome_unknown().to_string(),
            NavidromeStatus::Connected => health
                .navidrome_failure
                .as_ref()
                .map(|f| f.message.clone())
                .unwrap_or_else(|| t.home_checklist_navidrome_no_health().to_string()),
        };
        SetupChecklistItem {
            id: "navidrome",
            label: t.home_checklist_navidrome_label(),
            state: ChecklistState::Attention,
            summary,
            detail: None,
            cta_label: t.home_checklist_cta_open_account(),
            target_tab: SettingsTab::Account,
        }
    };

    let online_downloaders: Vec<&str> = health
        .downloaders
        .iter()
        .filter(|d| d.online)
        .map(|d| d.name.as_str())
        .collect();
    let downloader_item = if health.downloader_online || !online_downloaders.is_empty() {
        let names = if online_downloaders.is_empty() {
            "Soulseek".to_string()
        } else {
            online_downloaders.join(", ")
        };
        SetupChecklistItem {
            id: "downloader",
            label: t.home_checklist_downloader_label(),
            state: ChecklistState::Ready,
            summary: t.home_checklist_downloader_online(&names),
            detail: None,
            cta_label: t.home_checklist_cta_open_connections(),
            target_tab: SettingsTab::Connections,
        }
    } else if health.downloaders.is_empty()
        && health.downloader_failure.is_none()
        && health.importer.level == HealthLevel::Checking
    {
        SetupChecklistItem {
            id: "downloader",
            label: t.home_checklist_downloader_label(),
            state: ChecklistState::Checking,
            summary: t.home_checklist_downloader_checking().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_open_connections(),
            target_tab: SettingsTab::Connections,
        }
    } else {
        let reason = health
            .downloaders
            .iter()
            .find_map(|d| d.failure.as_ref().map(|f| f.message.clone()))
            .or_else(|| health.downloader_failure.as_ref().map(|f| f.message.clone()))
            .unwrap_or_else(|| t.home_checklist_downloader_fallback().to_string());
        SetupChecklistItem {
            id: "downloader",
            label: t.home_checklist_downloader_label(),
            state: ChecklistState::Attention,
            summary: reason,
            detail: None,
            cta_label: t.home_checklist_cta_configure_backends(),
            target_tab: SettingsTab::Connections,
        }
    };

    let beets_item = match health.importer.level {
        HealthLevel::Ready => SetupChecklistItem {
            id: "beets",
            label: t.home_checklist_beets_label(),
            state: ChecklistState::Ready,
            summary: t.home_checklist_beets_ready().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_inspect_importer(),
            target_tab: SettingsTab::System,
        },
        HealthLevel::Checking => SetupChecklistItem {
            id: "beets",
            label: t.home_checklist_beets_label(),
            state: ChecklistState::Checking,
            summary: t.home_checklist_beets_checking().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_inspect_importer(),
            target_tab: SettingsTab::System,
        },
        HealthLevel::Degraded => {
            let first = health.importer.issues.first();
            SetupChecklistItem {
                id: "beets",
                label: t.home_checklist_beets_label(),
                state: ChecklistState::Attention,
                summary: first
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| t.home_checklist_beets_degraded().to_string()),
                detail: first
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: t.home_checklist_cta_inspect_importer(),
                target_tab: SettingsTab::System,
            }
        }
        HealthLevel::Broken => {
            let blocking = health
                .importer
                .blocking_issue()
                .or_else(|| health.importer.issues.first());
            SetupChecklistItem {
                id: "beets",
                label: t.home_checklist_beets_label(),
                state: ChecklistState::Broken,
                summary: blocking
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| t.home_checklist_beets_broken().to_string()),
                detail: blocking
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: t.home_checklist_cta_fix_importer(),
                target_tab: SettingsTab::System,
            }
        }
    };

    let storage_item = match health.storage.level {
        HealthLevel::Ready => SetupChecklistItem {
            id: "storage",
            label: t.home_checklist_storage_label(),
            state: ChecklistState::Ready,
            summary: t.home_checklist_storage_ready().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_inspect_storage(),
            target_tab: SettingsTab::System,
        },
        HealthLevel::Checking => SetupChecklistItem {
            id: "storage",
            label: t.home_checklist_storage_label(),
            state: ChecklistState::Checking,
            summary: t.home_checklist_storage_checking().to_string(),
            detail: None,
            cta_label: t.home_checklist_cta_inspect_storage(),
            target_tab: SettingsTab::System,
        },
        HealthLevel::Degraded => {
            let first = health.storage.issues.first();
            SetupChecklistItem {
                id: "storage",
                label: t.home_checklist_storage_label(),
                state: ChecklistState::Attention,
                summary: first
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| t.home_checklist_storage_degraded().to_string()),
                detail: first
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: t.home_checklist_cta_inspect_storage(),
                target_tab: SettingsTab::System,
            }
        }
        HealthLevel::Broken => {
            let blocking = health
                .storage
                .blocking_issue()
                .or_else(|| health.storage.issues.first());
            SetupChecklistItem {
                id: "storage",
                label: t.home_checklist_storage_label(),
                state: ChecklistState::Broken,
                summary: blocking
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| t.home_checklist_storage_broken().to_string()),
                detail: blocking
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: t.home_checklist_cta_fix_storage(),
                target_tab: SettingsTab::System,
            }
        }
    };

    SetupChecklist {
        items: vec![navidrome_item, downloader_item, beets_item, storage_item],
    }
}

#[cfg(test)]
pub(crate) fn compute_setup_checklist(
    navidrome_status: NavidromeStatus,
    health: &SystemHealth,
) -> SetupChecklist {
    compute_setup_checklist_localized(navidrome_status, health, Translator(Locale::En))
}

#[component]
pub(crate) fn AdminSetupChecklistCard(
    checklist: SetupChecklist,
    on_open_tab: EventHandler<SettingsTab>,
    on_import_library: EventHandler<()>,
    on_dismiss: EventHandler<()>,
    #[props(default)] hide_import_footer: bool,
) -> Element {
    let t = use_i18n();
    let ready = checklist.ready_count();
    let total = checklist.items.len();

    rsx! {
        section {
            aria_label: "{t.home_checklist_title()}",
            class: "rounded-[12px] bg-beet-surface-low border border-beet-border-default p-4 sm:p-5 space-y-4",
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "space-y-1 min-w-0",
                    div { class: "flex flex-wrap items-center gap-2",
                        IconShieldAlert { size: 17, class: "text-beet-gold".to_string() }
                        h2 { class: "text-[16px] font-semibold tracking-tight text-beet-text-primary",
                            "{t.home_checklist_title()}"
                        }
                        span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-border-default text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                            "{t.home_checklist_ready_badge(ready, total)}"
                        }
                    }
                    p { class: "text-[12px] text-beet-text-secondary",
                        "{t.home_checklist_subtitle()}"
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "{t.home_checklist_dismiss_aria()}",
                    class: "inline-flex items-center gap-1 px-2.5 h-9 rounded-[8px] text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface transition-colors cursor-pointer shrink-0",
                    onclick: move |_| on_dismiss.call(()),
                    IconX { size: 14 }
                    span { "{t.home_checklist_dismiss()}" }
                }
            }

            ul { class: "grid grid-cols-1 md:grid-cols-2 gap-3",
                for item in checklist.items.iter() {
                    {
                        let tab = item.target_tab;
                        let (badge_class, dot_class, border_class) = match item.state {
                            ChecklistState::Ready => (
                                "bg-beet-leaf-surface text-beet-leaf-text",
                                "bg-beet-leaf-solid",
                                "border-beet-border-subtle",
                            ),
                            ChecklistState::Optional => (
                                "bg-beet-surface-high text-beet-text-tertiary",
                                "bg-beet-text-tertiary",
                                "border-beet-border-subtle",
                            ),
                            ChecklistState::Checking => (
                                "bg-beet-surface-high text-beet-text-tertiary",
                                "bg-beet-text-tertiary animate-pulse",
                                "border-beet-border-subtle",
                            ),
                            ChecklistState::Attention => (
                                "bg-beet-gold-surface text-beet-gold",
                                "bg-beet-gold",
                                "border-beet-border-default",
                            ),
                            ChecklistState::Broken => (
                                "bg-beet-crimson-surface text-beet-crimson-text",
                                "bg-beet-crimson-text",
                                "border-beet-crimson-solid/40",
                            ),
                        };
                        let status_text = match item.state {
                            ChecklistState::Ready => t.home_checklist_status_ready(),
                            ChecklistState::Optional => t.home_checklist_status_optional(),
                            ChecklistState::Checking => t.home_checklist_status_checking(),
                            ChecklistState::Attention => t.home_checklist_status_attention(),
                            ChecklistState::Broken => t.home_checklist_status_broken(),
                        };
                        rsx! {
                            li {
                                key: "setup-{item.id}",
                                class: "p-3.5 rounded-[12px] bg-beet-surface border {border_class} flex flex-col justify-between gap-2.5",
                                div { class: "space-y-1.5",
                                    div { class: "flex items-center justify-between gap-2",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            span { class: "w-5 h-5 rounded-full {badge_class} flex items-center justify-center shrink-0",
                                                if item.state == ChecklistState::Ready {
                                                    IconCheck { size: 12 }
                                                } else {
                                                    span { class: "w-2 h-2 rounded-full {dot_class}" }
                                                }
                                            }
                                            span { class: "text-[13px] font-semibold text-beet-text-primary truncate",
                                                "{item.label}"
                                            }
                                        }
                                        span { class: "px-1.5 py-0.5 rounded {badge_class} tabular-nums-mono text-[10px] font-semibold shrink-0",
                                            "{status_text}"
                                        }
                                    }
                                    p { class: "text-[12px] text-beet-text-secondary leading-relaxed",
                                        "{item.summary}"
                                    }
                                    if let Some(detail) = &item.detail {
                                        p { class: "text-[11px] text-beet-text-tertiary leading-relaxed whitespace-pre-wrap break-words p-2 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle",
                                            "{detail}"
                                        }
                                    }
                                }
                                if item.state != ChecklistState::Ready {
                                    div { class: "pt-0.5",
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-leaf-text hover:text-beet-text-primary cursor-pointer",
                                            onclick: move |_| on_open_tab.call(tab),
                                            span { "{item.cta_label}" }
                                            IconArrowRight { size: 13 }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            if !hide_import_footer {
                div { class: "flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-beet-border-subtle",
                    p { class: "text-[12px] text-beet-text-tertiary",
                        "{t.home_checklist_import_hint()}"
                    }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center gap-1.5 px-3 h-9 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                        onclick: move |_| on_import_library.call(()),
                        IconLibrary { size: 14 }
                        span { "{t.home_import_existing_library()}" }
                    }
                }
            }
        }
    }
}

#[component]
fn HomeLoadingSkeleton() -> Element {
    let t = use_i18n();
    rsx! {
        div {
            aria_busy: "true",
            aria_label: "{t.home_loading_aria()}",
            class: "space-y-8",

            // 1. Quick-Resume Bento Grid Skeleton
            section { class: "space-y-3",
                div { class: "flex items-center justify-between",
                    div { class: "h-5 w-32 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                    div { class: "h-4 w-20 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                }
                div { class: "grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3",
                    for (idx, (title_w, sub_w)) in [
                        ("w-3/4", "w-1/2"),
                        ("w-2/3", "w-2/5"),
                        ("w-4/5", "w-1/2"),
                        ("w-3/5", "w-1/3"),
                        ("w-3/4", "w-2/5"),
                        ("w-2/3", "w-1/2"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        div {
                            key: "home-skel-jump-{idx}",
                            class: "flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                            div { class: "w-12 h-12 rounded-[8px] bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                            div { class: "min-w-0 flex-1 space-y-2",
                                div { class: "h-3.5 {title_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                div { class: "h-3 {sub_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                            }
                        }
                    }
                }
            }

            // 2. Contextual & Rolling Mixes Shelf Skeleton
            section { class: "space-y-3",
                div { class: "flex items-center justify-between",
                    div { class: "h-5 w-40 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                    div { class: "h-4 w-24 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                }
                div { class: "grid grid-cols-1 sm:grid-cols-2 lg:grid-cols-4 gap-3",
                    for (idx, title_w) in ["w-3/4", "w-2/3", "w-4/5", "w-3/5"].into_iter().enumerate() {
                        div {
                            key: "home-skel-mix-{idx}",
                            class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3 space-y-3",
                            div { class: "aspect-square w-full rounded-[8px] bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                            div { class: "space-y-1.5",
                                div { class: "h-3.5 {title_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                div { class: "h-3 w-1/2 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                            }
                        }
                    }
                }
            }

            // 3. Track Strip Skeleton
            section { class: "space-y-3",
                div { class: "h-5 w-36 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                div { class: "space-y-1.5",
                    for (idx, (title_w, sub_w)) in [
                        ("w-2/5", "w-1/4"),
                        ("w-1/2", "w-1/3"),
                        ("w-1/3", "w-1/4"),
                        ("w-2/5", "w-1/3"),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        div {
                            key: "home-skel-track-{idx}",
                            class: "flex items-center gap-3 px-2.5 py-2 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle",
                            div { class: "w-10 h-10 rounded-[6px] bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                            div { class: "min-w-0 flex-1 space-y-1.5",
                                div { class: "h-3.5 {title_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                div { class: "h-3 {sub_w} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                            }
                            div { class: "h-3 w-10 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn HomeOnboarding(
    user_id: String,
    navidrome_state: NavidromeOnboardingState,
    has_music: bool,
    visible: bool,
    editing: Signal<bool>,
    playlist_started: Signal<Option<String>>,
    on_open_playlist_import: EventHandler<Option<String>>,
    on_open_disk_import: EventHandler<DiskImportRequest>,
) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let studio = use_studio();
    let nav = use_navigator();
    let mut dismissed = use_signal(|| load_onboarding_dismissed(&user_id));
    let mut expanded = use_signal(|| false);
    let mut editing = editing;
    let initial_tab =
        (navidrome_state == NavidromeOnboardingState::Unconfigured).then_some(OnboardingTab::Disk);

    let mut folder = use_resource(use_reactive(&visible, move |visible| async move {
        if !visible {
            return Ok(None);
        }
        let _ = (studio.settings_rev)();
        auth.call(api::get_user_folder())
            .await
            .map(|folder| folder.map(|f| f.path))
            .map_err(|error| ui::friendly_error(&error))
    }));
    let batch_change = use_memo(move || {
        studio.library_import_event.read().as_ref().map(|event| {
            (
                event.batch.id.clone(),
                is_actively_importing_library(event.batch.status),
            )
        })
    });
    // Events invalidate the snapshot, never override it. use_resource cancels
    // an older fetch if the batch changes or the socket reconnects mid-read.
    let mut imports = use_resource(use_reactive(&visible, move |visible| async move {
        if !visible {
            return Ok(api::ActiveImports::default());
        }
        let _ = (
            batch_change(),
            playlist_started(),
            (studio.ws_connected)(),
            (studio.library_rev)(),
            (studio.playlists_rev)(),
        );
        auth.call(api::get_active_imports())
            .await
            .map_err(|error| ui::friendly_error(&error))
    }));
    #[cfg(feature = "web")]
    let _poll_active = use_resource(move || async move {
        // A search can finish without ever producing a download event. Each
        // snapshot schedules another check only while work is outstanding.
        if !matches!(imports.read().as_ref(), Some(Ok(active))
            if active.library_batch_id.is_some() || !active.playlist_job_ids.is_empty())
        {
            return;
        }
        loop {
            ui::sleep_ms(8_000).await;
            if !imports.pending()
                && !web_sys::window()
                    .and_then(|w| w.document())
                    .is_some_and(|d| d.hidden())
            {
                imports.restart();
                return;
            }
        }
    });
    use_effect(move || {
        if playlist_started().is_some() {
            expanded.set(false);
        }
    });

    let folder_result = folder();
    let import_result = imports();
    let loading =
        folder_result.is_none() || import_result.is_none() || !(studio.downloads_loaded)();
    let error = import_result
        .as_ref()
        .and_then(|res| res.as_ref().err())
        .or_else(|| folder_result.as_ref().and_then(|res| res.as_ref().err()));
    let active = import_result.as_ref().and_then(|r| r.as_ref().ok());
    let ids = active.map_or(&[][..], |a| a.playlist_job_ids.as_slice());
    let library_running = active.is_some_and(|a| a.library_batch_id.is_some());
    let active_downloads = count_active_downloads(&studio.downloads.read(), ids);
    let display = compute_home_onboarding_display(
        !loading && error.is_none(),
        dismissed() && !has_music,
        active_downloads,
        library_running,
    );
    let warming = matches!(display, HomeOnboardingDisplay::Warming { .. });
    let show_workbench = display == HomeOnboardingDisplay::Full || (warming && expanded());
    let show_imports = active.is_some_and(|a| a.has_direct_playlist_jobs)
        || (library_running && active_downloads == 0);
    let change_dismissal = use_callback(move |value: bool| {
        dismissed.set(value);
        if let Some(uid) = auth.peek_user_id() {
            save_onboarding_dismissed(&uid, value);
        }
    });

    let open_settings_account = use_callback(move |()| {
        nav.push(Route::SettingsPage {
            tab: Some(SettingsTab::Account.id().to_string()),
        });
    });
    let open_settings_library = use_callback(move |()| {
        nav.push(Route::SettingsPage {
            tab: Some(SettingsTab::Library.id().to_string()),
        });
    });
    let open_settings_system = use_callback(move |()| {
        nav.push(Route::SettingsPage {
            tab: Some(SettingsTab::System.id().to_string()),
        });
    });
    let open_search = use_callback(move |()| {
        nav.push(Route::SearchPage {
            query: crate::views::SearchRouteQuery::default(),
        });
    });
    let open_taste = use_callback(move |()| {
        nav.push(Route::DiscoverPage {
            panel: Some("taste".to_string()),
        });
    });

    rsx! {
        div { class: "space-y-5", hidden: !visible,
            if let Some(error) = error {
                div { role: "alert", class: "space-y-2 text-sm text-beet-text-secondary",
                    p { "{error}" }
                    button {
                        r#type: "button",
                        class: "font-medium text-beet-accent-text",
                        onclick: move |_| {
                            imports.restart();
                            folder.restart();
                        },
                        "{t.errors_retry()}"
                    }
                }
            } else if loading {
                HomeLoadingSkeleton {}
            } else if display == HomeOnboardingDisplay::Dismissed {
                DismissedOnboardingStrip {
                    navidrome_state,
                    on_restore: move |_| change_dismissal.call(false),
                    on_search: open_search,
                }
            } else if warming {
                OnboardingWarmingRibbon {
                    active_download_count: active_downloads,
                    has_active_library_import: library_running,
                    workbench_expanded: expanded(),
                    on_toggle_workbench: move |_| expanded.toggle(),
                    on_view_activity: move |_| {
                        nav.push(Route::ActivityPage { tab: show_imports.then(|| "imports".to_string()) });
                    },
                }
            }
            // Keep a single instance mounted while activity starts and stops,
            // so changing the ribbon never clears an in-progress draft.
            div {
                hidden: !show_workbench,
                oninput: move |_| {
                    editing.set(true);
                    expanded.set(true);
                },
                EmptyLibraryWorkbench {
                    user_folder: folder_result.as_ref().and_then(|result| result.as_ref().ok()).cloned().flatten(),
                    navidrome_state,
                    has_music,
                    compact_header: warming,
                    is_admin: auth.is_admin(),
                    show_dismiss: !warming,
                    initial_tab,
                    on_open_playlist_import,
                    on_open_disk_import,
                    on_open_settings_account: open_settings_account,
                    on_open_settings_library: open_settings_library,
                    on_open_settings_system: open_settings_system,
                    on_search: open_search,
                    on_taste: open_taste,
                    on_dismiss: Some(EventHandler::new(move |_| {
                        editing.set(false);
                        if !has_music {
                            change_dismissal.call(true);
                        }
                    })),
                }
            }
        }
    }
}

#[component]
pub fn HomePage() -> Element {
    // A session change must discard modal inputs, drafts and pending requests.
    let user_id = use_auth().user_id();
    rsx! {
        for uid in user_id {
            SessionHome { key: "{uid}", user_id: uid.clone() }
        }
    }
}

#[component]
fn SessionHome(user_id: String) -> Element {
    let t = use_i18n();
    let locale = use_locale_signal();
    let auth = use_auth();
    let health = use_system_health();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let mut import_modal_open = use_signal(|| false);
    let mut import_modal_mode = use_signal(|| None::<LibraryImportMode>);
    let mut import_modal_source = use_signal(|| None::<String>);
    let mut playlist_import_open = use_signal(|| false);
    let mut playlist_import_initial_url = use_signal(|| None::<String>);
    let mut checklist_dismissed = use_signal(load_checklist_dismissed);
    let mut editing_guide = use_signal(|| false);
    let mut playlist_started = use_signal(|| None::<String>);

    let navidrome_status = auth.navidrome_status();
    let is_admin = auth.is_admin();
    let current_health = health.get();
    let navidrome_state = compute_navidrome_onboarding_state(navidrome_status, &current_health);
    let health_state = health.is_loaded().then_some(navidrome_state);

    let setup_checklist = compute_setup_checklist_localized(navidrome_status, &current_health, t);
    let show_admin_checklist = should_show_admin_checklist(
        is_admin,
        health.is_loaded(),
        checklist_dismissed(),
        &setup_checklist,
    );

    let readiness = HomeReadiness {
        bootstrap_loaded: (studio.bootstrap_loaded)(),
        browse_loaded: (studio.browse_loaded)(),
        triage_loaded: (studio.triage_loaded)(),
        mixes_loaded: (studio.mixes_loaded)(),
    };
    let home_ready = readiness.is_ready();

    let offline_only = player.offline_only();
    let mixes = {
        let raw_mixes = studio.contextual_mixes.read();
        let progress = studio.discovery_progress.read();
        ui::overlay_mix_preparation(&raw_mixes, progress.as_ref())
    };
    let groups = partition_discover_mixes(&mixes);

    let visible_triage = studio.visible_triage_tracks();

    let recent_albums = studio.recent_albums.read().clone();
    let playlists = studio.playlists.read().clone();
    let starred: Vec<_> = studio
        .starred_tracks
        .read()
        .iter()
        .cloned()
        .map(|mut t| {
            studio.apply_curation_overrides(&mut t);
            t
        })
        .collect();

    let play_album = use_callback(move |(album_id, album_name): (String, String)| {
        let t_cb = peek_translator(locale);
        if player.offline_only() {
            studio.show_toast(t_cb.home_offline_album_toast());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_album_tracks(&info, &album_id).await {
                Ok(mut tracks) if !tracks.is_empty() => {
                    for t in &mut tracks {
                        studio.apply_curation_overrides(t);
                    }
                    player.play_queue(tracks, 0);
                    player.set_album_source(Some(album_id));
                }
                _ => {
                    studio.show_toast(t_cb.home_no_playable_album_toast(&album_name));
                }
            }
        });
    });

    let play_playlist = use_callback(move |(playlist_id, name): (String, String)| {
        let t_cb = peek_translator(locale);
        if player.offline_only() {
            studio.show_toast(t_cb.home_offline_playlist_toast());
            return;
        }
        let Some(info) = studio.navidrome_info() else {
            return;
        };
        spawn(async move {
            match fetch_playlist_tracks(&info, &playlist_id).await {
                Ok(mut tracks) => {
                    studio.sync_playlist_count(&playlist_id, tracks.len() as u32);
                    if tracks.is_empty() {
                        studio.show_toast(t_cb.home_no_playable_playlist_toast(&name));
                    } else {
                        for t in &mut tracks {
                            studio.apply_curation_overrides(t);
                        }
                        let resolved_slug = {
                            let pl_opt = studio
                                .playlists
                                .peek()
                                .iter()
                                .find(|p| p.id == playlist_id)
                                .cloned();
                            let matched_slug = studio
                                .contextual_mixes
                                .peek()
                                .iter()
                                .find(|m| m.navidrome_playlist_id.as_deref() == Some(playlist_id.as_str()))
                                .map(|m| m.slug.clone());
                            resolve_playlist_mix_sleeve_slug(
                                matched_slug.as_deref(),
                                pl_opt.as_ref().map(|p| p.name.as_str()).unwrap_or(&name),
                                pl_opt.as_ref().map(|p| p.comment.as_str()),
                            )
                        };
                        player.play_queue(tracks, 0);
                        player.set_playback_source(resolved_slug, Some(playlist_id.clone()));
                    }
                }
                Err(_) => {
                    studio.show_toast(t_cb.home_no_playable_playlist_toast(&name));
                }
            }
        });
    });

    // Prefer personal / custom smart playlists for Jump Back In so we don't duplicate
    // the "Made for Right Now" or Seasonal Hero mixes shown right below.
    let shown_mix_playlist_ids: Vec<&str> = mixes
        .iter()
        .filter_map(|m| m.navidrome_playlist_id.as_deref())
        .collect();
    let mut jump_playlists: Vec<_> = playlists
        .iter()
        .filter(|pl| !pl.category.is_soulbeet_mix() && pl.song_count > 0)
        .take(2)
        .cloned()
        .collect();
    if jump_playlists.len() < 2 {
        let needed = 2 - jump_playlists.len();
        jump_playlists.extend(
            playlists
                .iter()
                .filter(|pl| {
                    pl.category.is_soulbeet_mix()
                        && pl.song_count > 0
                        && !shown_mix_playlist_ids.contains(&pl.id.as_str())
                })
                .take(needed)
                .cloned(),
        );
    }

    let shelves_empty = home_shelves_empty(
        readiness,
        recent_albums.is_empty(),
        !has_playable_playlists(&playlists),
        visible_triage.is_empty(),
        !has_playable_mixes(&mixes),
    ) && starred.is_empty();

    let has_session = studio
        .bootstrap
        .read()
        .as_ref()
        .filter(|boot| boot.user_id == user_id)
        .map(|boot| boot.navidrome.is_some());
    let check_albums = shelves_empty
        && !offline_only
        && has_session == Some(true)
        && matches!(
            health_state,
            None | Some(NavidromeOnboardingState::Connected)
        );
    let newest = use_resource(use_reactive(&check_albums, move |check| async move {
        if !check {
            return None;
        }
        let info = studio.navidrome_info()?;
        // A newly indexed album need never have been played. Recheck even
        // when a library invalidation leaves the recent shelf unchanged.
        let _ = ((studio.library_rev)(), (studio.ws_connected)());
        Some(fetch_album_list(&info, AlbumListSort::Newest, 4, 0).await)
    }));
    // A scan can finish long after the library event, or start before Home mounts.
    #[cfg(feature = "web")]
    let waiting_for_album = use_memo(move || {
        matches!(newest.read().as_ref(), Some(Some(Ok(page))) if page.is_empty())
    });
    #[cfg(feature = "web")]
    let _scan_follow_up = use_resource(use_reactive(&check_albums, move |check| async move {
        if !check || !waiting_for_album() {
            return;
        }
        let mut newest = newest;
        let mut delay = if (studio.library_rev)() > 0 { 5_000 } else { 60_000 };
        loop {
            crate::websocket::sleep_or_wake_on_foreground(delay).await;
            delay = if delay == 5_000 { 20_000 } else { 60_000 };
            if !newest.pending()
                && web_sys::window()
                    .and_then(|window| window.document())
                    .is_some_and(|doc| !doc.hidden())
            {
                newest.restart();
            }
        }
    }));
    // Health includes other services with a 30 s timeout. Offer a retry if
    // the initial health request keeps failing instead of loading forever.
    let waiting_health = shelves_empty && health_state.is_none() && !offline_only;
    let health_stalled = use_resource(use_reactive(&waiting_health, move |waiting| async move {
        if waiting {
            ui::sleep_ms(35_000).await;
        }
        waiting
    }));
    let newest_page = newest().flatten();
    let mut library = home_library(
        shelves_empty,
        offline_only,
        has_session,
        health_state,
        newest_page.as_ref(),
    );
    if waiting_health && library == HomeLibrary::Checking && health_stalled() == Some(true) {
        library = HomeLibrary::Unavailable;
    }
    let show_onboarding = library == HomeLibrary::Onboarding;
    let albums = match newest_page {
        Some(Ok(albums)) if library == HomeLibrary::RecentlyAdded => albums,
        _ => recent_albums,
    };
    let has_music =
        home_ready && matches!(library, HomeLibrary::Shelves | HomeLibrary::RecentlyAdded);
    let show_guide = show_onboarding || (editing_guide() && has_music && !offline_only);

    let open_playlist_import = use_callback(move |url: Option<String>| {
        playlist_import_initial_url.set(url);
        playlist_import_open.set(true);
    });
    let open_disk_import = use_callback(move |req: DiskImportRequest| {
        import_modal_mode.set(Some(req.mode));
        import_modal_source.set(req.source_path);
        import_modal_open.set(true);
    });
    let active_mix_slug = player.active_mix_slug();
    let active_playlist_id = player.active_playlist_id();

    rsx! {
        div { class: "space-y-8",
            if show_admin_checklist {
                AdminSetupChecklistCard {
                    checklist: setup_checklist,
                    hide_import_footer: show_guide || library == HomeLibrary::Checking,
                    on_open_tab: move |tab: SettingsTab| {
                        nav.push(Route::SettingsPage {
                            tab: Some(tab.id().to_string()),
                        });
                    },
                    on_import_library: move |_| {
                        import_modal_mode.set(None);
                        import_modal_source.set(None);
                        import_modal_open.set(true);
                    },
                    on_dismiss: move |_| {
                        checklist_dismissed.set(true);
                        save_checklist_dismissed(true);
                    },
                }
            }

            if !home_ready || library == HomeLibrary::Checking {
                HomeLoadingSkeleton {}
            } else {
                // 1. Quick-Resume Bento Grid (Recent Albums + Playlists)
                if !albums.is_empty() || !jump_playlists.is_empty() {
                section { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                            if library == HomeLibrary::RecentlyAdded {
                                "{t.library_recently_added()}"
                            } else {
                                "{t.home_jump_back_in()}"
                            }
                        }
                        Link {
                            to: Route::LibraryPage { tab: None },
                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary",
                            span { "{t.home_open_library()}" }
                            IconArrowRight { size: 13 }
                        }
                    }

                    div { class: "grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3",
                        for alb in albums.iter().take(4) {
                            {
                                let aid_play = alb.id.clone();
                                let aname = alb.name.clone();
                                rsx! {
                                    article {
                                        key: "home-alb-{alb.id}",
                                        class: "group relative flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors",
                                        div { class: "w-12 h-12 rounded-[8px] overflow-hidden bg-beet-surface-low border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                            CoverImage {
                                                src: alb.cover_art_url.clone(),
                                                alt: alb.name.clone(),
                                                kind: ArtFallbackKind::Album,
                                                icon_size: 20,
                                            }
                                        }
                                        div { class: "min-w-0 flex-1",
                                            Link {
                                                to: Route::AlbumDetailPage { id: alb.id.clone() },
                                                class: "block text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                "{alb.name}"
                                            }
                                            p { class: "text-[12px] text-beet-text-secondary truncate",
                                                "{alb.artist}"
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            aria_label: t.mix_card_play_aria(&alb.name),
                                            title: t.mix_card_play_aria(&alb.name),
                                            class: "relative z-10 min-w-[44px] min-h-[44px] sm:min-w-0 sm:min-h-0 sm:w-8 sm:h-8 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center opacity-0 [@media(hover:none)]:opacity-100 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shrink-0 cursor-pointer",
                                            onclick: move |_| {
                                                play_album.call((aid_play.clone(), aname.clone()));
                                            },
                                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                        }
                                    }
                                }
                            }
                        }

                        for pl in jump_playlists.iter() {
                            {
                                let pid_play = pl.id.clone();
                                let pname = pl.name.clone();
                                let category = pl.category;
                                let tracks_upper_label = t.mix_card_tracks_upper(u64::from(pl.song_count));
                                let matched_mix_slug = mixes
                                    .iter()
                                    .find(|m| m.navidrome_playlist_id.as_deref() == Some(pl.id.as_str()))
                                    .map(|m| m.slug.as_str());
                                let mix_slug = resolve_playlist_mix_sleeve_slug(
                                    matched_mix_slug,
                                    &pl.name,
                                    Some(&pl.comment),
                                );
                                let pl_cover_url = pl.cover_art_url(300);
                                let pl_is_active = active_playlist_id.as_deref() == Some(pl.id.as_str())
                                    || mix_slug.as_deref().is_some_and(|s| {
                                        active_mix_slug
                                            .as_deref()
                                            .is_some_and(|a| normalize_mix_slug(a) == normalize_mix_slug(s))
                                    });
                                rsx! {
                                    article {
                                        key: "home-pl-{pl.id}",
                                        class: "group relative flex items-center gap-3 p-2.5 rounded-[12px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle hover:border-beet-border-default text-left transition-colors",
                                        div { class: "w-12 h-12 rounded-[8px] overflow-hidden border border-beet-border-subtle shrink-0 flex items-center justify-center",
                                            PlaylistArtwork {
                                                mix_slug,
                                                cover_art_url: pl_cover_url,
                                                alt: pl.name.clone(),
                                                svg_id_prefix: format!("home-pl-{}", pl.id),
                                                icon_size: 20,
                                                is_active: pl_is_active,
                                            }
                                        }
                                        div { class: "min-w-0 flex-1",
                                            Link {
                                                to: Route::PlaylistDetailPage { id: pl.id.clone() },
                                                class: "block text-[14px] font-semibold text-beet-text-primary truncate rounded-[4px] after:absolute after:inset-0 after:content-[''] after:rounded-[12px]",
                                                "{pl.name}"
                                            }
                                            div { class: "flex items-center gap-1.5 mt-0.5",
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{tracks_upper_label}"
                                                }
                                                if let Some(tag) = category.badge_label() {
                                                    span { class: "px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[11px] font-semibold tracking-wider text-beet-text-tertiary",
                                                        "{tag}"
                                                    }
                                                }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            aria_label: t.mix_card_play_aria(&pl.name),
                                            title: t.mix_card_play_aria(&pl.name),
                                            class: "relative z-10 min-w-[44px] min-h-[44px] sm:min-w-0 sm:min-h-0 sm:w-8 sm:h-8 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center opacity-0 [@media(hover:none)]:opacity-100 group-hover:opacity-100 focus-visible:opacity-100 hover:scale-105 transition-[opacity,transform] shrink-0 cursor-pointer",
                                            onclick: move |_| {
                                                play_playlist.call((pid_play.clone(), pname.clone()));
                                            },
                                            IconPlay { size: 13, filled: true, class: "ml-0.5".to_string() }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 2. Compact 1-Line Discovery Triage Banner (only when pending tracks exist)
            if !visible_triage.is_empty() {
                {
                    let count = visible_triage.len();
                    let segments = t.home_pending_discovery_banner(count as u64);
                    rsx! {
                        section {
                            aria_label: "{t.home_pending_discovery_aria()}",
                            class: "rounded-[12px] bg-beet-surface-low border border-beet-accent/25 px-3.5 sm:px-4 py-2.5 flex items-center justify-between gap-3 min-w-0",
                            div { class: "flex items-center gap-2.5 min-w-0 flex-1",
                                span { class: "w-7 h-7 rounded-full bg-beet-accent-surface text-beet-accent-text flex items-center justify-center shrink-0",
                                    IconDiscover { size: 14 }
                                }
                                p { class: "text-[13px] font-medium text-beet-text-primary leading-snug",
                                    for seg in segments {
                                        match seg {
                                            RichSegment::Text(text) => rsx! { "{text}" },
                                            RichSegment::Strong(text) => rsx! {
                                                span { class: "tabular-nums-mono font-semibold text-beet-accent-text", "{text}" }
                                            },
                                            RichSegment::Code(text) | RichSegment::Link(text) => rsx! { "{text}" },
                                        }
                                    }
                                }
                            }
                            Link {
                                to: Route::DiscoverPage { panel: None },
                                class: "inline-flex items-center gap-1 min-h-[44px] sm:min-h-[36px] px-3 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-[12px] font-semibold text-beet-accent-text hover:brightness-110 transition-[filter] shrink-0",
                                span { "{t.home_review_btn()}" }
                                IconArrowRight { size: 13 }
                            }
                        }
                    }
                }
            }

            // 3. Compact Right Now (slim Seasonal Spotlight + max 3 active Moments)
            if !shelves_empty && (groups.seasonal.is_some() || !groups.primary_moments.is_empty()) {
                {
                    let moments_grid_desktop = match groups.primary_moments.len() {
                        1 => "md:grid-cols-1 md:max-w-[360px]",
                        2 => "md:grid-cols-2",
                        _ => "md:grid-cols-3",
                    };
                    let active_norm = active_mix_slug.as_deref().map(normalize_mix_slug);
                    let is_active_slug = |slug: &str| {
                        active_norm
                            .as_deref()
                            .is_some_and(|a| a == normalize_mix_slug(slug))
                    };
                    rsx! {
                        section { class: "space-y-3.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2",
                                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                    "{t.discover_section_right_now()}"
                                }
                                Link {
                                    to: Route::DiscoverPage { panel: None },
                                    class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary shrink-0",
                                    span { "{t.home_explore_discover()}" }
                                    IconArrowRight { size: 13 }
                                }
                            }

                            if let Some(ref pack) = groups.seasonal {
                                SeasonalSpotlightStrip {
                                    pack: pack.clone(),
                                    is_active: is_active_slug(&pack.slug),
                                    on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                                    on_open: move |slug| {
                                        nav.push(Route::MixDetailPage { slug });
                                    },
                                }
                            }

                            if !groups.primary_moments.is_empty() {
                                div { class: "flex md:grid {moments_grid_desktop} gap-3 overflow-x-auto md:overflow-visible snap-x snap-mandatory no-scrollbar -mx-1 px-1 pb-1 md:mx-0 md:px-0 md:pb-0",
                                    for (idx, mix) in groups.primary_moments.iter().enumerate() {
                                        MomentSleeveCard {
                                            key: "home-rn-{idx}-{mix.slug}",
                                            mix: mix.clone(),
                                            id_prefix: format!("home-rn-{idx}"),
                                            is_active: is_active_slug(&mix.slug),
                                            class: "shrink-0 w-[264px] sm:w-[280px] md:w-auto snap-start".to_string(),
                                            on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                                            on_open: move |slug| {
                                                nav.push(Route::MixDetailPage { slug });
                                            },
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. Compact Daily Mixes Preview Row (Core daily mixes only, silently omitted when empty)
            if !shelves_empty && !groups.core_daily_mixes.is_empty() {
                {
                    let daily_grid_desktop = match groups.core_daily_mixes.len() {
                        1 => "md:grid-cols-1 md:max-w-[340px]",
                        2 => "md:grid-cols-2",
                        _ => "md:grid-cols-3",
                    };
                    let active_norm = active_mix_slug.as_deref().map(normalize_mix_slug);
                    let is_active_slug = |slug: &str| {
                        active_norm
                            .as_deref()
                            .is_some_and(|a| a == normalize_mix_slug(slug))
                    };
                    rsx! {
                        section { class: "space-y-3.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2",
                                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                    "{t.discover_daily_mixes()}"
                                }
                                Link {
                                    to: Route::DiscoverPage { panel: None },
                                    class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary shrink-0",
                                    span { "{t.home_see_all()}" }
                                    IconArrowRight { size: 13 }
                                }
                            }
                            div { class: "flex md:grid {daily_grid_desktop} gap-3 overflow-x-auto md:overflow-visible snap-x snap-mandatory no-scrollbar -mx-1 px-1 pb-1 md:mx-0 md:px-0 md:pb-0",
                                for (idx, mix) in groups.core_daily_mixes.iter().enumerate() {
                                    DailyMixCard {
                                        key: "home-dm-{idx}-{mix.slug}",
                                        mix: mix.clone(),
                                        id_prefix: format!("home-dm-{idx}"),
                                        is_active: is_active_slug(&mix.slug),
                                        class: "shrink-0 w-[236px] md:w-auto snap-start".to_string(),
                                        on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                                        on_open: move |slug| {
                                            nav.push(Route::MixDetailPage { slug });
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 5. Starred Favorites / Library Tracks
            if !starred.is_empty() {
                section { class: "space-y-3",
                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "{t.home_starred_favorites()}"
                    }
                    div { class: "space-y-1", role: "list", aria_label: "{t.home_starred_tracks_aria()}",
                        for (idx, track) in starred.iter().take(10).enumerate() {
                            {
                                let all_tracks = starred.clone();
                                let is_playing = player.is_track_playing(&track.id);
                                let t_next = track.clone();
                                let t_queue = track.clone();
                                let t_pl = track.clone();
                                let t_star = track.clone();
                                let t_rate = track.clone();
                                let t_inspect = track.clone();
                                let row_state = if offline_only && !track.is_offline_cached {
                                    TrackRowState::OfflineUnavailable
                                } else {
                                    TrackRowState::Owned {
                                        is_offline_cached: track.is_offline_cached,
                                        starred: track.starred,
                                        rating: track.rating,
                                    }
                                };
                                rsx! {
                                    TrackRow {
                                        key: "home-star-{track.id}",
                                        title: track.title.clone(),
                                        artist: track.artist.clone(),
                                        album: track.album.clone(),
                                        cover_art_url: track.cover_art_url.clone(),
                                        duration_secs: track.duration_secs,
                                        codec_badge: track.codec_badge.clone(),
                                        is_playing,
                                        state: row_state,
                                        on_play: move |_| player.play_queue(all_tracks.clone(), idx),
                                        on_play_next: move |_| {
                                            player.enqueue_next(t_next.clone());
                                            studio.show_toast(
                                                peek_translator(locale)
                                                    .mix_detail_playing_next_toast(&t_next.title),
                                            );
                                        },
                                        on_add_to_queue: move |_| {
                                            player.enqueue_last(t_queue.clone());
                                            studio.show_toast(
                                                peek_translator(locale)
                                                    .mix_detail_added_queue_toast(&t_queue.title),
                                            );
                                        },
                                        on_add_to_playlist: move |_| {
                                            studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                        },
                                        on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                                        on_album_click: move |album| studio.navigate_to_album(nav, album),
                                        on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                        on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                        on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                    }
                                }
                            }
                        }
                    }
                }
            }

                if library == HomeLibrary::OfflineOnly {
                    p { class: "text-sm text-beet-text-secondary", "{t.library_empty_albums_offline()}" }
                } else if library == HomeLibrary::Unavailable {
                    div { class: "space-y-3 text-sm text-beet-text-secondary", role: "alert",
                        if has_session.is_none() {
                            p { "{t.library_err_server_config()}" }
                        } else if health_state.is_none() {
                            p { "{t.errors_server_unreachable()}" }
                        } else if check_albums {
                            p { "{t.errors_try_again()}" }
                        } else {
                            p { "{t.home_checklist_navidrome_unreachable()}" }
                        }
                        button {
                            r#type: "button",
                            class: "font-medium text-beet-accent-text",
                            onclick: move |_| {
                                #[cfg(feature = "web")]
                                if let Some(window) = web_sys::window() {
                                    let _ = window.location().reload();
                                }
                            },
                            "{t.library_banner_reload()}"
                        }
                    }
                }
            }

            if show_onboarding || editing_guide() {
                HomeOnboarding {
                    user_id,
                    navidrome_state,
                    has_music,
                    visible: show_guide,
                    editing: editing_guide,
                    playlist_started,
                    on_open_playlist_import: open_playlist_import,
                    on_open_disk_import: open_disk_import,
                }
            }

            LibraryImportModal {
                open: import_modal_open,
                initial_mode: import_modal_mode(),
                initial_source_path: import_modal_source(),
                on_started: move |_| {
                    nav.push(Route::ActivityPage {
                        tab: Some("imports".to_string()),
                    });
                },
            }

            if playlist_import_open() {
                PlaylistImportModal {
                    initial_url: playlist_import_initial_url(),
                    on_close: move |_| {
                        playlist_import_open.set(false);
                        playlist_import_initial_url.set(None);
                    },
                    on_imported: move |result: shared::playlist_import::CommitPlaylistImportResponse| {
                        playlist_started.set(result.batch_id);
                        editing_guide.set(false);
                        studio.refresh_playlists();
                    },
                    on_view_activity: Some(EventHandler::new(move |_| {
                        playlist_import_open.set(false);
                        playlist_import_initial_url.set(None);
                        nav.push(Route::ActivityPage {
                            tab: Some("imports".to_string()),
                        });
                    })),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::download::{DownloadState, IndexState};
    use shared::system::{DownloaderHealth, HealthIssue, ImporterHealth, StorageHealth};

    #[test]
    fn setup_checklist_hides_when_everything_is_ready() {
        let health = SystemHealth {
            downloader_online: true,
            downloaders: vec![DownloaderHealth {
                id: "slskd".into(),
                name: "Soulseek".into(),
                online: true,
                failure: None,
            }],
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: true,
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let checklist = compute_setup_checklist(NavidromeStatus::Connected, &health);
        assert_eq!(checklist.ready_count(), 4);
        assert!(!checklist.should_show());
    }

    #[test]
    fn setup_checklist_surfaces_degraded_beets_and_storage_warnings() {
        let health = SystemHealth {
            downloader_online: false,
            downloaders: vec![DownloaderHealth {
                id: "slskd".into(),
                name: "Soulseek".into(),
                online: false,
                failure: None,
            }],
            importer: ImporterHealth {
                level: HealthLevel::Degraded,
                issues: vec![HealthIssue {
                    severity: HealthLevel::Degraded,
                    title: "replaygain plugin could not load".into(),
                    detail: "Install ffmpeg or switch replaygain backend.".into(),
                }],
                facts: vec![],
            },
            navidrome_online: false,
            storage: StorageHealth {
                level: HealthLevel::Degraded,
                issues: vec![HealthIssue {
                    severity: HealthLevel::Degraded,
                    title: "Data directory is on NFS network storage".into(),
                    detail: "Move /data to a local disk to prevent SQLite locking errors.".into(),
                }],
                facts: vec![],
            },
            ..Default::default()
        };
        let checklist = compute_setup_checklist(NavidromeStatus::NotLinked, &health);
        assert_eq!(checklist.ready_count(), 0);
        assert!(checklist.should_show());
        assert_eq!(checklist.items[2].state, ChecklistState::Attention);
        assert_eq!(
            checklist.items[2].detail.as_deref(),
            Some("Install ffmpeg or switch replaygain backend.")
        );
        assert_eq!(checklist.items[3].state, ChecklistState::Attention);
        assert_eq!(
            checklist.items[3].detail.as_deref(),
            Some("Move /data to a local disk to prevent SQLite locking errors.")
        );
    }

    #[test]
    fn setup_checklist_marks_navidrome_ready_when_live_health_is_online() {
        let health = SystemHealth {
            downloader_online: true,
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: true,
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let checklist = compute_setup_checklist(NavidromeStatus::NotLinked, &health);
        assert_eq!(checklist.items[0].state, ChecklistState::Ready);
        assert_eq!(checklist.ready_count(), 4);
        assert!(!checklist.should_show());
    }

    #[test]
    fn setup_checklist_treats_unconfigured_navidrome_as_optional_not_attention() {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};

        let no_server_failure = Failure::new(
            FailureCode::NavidromeNotLinked,
            Stage::LibraryCheck,
            RetryAdvice::NeedsUser,
            "NAVIDROME_URL environment variable not set",
        )
        .with_user_action(UserAction::new(
            UserActionCode::ConfigureNavidrome,
            "Configure Navidrome",
            "Set NAVIDROME_URL",
        ));

        // Local-only install where downloader, beets, and storage are Ready:
        // Navidrome is Optional and the checklist stays hidden.
        let ready_local = SystemHealth {
            downloader_online: true,
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: false,
            navidrome_failure: Some(no_server_failure.clone()),
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let checklist = compute_setup_checklist(NavidromeStatus::Unknown, &ready_local);
        assert_eq!(checklist.items[0].state, ChecklistState::Optional);
        assert!(!checklist.should_show());

        // When another component still needs attention, the card shows, and Navidrome stays Optional.
        let degraded_local = SystemHealth {
            downloader_online: false,
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: false,
            navidrome_failure: Some(no_server_failure),
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let checklist = compute_setup_checklist(NavidromeStatus::Unknown, &degraded_local);
        assert!(checklist.should_show());
        assert_eq!(checklist.items[0].state, ChecklistState::Optional);
        assert_eq!(checklist.items[1].state, ChecklistState::Attention);
    }

    #[test]
    fn setup_checklist_never_shows_while_health_is_unloaded() {
        let default_health = SystemHealth::default();
        let initial_checklist = compute_setup_checklist(NavidromeStatus::Unknown, &default_health);
        assert_eq!(initial_checklist.ready_count(), 0);
        assert!(initial_checklist
            .items
            .iter()
            .all(|i| i.state == ChecklistState::Checking));
        assert!(!initial_checklist.should_show());
        assert!(!should_show_admin_checklist(
            true,
            false,
            false,
            &initial_checklist
        ));

        // Even if a degraded checklist is computed, unloaded health must still suppress the card.
        let degraded_health = SystemHealth {
            downloader_online: false,
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: false,
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let degraded_checklist =
            compute_setup_checklist(NavidromeStatus::NotLinked, &degraded_health);
        assert!(degraded_checklist.should_show());
        assert!(!should_show_admin_checklist(
            true,
            false,
            false,
            &degraded_checklist
        ));
        assert!(should_show_admin_checklist(
            true,
            true,
            false,
            &degraded_checklist
        ));
        assert!(!should_show_admin_checklist(
            true,
            true,
            true,
            &degraded_checklist
        ));
        assert!(!should_show_admin_checklist(
            false,
            true,
            false,
            &degraded_checklist
        ));
    }

    #[test]
    fn home_onboarding_requires_all_home_slices_loaded_and_empty() {
        let all_loaded = HomeReadiness {
            bootstrap_loaded: true,
            browse_loaded: true,
            triage_loaded: true,
            mixes_loaded: true,
        };
        assert!(!home_shelves_empty(
            HomeReadiness {
                bootstrap_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!home_shelves_empty(
            HomeReadiness {
                browse_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!home_shelves_empty(
            HomeReadiness {
                triage_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!home_shelves_empty(
            HomeReadiness {
                mixes_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!home_shelves_empty(all_loaded, false, true, true, true));
        assert!(!home_shelves_empty(all_loaded, true, false, true, true));
        assert!(!home_shelves_empty(all_loaded, true, true, false, true));
        assert!(!home_shelves_empty(all_loaded, true, true, true, false));
        assert!(home_shelves_empty(all_loaded, true, true, true, true));
    }

    #[test]
    fn empty_shelves_need_an_authoritative_library_read() {
        use NavidromeOnboardingState::*;

        let connected = Some(Connected);
        let session = Some(true);
        fn catalog(newest: Option<&Result<Vec<SubsonicAlbumSummary>, String>>) -> HomeLibrary {
            home_library(true, false, Some(true), Some(Connected), newest)
        }
        assert_eq!(catalog(None), HomeLibrary::Checking);
        assert_eq!(
            catalog(Some(&Err("timeout".into()))),
            HomeLibrary::Unavailable
        );
        assert_eq!(catalog(Some(&Ok(vec![]))), HomeLibrary::Onboarding);
        assert_eq!(
            catalog(Some(&Ok(vec![SubsonicAlbumSummary::default()]))),
            HomeLibrary::RecentlyAdded
        );
        assert_eq!(
            home_library(false, false, session, connected, None),
            HomeLibrary::Shelves
        );
        assert_eq!(
            home_library(true, true, session, connected, None),
            HomeLibrary::OfflineOnly
        );
        assert_eq!(
            home_library(true, false, session, None, None),
            HomeLibrary::Checking
        );
        assert_eq!(
            home_library(true, false, None, connected, None),
            HomeLibrary::Unavailable
        );
        assert_eq!(
            home_library(true, false, session, Some(Offline), Some(&Ok(vec![]))),
            HomeLibrary::Unavailable
        );
    }

    #[test]
    fn standalone_accounts_can_use_setup_without_a_navidrome_session() {
        use NavidromeOnboardingState::*;

        for state in [Unconfigured, NotLinked] {
            assert_eq!(
                home_library(true, false, Some(false), Some(state), None),
                HomeLibrary::Onboarding
            );
            assert_eq!(
                home_library(true, false, None, Some(state), None),
                HomeLibrary::Unavailable
            );
        }
        for state in [Connected, Offline] {
            assert_eq!(
                home_library(true, false, Some(false), Some(state), None),
                HomeLibrary::Unavailable
            );
        }
    }

    fn sample_download(id: &str, state: DownloadState) -> DownloadProgress {
        DownloadProgress {
            id: id.into(),
            source: "peer".into(),
            item: format!("{id}.flac"),
            size: 100,
            transferred: 50,
            state,
            percent: 50.0,
            speed: 0.0,
            error: None,
            backend: Some("slskd".into()),
            batch_id: None,
            batch_label: None,
            local_path: None,
            import_output: None,
            retryable: false,
            failure: None,
            skip: None,
            queued_at_source: false,
            attempts: 1,
            queue_position: None,
            pending_retry: None,
            job: None,
            job_id: None,
            request: None,
            index: None,
        }
    }

    #[test]
    fn onboarding_dismissed_storage_key_namespaces_and_rejects_empty() {
        assert_eq!(onboarding_dismissed_storage_key(""), None);
        assert_eq!(onboarding_dismissed_storage_key("   \t\n "), None);
        assert_eq!(
            onboarding_dismissed_storage_key("user-123"),
            Some("soulbeet_home_onboarding_dismissed:v1:user-123".to_string())
        );
        assert_eq!(
            onboarding_dismissed_storage_key("  user-123  "),
            Some("soulbeet_home_onboarding_dismissed:v1:user-123".to_string())
        );
        assert_ne!(
            onboarding_dismissed_storage_key("alice"),
            onboarding_dismissed_storage_key("bob")
        );
    }

    #[test]
    fn count_active_downloads_counts_in_flight_and_ignores_terminal() {
        assert_eq!(count_active_downloads(&HashMap::new(), &[]), 0);

        let downloads: HashMap<String, DownloadProgress> = [
            ("q", DownloadState::Queued),
            ("p", DownloadState::InProgress),
            ("c", DownloadState::Completed),
            ("iq", DownloadState::ImportQueued(2)),
            ("ing", DownloadState::Importing),
            ("done", DownloadState::Imported),
            ("skip", DownloadState::ImportSkipped),
            ("fail", DownloadState::Failed("network".into())),
            ("cancel", DownloadState::Cancelled),
        ]
        .into_iter()
        .map(|(id, state)| (id.to_string(), sample_download(id, state)))
        .collect();

        assert_eq!(count_active_downloads(&downloads, &[]), 5);
    }

    #[test]
    fn playlist_search_and_indexing_count_once_per_job() {
        let mut row = sample_download("track", DownloadState::Imported);
        row.job_id = Some("indexing".into());
        row.index = Some(IndexState::Waiting);
        let mut downloads = HashMap::from([
            ("track".into(), row.clone()),
            ("other_file".into(), row),
            (
                "untracked".into(),
                sample_download("untracked", DownloadState::Queued),
            ),
        ]);
        let jobs = ["searching".to_string(), "indexing".to_string()];
        assert_eq!(count_active_downloads(&downloads, &jobs), 3);
        assert_eq!(count_active_downloads(&downloads, &[]), 2);
        downloads.remove("untracked");
        for row in downloads.values_mut() {
            row.index = Some(IndexState::Listed);
        }
        assert_eq!(count_active_downloads(&downloads, &[]), 0);
        assert_eq!(count_active_downloads(&downloads, &jobs[..1]), 1);
    }

    #[test]
    fn compute_home_onboarding_display_covers_all_states_and_precedence() {
        assert_eq!(
            compute_home_onboarding_display(false, false, 0, false),
            HomeOnboardingDisplay::Hidden
        );
        assert_eq!(
            compute_home_onboarding_display(false, true, 3, true),
            HomeOnboardingDisplay::Hidden
        );

        assert_eq!(
            compute_home_onboarding_display(true, false, 0, false),
            HomeOnboardingDisplay::Full
        );

        assert_eq!(
            compute_home_onboarding_display(true, true, 0, false),
            HomeOnboardingDisplay::Dismissed
        );

        assert_eq!(
            compute_home_onboarding_display(true, false, 3, false),
            HomeOnboardingDisplay::Warming {
                active_downloads: 3,
                active_library_import: false,
            }
        );
        assert_eq!(
            compute_home_onboarding_display(true, false, 0, true),
            HomeOnboardingDisplay::Warming {
                active_downloads: 0,
                active_library_import: true,
            }
        );
        assert_eq!(
            compute_home_onboarding_display(true, false, 2, true),
            HomeOnboardingDisplay::Warming {
                active_downloads: 2,
                active_library_import: true,
            }
        );

        // Warming beats Dismissed whenever active downloads or library imports start.
        assert_eq!(
            compute_home_onboarding_display(true, true, 1, false),
            HomeOnboardingDisplay::Warming {
                active_downloads: 1,
                active_library_import: false,
            }
        );
        assert_eq!(
            compute_home_onboarding_display(true, true, 0, true),
            HomeOnboardingDisplay::Warming {
                active_downloads: 0,
                active_library_import: true,
            }
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn admin_setup_checklist_hides_import_footer_when_requested() {
        let degraded = SystemHealth {
            downloader_online: false,
            importer: ImporterHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            navidrome_online: false,
            storage: StorageHealth {
                level: HealthLevel::Ready,
                ..Default::default()
            },
            ..Default::default()
        };
        let checklist_shown = compute_setup_checklist(NavidromeStatus::NotLinked, &degraded);
        let checklist_hidden = checklist_shown.clone();

        let mut dom_shown = VirtualDom::new_with_props(
            |checklist: SetupChecklist| {
                rsx! {
                    AdminSetupChecklistCard {
                        checklist,
                        on_open_tab: |_| {},
                        on_import_library: |_| {},
                        on_dismiss: |_| {},
                        hide_import_footer: false,
                    }
                }
            },
            checklist_shown,
        );
        dom_shown.rebuild_in_place();
        let html_shown = dioxus::ssr::render(&dom_shown);
        assert!(html_shown.contains("Import Existing Library"), "{html_shown}");

        let mut dom_hidden = VirtualDom::new_with_props(
            |checklist: SetupChecklist| {
                rsx! {
                    AdminSetupChecklistCard {
                        checklist,
                        on_open_tab: |_| {},
                        on_import_library: |_| {},
                        on_dismiss: |_| {},
                        hide_import_footer: true,
                    }
                }
            },
            checklist_hidden,
        );
        dom_hidden.rebuild_in_place();
        let html_hidden = dioxus::ssr::render(&dom_hidden);
        assert!(
            !html_hidden.contains("Import Existing Library"),
            "{html_hidden}"
        );
    }

    #[test]
    fn has_playable_mixes_ignores_zero_track_moment_placeholders() {
        use shared::recommendation::{ContextualMixKind, ContextualMixSummary};

        let make_mix = |slug: &str, track_count: u32| ContextualMixSummary {
            slug: slug.to_string(),
            kind: ContextualMixKind::Moment,
            i18n_key: format!("mix.moment.{slug}"),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 100,
            offline_priority: false,
            exclude_from_core_taste: false,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count,
            target_tracks: 20,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: None,
        };

        assert!(!has_playable_mixes(&[]));
        assert!(!has_playable_mixes(&[
            make_mix("drive", 0),
            make_mix("evening_unwind", 0),
        ]));
        assert!(has_playable_mixes(&[
            make_mix("drive", 0),
            make_mix("evening_unwind", 6),
        ]));
    }

    #[test]
    fn has_playable_playlists_ignores_zero_song_playlists() {
        let make_pl = |id: &str, song_count: u32| SubsonicPlaylistSummary {
            id: id.to_string(),
            name: format!("Playlist {id}"),
            song_count,
            ..Default::default()
        };

        assert!(!has_playable_playlists(&[]));
        assert!(!has_playable_playlists(&[
            make_pl("p1", 0),
            make_pl("p2", 0),
        ]));
        assert!(has_playable_playlists(&[
            make_pl("p1", 0),
            make_pl("p2", 1),
        ]));
    }

    #[test]
    fn is_actively_importing_library_only_matches_queued_and_running() {
        assert!(is_actively_importing_library(
            LibraryImportBatchStatus::Queued
        ));
        assert!(is_actively_importing_library(
            LibraryImportBatchStatus::Running
        ));
        assert!(!is_actively_importing_library(
            LibraryImportBatchStatus::Paused
        ));
        assert!(!is_actively_importing_library(
            LibraryImportBatchStatus::Completed
        ));
        assert!(!is_actively_importing_library(
            LibraryImportBatchStatus::Failed
        ));
        assert!(!is_actively_importing_library(
            LibraryImportBatchStatus::Cancelled
        ));
    }

    #[test]
    fn compute_navidrome_onboarding_state_covers_all_variants() {
        use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};

        let unconfigured_health = SystemHealth {
            navidrome_online: false,
            navidrome_failure: Some(
                Failure::new(
                    FailureCode::NavidromeNotLinked,
                    Stage::LibraryCheck,
                    RetryAdvice::NeedsUser,
                    "NAVIDROME_URL environment variable not set",
                )
                .with_user_action(UserAction::new(
                    UserActionCode::ConfigureNavidrome,
                    "Configure Navidrome",
                    "Set NAVIDROME_URL",
                )),
            ),
            ..Default::default()
        };
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Unknown, &unconfigured_health),
            NavidromeOnboardingState::Unconfigured
        );

        let failed_health = SystemHealth {
            navidrome_failure: Some(Failure::new(
                FailureCode::NavidromeUnreachable,
                Stage::LibraryCheck,
                RetryAdvice::SameSourceLater,
                "Connection failed",
            )),
            ..Default::default()
        };
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Unknown, &failed_health),
            NavidromeOnboardingState::Offline
        );

        let online_health = SystemHealth {
            navidrome_online: true,
            ..Default::default()
        };
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Connected, &online_health),
            NavidromeOnboardingState::Connected
        );
        // Live-health override matches `compute_setup_checklist`.
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::NotLinked, &online_health),
            NavidromeOnboardingState::Connected
        );

        let offline_health = SystemHealth {
            navidrome_online: false,
            ..Default::default()
        };
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Connected, &offline_health),
            NavidromeOnboardingState::Offline
        );
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Offline, &offline_health),
            NavidromeOnboardingState::Offline
        );
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::NotLinked, &offline_health),
            NavidromeOnboardingState::NotLinked
        );
        assert_eq!(
            compute_navidrome_onboarding_state(NavidromeStatus::Unknown, &offline_health),
            NavidromeOnboardingState::NotLinked
        );
        assert_eq!(
            compute_navidrome_onboarding_state(
                NavidromeStatus::InvalidCredentials,
                &offline_health
            ),
            NavidromeOnboardingState::NotLinked
        );
    }
}
