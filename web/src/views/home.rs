//! Studio Home view: Quick-Resume grid, active Seasonal Hero with live steering,
//! inline Discovery Triage strip, Contextual & Rolling Mixes shelf, and Jump Back In.

use dioxus::prelude::*;
use shared::recommendation::{ContextualMixKind, CultureSteering};
use shared::system::{HealthLevel, NavidromeStatus, SystemHealth};
use ui::{
    format_mix_subtitle, format_mix_title, format_mix_window_badge, normalize_mix_slug,
    resolve_playlist_mix_sleeve_slug, use_player, use_system_health, ArtFallbackKind, CoverImage,
    IconArrowRight, IconCheck, IconCompass, IconLibrary, IconPlay, IconShieldAlert, IconSparkles,
    IconX, LibraryImportModal, MixSleeveShelves, PlaylistArtwork, PlaylistCategory,
    SeasonalHeroCard, TrackRow, TrackRowState,
};

use crate::auth::use_auth;
use crate::navidrome_web::{fetch_album_tracks, fetch_playlist_tracks};
use crate::views::{SettingsTab, SettingsTabRequest};
use crate::web_player::use_studio;
use crate::Route;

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

pub(crate) fn should_show_home_onboarding(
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

pub(crate) fn compute_setup_checklist(
    navidrome_status: NavidromeStatus,
    health: &SystemHealth,
) -> SetupChecklist {
    let navidrome_item = if health.navidrome_online {
        SetupChecklistItem {
            id: "navidrome",
            label: "Navidrome linked",
            state: ChecklistState::Ready,
            summary: "Connected for library streaming, ratings, and scans.".to_string(),
            detail: None,
            cta_label: "Account & Apps",
            target_tab: SettingsTab::Account,
        }
    } else if is_navidrome_unconfigured(health) {
        SetupChecklistItem {
            id: "navidrome",
            label: "Navidrome linked",
            state: ChecklistState::Optional,
            summary: "Optional on local-only installs. Set NAVIDROME_URL to enable library streaming, ratings, and scans.".to_string(),
            detail: None,
            cta_label: "Open Connections",
            target_tab: SettingsTab::Connections,
        }
    } else if health.navidrome_failure.is_none()
        && health.importer.level == HealthLevel::Checking
        && health.storage.level == HealthLevel::Checking
    {
        SetupChecklistItem {
            id: "navidrome",
            label: "Navidrome linked",
            state: ChecklistState::Checking,
            summary: "Checking Navidrome connection...".to_string(),
            detail: None,
            cta_label: "Open Account",
            target_tab: SettingsTab::Account,
        }
    } else {
        let summary = match navidrome_status {
            NavidromeStatus::NotLinked => {
                "Link your Navidrome account in Settings > Account & Apps.".to_string()
            }
            NavidromeStatus::InvalidCredentials => {
                "Create a matching user in Navidrome or re-link your password.".to_string()
            }
            NavidromeStatus::Offline => health
                .navidrome_failure
                .as_ref()
                .map(|f| f.message.clone())
                .unwrap_or_else(|| "Navidrome server is unreachable.".to_string()),
            NavidromeStatus::Unknown => {
                "Connect Navidrome so Soulbeet can stream and index your library.".to_string()
            }
            NavidromeStatus::Connected => health
                .navidrome_failure
                .as_ref()
                .map(|f| f.message.clone())
                .unwrap_or_else(|| "Navidrome did not answer health check.".to_string()),
        };
        SetupChecklistItem {
            id: "navidrome",
            label: "Navidrome linked",
            state: ChecklistState::Attention,
            summary,
            detail: None,
            cta_label: "Open Account",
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
            label: "Download backend online",
            state: ChecklistState::Ready,
            summary: format!("Online: {names}"),
            detail: None,
            cta_label: "Open Connections",
            target_tab: SettingsTab::Connections,
        }
    } else if health.downloaders.is_empty()
        && health.downloader_failure.is_none()
        && health.importer.level == HealthLevel::Checking
    {
        SetupChecklistItem {
            id: "downloader",
            label: "Download backend online",
            state: ChecklistState::Checking,
            summary: "Checking configured download sources...".to_string(),
            detail: None,
            cta_label: "Open Connections",
            target_tab: SettingsTab::Connections,
        }
    } else {
        let reason = health
            .downloaders
            .iter()
            .find_map(|d| d.failure.as_ref().map(|f| f.message.clone()))
            .or_else(|| health.downloader_failure.as_ref().map(|f| f.message.clone()))
            .unwrap_or_else(|| {
                "Add your slskd URL and API key, or turn on Internet Archive / Direct Connect."
                    .to_string()
            });
        SetupChecklistItem {
            id: "downloader",
            label: "Download backend online",
            state: ChecklistState::Attention,
            summary: reason,
            detail: None,
            cta_label: "Configure Backends",
            target_tab: SettingsTab::Connections,
        }
    };

    let beets_item = match health.importer.level {
        HealthLevel::Ready => SetupChecklistItem {
            id: "beets",
            label: "Beets importer ready",
            state: ChecklistState::Ready,
            summary: "Ready to tag and organize imported music.".to_string(),
            detail: None,
            cta_label: "Inspect Beets",
            target_tab: SettingsTab::System,
        },
        HealthLevel::Checking => SetupChecklistItem {
            id: "beets",
            label: "Beets importer ready",
            state: ChecklistState::Checking,
            summary: "Checking beets configuration...".to_string(),
            detail: None,
            cta_label: "Inspect Beets",
            target_tab: SettingsTab::System,
        },
        HealthLevel::Degraded => {
            let first = health.importer.issues.first();
            SetupChecklistItem {
                id: "beets",
                label: "Beets importer ready",
                state: ChecklistState::Attention,
                summary: first
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| "Beets reported configuration warnings.".to_string()),
                detail: first
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: "Inspect Beets",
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
                label: "Beets importer ready",
                state: ChecklistState::Broken,
                summary: blocking
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| "Beets importer is broken.".to_string()),
                detail: blocking
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: "Fix Beets",
                target_tab: SettingsTab::System,
            }
        }
    };

    let storage_item = match health.storage.level {
        HealthLevel::Ready => SetupChecklistItem {
            id: "storage",
            label: "Storage paths healthy",
            state: ChecklistState::Ready,
            summary: "Data directory and DOWNLOAD_PATH verified.".to_string(),
            detail: None,
            cta_label: "Inspect Storage",
            target_tab: SettingsTab::System,
        },
        HealthLevel::Checking => SetupChecklistItem {
            id: "storage",
            label: "Storage paths healthy",
            state: ChecklistState::Checking,
            summary: "Checking /data filesystem and DOWNLOAD_PATH...".to_string(),
            detail: None,
            cta_label: "Inspect Storage",
            target_tab: SettingsTab::System,
        },
        HealthLevel::Degraded => {
            let first = health.storage.issues.first();
            SetupChecklistItem {
                id: "storage",
                label: "Storage paths healthy",
                state: ChecklistState::Attention,
                summary: first
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| "Storage mount warning detected.".to_string()),
                detail: first
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: "Inspect Storage",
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
                label: "Storage paths healthy",
                state: ChecklistState::Broken,
                summary: blocking
                    .map(|i| i.title.clone())
                    .unwrap_or_else(|| "DOWNLOAD_PATH is unreachable or unwritable.".to_string()),
                detail: blocking
                    .map(|i| i.detail.clone())
                    .filter(|d| !d.is_empty()),
                cta_label: "Fix Storage",
                target_tab: SettingsTab::System,
            }
        }
    };

    SetupChecklist {
        items: vec![navidrome_item, downloader_item, beets_item, storage_item],
    }
}

