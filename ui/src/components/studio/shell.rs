//! Adaptive 3-pane Studio Shell chrome: Left Sidebar Rail (240px on `lg+`),
//! Responsive Mobile Bottom Navigation (`< lg`), and Sticky Top Bar (`Ctrl+K`, Offline only).

use dioxus::prelude::*;
use shared::playlist_mix::playlist_mix;
use shared::recommendation::{ContextualMixKind, ContextualMixSummary};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    IconActivity, IconBell, IconDiscover, IconHome, IconLibrary, IconListMusic,
    IconLogOut, IconPlus, IconRadio, IconSearch, IconSettings, IconSparkles, Logo,
    OfflineShown, SearchMore,
};

use crate::components::offline_pair::{OfflineBox, OfflineSlot, SECTION_TITLE};

use super::format_mix_title;
use super::palette_key::{use_palette_key, PaletteKey, PaletteKeys};

/// Primary navigation sections of the Refined Midnight Studio shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StudioNavSection {
    Home,
    Discover,
    Search,
    Library,
    Activity,
    Settings,
}

impl StudioNavSection {
    pub fn label(self, t: Translator) -> &'static str {
        match self {
            Self::Home => t.nav_home(),
            Self::Discover => t.nav_discover(),
            Self::Search => t.nav_search(),
            Self::Library => t.nav_library(),
            Self::Activity => t.nav_activity(),
            Self::Settings => t.nav_settings(),
        }
    }

    fn icon(self, active: bool, size: u32, class: String) -> Element {
        match self {
            Self::Home => rsx! { IconHome { size, class, active } },
            Self::Discover => rsx! { IconDiscover { size, class, active } },
            Self::Search => rsx! { IconSearch { size, class, active } },
            Self::Library => rsx! { IconLibrary { size, class, active } },
            Self::Activity => rsx! { IconActivity { size, class } },
            Self::Settings => rsx! { IconSettings { size, class } },
        }
    }

    pub const fn href(self) -> &'static str {
        match self {
            Self::Home => "/",
            Self::Discover => "/discover",
            Self::Search => "/search",
            Self::Library => "/library",
            Self::Activity => "/activity",
            Self::Settings => "/settings",
        }
    }
}

/// Visual classification for playlists across Sidebar, Library, and Home.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaylistCategory {
    Seasonal,
    Discovery,
    MomentMix,
    Smart,
    #[default]
    User,
}

impl PlaylistCategory {
    /// Returns true for Soulbeet-managed mixes (Seasonal, Rolling Discovery, Moment Mixes).
    pub const fn is_soulbeet_mix(self) -> bool {
        matches!(self, Self::Seasonal | Self::Discovery | Self::MomentMix)
    }

    /// Compact `Commit Mono` category badge label (`None` for plain user playlists).
    pub const fn badge_label(self) -> Option<&'static str> {
        match self {
            Self::Seasonal => Some("SEASONAL"),
            Self::Discovery => Some("ROLLING"),
            Self::MomentMix => Some("MOMENT"),
            Self::Smart => Some("SMART"),
            Self::User => None,
        }
    }

    /// Localized compact `Commit Mono` category badge label (`None` for plain user playlists).
    pub fn badge_label_localized(self, t: Translator) -> Option<&'static str> {
        match self {
            Self::Seasonal => Some(t.nav_badge_seasonal()),
            Self::Discovery => Some(t.nav_badge_rolling()),
            Self::MomentMix => Some(t.nav_badge_moment()),
            Self::Smart => Some(t.nav_badge_smart()),
            Self::User => None,
        }
    }

    /// Deterministic ordering inside grouped mix lists.
    pub const fn sort_rank(self) -> u8 {
        match self {
            Self::Seasonal => 0,
            Self::Discovery => 1,
            Self::MomentMix => 2,
            Self::Smart => 3,
            Self::User => 4,
        }
    }
}

/// Classifies a Navidrome playlist with the shared rule in `shared::playlist_mix`.
pub fn classify_playlist_category(
    playlist_id: &str,
    comment: Option<&str>,
    of_another: bool,
    is_smart: bool,
    contextual_mixes: &[ContextualMixSummary],
) -> PlaylistCategory {
    if let Some(mix) = playlist_mix(playlist_id, comment, of_another, contextual_mixes) {
        return match mix.kind {
            ContextualMixKind::Seasonal => PlaylistCategory::Seasonal,
            ContextualMixKind::Rolling => PlaylistCategory::Discovery,
            ContextualMixKind::Moment => PlaylistCategory::MomentMix,
        };
    }
    if is_smart {
        PlaylistCategory::Smart
    } else {
        PlaylistCategory::User
    }
}

/// Classifies a mirrored Desktop `LocalPlaylist`: client-core stored it by the same rule.
pub fn classify_local_playlist_category(kind: &str, is_smart: bool) -> PlaylistCategory {
    match kind.trim().to_ascii_lowercase().as_str() {
        "seasonal" => PlaylistCategory::Seasonal,
        "discovery" | "rolling" => PlaylistCategory::Discovery,
        "moment" => PlaylistCategory::MomentMix,
        _ if is_smart => PlaylistCategory::Smart,
        _ => PlaylistCategory::User,
    }
}

/// Lightweight playlist entry displayed in the Left Rail's scrollable Playlists list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarPlaylistItem {
    pub id: String,
    pub name: String,
    pub song_count: u32,
    pub is_smart: bool,
    pub is_offline_pinned: bool,
    pub category: PlaylistCategory,
    pub is_preparing: bool,
    pub is_actively_preparing: bool,
    pub is_queued: bool,
    pub preparing_label: Option<String>,
}

fn localize_prep_phase(phase: shared::navidrome::ProfilePhase, t: Translator) -> &'static str {
    use shared::navidrome::ProfilePhase;
    match phase {
        ProfilePhase::Waiting => t.nav_prep_queued(),
        ProfilePhase::PullingCandidates => t.nav_prep_scanning(),
        ProfilePhase::GeneratingRecommendations => t.nav_prep_curating(),
        ProfilePhase::SearchingSoulseek => t.nav_prep_searching(),
        ProfilePhase::Downloading => t.nav_prep_downloading(),
        ProfilePhase::Importing => t.nav_prep_importing(),
        ProfilePhase::Done | ProfilePhase::Skipped => t.nav_prep_ready(),
    }
}

fn localize_mix_prep_status(mix: &ContextualMixSummary, t: Translator) -> String {
    use shared::recommendation::MixPreparationState;
    let Some(state) = mix.preparation_state else {
        return t.nav_prep_preparing().to_string();
    };
    match mix.preparation_phase {
        Some(phase) if phase.is_active() => {
            let label = localize_prep_phase(phase, t);
            if matches!(phase, shared::navidrome::ProfilePhase::Waiting) {
                return label.to_string();
            }
            match (mix.preparation_current, mix.preparation_total) {
                (Some(cur), Some(tot)) if tot > 0 => format!("{label} {cur}/{tot}"),
                _ => label.to_string(),
            }
        }
        _ => match state {
            MixPreparationState::Preparing => t.nav_prep_preparing().to_string(),
            MixPreparationState::Pending => t.nav_prep_pending().to_string(),
        },
    }
}

