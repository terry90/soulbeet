//! Studio Home view: Quick-Resume grid, compact Right Now (max 3 active moments),
//! 1-line Discovery Triage banner, Core Daily Mixes preview row, and Starred Favorites.

use dioxus::prelude::*;
use shared::system::{HealthLevel, NavidromeStatus, SystemHealth};
use ui::soulbeet_i18n::{use_locale_signal, RichSegment};
use ui::{
    normalize_mix_slug, partition_discover_mixes, resolve_playlist_mix_sleeve_slug, use_i18n,
    use_player, use_system_health, ArtFallbackKind, CoverImage, IconArrowRight, IconCheck,
    IconCompass, IconLibrary, IconPlay, IconShieldAlert, IconSparkles, IconX, LibraryImportModal,
    Locale, PlaylistArtwork, PlaylistCategory, TrackRow, TrackRowState, Translator,
};

use super::discover_cards::{DailyMixCard, MomentSleeveCard, SeasonalSpotlightStrip};
use crate::auth::use_auth;
use crate::navidrome_web::{fetch_album_tracks, fetch_playlist_tracks};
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
pub fn HomePage() -> Element {
    let t = use_i18n();
    let locale = use_locale_signal();
    let auth = use_auth();
    let health = use_system_health();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();
    let mut import_modal_open = use_signal(|| false);
    let mut checklist_dismissed = use_signal(load_checklist_dismissed);

    let setup_checklist =
        compute_setup_checklist_localized(auth.navidrome_status(), &health.get(), t);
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
                    on_open_tab: move |tab: SettingsTab| {
                        nav.push(Route::SettingsPage {
                            tab: Some(tab.id().to_string()),
                        });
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
                            "{t.home_jump_back_in()}"
                        }
                        Link {
                            to: Route::LibraryPage { tab: None },
                            class: "inline-flex items-center gap-1 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-primary",
                            span { "{t.home_open_library()}" }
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
                                    IconSparkles { size: 14 }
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
            if groups.seasonal.is_some() || !groups.primary_moments.is_empty() {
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
            if !groups.core_daily_mixes.is_empty() {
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

                // Clean Empty / First-Run Onboarding Card when all slices finished loading and Home is empty
                if show_onboarding {
                    section { class: "rounded-[16px] bg-beet-surface border border-beet-border-default p-6 sm:p-8 text-center space-y-4",
                        div { class: "w-12 h-12 rounded-full bg-beet-accent-surface text-beet-accent-text mx-auto flex items-center justify-center",
                            IconCompass { size: 24 }
                        }
                        div { class: "space-y-1.5 max-w-md mx-auto",
                            h2 { class: "text-[20px] font-bold text-beet-text-primary",
                                "{t.home_onboarding_title()}"
                            }
                            p { class: "text-[14px] text-beet-text-secondary",
                                "{t.home_onboarding_body()}"
                            }
                        }
                        div { class: "flex flex-wrap items-center justify-center gap-3 pt-1",
                            Link {
                                to: Route::SearchPage {
                                    query: crate::views::SearchRouteQuery::default(),
                                },
                                class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105",
                                "{t.home_search_and_acquire()}"
                            }
                            if !show_admin_checklist {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-2 h-10 px-5 rounded-full bg-beet-accent-surface border border-beet-accent-solid/45 text-beet-accent-text hover:bg-beet-accent-solid hover:text-beet-text-primary text-[14px] font-semibold transition-colors cursor-pointer",
                                    onclick: move |_| import_modal_open.set(true),
                                    IconLibrary { size: 16 }
                                    span { "{t.home_import_existing_library()}" }
                                }
                            }
                            Link {
                                to: Route::DiscoverPage {
                                    panel: Some("taste".to_string()),
                                },
                                class: "inline-flex items-center justify-center h-10 px-5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[14px] font-medium",
                                "{t.home_configure_taste_weather()}"
                            }
                        }
                    }
                }
            }

            LibraryImportModal {
                open: import_modal_open,
                on_started: move |_| {
                    nav.push(Route::ActivityPage {
                        tab: Some("imports".to_string()),
                    });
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