#[component]
pub(crate) fn AdminSetupChecklistCard(
    checklist: SetupChecklist,
    on_open_tab: EventHandler<SettingsTab>,
    on_import_library: EventHandler<()>,
    on_dismiss: EventHandler<()>,
) -> Element {
    let ready = checklist.ready_count();
    let total = checklist.items.len();

    rsx! {
        section {
            aria_label: "Admin Setup Checklist",
            class: "rounded-[12px] bg-beet-surface-low border border-beet-border-default p-4 sm:p-5 space-y-4",
            div { class: "flex flex-wrap items-start justify-between gap-3",
                div { class: "space-y-1 min-w-0",
                    div { class: "flex flex-wrap items-center gap-2",
                        IconShieldAlert { size: 17, class: "text-beet-gold".to_string() }
                        h2 { class: "text-[16px] font-semibold tracking-tight text-beet-text-primary",
                            "Admin Setup Checklist"
                        }
                        span { class: "px-2 py-0.5 rounded-full bg-beet-gold-surface border border-beet-border-default text-beet-gold tabular-nums-mono text-[11px] font-semibold",
                            "{ready} OF {total} READY"
                        }
                    }
                    p { class: "text-[12px] text-beet-text-secondary",
                        "Finish wiring your stack so downloads, tagging, and library streaming work smoothly."
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "Dismiss setup checklist",
                    class: "inline-flex items-center gap-1 px-2.5 h-9 rounded-[8px] text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface transition-colors cursor-pointer shrink-0",
                    onclick: move |_| on_dismiss.call(()),
                    IconX { size: 14 }
                    span { "Dismiss" }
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
                            ChecklistState::Ready => "READY",
                            ChecklistState::Optional => "OPTIONAL",
                            ChecklistState::Checking => "CHECKING",
                            ChecklistState::Attention => "ACTION NEEDED",
                            ChecklistState::Broken => "BLOCKED",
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

            div { class: "flex flex-wrap items-center justify-between gap-2 pt-1 border-t border-beet-border-subtle",
                p { class: "text-[12px] text-beet-text-tertiary",
                    "Already have MP3 or FLAC files under /music? Import them into your beets database anytime."
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1.5 px-3 h-9 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                    onclick: move |_| on_import_library.call(()),
                    IconLibrary { size: 14 }
                    span { "Import Existing Library" }
                }
            }
        }
    }
}

#[component]
fn HomeLoadingSkeleton() -> Element {
    rsx! {
        div {
            aria_busy: "true",
            aria_label: "Loading Studio Home",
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
pub fn HomePage() -> Element {
    let auth = use_auth();
    let health = use_system_health();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let SettingsTabRequest(mut requested_tab) = use_context();
    let mut import_modal_open = use_signal(|| false);
    let mut checklist_dismissed = use_signal(load_checklist_dismissed);

    let setup_checklist = compute_setup_checklist(auth.navidrome_status(), &health.get());
    let show_admin_checklist = should_show_admin_checklist(
        auth.is_admin(),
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
    let seasonal = mixes
        .iter()
        .find(|m| m.kind == ContextualMixKind::Seasonal && (m.track_count > 0 || m.is_preparing()))
        .cloned();
    let hero_slug = seasonal.as_ref().map(|h| h.slug.as_str());
    let moment_and_rolling: Vec<_> = mixes
        .iter()
        .filter(|m| {
            Some(m.slug.as_str()) != hero_slug && m.kind != ContextualMixKind::Seasonal
        })
        .cloned()
        .collect();

    let culture = studio.culture_profile.read().clone();
    let local_code = culture
        .effective_country()
        .unwrap_or("LOCAL")
        .to_ascii_uppercase();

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
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: album streaming is unavailable.");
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
                    studio.show_toast(format!("No playable tracks found in {album_name}"));
                }
            }
        });
    });

    let play_playlist = use_callback(move |(playlist_id, name): (String, String)| {
        if player.offline_only() {
            studio.show_toast("Offline Only mode is active: playlist streaming is unavailable.");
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
                        studio.show_toast(format!("Playlist \"{name}\" has no playable tracks yet"));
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
                    studio.show_toast(format!("Playlist \"{name}\" has no playable tracks yet"));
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
        .filter(|pl| !pl.category.is_soulbeet_mix())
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
                        && !(pl.category == PlaylistCategory::Seasonal && pl.song_count == 0)
                        && !shown_mix_playlist_ids.contains(&pl.id.as_str())
                })
                .take(needed)
                .cloned(),
        );
    }

    let show_onboarding = should_show_home_onboarding(
        readiness,
        recent_albums.is_empty(),
        playlists.is_empty(),
        visible_triage.is_empty(),
        mixes.is_empty(),
    );
    let active_mix_slug = player.active_mix_slug();
    let active_playlist_id = player.active_playlist_id();

    rsx! {
        div { class: "space-y-8",
            if show_admin_checklist {
                AdminSetupChecklistCard {
                    checklist: setup_checklist,
                    on_open_tab: move |tab| {
                        requested_tab.set(Some(tab));
                        nav.push(Route::SettingsPage {});
                    },
                    on_import_library: move |_| {
                        import_modal_open.set(true);
                    },
                    on_dismiss: move |_| {
                        checklist_dismissed.set(true);
                        save_checklist_dismissed(true);
                    },
                }
            }

            if !home_ready {
                HomeLoadingSkeleton {}
            } else {
                // 1. Quick-Resume Bento Grid (Recent Albums + Playlists)
                if !recent_albums.is_empty() || !jump_playlists.is_empty() {
                section { class: "space-y-3",
                    div { class: "flex items-center justify-between",
                        h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                            "Jump Back In"
                        }
                        Link {
                            to: Route::LibraryPage {},
                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary",
                            span { "Open Library" }
                            IconArrowRight { size: 13 }
                        }
                    }

                    div { class: "grid grid-cols-1 sm:grid-cols-2 xl:grid-cols-3 gap-3",
                        for alb in recent_albums.iter().take(4) {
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
                                            aria_label: format!("Play {}", alb.name),
                                            title: format!("Play {}", alb.name),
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
                                let track_word = if pl.song_count == 1 { "TRACK" } else { "TRACKS" };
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
                                                    "{pl.song_count} {track_word}"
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
                                            aria_label: format!("Play {}", pl.name),
                                            title: format!("Play {}", pl.name),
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

            // 2. Active Seasonal Hero Card (with live Culture Ratio Steering)
            if let Some(pack) = seasonal {
                {
                    let slug_play = pack.slug.clone();
                    let slug_open = pack.slug.clone();
                    let slug_steer = pack.slug.clone();
                    let local_ratio = pack
                        .local_pct
                        .map(|p| f32::from(p) / 100.0)
                        .unwrap_or(culture.local_culture_ratio);
                    let pack_country = pack
                        .country_code
                        .clone()
                        .unwrap_or_else(|| local_code.clone());
                    let hero_is_active = active_mix_slug
                        .as_deref()
                        .is_some_and(|a| normalize_mix_slug(a) == normalize_mix_slug(&pack.slug));
                    rsx! {
                        SeasonalHeroCard {
                            title: format_mix_title(&pack),
                            subtitle: format_mix_subtitle(&pack),
                            window_badge: format_mix_window_badge(&pack),
                            mix_slug: Some(pack.slug.clone()),
                            track_count: pack.track_count,
                            local_ratio,
                            local_label: pack_country,
                            steering: pack.steering.unwrap_or(CultureSteering::Balanced),
                            exclude_from_core_taste: pack.exclude_from_core_taste,
                            is_active: hero_is_active,
                            preparing_label: pack.preparation_status_label(),
                            preparing_active: pack.is_actively_preparing(),
                            preparing_queued: pack.is_queued(),
                            on_play: move |_| studio.play_contextual_mix(auth, player, slug_play.clone()),
                            on_open: move |_| {
                                nav.push(Route::MixDetailPage { slug: slug_open.clone() });
                            },
                            on_steer: move |next| studio.steer_seasonal_mix(auth, slug_steer.clone(), next),
                        }
                    }
                }
            }

            // 3. Inline Pending Discovery Triage Callout & Strip
            if !visible_triage.is_empty() {
                section { class: "rounded-[12px] bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 space-y-3",
                    div { class: "flex flex-wrap items-center justify-between gap-2",
                        div { class: "flex items-center gap-2",
                            IconSparkles { size: 16, class: "text-beet-accent-text".to_string() }
                            h2 { class: "text-[17px] font-semibold text-beet-text-primary",
                                "Discovery Triage"
                            }
                            span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold",
                                "{visible_triage.len()} PENDING"
                            }
                        }
                        Link {
                            to: Route::DiscoverPage {},
                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-accent-text hover:underline",
                            span { "Open Triage Deck" }
                            IconArrowRight { size: 13 }
                        }
                    }

                    div { class: "space-y-1", role: "list", aria_label: "Pending discovery tracks",
                        for dt in visible_triage.iter().take(4) {
                            {
                                let track = studio.track_from_discovery(dt);
                                let is_playing = !track.id.is_empty() && player.is_track_playing(&track.id);
                                let triage_for_row = visible_triage.clone();
                                let t_play = track.clone();
                                let t_next = track.clone();
                                let t_queue = track.clone();
                                let t_pl = track.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_rate = track.clone();
                                let t_inspect = track.clone();
                                rsx! {
                                    TrackRow {
                                        key: "home-triage-{dt.id}",
                                        title: track.title.clone(),
                                        artist: track.artist.clone(),
                                        album: track.album.clone(),
                                        cover_art_url: track.cover_art_url.clone(),
                                        is_playing,
                                        state: TrackRowState::PendingDiscovery {
                                            days_remaining: track.days_remaining,
                                            reason_label: track.reason_label.clone(),
                                            rating: track.rating,
                                        },
                                        on_play: move |_| {
                                            studio.play_or_toggle_triage(
                                                player,
                                                &triage_for_row,
                                                &t_play,
                                                false,
                                            )
                                        },
                                        on_play_next: move |_| {
                                            player.enqueue_next(t_next.clone());
                                            studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                        },
                                        on_add_to_queue: move |_| {
                                            player.enqueue_last(t_queue.clone());
                                            studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
                                        },
                                        on_add_to_playlist: move |_| {
                                            studio.open_add_to_playlist(t_pl.title.clone(), vec![t_pl.id.clone()]);
                                        },
                                        on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                                        on_album_click: move |album| studio.navigate_to_album(nav, album),
                                        on_keep: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                        on_drop: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                        on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                        on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. Contextual & Rolling Mixes Split-Shelf (Right Now wide + From Your Collection square)
            if !moment_and_rolling.is_empty() {
                MixSleeveShelves {
                    mixes: moment_and_rolling,
                    id_prefix: "home".to_string(),
                    show_owned_pct: true,
                    active_mix_slug: active_mix_slug.clone(),
                    header_action: Some(rsx! {
                        Link {
                            to: Route::DiscoverPage {},
                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary",
                            span { "Explore Discover" }
                            IconArrowRight { size: 13 }
                        }
                    }),
                    on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                    on_open: move |slug| {
                        nav.push(Route::MixDetailPage { slug });
                    },
                }
            }

            // 5. Starred Favorites / Library Tracks
            if !starred.is_empty() {
                section { class: "space-y-3",
                    h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                        "Starred Favorites"
                    }
                    div { class: "space-y-1", role: "list", aria_label: "Starred tracks",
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
                                            studio.show_toast(format!("Playing \"{}\" next", t_next.title));
                                        },
                                        on_add_to_queue: move |_| {
                                            player.enqueue_last(t_queue.clone());
                                            studio.show_toast(format!("Added \"{}\" to queue", t_queue.title));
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

                // Clean Empty / First-Run Onboarding Card when all slices finished loading and Home is empty
                if show_onboarding {
                    section { class: "rounded-[16px] bg-beet-surface border border-beet-border-default p-6 sm:p-8 text-center space-y-4",
                        div { class: "w-12 h-12 rounded-full bg-beet-accent-surface text-beet-accent-text mx-auto flex items-center justify-center",
                            IconCompass { size: 24 }
                        }
                        div { class: "space-y-1.5 max-w-md mx-auto",
                            h2 { class: "text-[20px] font-bold text-beet-text-primary",
                                "Welcome to Soulbeet Studio"
                            }
                            p { class: "text-[14px] text-beet-text-secondary",
                                "Connect Navidrome in Settings to stream your library, or jump straight into Search to Acquire & Play any track from the catalog."
                            }
                        }
                        div { class: "flex flex-wrap items-center justify-center gap-3 pt-1",
                            Link {
                                to: Route::SearchPage {},
                                class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105",
                                "Search & Acquire"
                            }
                            if !show_admin_checklist {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-2 h-10 px-5 rounded-full bg-beet-accent-surface border border-beet-accent-solid/45 text-beet-accent-text hover:bg-beet-accent-solid hover:text-beet-text-primary text-[14px] font-semibold transition-colors cursor-pointer",
                                    onclick: move |_| import_modal_open.set(true),
                                    IconLibrary { size: 16 }
                                    span { "Import Existing Library" }
                                }
                            }
                            Link {
                                to: Route::DiscoverPage {},
                                class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[14px] font-medium",
                                "Configure Taste DNA"
                            }
                        }
                    }
                }
            }

            LibraryImportModal {
                open: import_modal_open,
                on_started: move |_| {
                    nav.push(Route::ActivityPage {});
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(!should_show_home_onboarding(
            HomeReadiness {
                bootstrap_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!should_show_home_onboarding(
            HomeReadiness {
                browse_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!should_show_home_onboarding(
            HomeReadiness {
                triage_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!should_show_home_onboarding(
            HomeReadiness {
                mixes_loaded: false,
                ..all_loaded
            },
            true,
            true,
            true,
            true
        ));
        assert!(!should_show_home_onboarding(
            all_loaded, false, true, true, true
        ));
        assert!(!should_show_home_onboarding(
            all_loaded, true, false, true, true
        ));
        assert!(!should_show_home_onboarding(
            all_loaded, true, true, false, true
        ));
        assert!(!should_show_home_onboarding(
            all_loaded, true, true, true, false
        ));
        assert!(should_show_home_onboarding(
            all_loaded, true, true, true, true
        ));
    }
}