fn localize_prep_badge(raw: Option<&str>, t: Translator) -> String {
    let Some(label) = raw else {
        return t.nav_prep_preparing().to_string();
    };
    let trimmed = label.trim();
    let (head, rest) = match trimmed.split_once(' ') {
        Some((h, r)) => (h, Some(r)),
        None => (trimmed, None),
    };
    let mapped = match head {
        "Preparing" => Some(t.nav_prep_preparing()),
        "Pending" => Some(t.nav_prep_pending()),
        "Queued" => Some(t.nav_prep_queued()),
        "Scanning" => Some(t.nav_prep_scanning()),
        "Curating" => Some(t.nav_prep_curating()),
        "Searching" => Some(t.nav_prep_searching()),
        "Downloading" => Some(t.nav_prep_downloading()),
        "Importing" => Some(t.nav_prep_importing()),
        "Ready" => Some(t.nav_prep_ready()),
        _ => None,
    };
    match (mapped, rest) {
        (Some(m), Some(r)) => format!("{m} {r}"),
        (Some(m), None) => m.to_string(),
        (None, _) => trimmed.to_string(),
    }
}

/// 240px desktop left navigation rail (`surface.sunken` `#0B0312`).
#[component]
pub fn StudioSidebar(
    active: StudioNavSection,
    on_navigate: EventHandler<StudioNavSection>,
    #[props(default)] offline: OfflineShown,
    #[props(default)] on_go_online: Option<EventHandler<()>>,
    #[props(default)] active_transfers_count: usize,
    #[props(default)] needs_attention_count: usize,
    #[props(default)] pinned_seasonal: Option<ContextualMixSummary>,
    #[props(default)] on_open_seasonal: Option<EventHandler<String>>,
    #[props(default)] playlists: Vec<SidebarPlaylistItem>,
    #[props(default)] playlists_loading: bool,
    #[props(default)] navidrome_connected: bool,
    #[props(default)] on_select_playlist: Option<EventHandler<String>>,
    #[props(default)] on_create_playlist: Option<EventHandler<()>>,
    #[props(default)] username: Option<String>,
    #[props(default)] on_whats_new: Option<EventHandler<()>>,
    on_logout: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let nav_items = [
        StudioNavSection::Home,
        StudioNavSection::Discover,
        StudioNavSection::Search,
        StudioNavSection::Library,
        StudioNavSection::Activity,
        StudioNavSection::Settings,
    ];

    let pinned_seasonal = pinned_seasonal.filter(|s| s.track_count > 0 || s.is_preparing());
    let has_pinned_seasonal = pinned_seasonal.is_some();
    let pinned_seasonal_playlist_id = pinned_seasonal
        .as_ref()
        .and_then(|s| s.navidrome_playlist_id.as_deref());
    let pinned_seasonal_synth_id = pinned_seasonal
        .as_ref()
        .map(|s| format!("mix:{}", s.slug));

    let mut mix_playlists: Vec<&SidebarPlaylistItem> = playlists
        .iter()
        .filter(|pl| {
            pl.category.is_soulbeet_mix()
                && !(pl.category == PlaylistCategory::Seasonal
                    && pl.song_count == 0
                    && !pl.is_preparing)
                && pinned_seasonal_playlist_id != Some(pl.id.as_str())
                && pinned_seasonal_synth_id.as_deref() != Some(pl.id.as_str())
        })
        .collect();
    mix_playlists.sort_by_key(|pl| pl.category.sort_rank());

    let user_playlists: Vec<&SidebarPlaylistItem> = playlists
        .iter()
        .filter(|pl| !pl.category.is_soulbeet_mix())
        .collect();

    rsx! {
        aside {
            aria_label: "{t.nav_primary_aria()}",
            class: "hidden lg:flex flex-col w-[240px] shrink-0 h-full bg-beet-sunken border-r border-beet-border-subtle select-none safe-top safe-left",

            // Brand Header (32px pixel-art Logo: exact multiple of 16px)
            div { class: "h-14 px-4 flex items-center gap-3 border-b border-beet-border-subtle shrink-0",
                button {
                    r#type: "button",
                    class: "flex items-center gap-2.5 text-left cursor-pointer group",
                    onclick: move |_| on_navigate.call(StudioNavSection::Home),
                    Logo { size: 32 }
                    div { class: "leading-none",
                        span { class: "block text-[16px] font-bold tracking-tight text-beet-text-primary group-hover:text-beet-leaf-text transition-colors",
                            "Soulbeet"
                        }
                        span { class: "block tabular-nums-mono text-[9px] font-semibold uppercase tracking-[0.14em] text-beet-text-tertiary mt-0.5",
                            "STUDIO"
                        }
                    }
                }
            }

            // Primary Navigation
            nav { class: "p-3 space-y-1 shrink-0", aria_label: "{t.nav_main_sections_aria()}",
                for section in nav_items {
                    {
                        let is_active = active == section;
                        let item_cls = if is_active {
                            "bg-beet-surface-high text-beet-text-primary border-beet-border-default"
                        } else {
                            "text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-low border-transparent"
                        };
                        let icon_cls = if is_active {
                            "text-beet-leaf-text".to_string()
                        } else {
                            "text-beet-text-tertiary".to_string()
                        };
                        rsx! {
                            a {
                                key: "{section.href()}",
                                href: "{section.href()}",
                                aria_current: if is_active { Some("page") } else { None },
                                class: "w-full h-9 px-3 rounded-[8px] border flex items-center justify-between gap-2 text-[14px] font-medium transition-colors duration-150 cursor-pointer {item_cls}",
                                onclick: move |evt| {
                                    evt.prevent_default();
                                    on_navigate.call(section);
                                },
                                span { class: "flex items-center gap-2.5 min-w-0",
                                    {section.icon(is_active, 17, icon_cls)}
                                    span { class: "truncate", "{section.label(t)}" }
                                }
                                if section == StudioNavSection::Activity
                                    && (needs_attention_count > 0 || active_transfers_count > 0)
                                {
                                    span { class: "flex items-center gap-1 shrink-0",
                                        if needs_attention_count > 0 {
                                            span {
                                                title: "{t.nav_transfers_attention_title(needs_attention_count as u64)}",
                                                class: "px-1.5 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/45 text-beet-gold tabular-nums-mono text-[10px] font-semibold",
                                                "{needs_attention_count}"
                                            }
                                        }
                                        if active_transfers_count > 0 {
                                            span {
                                                title: "{t.nav_transfers_active_title(active_transfers_count as u64)}",
                                                class: "px-1.5 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[10px] font-semibold",
                                                "{active_transfers_count}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            div { class: "border-b border-beet-border-subtle shrink-0" }

            // Pinned Seasonal Pack + Scrollable Mixes & Playlists
            div { class: "flex-1 overflow-y-auto studio-scrollbar px-3 py-3 space-y-4",
                if playlists_loading {
                    div {
                        aria_busy: "true",
                        aria_label: "{t.nav_loading_playlists_aria()}",
                        class: "space-y-1",
                        div { class: "flex items-center justify-between px-2 min-h-[32px]",
                            p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                "{t.nav_your_playlists()}"
                            }
                            if let Some(create_cb) = on_create_playlist {
                                button {
                                    r#type: "button",
                                    aria_label: "{t.nav_new_playlist()}",
                                    title: "{t.nav_new_playlist()}",
                                    class: "min-w-[32px] min-h-[32px] w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                    onclick: move |_| create_cb.call(()),
                                    IconPlus { size: 15 }
                                }
                            }
                        }
                        for (idx, width_cls) in ["w-3/4", "w-2/3", "w-4/5", "w-3/5", "w-1/2"].into_iter().enumerate() {
                            div {
                                key: "pl-skel-{idx}",
                                class: "w-full px-2 py-2 rounded-[8px] flex items-center justify-between gap-2",
                                div { class: "flex items-center gap-2 min-w-0 flex-1",
                                    div { class: "w-3.5 h-3.5 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                                    div { class: "h-3 {width_cls} rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none" }
                                }
                                div { class: "w-5 h-2.5 rounded bg-white/[0.06] animate-pulse motion-reduce:animate-none shrink-0" }
                            }
                        }
                    }
                } else {
                    if let Some(seasonal) = pinned_seasonal {
                        {
                            let slug = seasonal.slug.clone();
                            let title = format_mix_title(&seasonal);
                            let seasonal_preparing = seasonal.is_preparing();
                            let seasonal_active = seasonal.is_actively_preparing();
                            let seasonal_queued = seasonal.is_queued();
                            let seasonal_prep_label = localize_mix_prep_status(&seasonal, t);
                            let seasonal_dot_cls = if seasonal_active {
                                "bg-beet-accent animate-pulse motion-reduce:animate-none"
                            } else if seasonal_queued {
                                "bg-beet-accent"
                            } else {
                                "bg-beet-text-tertiary"
                            };
                            let seasonal_label_cls = if seasonal_active || seasonal_queued {
                                "text-beet-accent-text"
                            } else {
                                "text-beet-text-secondary"
                            };
                            rsx! {
                                div { class: "space-y-1.5",
                                    p { class: "px-2 tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                        "{t.nav_seasonal()}"
                                    }
                                    button {
                                        r#type: "button",
                                        class: "w-full p-2.5 rounded-[10px] bg-beet-accent-surface border border-beet-accent/30 hover:border-beet-accent/55 text-left transition-colors cursor-pointer space-y-1",
                                        onclick: move |_| {
                                            if let Some(cb) = &on_open_seasonal {
                                                cb.call(slug.clone());
                                            } else {
                                                on_navigate.call(StudioNavSection::Discover);
                                            }
                                        },
                                        div { class: "flex items-center gap-1.5 min-w-0 text-beet-accent-text",
                                            IconSparkles { size: 13, class: "shrink-0".to_string() }
                                            span { class: "text-[13px] font-semibold truncate", "{title}" }
                                        }
                                        if seasonal_preparing {
                                            div { class: "flex items-center gap-1.5 min-w-0",
                                                span { class: "w-1.5 h-1.5 rounded-full {seasonal_dot_cls} shrink-0" }
                                                span { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider {seasonal_label_cls} truncate",
                                                    if seasonal.track_count == 0 {
                                                        "{seasonal_prep_label}"
                                                    } else {
                                                        "{t.nav_tracks_prep_summary(seasonal.track_count as u64, &seasonal_prep_label)}"
                                                    }
                                                }
                                            }
                                        } else {
                                            p { class: "tabular-nums-mono text-[10px] text-beet-text-secondary truncate",
                                                "{t.nav_seasonal_pack_summary(seasonal.track_count as u64)}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Soulbeet Mixes (Seasonal, Rolling Discovery, Moment Mixes)
                    if !mix_playlists.is_empty() {
                        div { class: "space-y-1",
                            p { class: "px-2 tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                "{t.nav_soulbeet_mixes()}"
                            }
                            for pl in mix_playlists.iter() {
                                {
                                    let pid = pl.id.clone();
                                    let category = pl.category;
                                    let row_opacity = if pl.is_preparing {
                                        "opacity-75 hover:opacity-100"
                                    } else {
                                        ""
                                    };
                                    let prep_badge = localize_prep_badge(pl.preparing_label.as_deref(), t);
                                    let prep_dot_cls = if pl.is_actively_preparing {
                                        "bg-beet-accent animate-pulse motion-reduce:animate-none"
                                    } else if pl.is_queued {
                                        "bg-beet-accent"
                                    } else {
                                        "bg-beet-text-tertiary"
                                    };
                                    let prep_badge_cls = if pl.is_actively_preparing || pl.is_queued {
                                        "text-beet-accent-text"
                                    } else {
                                        "text-beet-text-secondary"
                                    };
                                    rsx! {
                                        button {
                                            key: "mix-{pl.id}",
                                            r#type: "button",
                                            class: "w-full px-2 py-1.5 rounded-[8px] flex items-center justify-between gap-2 text-left text-[13px] text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-low transition-[color,background-color,opacity] cursor-pointer {row_opacity}",
                                            onclick: move |_| {
                                                if let Some(cb) = &on_select_playlist {
                                                    cb.call(pid.clone());
                                                } else {
                                                    on_navigate.call(StudioNavSection::Library);
                                                }
                                            },
                                            span { class: "flex items-center gap-2 min-w-0",
                                                if pl.is_preparing {
                                                    span { class: "w-[14px] h-[14px] inline-flex items-center justify-center shrink-0",
                                                        span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls}" }
                                                    }
                                                } else {
                                                    match category {
                                                        PlaylistCategory::Seasonal => rsx! {
                                                            IconSparkles { size: 14, class: "text-beet-accent-text shrink-0".to_string() }
                                                        },
                                                        PlaylistCategory::Discovery => rsx! {
                                                            IconDiscover { size: 14, class: "text-beet-accent-text shrink-0".to_string() }
                                                        },
                                                        PlaylistCategory::MomentMix => rsx! {
                                                            IconRadio { size: 14, class: "text-beet-leaf-text shrink-0".to_string() }
                                                        },
                                                        _ => rsx! {
                                                            IconListMusic { size: 14, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                        },
                                                    }
                                                }
                                                span { class: "min-w-0 truncate", "{pl.name}" }
                                            }
                                            span { class: "flex items-center gap-1.5 shrink-0 min-w-0",
                                                if pl.is_offline_pinned {
                                                    span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0", title: "{t.nav_pinned_offline()}" }
                                                }
                                                if pl.is_preparing {
                                                    span { class: "max-w-[96px] truncate tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider {prep_badge_cls}",
                                                        "{prep_badge}"
                                                    }
                                                } else {
                                                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                        "{pl.song_count}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // Your Playlists (User & Custom Smart Playlists)
                    div { class: "space-y-1",
                        div { class: "flex items-center justify-between px-2 min-h-[32px]",
                            p { class: "tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                "{t.nav_your_playlists()}"
                            }
                            if let Some(create_cb) = on_create_playlist {
                                button {
                                    r#type: "button",
                                    aria_label: "{t.nav_new_playlist()}",
                                    title: "{t.nav_new_playlist()}",
                                    class: "min-w-[32px] min-h-[32px] w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                    onclick: move |_| create_cb.call(()),
                                    IconPlus { size: 15 }
                                }
                            }
                        }
                        if !navidrome_connected && user_playlists.is_empty() && mix_playlists.is_empty() && !has_pinned_seasonal {
                            p { class: "px-2 py-2 text-[12px] text-beet-text-tertiary",
                                "{t.nav_connect_navidrome_playlists()}"
                            }
                        } else if user_playlists.is_empty() {
                            p { class: "px-2 py-2 text-[12px] text-beet-text-tertiary",
                                "{t.nav_no_personal_playlists()}"
                            }
                        } else {
                            for pl in user_playlists.iter() {
                                {
                                    let pid = pl.id.clone();
                                    let is_smart_badge = pl.category == PlaylistCategory::Smart;
                                    rsx! {
                                        button {
                                            key: "pl-{pl.id}",
                                            r#type: "button",
                                            class: "w-full px-2 py-1.5 rounded-[8px] flex items-center justify-between gap-2 text-left text-[13px] text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-low transition-colors cursor-pointer",
                                            onclick: move |_| {
                                                if let Some(cb) = &on_select_playlist {
                                                    cb.call(pid.clone());
                                                } else {
                                                    on_navigate.call(StudioNavSection::Library);
                                                }
                                            },
                                            span { class: "flex items-center gap-2 min-w-0",
                                                IconListMusic { size: 14, class: "text-beet-text-tertiary shrink-0".to_string() }
                                                span { class: "truncate", "{pl.name}" }
                                            }
                                            span { class: "flex items-center gap-1.5 shrink-0 min-w-0",
                                                if is_smart_badge {
                                                    span { class: "max-w-[68px] truncate px-1.5 py-0.5 rounded bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[9px] font-semibold tracking-wider",
                                                        "{t.nav_badge_smart()}"
                                                    }
                                                }
                                                if pl.is_offline_pinned {
                                                    span { class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0", title: "{t.nav_pinned_offline()}" }
                                                }
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                                                    "{pl.song_count}"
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

            OfflineBox { shown: offline, on_go_online }

            // Account Footer
            div { class: "p-3 border-t border-beet-border-subtle flex items-center justify-between gap-2 shrink-0",
                div { class: "min-w-0 flex-1",
                    p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                        {username.as_deref().unwrap_or_else(|| t.nav_listener_fallback())}
                    }
                    div { class: "flex flex-wrap items-center gap-x-2 gap-y-0.5 min-w-0",
                        p { class: "tabular-nums-mono text-[10px] text-beet-text-tertiary shrink-0",
                            "SOULBEET"
                        }
                        if let Some(whats_new_cb) = on_whats_new {
                            button {
                                r#type: "button",
                                class: "min-w-0 truncate tabular-nums-mono text-[10px] text-beet-text-tertiary hover:text-beet-accent-text transition-colors cursor-pointer",
                                onclick: move |_| whats_new_cb.call(()),
                                "{t.nav_whats_new()}"
                            }
                        }
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "{t.nav_sign_out()}",
                    title: "{t.nav_sign_out()}",
                    class: "w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface transition-colors cursor-pointer shrink-0",
                    onclick: move |_| on_logout.call(()),
                    IconLogOut { size: 16 }
                }
            }
        }
    }
}

/// Sticky Center-Stage Top Bar with clickable `Ctrl+K` Command Palette trigger,
/// Offline only, live Activity & Attention badge, and mobile Settings / Sign Out access.
#[component]
pub fn StudioTopBar(
    active: StudioNavSection,
    /// For an app that has Offline only.
    #[props(default)] offline: Option<OfflineShown>,
    #[props(default)] on_go_online: Option<EventHandler<()>>,
    on_open_palette: EventHandler<()>,
    on_open_downloads: EventHandler<()>,
    #[props(default)] on_downloads_toggle_mounted: Option<EventHandler<std::rc::Rc<MountedData>>>,
    #[props(default)] on_open_settings: Option<EventHandler<()>>,
    #[props(default)] on_logout: Option<EventHandler<()>>,
    #[props(default)] active_transfers_count: usize,
    #[props(default)] needs_attention_count: usize,
    #[props(default)] unread_notifications: u64,
    #[props(default)] notifications_open: bool,
    #[props(default)] on_toggle_notifications: Option<EventHandler<()>>,
    #[props(default)] on_notifications_toggle_mounted: Option<EventHandler<std::rc::Rc<MountedData>>>,
    #[props(default)] hide_search_bar: bool,
) -> Element {
    let t = use_i18n();
    let settings_active = active == StudioNavSection::Settings;
    let palette_name = use_palette_key().unwrap_or(PaletteKey::Unknown).tooltip(t);

    rsx! {
        header { class: "bg-beet-canvas shrink-0 z-20 overflow-hidden safe-top",
            div { class: "h-[60px] lg:h-[56px] border-b border-beet-border-subtle pl-[calc(14px+env(safe-area-inset-left,0px))] pr-[calc(14px+env(safe-area-inset-right,0px))] sm:pl-[calc(1.5rem+env(safe-area-inset-left,0px))] sm:pr-[calc(1.5rem+env(safe-area-inset-right,0px))] flex items-center justify-between gap-[8px] sm:gap-3",
                // Left: Mobile Logo + Section Title (title shown on sm+ so 390px mobile stays uncrowded)
            div { class: "flex items-center gap-2 sm:gap-2.5 min-w-0 max-w-[180px] lg:max-w-[240px] shrink-0",
                // Its box has 2 px without ink, so the ink stands on the page margin.
                div { class: "lg:hidden w-[32px] h-[32px] -ml-[2px] shrink-0 flex items-center justify-center",
                    Logo { size: 32, class: "w-[32px] h-[32px] shrink-0 block".to_string() }
                }
                span {
                    id: offline.is_some().then_some(SECTION_TITLE),
                    tabindex: offline.is_some().then_some("-1"),
                    class: "hidden sm:block min-w-0 truncate text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary outline-none",
                    "{active.label(t)}"
                }
            }

            // Center: Clickable Command Palette Trigger (collapsed on /search so we never show two stacked search bars)
            if !hide_search_bar {
                button {
                    r#type: "button",
                    aria_label: "{t.nav_open_command_palette()}",
                    title: "{palette_name}",
                    class: "flex-1 min-w-0 max-w-md min-h-[44px] h-[44px] lg:min-h-[36px] lg:h-[36px] pl-[10px] pr-[5px] md:pl-[12px] md:pr-[7px] rounded-[8px] bg-beet-surface border border-beet-border-default hover:border-beet-border-strong text-beet-text-tertiary hover:text-beet-text-secondary flex items-center justify-between gap-2 overflow-hidden transition-colors cursor-pointer",
                    // It takes the room first, and the slot beside it what is left.
                    class: if offline.is_some() { "max-lg:grow-[1000]" },
                    onclick: move |_| on_open_palette.call(()),
                    // On a phone a word without room falls to a second line, and only the icon is seen.
                    span { class: "flex max-md:flex-wrap items-center gap-x-[6px] md:gap-x-[8px] h-[20px] min-w-0 overflow-hidden text-[13px] leading-[20px]",
                        span { class: "shrink-0 inline-flex items-center h-[20px]", IconSearch { size: 15 } }
                        span { class: "md:hidden whitespace-nowrap", "{t.nav_search_short()}" }
                        span { class: "hidden md:inline truncate", "{t.nav_search_placeholder()}" }
                    }
                    span { class: "hidden md:inline-flex items-center px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle font-semibold text-beet-text-secondary shrink-0",
                        PaletteKeys {}
                    }
                }
            } else {
                div { class: "flex-1" }
            }

            // On a phone the field of Search lies over this place, and the dots have Go online.
            if let Some(shown) = offline {
                div { class: if hide_search_bar { "hidden sm:contents" } else { "contents" },
                    OfflineSlot { shown, on_go_online }
                }
            }

            // Right: Compact Command Palette (on /search), Active Transfers, Notifications, Mobile Settings & Sign Out
            // On a phone Search has its field here, and the rest is behind one menu.
            if hide_search_bar {
                SearchMore {
                    offline: offline.unwrap_or_default(),
                    on_go_online,
                    active_transfers_count,
                    needs_attention_count,
                    unread_notifications,
                    on_transfers_from: move |dots| {
                        if let Some(from) = &on_downloads_toggle_mounted {
                            from.call(dots);
                        }
                    },
                    on_open_downloads,
                    on_notifications_from: move |dots| {
                        if let Some(from) = &on_notifications_toggle_mounted {
                            from.call(dots);
                        }
                    },
                    on_toggle_notifications,
                    on_open_palette,
                    on_open_settings,
                }
            }
            div {
                class: "items-center gap-[8px] shrink-0",
                class: if hide_search_bar { "hidden sm:flex" } else { "flex" },
                if hide_search_bar {
                    button {
                        r#type: "button",
                        aria_label: "{t.nav_open_command_palette()}",
                        title: "{palette_name}",
                        class: "inline-flex items-center justify-center gap-1 min-w-[44px] min-h-[44px] h-[44px] lg:min-w-0 lg:min-h-[36px] lg:h-[36px] px-3 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high tabular-nums-mono text-[11px] font-semibold cursor-pointer transition-colors shrink-0",
                        onclick: move |_| on_open_palette.call(()),
                        span { class: "lg:hidden inline-flex", IconSearch { size: 16 } }
                        span { class: "hidden lg:inline-flex", PaletteKeys {} }
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "{t.nav_active_transfers_drawer()}",
                    title: if needs_attention_count > 0 {
                        t.nav_transfers_attention_title(needs_attention_count as u64)
                    } else {
                        t.nav_active_transfers_imports().to_string()
                    },
                    onmounted: move |evt| {
                        if let Some(cb) = &on_downloads_toggle_mounted {
                            cb.call(evt.data());
                        }
                    },
                    // The chips beside it stay where they are, so it has the room for each of its words.
                    class: "inline-flex items-center justify-center gap-[4px] md:gap-1.5 h-[44px] w-[44px] md:w-auto md:max-w-[180px] xl:max-w-none md:px-3 lg:min-h-[36px] lg:h-[36px] rounded-full border text-[12px] cursor-pointer transition-[color,background-color,border-color,filter] shrink-0",
                    class: if needs_attention_count > 0 {
                        "bg-beet-gold-surface border-beet-gold/45 hover:border-beet-gold/65 hover:brightness-110 text-beet-gold"
                    } else if active_transfers_count > 0 {
                        "bg-beet-accent-surface border-beet-accent/35 hover:border-beet-accent/50 hover:brightness-110 text-beet-accent-text"
                    } else {
                        "bg-beet-surface border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high"
                    },
                    onclick: move |_| on_open_downloads.call(()),
                    IconActivity { size: 15 }
                    if needs_attention_count + active_transfers_count > 0 {
                        span { class: "md:hidden leading-none tabular-nums-mono font-semibold",
                            if needs_attention_count > 0 { "{needs_attention_count}" } else { "{active_transfers_count}" }
                        }
                    }
                    TransfersWord { attention: needs_attention_count, active: active_transfers_count }
                }

                if let Some(notif_cb) = on_toggle_notifications {
                    {
                        let badge_label = if unread_notifications > 9 {
                            "9+".to_string()
                        } else {
                            unread_notifications.to_string()
                        };
                        let notif_aria = if unread_notifications > 0 {
                            t.nav_notifications_unread_aria(unread_notifications)
                        } else {
                            t.nav_notifications_aria().to_string()
                        };
                        let bell_cls = if notifications_open {
                            "bg-beet-accent-surface border-beet-accent/45 text-beet-accent-text"
                        } else if unread_notifications > 0 {
                            "bg-beet-surface border-beet-border-default text-beet-text-primary hover:bg-beet-surface-high"
                        } else {
                            "bg-beet-surface border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high"
                        };
                        rsx! {
                            button {
                                r#type: "button",
                                aria_label: "{notif_aria}",
                                aria_expanded: if notifications_open { "true" } else { "false" },
                                title: "{notif_aria}",
                                onmounted: move |evt| {
                                    if let Some(cb) = &on_notifications_toggle_mounted {
                                        cb.call(evt.data());
                                    }
                                },
                                // On wide screens its 44 px reach over the circle.
                                class: "relative size-[44px] lg:size-[36px] lg:before:absolute lg:before:inset-[-5px] lg:before:rounded-full rounded-full border inline-flex items-center justify-center transition-colors cursor-pointer shrink-0 {bell_cls}",
                                onclick: move |_| notif_cb.call(()),
                                IconBell { size: 18 }
                                if unread_notifications > 0 {
                                    span {
                                        "data-testid": "notifications-unread-badge",
                                        class: "absolute top-0 right-0 lg:-top-0.5 lg:-right-0.5 min-w-[18px] h-[18px] px-1 rounded-full bg-beet-accent-solid text-beet-text-primary tabular-nums-mono text-[10px] font-bold flex items-center justify-center leading-none shadow-sm ring-2 ring-beet-canvas",
                                        "{badge_label}"
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(settings_cb) = on_open_settings {
                    a {
                        href: "{StudioNavSection::Settings.href()}",
                        aria_label: "{t.nav_settings()}",
                        aria_current: if settings_active { Some("page") } else { None },
                        title: "{t.nav_settings()}",
                        class: if settings_active {
                            "lg:hidden min-w-[44px] min-h-[44px] w-[44px] h-[44px] rounded-full inline-flex items-center justify-center bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text transition-colors cursor-pointer shrink-0"
                        } else {
                            "lg:hidden min-w-[44px] min-h-[44px] w-[44px] h-[44px] rounded-full inline-flex items-center justify-center bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0"
                        },
                        onclick: move |evt| {
                            evt.prevent_default();
                            settings_cb.call(());
                        },
                        IconSettings { size: 18 }
                    }
                }

                if let Some(logout_cb) = on_logout {
                    button {
                        r#type: "button",
                        aria_label: "{t.nav_sign_out()}",
                        title: "{t.nav_sign_out()}",
                        class: "hidden md:inline-flex lg:hidden min-w-[44px] min-h-[44px] w-[44px] h-[44px] rounded-full items-center justify-center bg-beet-surface border border-beet-border-default text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface transition-colors cursor-pointer shrink-0",
                        onclick: move |_| logout_cb.call(()),
                        IconLogOut { size: 17 }
                    }
                }
            }
            }
        }
    }
}

/// Clean 5-tab mobile bottom navigation bar (`< lg` viewports).
/// Settings is hosted in the mobile top header gear button to keep all 5 bottom tabs
/// comfortably sized (`>= 44px` touch targets) with persistent transfer/attention badges.
#[component]
pub fn StudioMobileNav(
    active: StudioNavSection,
    on_navigate: EventHandler<StudioNavSection>,
    #[props(default)] active_transfers_count: usize,
    #[props(default)] needs_attention_count: usize,
) -> Element {
    let t = use_i18n();
    let tabs = [
        StudioNavSection::Home,
        StudioNavSection::Discover,
        StudioNavSection::Search,
        StudioNavSection::Library,
        StudioNavSection::Activity,
    ];

    rsx! {
        nav {
            aria_label: "{t.nav_mobile_aria()}",
            "data-bottom-bar": "",
            class: "lg:hidden bg-beet-sunken shrink-0 z-30 safe-bottom",
            div { class: "h-[58px] border-t border-beet-border-subtle pl-[calc(0.375rem+env(safe-area-inset-left,0px))] pr-[calc(0.375rem+env(safe-area-inset-right,0px))] flex items-center justify-around",
            for section in tabs {
                {
                    let is_active = active == section;
                    let cls = if is_active {
                        "text-beet-leaf-text"
                    } else {
                        "text-beet-text-tertiary hover:text-beet-text-primary"
                    };
                    let badge_text = if needs_attention_count > 99 {
                        "99+".to_string()
                    } else if needs_attention_count > 0 {
                        needs_attention_count.to_string()
                    } else if active_transfers_count > 99 {
                        "99+".to_string()
                    } else {
                        active_transfers_count.to_string()
                    };
                    rsx! {
                        a {
                            key: "mob-{section.href()}",
                            href: "{section.href()}",
                            aria_current: if is_active { Some("page") } else { None },
                            class: "flex-1 min-w-0 flex flex-col items-center justify-center gap-0.5 min-h-[48px] h-12 rounded-[8px] transition-colors cursor-pointer {cls}",
                            onclick: move |evt| {
                                evt.prevent_default();
                                on_navigate.call(section);
                            },
                            span { class: "relative inline-flex items-center justify-center",
                                {section.icon(is_active, 19, String::new())}
                                if section == StudioNavSection::Activity && needs_attention_count > 0 {
                                    span {
                                        title: "{t.nav_transfers_attention_title(needs_attention_count as u64)}",
                                        class: "absolute -top-1.5 -right-3 min-w-[18px] h-[18px] px-1 rounded-full bg-beet-gold text-beet-sunken tabular-nums-mono text-[10px] font-bold flex items-center justify-center leading-none shadow-sm",
                                        "{badge_text}"
                                    }
                                } else if section == StudioNavSection::Activity && active_transfers_count > 0 {
                                    span {
                                        title: "{t.nav_transfers_active_title(active_transfers_count as u64)}",
                                        class: "absolute -top-1.5 -right-3 min-w-[18px] h-[18px] px-1 rounded-full bg-beet-accent-solid text-beet-text-primary tabular-nums-mono text-[10px] font-bold flex items-center justify-center leading-none shadow-sm",
                                        "{badge_text}"
                                    }
                                }
                            }
                            // As large as the longest word of all languages has room for.
                            span { class: "text-[10px] min-[360px]:text-[11px] min-[390px]:text-[12px] font-medium leading-tight tracking-[-0.015em] truncate max-w-full", "{section.label(t)}" }
                        }
                    }
                }
            }
            }
        }
    }
}

/// The word of the button for Transfers, with room for the others it can have.
#[component]
fn TransfersWord(attention: usize, active: usize) -> Element {
    const COUNT: &str = "tabular-nums-mono font-semibold";
    let t = use_i18n();
    let both = attention > 0 && active > 0;
    let words = [
        (
            t.nav_transfers_pill().to_string(),
            "font-medium",
            attention + active == 0,
        ),
        (
            t.nav_active_pill(active.max(1)),
            COUNT,
            attention == 0 && active > 0,
        ),
        (t.nav_attention_pill(attention.max(1)), COUNT, attention > 0),
    ];
    rsx! {
        span { class: "hidden md:grid min-w-0 justify-items-center", class: if both { "xl:hidden" },
            for (at, (word, look, is_shown)) in words.into_iter().enumerate() {
                span {
                    key: "{at}",
                    class: "col-start-1 row-start-1 max-w-full truncate {look}",
                    class: if !is_shown { "invisible" },
                    aria_hidden: (!is_shown).then_some("true"),
                    "{word}"
                }
            }
        }
        if both {
            span { class: "hidden xl:inline min-w-0 truncate {COUNT}", "{t.nav_attention_active_pill(attention, active)}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_mix(id: &str, kind: ContextualMixKind) -> ContextualMixSummary {
        ContextualMixSummary {
            slug: format!("slug-{id}"),
            kind,
            i18n_key: "mix.rolling.balanced".into(),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 50,
            offline_priority: false,
            exclude_from_core_taste: false,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
            navidrome_playlist_id: Some(id.into()),
            weather_badge: None,
            track_count: 10,
            target_tracks: 10,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: None,
        }
    }

    #[test]
    fn classifies_playlists_by_mix_id_comment_and_smart_flag() {
        let mixes = vec![
            sample_mix("pl-seasonal", ContextualMixKind::Seasonal),
            sample_mix("pl-rolling", ContextualMixKind::Rolling),
            sample_mix("pl-moment", ContextualMixKind::Moment),
        ];

        assert_eq!(
            classify_playlist_category("pl-seasonal", None, false, false, &mixes),
            PlaylistCategory::Seasonal
        );
        assert_eq!(
            classify_playlist_category("pl-rolling", None, false, false, &mixes),
            PlaylistCategory::Discovery
        );
        assert_eq!(
            classify_playlist_category("pl-moment", None, false, false, &mixes),
            PlaylistCategory::MomentMix
        );
        assert_eq!(
            classify_playlist_category("other", Some("soulbeet:contextual:summer"), false, true, &mixes),
            PlaylistCategory::Seasonal
        );
        assert_eq!(
            classify_playlist_category("other", Some("Soulbeet discovery (Conservative)"), false, true, &mixes),
            PlaylistCategory::Discovery
        );
        assert_eq!(
            classify_playlist_category("other", Some("Custom smart rule"), false, true, &mixes),
            PlaylistCategory::Smart
        );
        assert_eq!(
            classify_playlist_category("other", None, false, false, &mixes),
            PlaylistCategory::User
        );
    }

    #[test]
    fn sidebar_splits_mixes_and_hides_offline_toggle_by_default() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioSidebar {
                    active: StudioNavSection::Home,
                    on_navigate: |_| {},
                    playlists: vec![
                        SidebarPlaylistItem {
                            id: "m1".into(),
                            name: "Comfort Zone".into(),
                            song_count: 9,
                            is_smart: true,
                            is_offline_pinned: false,
                            category: PlaylistCategory::Discovery,
                            is_preparing: false,
                            is_actively_preparing: false,
                            is_queued: false,
                            preparing_label: None,
                        },
                        SidebarPlaylistItem {
                            id: "u1".into(),
                            name: "Road Trip".into(),
                            song_count: 24,
                            is_smart: false,
                            is_offline_pinned: false,
                            category: PlaylistCategory::User,
                            is_preparing: false,
                            is_actively_preparing: false,
                            is_queued: false,
                            preparing_label: None,
                        },
                        SidebarPlaylistItem {
                            id: "s1".into(),
                            name: "Recent 5-Star".into(),
                            song_count: 15,
                            is_smart: true,
                            is_offline_pinned: false,
                            category: PlaylistCategory::Smart,
                            is_preparing: false,
                            is_actively_preparing: false,
                            is_queued: false,
                            preparing_label: None,
                        },
                    ],
                    on_logout: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Soulbeet Mixes"), "{html}");
        assert!(html.contains("Your Playlists"), "{html}");
        assert!(html.contains("SMART"), "{html}");
        assert!(!html.contains("role=\"switch\""), "{html}");
    }

    #[test]
    fn offline_only_stands_above_the_account_and_the_web_has_no_room_for_it() {
        let html = |offline: Option<OfflineShown>| {
            let mut dom = VirtualDom::new_with_props(
                |offline: Option<OfflineShown>| rsx! {
                    StudioSidebar {
                        active: StudioNavSection::Home,
                        on_navigate: |_| {},
                        offline: offline.unwrap_or_default(),
                        username: "Listener",
                        on_logout: |_| {},
                    }
                    StudioTopBar {
                        active: StudioNavSection::Home,
                        offline,
                        on_open_palette: |_| {},
                        on_open_downloads: |_| {},
                    }
                },
                offline,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let on = html(Some(OfflineShown::On));
        let (list, account) = (on.find("Connect Navidrome"), on.find("Listener"));
        let words = on.find("Offline only");
        assert!(list < words && words < account, "{on}");
        assert_eq!(on.matches("Offline only</p>").count(), 2, "{on}");
        assert!(on.contains(SECTION_TITLE), "{on}");

        let web = html(None);
        for gone in ["Go online", "Offline only", "grow-[1000]", SECTION_TITLE] {
            assert!(!web.contains(gone), "{gone}: {web}");
        }
    }

    #[test]
    fn sidebar_with_only_pinned_seasonal_does_not_show_connect_navidrome_prompt() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioSidebar {
                    active: StudioNavSection::Home,
                    on_navigate: |_| {},
                    pinned_seasonal: Some(sample_mix("pl-seasonal", ContextualMixKind::Seasonal)),
                    playlists: vec![SidebarPlaylistItem {
                        id: "pl-seasonal".into(),
                        name: "Summer".into(),
                        song_count: 10,
                        is_smart: true,
                        is_offline_pinned: false,
                        category: PlaylistCategory::Seasonal,
                        is_preparing: false,
                        is_actively_preparing: false,
                        is_queued: false,
                        preparing_label: None,
                    }],
                    on_logout: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Connect Navidrome to browse playlists."), "{html}");
        assert!(html.contains("No personal playlists yet."), "{html}");
    }

    #[test]
    fn sidebar_connected_with_empty_library_shows_no_personal_playlists_not_connect_prompt() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioSidebar {
                    active: StudioNavSection::Home,
                    on_navigate: |_| {},
                    navidrome_connected: true,
                    on_logout: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Connect Navidrome to browse playlists."), "{html}");
        assert!(html.contains("No personal playlists yet."), "{html}");
    }

    #[test]
    fn mobile_nav_renders_five_tabs_and_attention_badge() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioMobileNav {
                    active: StudioNavSection::Home,
                    on_navigate: |_| {},
                    active_transfers_count: 1,
                    needs_attention_count: 3,
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let ordered_labels = ["Home", "Discover", "Search", "Library", "Activity"];
        let mut last_idx = 0usize;
        for label in ordered_labels {
            let idx = html
                .find(label)
                .unwrap_or_else(|| panic!("missing tab {label}: {html}"));
            assert!(
                idx >= last_idx,
                "expected tab {label} after index {last_idx} to match desktop sidebar order: {html}"
            );
            last_idx = idx;
        }
        assert!(!html.contains("Settings"), "Settings should move to TopBar on mobile: {html}");
        assert!(html.contains("bg-beet-gold"), "{html}");
        assert!(html.contains(">3<"), "{html}");
        assert!(html.contains("safe-bottom"), "{html}");
        assert!(html.contains("h-[58px]"), "{html}");
    }

    #[test]
    fn top_bar_and_sidebar_surface_amber_attention_badge_and_mobile_settings_gear() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                div {
                    StudioSidebar {
                        active: StudioNavSection::Home,
                        on_navigate: |_| {},
                        active_transfers_count: 1,
                        needs_attention_count: 2,
                        on_logout: |_| {},
                    }
                    StudioTopBar {
                        active: StudioNavSection::Home,
                        on_open_palette: |_| {},
                        on_open_downloads: |_| {},
                        on_open_settings: Some(EventHandler::new(|_| {})),
                        active_transfers_count: 1,
                        needs_attention_count: 2,
                    }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("bg-beet-gold-surface"), "{html}");
        assert!(html.contains("2 Attention"), "{html}");
        assert!(html.contains("aria-label=\"Settings\""), "{html}");
        assert!(html.contains("min-w-[44px] min-h-[44px]"), "{html}");
        assert!(html.contains("safe-top"), "{html}");
        assert!(html.contains("h-[60px]"), "{html}");
    }

    #[test]
    fn sidebar_shows_skeleton_and_hides_unclassified_playlists_while_loading() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                StudioSidebar {
                    active: StudioNavSection::Home,
                    on_navigate: |_| {},
                    playlists_loading: true,
                    playlists: vec![SidebarPlaylistItem {
                        id: "unclassified-mix".into(),
                        name: "Morning Energy".into(),
                        song_count: 14,
                        is_smart: false,
                        is_offline_pinned: false,
                        category: PlaylistCategory::User,
                        is_preparing: false,
                        is_actively_preparing: false,
                        is_queued: false,
                        preparing_label: None,
                    }],
                    on_logout: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("aria-busy=\"true\""), "{html}");
        assert!(html.contains("animate-pulse"), "{html}");
        assert!(html.contains("bg-white/[0.06]"), "{html}");
        assert!(!html.contains("Connect Navidrome to browse playlists."), "{html}");
        assert!(!html.contains("No personal playlists yet."), "{html}");
        assert!(!html.contains("Morning Energy"), "{html}");
    }

    #[test]
    fn sidebar_renders_preparing_mixes_and_pinned_seasonal_without_zero_tracks() {
        use shared::navidrome::ProfilePhase;
        use shared::recommendation::MixPreparationState;

        let mut seasonal = sample_mix("pl-winter", ContextualMixKind::Seasonal);
        seasonal.slug = "winter_holiday".into();
        seasonal.i18n_key = "mix.seasonal.winter_holiday".into();
        seasonal.track_count = 0;
        seasonal.preparation_state = Some(MixPreparationState::Preparing);
        seasonal.preparation_phase = Some(ProfilePhase::SearchingSoulseek);

        let mut dom = VirtualDom::new_with_props(
            |seasonal: ContextualMixSummary| {
                rsx! {
                    StudioSidebar {
                        active: StudioNavSection::Home,
                        on_navigate: |_| {},
                        pinned_seasonal: Some(seasonal),
                        playlists: vec![
                            SidebarPlaylistItem {
                                id: "mix:adventurous".into(),
                                name: "Deep Cuts".into(),
                                song_count: 0,
                                is_smart: true,
                                is_offline_pinned: false,
                                category: PlaylistCategory::Discovery,
                                is_preparing: true,
                                is_actively_preparing: true,
                                is_queued: false,
                                preparing_label: Some("3/15".into()),
                            },
                            SidebarPlaylistItem {
                                id: "mix:conservative".into(),
                                name: "Comfort Zone".into(),
                                song_count: 0,
                                is_smart: true,
                                is_offline_pinned: false,
                                category: PlaylistCategory::Discovery,
                                is_preparing: true,
                                is_actively_preparing: false,
                                is_queued: false,
                                preparing_label: Some("Pending".into()),
                            },
                        ],
                        on_logout: |_| {},
                    }
                }
            },
            seasonal,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Christmas Mix"), "{html}");
        assert!(html.contains("Searching"), "{html}");
        assert!(html.contains("Deep Cuts"), "{html}");
        assert!(html.contains("3/15"), "{html}");
        assert!(html.contains("Comfort Zone"), "{html}");
        assert!(html.contains("Pending"), "{html}");
        assert!(html.contains("w-[14px] h-[14px]"), "{html}");
        assert!(html.contains("bg-beet-text-tertiary"), "{html}");
        assert!(html.contains("opacity-75"), "{html}");
        assert!(!html.contains("0 TRACKS"), "{html}");
    }

    #[test]
    fn sidebar_pinned_seasonal_preserves_preparing_indicator_when_topping_up() {
        use shared::navidrome::ProfilePhase;
        use shared::recommendation::MixPreparationState;

        let mut seasonal = sample_mix("pl-winter", ContextualMixKind::Seasonal);
        seasonal.slug = "winter_holiday".into();
        seasonal.i18n_key = "mix.seasonal.winter_holiday".into();
        seasonal.track_count = 12;
        seasonal.preparation_state = Some(MixPreparationState::Preparing);
        seasonal.preparation_phase = Some(ProfilePhase::Downloading);
        seasonal.preparation_current = Some(2);
        seasonal.preparation_total = Some(5);

        let mut dom = VirtualDom::new_with_props(
            |seasonal: ContextualMixSummary| {
                rsx! {
                    StudioSidebar {
                        active: StudioNavSection::Home,
                        on_navigate: |_| {},
                        pinned_seasonal: Some(seasonal),
                        on_logout: |_| {},
                    }
                }
            },
            seasonal,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("12 TRACKS · Downloading 2/5"), "{html}");
        assert!(html.contains("animate-pulse"), "{html}");
    }

    #[test]
    fn shell_renders_french_and_german_copy_inside_locale_provider() {
        use crate::{Locale, LocaleProvider};

        let render_in = |loc: Locale| {
            let mut dom = VirtualDom::new_with_props(
                |loc: Locale| {
                    rsx! {
                        LocaleProvider {
                            initial_locale: loc,
                            initial_preference: Some(loc),
                            StudioSidebar {
                                active: StudioNavSection::Home,
                                on_navigate: |_| {},
                                playlists: vec![SidebarPlaylistItem {
                                    id: "m1".into(),
                                    name: "Comfort Zone".into(),
                                    song_count: 9,
                                    is_smart: true,
                                    is_offline_pinned: false,
                                    category: PlaylistCategory::Discovery,
                                    is_preparing: false,
                                    is_actively_preparing: false,
                                    is_queued: false,
                                    preparing_label: None,
                                }],
                                on_whats_new: Some(EventHandler::new(|_| {})),
                                on_logout: |_| {},
                            }
                            StudioMobileNav {
                                active: StudioNavSection::Home,
                                on_navigate: |_| {},
                            }
                        }
                    }
                },
                loc,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };

        let fr = render_in(Locale::Fr);
        assert!(fr.contains("Accueil"), "{fr}");
        assert!(fr.contains("Découvrir"), "{fr}");
        assert!(fr.contains("Bibliothèque"), "{fr}");
        assert!(fr.contains("Mix Soulbeet"), "{fr}");
        assert!(fr.contains("Vos Playlists"), "{fr}");
        assert!(fr.contains("Nouveautés"), "{fr}");
        assert!(fr.contains("Déconnexion"), "{fr}");

        let de = render_in(Locale::De);
        assert!(de.contains("Start"), "{de}");
        assert!(de.contains("Entdecken"), "{de}");
        assert!(de.contains("Mediathek"), "{de}");
        assert!(de.contains("Soulbeet-Mixe"), "{de}");
        assert!(de.contains("Deine Playlists"), "{de}");
        assert!(de.contains("Neuigkeiten"), "{de}");
        assert!(de.contains("Abmelden"), "{de}");
    }
}
