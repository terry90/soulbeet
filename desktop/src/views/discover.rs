//! Desktop Studio Discover & Triage View: Pending Discovery queue with 1-click Keep / Drop
//! (5-second Undo via `DesktopStudio`), Seasonal Hero card with real server steering, and
//! Taste DNA populated from `ClientBootstrap` + local SQLite top genres fallback.

use std::collections::HashSet;

use client_core::models::PinTarget;
use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixKind, ContextualMixTrack, CultureSteering,
    SetMixEnabledRequest, UpsertContextualMixRequest, UserCultureProfile,
};
use shared::vibe::{SaveVibeMixRequest, VibeFilter, VibePreviewRequest, VibePreviewResponse};
use ui::i18n::{
    format_mix_prep_status_localized, format_mix_subtitle_localized,
    format_mix_title_by_key_localized, format_mix_title_localized,
    format_mix_window_badge_localized, waiting_for_picks,
};
use ui::soulbeet_i18n::use_locale_signal;
use ui::{
    normalize_mix_slug, use_i18n, use_player, CoverArtMode, DiscoverSubPanel, IconDiscover,
    IconListMusic, IconLoader, IconPlay, IconRefreshCw, IconSettings, LivingMixesStudio, Locale,
    MixSleeveCard, MixSleeveLayout, PlayAMoodPanel, PlayerTrack, SeasonalHeroCard,
    StudioNavSection, TasteDnaBar, TrackRow, TrackRowState, Translator, YourSoundPortraitPanel,
};

fn peek_translator(locale: Option<Signal<Locale>>) -> Translator {
    Translator(locale.map(|s| *s.peek()).unwrap_or(Locale::En))
}

use crate::desktop_state::{
    load_local_top_genres, load_pending_discovery_tracks, load_tracks_for_playlist,
    use_desktop_studio,
};

#[component]
fn DiscoveryHeader(
    discovery_off: bool,
    is_generating: bool,
    syncing: bool,
    offline_only: bool,
    on_refresh: EventHandler<()>,
    on_settings: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "flex flex-wrap items-center justify-between gap-3",
            div {
                h1 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                    "{t.discover_title()}"
                }
                if discovery_off {
                    p { id: "discovery-disabled", class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "{t.discover_desktop_disabled()}"
                    }
                } else {
                    p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                        "{t.discover_desktop_subtitle()}"
                    }
                }
            }
            div { class: "flex items-center gap-2",
                button {
                    r#type: "button",
                    disabled: is_generating || syncing || offline_only || discovery_off,
                    aria_describedby: if discovery_off { Some("discovery-disabled") } else { None },
                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]",
                    onclick: move |_| on_refresh.call(()),
                    IconRefreshCw {
                        size: 14,
                        class: if is_generating || syncing { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                    }
                    span {
                        if is_generating {
                            "{t.discover_refreshing()}"
                        } else if syncing {
                            "{t.discover_syncing()}"
                        } else {
                            "{t.discover_refresh_discovery()}"
                        }
                    }
                }
                button {
                    r#type: "button",
                    class: "inline-flex items-center gap-1.5 h-9 px-3.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors",
                    onclick: move |_| on_settings.call(()),
                    IconSettings { size: 14 }
                    span { "{t.nav_settings()}" }
                }
            }
        }
    }
}

#[component]
pub fn DiscoverView() -> Element {
    let t = use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let offline_only = player.offline_only();
    let sync_st = studio.sync_status.read().clone();
    let is_generating = (studio.discovery_generating)();
    let progress_label = studio.discovery_progress_label.read().clone();
    let progress_pct = (studio.discovery_progress_pct)();
    let refresh_error = studio.discovery_refresh_error.read().clone();
    // The server refuses a refresh when Discovery is off for the account.
    let discovery_off = studio
        .bootstrap
        .read()
        .as_ref()
        .is_some_and(|b| !b.discovery_enabled);
    let mut steering = use_signal(|| CultureSteering::Balanced);

    // Reactive reads INSIDE `use_resource` so triage & genres refresh automatically on sync/curation.
    let pending_res = use_resource(move || {
        let core = studio.core.read().clone();
        let _rev = (studio.library_revision)();
        let offline = player.offline_only();
        async move {
            match core {
                Some(c) => {
                    let tracks = load_pending_discovery_tracks(&c, offline).await;
                    let genres = load_local_top_genres(&c).await;
                    (tracks, genres)
                }
                None => (Vec::new(), Vec::new()),
            }
        }
    });

    let (raw_tracks, local_genres) = pending_res.read().clone().unwrap_or_default();

    let drops_queue = studio.pending_drops.read();
    let kept_set = studio.optimistic_kept.read();
    let visible_tracks: Vec<_> = raw_tracks
        .into_iter()
        .filter(|t| {
            !drops_queue.is_hidden(&t.id)
                && !kept_set.contains(&t.id)
                && !t
                    .discovery_track_id
                    .as_deref()
                    .is_some_and(|did| drops_queue.is_hidden(did) || kept_set.contains(did))
        })
        .collect();
    drop(kept_set);
    drop(drops_queue);

    let playlists = studio.playlists.read().clone();
    let overlaid_mixes = studio.overlaid_contextual_mixes();
    let seasonal_pl = playlists
        .iter()
        .find(|p| p.playlist.kind == "seasonal" && p.playlist.song_count > 0)
        .cloned();
    let preparing_seasonal_mix = if seasonal_pl.is_none() {
        overlaid_mixes
            .iter()
            .find(|m| m.kind == ContextualMixKind::Seasonal && m.is_preparing())
            .cloned()
    } else {
        None
    };
    let hero_seasonal_slug = seasonal_pl
        .as_ref()
        .and_then(|p| p.playlist.slug.as_deref())
        .or_else(|| preparing_seasonal_mix.as_ref().map(|m| m.slug.as_str()))
        .map(normalize_mix_slug);
    let hero_seasonal_pl_id = seasonal_pl.as_ref().map(|p| p.playlist.id.as_str());
    let preparing_mixes: Vec<_> = overlaid_mixes
        .iter()
        .filter(|m| {
            if !m.is_preparing() {
                return false;
            }
            if hero_seasonal_pl_id.is_some()
                && m.navidrome_playlist_id.as_deref() == hero_seasonal_pl_id
            {
                return false;
            }
            if hero_seasonal_slug
                .as_deref()
                .is_some_and(|hs| hs == normalize_mix_slug(&m.slug))
            {
                return false;
            }
            true
        })
        .cloned()
        .collect();
    let waiting =
        !discovery_off && !offline_only && !is_generating && waiting_for_picks(&overlaid_mixes);
    let mut discovery_playlists = playlists
        .iter()
        .filter(|p| p.playlist.kind == "discovery" && p.playlist.song_count > 0);
    let weekly_radar_pl = discovery_playlists.next();
    let mut ready_mixes = overlaid_mixes
        .iter()
        .filter(|m| m.kind == ContextualMixKind::Rolling && m.track_count > 0);
    let first_ready = ready_mixes.next();
    let combined = !visible_tracks.is_empty()
        && (discovery_playlists.next().is_some() || ready_mixes.next().is_some());

    let current_id = player.current_track().map(|t| t.id);
    let is_playing = player.is_playing();

    let boot_culture = studio
        .bootstrap
        .read()
        .as_ref()
        .and_then(|b| b.active_culture_profile.clone());
    let base_ratio = boot_culture
        .as_ref()
        .map(|c| c.local_culture_ratio)
        .unwrap_or(0.45);
    let local_code = boot_culture
        .as_ref()
        .map(|c| c.home_country.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "LOCAL".to_string());
    let effective_ratio = match steering() {
        CultureSteering::MoreLocal => (base_ratio + 0.25).min(0.85),
        CultureSteering::Balanced => base_ratio,
        CultureSteering::MoreInternational => (base_ratio - 0.25).max(0.15),
    };

    let taste_profile = UserCultureProfile {
        home_country: Some(local_code.clone()),
        preferred_languages: boot_culture
            .as_ref()
            .map(|c| c.primary_languages.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| vec!["EN".into()]),
        local_culture_ratio: effective_ratio,
        inferred_area_weights: Vec::new(),
        inferred_local_tags: Vec::new(),
        weather_city: boot_culture.as_ref().and_then(|c| c.weather_city.clone()),
        ..Default::default()
    };

    let active_panel = (studio.discover_panel)();

    rsx! {
        div { class: "p-6 space-y-8 max-w-6xl mx-auto",
            // Discover Header + Inline Discovery Refresh Progress
            header { class: "space-y-3",
                DiscoveryHeader {
                    discovery_off,
                    is_generating,
                    syncing: sync_st.syncing,
                    offline_only,
                    on_refresh: move |_| studio.refresh_discovery(),
                    on_settings: move |_| studio.active_section.set(StudioNavSection::Settings),
                }

                // Sub-navigation strip matching Web (`For You` | `Play a Mood` | `Living Mixes` | `Your Sound`)
                nav {
                    aria_label: "{t.discover_sections_aria()}",
                    class: "flex items-center gap-1.5 overflow-x-auto no-scrollbar pb-0.5",
                    for tab in DiscoverSubPanel::ALL.iter().copied() {
                        {
                            let is_active = active_panel == tab;
                            let tab_cls = if is_active {
                                "inline-flex items-center justify-center min-h-[34px] px-3.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[12.5px] font-semibold whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                            } else {
                                "inline-flex items-center justify-center min-h-[34px] px-3.5 rounded-full bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default text-[12.5px] font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                            };
                            rsx! {
                                button {
                                    key: "ddisc-tab-{tab.label()}",
                                    r#type: "button",
                                    aria_current: if is_active { Some("page") } else { None },
                                    class: "{tab_cls}",
                                    onclick: move |_| studio.discover_panel.set(tab),
                                    "{tab.label_localized(t)}"
                                }
                            }
                        }
                    }
                }

                if is_generating {
                    {
                        let status_label = progress_label
                            .unwrap_or_else(|| t.discover_starting_refresh().to_string());
                        let pct = progress_pct.unwrap_or(8);
                        rsx! {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-accent/30 px-4 py-3 space-y-2",
                                div { class: "flex items-center justify-between gap-3 text-[12px]",
                                    span { class: "inline-flex items-center gap-2 font-medium text-beet-text-primary truncate",
                                        IconLoader { size: 13 }
                                        span { class: "truncate", "{status_label}" }
                                    }
                                    span { class: "tabular-nums-mono text-[11px] font-semibold text-beet-accent-text shrink-0",
                                        "{pct}%"
                                    }
                                }
                                div { class: "h-1.5 w-full rounded-full bg-beet-surface-high overflow-hidden",
                                    div {
                                        class: "h-full rounded-full bg-beet-leaf-solid transition-[width] duration-300",
                                        style: "width: {pct}%;",
                                    }
                                }
                            }
                        }
                    }
                }

                if let Some(ref err) = refresh_error {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2 text-[12px] text-beet-crimson-text",
                        "{err}"
                    }
                }
            }

            if active_panel == DiscoverSubPanel::PlayAMood {
                DesktopPlayAMoodView {}
            } else if active_panel == DiscoverSubPanel::LivingMixes {
                DesktopLivingMixesView {}
            } else if active_panel == DiscoverSubPanel::YourSound {
                DesktopYourSoundView {}
            } else {
                div { class: "space-y-8",
            // Seasonal / Discovery Hero Card (never rendered when empty!)
            if let Some(seasonal) = seasonal_pl {
                {
                    let pl_id = seasonal.playlist.id.clone();
                    let slug = seasonal
                        .playlist
                        .slug
                        .clone()
                        .unwrap_or_else(|| seasonal.playlist.id.clone());
                    let slug_art = slug.clone();
                    let slug_steer = slug.clone();
                    let title = if seasonal.playlist.name.starts_with("Soulbeet: ") {
                        seasonal
                            .playlist
                            .slug
                            .as_deref()
                            .map(|s| format_mix_title_by_key_localized(s, None, None, t))
                            .unwrap_or_else(|| seasonal.playlist.name.clone())
                    } else {
                        seasonal.playlist.name.clone()
                    };
                    let title_play = title.clone();
                    let title_pin = title.clone();
                    let is_pinned = seasonal.is_pinned;
                    let count = u32::try_from(seasonal.playlist.song_count.max(0)).unwrap_or(0);
                    let subtitle = seasonal
                        .playlist
                        .comment
                        .as_deref()
                        .map(str::trim)
                        .filter(|c| {
                            !c.is_empty() && !c.to_ascii_lowercase().starts_with("soulbeet:")
                        })
                        .map(str::to_string)
                        .unwrap_or_else(|| t.discover_seasonal_offline_subtitle().to_string());
                    let pl_id_inspect = seasonal.playlist.id.clone();
                    let slug_play = slug_art.clone();
                    let hero_is_active = player.active_playlist_id().as_deref()
                        == Some(seasonal.playlist.id.as_str())
                        || player
                            .active_mix_slug()
                            .as_deref()
                            .is_some_and(|a| normalize_mix_slug(a) == normalize_mix_slug(&slug_art));
                    let matched_seasonal = overlaid_mixes.iter().find(|m| {
                        m.navidrome_playlist_id.as_deref() == Some(seasonal.playlist.id.as_str())
                            || m.slug.eq_ignore_ascii_case(&slug_art)
                    });
                    let seasonal_prep_label =
                        matched_seasonal.and_then(|m| format_mix_prep_status_localized(m, t));
                    let seasonal_prep_active =
                        matched_seasonal.is_some_and(|m| m.is_actively_preparing());
                    let seasonal_prep_queued = matched_seasonal.is_some_and(|m| m.is_queued());
                    rsx! {
                        div { class: "space-y-2",
                            SeasonalHeroCard {
                                title,
                                subtitle,
                                window_badge: Some(t.discover_seasonal_pack_auto_expires().to_string()),
                                mix_slug: Some(slug_art),
                                track_count: count,
                                local_ratio: effective_ratio,
                                local_label: local_code.clone(),
                                steering: steering(),
                                is_pinned_offline: is_pinned,
                                exclude_from_core_taste: true,
                                is_active: hero_is_active,
                                preparing_label: seasonal_prep_label,
                                preparing_active: seasonal_prep_active,
                                preparing_queued: seasonal_prep_queued,
                                on_play: move |_| {
                                    let pid = pl_id.clone();
                                    let label = title_play.clone();
                                    let mix_slug = slug_play.clone();
                                    if let Some(core) = studio.core.peek().clone() {
                                        spawn(async move {
                                            let tracks = load_tracks_for_playlist(&core, &pid).await;
                                            studio.play_collection_from_source(
                                                player,
                                                tracks,
                                                0,
                                                &label,
                                                Some(mix_slug),
                                                Some(pid),
                                            );
                                        });
                                    }
                                },
                                on_pin_offline: move |_| {
                                    if is_pinned {
                                        studio.unpin_target_offline(
                                            PinTarget::SeasonalPack(slug.clone()),
                                            title_pin.clone(),
                                        );
                                    } else {
                                        studio.pin_target_offline(
                                            PinTarget::SeasonalPack(slug.clone()),
                                            title_pin.clone(),
                                        );
                                    }
                                },
                                on_steer: move |next| {
                                    steering.set(next);
                                    studio.steer_seasonal_pack(slug_steer.clone(), next);
                                },
                            }
                            div { class: "flex justify-end",
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors",
                                    onclick: move |_| studio.open_playlist_detail(pl_id_inspect.clone()),
                                    IconListMusic { size: 13 }
                                    span { "{t.discover_inspect_mix_tracklist()}" }
                                }
                            }
                        }
                    }
                }
            } else if let Some(prep_pack) = preparing_seasonal_mix {
                {
                    let prep_ratio = prep_pack
                        .local_pct
                        .map(|p| f32::from(p) / 100.0)
                        .unwrap_or(effective_ratio);
                    let prep_country = prep_pack
                        .country_code
                        .clone()
                        .unwrap_or_else(|| local_code.clone());
                    let slug_steer = prep_pack.slug.clone();
                    rsx! {
                        SeasonalHeroCard {
                            title: format_mix_title_localized(&prep_pack, t),
                            subtitle: format_mix_subtitle_localized(&prep_pack, t),
                            window_badge: format_mix_window_badge_localized(&prep_pack, t),
                            mix_slug: Some(prep_pack.slug.clone()),
                            track_count: prep_pack.track_count,
                            local_ratio: prep_ratio,
                            local_label: prep_country,
                            steering: prep_pack.steering.unwrap_or(steering()),
                            exclude_from_core_taste: prep_pack.exclude_from_core_taste,
                            preparing_label: format_mix_prep_status_localized(&prep_pack, t),
                            preparing_active: prep_pack.is_actively_preparing(),
                            preparing_queued: prep_pack.is_queued(),
                            on_play: move |_| {},
                            on_steer: move |next| {
                                steering.set(next);
                                studio.steer_seasonal_pack(slug_steer.clone(), next);
                            },
                        }
                    }
                }
            } else if !visible_tracks.is_empty() || weekly_radar_pl.is_some() {
                {
                    let playlist = weekly_radar_pl.map(|p| &p.playlist);
                    let matched_mix = match playlist {
                        Some(pl) => overlaid_mixes.iter().find(|mix| {
                            mix.kind == ContextualMixKind::Rolling
                                && (mix.navidrome_playlist_id.as_deref() == Some(pl.id.as_str())
                                    || pl.slug.as_deref() == Some(mix.slug.as_str()))
                        }),
                        None => first_ready,
                    };
                    let playlist_title = matched_mix
                        .map(|mix| format_mix_title_localized(mix, t))
                        .or_else(|| playlist.map(|pl| pl.name.clone()))
                        .unwrap_or_else(|| t.discover_new_picks_heading().to_string());
                    let title = if combined {
                        t.discover_new_picks_heading().to_string()
                    } else {
                        playlist_title.clone()
                    };
                    let title_play = title.clone();
                    let title_pin = title.clone();
                    let radar_id_inspect = playlist.map(|pl| pl.id.clone());
                    let radar_id = radar_id_inspect.clone().filter(|_| !combined);
                    let slug = matched_mix
                        .map(|mix| mix.slug.clone())
                        .or_else(|| playlist.and_then(|pl| pl.slug.clone()))
                        .filter(|_| !combined);
                    let play_slug = slug.clone();
                    let is_pinned = weekly_radar_pl.is_some_and(|p| p.is_pinned);
                    let tracks_play = visible_tracks.clone();
                    let radar_count = if !visible_tracks.is_empty() {
                        visible_tracks.len() as u32
                    } else {
                        playlist
                            .map(|pl| u32::try_from(pl.song_count.max(0)).unwrap_or(0))
                            .unwrap_or(0)
                    };
                    let radar_is_active = radar_id
                        .as_deref()
                        .is_some_and(|rid| player.active_playlist_id().as_deref() == Some(rid))
                        || player
                            .active_mix_slug()
                            .as_deref()
                            .zip(slug.as_deref())
                            .is_some_and(|(active, current)| normalize_mix_slug(active) == normalize_mix_slug(current));
                    rsx! {
                        div { class: "space-y-2",
                            SeasonalHeroCard {
                                title,
                                subtitle: t.discover_fresh_picks_desktop_subtitle().to_string(),
                                window_badge: Some(t.discover_triage_offline_ready_badge().to_string()),
                                mix_slug: slug,
                                track_count: radar_count,
                                local_ratio: effective_ratio,
                                local_label: local_code.clone(),
                                is_pinned_offline: is_pinned,
                                exclude_from_core_taste: false,
                                is_active: radar_is_active,
                                on_play: move |_| {
                                    let label = title_play.clone();
                                    let source = play_slug.clone();
                                    if !tracks_play.is_empty() {
                                        studio.play_collection_from_source(
                                            player,
                                            tracks_play.clone(),
                                            0,
                                            &label,
                                            source,
                                            radar_id.clone(),
                                        );
                                    } else if let (Some(pid), Some(core)) = (radar_id.clone(), studio.core.peek().clone()) {
                                        spawn(async move {
                                            let tracks = load_tracks_for_playlist(&core, &pid).await;
                                            studio.play_collection_from_source(
                                                player,
                                                tracks,
                                                0,
                                                &label,
                                                source,
                                                Some(pid),
                                            );
                                        });
                                    }
                                },
                                on_pin_offline: move |_| {
                                    let label = title_pin.clone();
                                    if is_pinned {
                                        studio.unpin_target_offline(PinTarget::WeeklyRadar, label);
                                    } else {
                                        studio.pin_target_offline(PinTarget::WeeklyRadar, label);
                                    }
                                },
                            }
                            if let Some(pid) = radar_id_inspect {
                                div { class: "flex justify-end",
                                    button {
                                        r#type: "button",
                                        class: "inline-flex min-w-0 max-w-full items-center gap-1.5 h-8 px-3 rounded-full bg-beet-surface border border-beet-border-subtle hover:border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[12px] font-medium cursor-pointer transition-colors",
                                        title: "{playlist_title}",
                                        onclick: move |_| studio.open_playlist_detail(pid.clone()),
                                        IconListMusic { size: 13 }
                                        span { class: "min-w-0 truncate", "{t.mix_card_open_aria(&playlist_title)}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Live per-playlist Preparing Mixes strip (visible while enabled mixes are queued/filling)
            if !preparing_mixes.is_empty() {
                {
                    let any_active_prep = preparing_mixes.iter().any(|m| m.is_actively_preparing());
                    let any_queued = preparing_mixes.iter().any(|m| m.is_queued());
                    let strip_dot_cls = if any_active_prep {
                        "bg-beet-accent animate-pulse motion-reduce:animate-none"
                    } else if any_queued {
                        "bg-beet-accent"
                    } else {
                        "bg-beet-text-tertiary"
                    };
                    let strip_count_label = if any_active_prep {
                        t.discover_count_in_progress(preparing_mixes.len())
                    } else if any_queued {
                        t.discover_count_queued(preparing_mixes.len())
                    } else {
                        t.discover_count_pending(preparing_mixes.len())
                    };
                    rsx! {
                        section { class: "space-y-3",
                            div { class: "flex flex-wrap items-baseline justify-between gap-2",
                                div { class: "flex items-center gap-2",
                                    span { class: "w-2 h-2 rounded-full {strip_dot_cls} shrink-0" }
                                    h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                        "{t.discover_preparing_mixes()}"
                                    }
                                }
                                span { class: "tabular-nums-mono text-[11px] uppercase tracking-[0.06em] text-beet-text-tertiary",
                                    "{strip_count_label}"
                                }
                            }
                            div { class: "grid grid-cols-2 sm:grid-cols-3 lg:grid-cols-4 gap-3",
                                for (idx, mix) in preparing_mixes.iter().enumerate() {
                                    {
                                        let mix_title = format_mix_title_localized(mix, t);
                                        let idle = !mix.is_actively_preparing() && !mix.is_queued();
                                        let matched_pl_id = mix
                                            .navidrome_playlist_id
                                            .as_deref()
                                            .and_then(|pid| {
                                                playlists
                                                    .iter()
                                                    .find(|p| p.playlist.id == pid)
                                                    .map(|p| p.playlist.id.clone())
                                            });
                                        rsx! {
                                            MixSleeveCard {
                                                key: "desk-prep-{idx}-{mix.slug}",
                                                mix: mix.clone(),
                                                layout: MixSleeveLayout::Square,
                                                id_prefix: format!("desk-prep-{idx}"),
                                                on_play: move |_| {
                                                    if let Some(ref pid) = matched_pl_id {
                                                        studio.open_playlist_detail(pid.clone());
                                                    } else if idle {
                                                        studio.show_notice(t.mix_prep_awaiting_first_fill_desc().to_string());
                                                    } else {
                                                        studio.show_notice(t.mix_prep_still_preparing_notice(&mix_title));
                                                    }
                                                },
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Pending Discovery Triage Queue
            section { class: "space-y-3",
                div { class: "flex items-center justify-between gap-3",
                    div {
                        h3 { class: "text-[17px] font-semibold tracking-[-0.015em] text-beet-text-primary flex items-center gap-2",
                            IconDiscover { size: 16, class: "text-beet-accent-text".to_string() }
                            span { "{t.discover_new_picks_heading()}" }
                        }
                        p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                            "{t.discover_triage_shortcuts_hint()}"
                        }
                    }
                    if !visible_tracks.is_empty() {
                        {
                            let play_all = visible_tracks.clone();
                            rsx! {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 cursor-pointer",
                                    onclick: move |_| studio.play_collection(player, play_all.clone(), 0, t.discover_new_picks_heading()),
                                    IconPlay { size: 13, filled: true }
                                    span { "{t.discover_triage_all_count(visible_tracks.len())}" }
                                }
                            }
                        }
                    }
                }

                if visible_tracks.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-2",
                        p { class: "text-[14px] font-medium text-beet-text-secondary",
                            if waiting { "{t.mix_prep_awaiting_first_fill()}" } else { "{t.discover_desktop_all_caught_up()}" }
                        }
                        if waiting {
                            p { class: "text-[12px] text-beet-text-tertiary",
                                "{t.mix_prep_awaiting_first_fill_desc()}"
                            }
                        }
                    }
                } else {
                    div { class: "space-y-1", role: "list", aria_label: "{t.discover_triage_queue_aria()}",
                        for (idx, track) in visible_tracks.iter().enumerate() {
                            {
                                let queue_all = visible_tracks.clone();
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_rate = track.clone();
                                let t_inspect = track.clone();
                                let row_playing = current_id.as_deref() == Some(track.id.as_str()) && is_playing;
                                let row_state = if offline_only && !track.is_offline_cached {
                                    TrackRowState::OfflineUnavailable
                                } else {
                                    TrackRowState::PendingDiscovery {
                                        days_remaining: track.days_remaining,
                                        reason_label: track.reason_label.clone(),
                                        rating: track.rating,
                                    }
                                };
                                rsx! {
                                    TrackRow {
                                        key: "disc-{track.id}",
                                        title: track.title.clone(),
                                        artist: track.artist.clone(),
                                        album: track.album.clone(),
                                        cover_art_url: track.cover_art_url.clone(),
                                        duration_secs: track.duration_secs,
                                        codec_badge: track.codec_badge.clone(),
                                        is_playing: row_playing,
                                        state: row_state,
                                        on_play: move |_| player.play_queue(queue_all.clone(), idx),
                                        on_keep: move |_| studio.keep_track(player, t_keep.clone()),
                                        on_drop: move |_| studio.drop_track(player, t_drop.clone()),
                                        on_rate: move |r| studio.rate_track(player, t_rate.clone(), r),
                                        on_inspect: move |_| studio.inspect_track(t_inspect.clone()),
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Taste DNA Bar (populated from ClientBootstrap + local SQLite top genres)
            TasteDnaBar {
                profile: taste_profile,
                top_genres: local_genres,
            }
                }
            }
        }
    }
}

#[component]
fn DesktopPlayAMoodView() -> Element {
    let locale = use_locale_signal();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let server = studio.server;
    let offline_only = player.offline_only() || server.read().offline_only;

    let mut caps_tick = use_signal(|| 0u64);
    let caps_res = use_resource(move || {
        let _ = caps_tick();
        let t = Translator(locale.map(|s| s()).unwrap_or(Locale::En));
        let server = server();
        let offline = player.offline_only() || server.offline_only;
        let client = studio.http_client();
        async move {
            if offline {
                return Err(t.discover_offline_only_active().to_string());
            }
            let Some(base) = server.base_url else {
                return Err(t.discover_connect_server_mood().to_string());
            };
            crate::vibe_api::fetch_vibe_capabilities(&client, &base, server.auth.as_ref()).await
        }
    });

    let mut filter = use_signal(|| {
        studio
            .vibe_initial_filter
            .peek()
            .clone()
            .unwrap_or_default()
    });
    let mut preview = use_signal(|| None::<VibePreviewResponse>);
    let mut preview_loading = use_signal(|| false);
    let mut preview_error = use_signal(|| None::<String>);
    let mut preview_req_id = use_signal(|| 0u64);
    let mut playing_now = use_signal(|| false);
    let mut saving_mix = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let mut save_success_tick = use_signal(|| 0u64);

    use_effect(move || {
        if let Some(incoming) = (studio.vibe_initial_filter)() {
            studio.vibe_initial_filter.set(None);
            filter.set(incoming);
        }
    });

    use_effect(move || {
        let current_filter = filter();
        let server = server();
        let offline = player.offline_only() || server.offline_only;
        if offline {
            preview_loading.set(false);
            return;
        }
        let Some(base) = server.base_url else {
            preview_loading.set(false);
            return;
        };
        let auth = server.auth;
        let client = studio.http_client();
        let next_req = preview_req_id.peek().wrapping_add(1);
        preview_req_id.set(next_req);
        preview_loading.set(true);
        preview_error.set(None);

        spawn(async move {
            ui::sleep_ms(140).await;
            if *preview_req_id.peek() != next_req {
                return;
            }
            let req = VibePreviewRequest {
                filter: current_filter,
                limit: Some(6),
                shuffle_seed: None,
            };
            let res = crate::vibe_api::fetch_vibe_preview(&client, &base, auth.as_ref(), &req).await;
            if *preview_req_id.peek() != next_req {
                return;
            }
            match res {
                Ok(resp) => {
                    preview.set(Some(resp));
                    preview_error.set(None);
                }
                Err(err) => {
                    preview_error.set(Some(err));
                }
            }
            preview_loading.set(false);
        });
    });

    let caps_guard = caps_res.read();
    let (capabilities, capabilities_loading, capabilities_error) = match &*caps_guard {
        None => (None, true, None),
        Some(Ok(c)) => (Some(c.clone()), false, None),
        Some(Err(e)) => (None, false, Some(e.clone())),
    };
    drop(caps_guard);

    let editing_mix = (studio.vibe_editing_mix)();

    let on_play_now = move |active_filter: VibeFilter| {
        if *playing_now.peek() {
            return;
        }
        let cfg = studio.config.peek().clone();
        if cfg.offline_only || player.offline_only() {
            studio.status_toast.set(Some(
                peek_translator(locale)
                    .discover_offline_mood_toast()
                    .into(),
            ));
            return;
        }
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = studio.http_client();
        let core_opt = studio.core.peek().clone();
        playing_now.set(true);
        spawn(async move {
            let seed = chrono::Utc::now().timestamp_millis().unsigned_abs();
            let req = VibePreviewRequest {
                filter: active_filter,
                limit: Some(50),
                shuffle_seed: Some(seed),
            };
            match crate::vibe_api::fetch_vibe_preview(&client, &base, auth.as_ref(), &req).await {
                Ok(resp) => {
                    let cached_ids: HashSet<String> = if let Some(ref core) = core_opt {
                        core.list_offline_tracks()
                            .await
                            .unwrap_or_default()
                            .into_iter()
                            .map(|e| e.track_id)
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    let tracks: Vec<PlayerTrack> = resp
                        .tracks
                        .iter()
                        .map(|t| {
                            crate::vibe_api::contextual_track_to_desktop_player_track(t, &cached_ids)
                        })
                        .collect();
                    let t = peek_translator(locale);
                    if tracks.is_empty() {
                        studio
                            .status_toast
                            .set(Some(t.discover_no_mood_matches_toast().into()));
                    } else {
                        let count = tracks.len();
                        let label = if resp.generated_title.trim().is_empty() {
                            t.discover_mood_mix_fallback().to_string()
                        } else {
                            resp.generated_title
                        };
                        player.play_queue(tracks, 0);
                        studio
                            .status_toast
                            .set(Some(t.discover_playing_mood_toast(count as u64, &label)));
                    }
                }
                Err(err) => {
                    studio.status_toast.set(Some(
                        peek_translator(locale).discover_start_mix_failed(&err),
                    ));
                }
            }
            playing_now.set(false);
        });
    };

    let on_play_preview_track = move |track: ContextualMixTrack| {
        let core_opt = studio.core.peek().clone();
        spawn(async move {
            let cached_ids: HashSet<String> = if let Some(ref core) = core_opt {
                core.list_offline_tracks()
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| e.track_id)
                    .collect()
            } else {
                HashSet::new()
            };
            let pt = crate::vibe_api::contextual_track_to_desktop_player_track(&track, &cached_ids);
            player.play_track(pt);
        });
    };

    let on_save_living_mix = move |req: SaveVibeMixRequest| {
        if *saving_mix.peek() {
            return;
        }
        let cfg = studio.config.peek().clone();
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            save_error.set(Some(
                peek_translator(locale)
                    .discover_connect_server_first()
                    .into(),
            ));
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = studio.http_client();
        saving_mix.set(true);
        save_error.set(None);
        spawn(async move {
            match crate::vibe_api::save_vibe_as_living_mix(&client, &base, auth.as_ref(), &req).await {
                Ok(def) => {
                    let name = def.custom_name.clone().unwrap_or_else(|| def.slug.clone());
                    studio.vibe_editing_mix.set(None);
                    studio.refresh_contextual_mixes_after_mutation();
                    let next = save_success_tick.peek().wrapping_add(1);
                    save_success_tick.set(next);
                    studio.status_toast.set(Some(
                        peek_translator(locale).discover_saved_living_mix_toast(&name),
                    ));
                }
                Err(err) => {
                    save_error.set(Some(err));
                }
            }
            saving_mix.set(false);
        });
    };

    rsx! {
        PlayAMoodPanel {
            capabilities,
            capabilities_loading,
            capabilities_error,
            filter: filter(),
            editing_mix,
            preview: preview(),
            preview_loading: preview_loading(),
            preview_error: preview_error(),
            playing_now: playing_now(),
            saving_mix: saving_mix(),
            save_error: save_error(),
            save_success_tick: save_success_tick(),
            offline_mode: offline_only,
            cover_mode: CoverArtMode::Desktop,
            on_filter_change: move |next| filter.set(next),
            on_play_now,
            on_play_preview_track,
            on_save_living_mix,
            on_retry_capabilities: move |_| caps_tick += 1,
            on_clear_editing_mix: Some(EventHandler::new(move |_| {
                studio.vibe_editing_mix.set(None);
            })),
        }
    }
}

#[component]
fn DesktopLivingMixesView() -> Element {
    let locale = use_locale_signal();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let server = studio.server;
    let offline_only = player.offline_only() || server.read().offline_only;

    let mut refresh_tick = use_signal(|| 0u64);
    let mut local_defs = use_signal(|| None::<Vec<ContextualMixDefinition>>);
    let mut toggling_slug = use_signal(|| None::<String>);
    let mut mutating = use_signal(|| false);
    let mut mutation_error = use_signal(|| None::<String>);
    let mut mutation_success_tick = use_signal(|| 0u64);

    let defs_res = use_resource(move || {
        let _ = refresh_tick();
        let _ = (studio.library_revision)();
        let t = Translator(locale.map(|s| s()).unwrap_or(Locale::En));
        let server = server();
        let offline = player.offline_only() || server.offline_only;
        let client = studio.http_client();
        async move {
            if offline {
                return Err(t.discover_offline_only_active().to_string());
            }
            let Some(base) = server.base_url else {
                return Err(t.discover_connect_server_mixes().to_string());
            };
            crate::vibe_api::fetch_mix_definitions(&client, &base, server.auth.as_ref()).await
        }
    });

    use_effect(move || {
        if let Some(Ok(list)) = defs_res.read().as_ref() {
            local_defs.set(Some(list.clone()));
        }
    });

    let guard = defs_res.read();
    let (definitions, loading, error) = match (&*local_defs.read(), &*guard) {
        (Some(list), _) => (list.clone(), false, None),
        (None, None) => (Vec::new(), true, None),
        (None, Some(Ok(list))) => (list.clone(), false, None),
        (None, Some(Err(e))) => (Vec::new(), false, Some(e.clone())),
    };
    drop(guard);

    let boot = studio.bootstrap.read();
    let is_admin = boot.as_ref().is_some_and(|b| b.is_admin);
    let current_user_id = boot.as_ref().map(|b| b.user_id.clone());
    drop(boot);

    let on_toggle_enabled = move |(slug, enabled): (String, bool)| {
        if toggling_slug.peek().is_some() {
            return;
        }
        let cfg = studio.config.peek().clone();
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = studio.http_client();
        toggling_slug.set(Some(slug.clone()));
        mutation_error.set(None);
        spawn(async move {
            let req = SetMixEnabledRequest {
                slug: slug.clone(),
                enabled,
            };
            match crate::vibe_api::set_mix_enabled(&client, &base, auth.as_ref(), &req).await {
                Ok(updated) => {
                    if let Some(ref mut list) = *local_defs.write() {
                        if let Some(slot) = list.iter_mut().find(|d| d.slug == updated.slug) {
                            *slot = updated.clone();
                        }
                    }
                    studio.refresh_contextual_mixes_after_mutation();
                    let t = peek_translator(locale);
                    studio.status_toast.set(Some(if enabled {
                        t.discover_living_mix_enabled_toast().into()
                    } else {
                        t.discover_living_mix_muted_toast().into()
                    }));
                }
                Err(err) => {
                    mutation_error.set(Some(err));
                }
            }
            toggling_slug.set(None);
        });
    };

    let on_upsert_definition = move |req: UpsertContextualMixRequest| {
        if *mutating.peek() {
            return;
        }
        let cfg = studio.config.peek().clone();
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            mutation_error.set(Some(
                peek_translator(locale)
                    .discover_connect_server_first()
                    .into(),
            ));
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = studio.http_client();
        mutating.set(true);
        mutation_error.set(None);
        spawn(async move {
            match crate::vibe_api::upsert_mix_definition(&client, &base, auth.as_ref(), &req).await
            {
                Ok(saved) => {
                    let name = saved.custom_name.clone().unwrap_or_else(|| saved.slug.clone());
                    let next = mutation_success_tick.peek().wrapping_add(1);
                    mutation_success_tick.set(next);
                    refresh_tick += 1;
                    studio.refresh_contextual_mixes_after_mutation();
                    studio.status_toast.set(Some(
                        peek_translator(locale).discover_saved_living_mix_toast(&name),
                    ));
                }
                Err(err) => {
                    mutation_error.set(Some(err));
                }
            }
            mutating.set(false);
        });
    };

    let on_delete_definition = move |slug: String| {
        if *mutating.peek() {
            return;
        }
        let cfg = studio.config.peek().clone();
        let Some(base) = cfg
            .soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let auth = cfg.soulbeet_auth();
        let client = studio.http_client();
        mutating.set(true);
        mutation_error.set(None);
        spawn(async move {
            match crate::vibe_api::delete_mix_definition(&client, &base, auth.as_ref(), &slug)
                .await
            {
                Ok(()) => {
                    if let Some(ref mut list) = *local_defs.write() {
                        list.retain(|d| d.slug != slug);
                    }
                    let next = mutation_success_tick.peek().wrapping_add(1);
                    mutation_success_tick.set(next);
                    refresh_tick += 1;
                    studio.refresh_contextual_mixes_after_mutation();
                    studio.status_toast.set(Some(
                        peek_translator(locale)
                            .discover_living_mix_removed_toast()
                            .into(),
                    ));
                }
                Err(err) => {
                    mutation_error.set(Some(err));
                }
            }
            mutating.set(false);
        });
    };

    rsx! {
        LivingMixesStudio {
            definitions,
            loading,
            error,
            is_admin,
            current_user_id,
            offline_mode: offline_only,
            toggling_slug: toggling_slug(),
            mutating: mutating(),
            mutation_error: mutation_error(),
            mutation_success_tick: mutation_success_tick(),
            on_toggle_enabled,
            on_play_mix: move |slug| studio.play_contextual_mix_by_slug(player, slug),
            on_tune_in_mixer: move |(def, filter)| {
                studio.vibe_editing_mix.set(Some(def));
                studio.vibe_initial_filter.set(Some(filter));
                studio.discover_panel.set(DiscoverSubPanel::PlayAMood);
            },
            on_upsert_definition,
            on_delete_definition,
            on_new_in_mixer: move |_| {
                studio.vibe_editing_mix.set(None);
                studio.vibe_initial_filter.set(Some(VibeFilter::default()));
                studio.discover_panel.set(DiscoverSubPanel::PlayAMood);
            },
            on_retry: move |_| refresh_tick += 1,
        }
    }
}

#[component]
fn DesktopYourSoundView() -> Element {
    let locale = use_locale_signal();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let server = studio.server;
    let offline_only = player.offline_only() || server.read().offline_only;

    let mut refresh_tick = use_signal(|| 0u64);
    let portrait_res = use_resource(move || {
        let _ = refresh_tick();
        let t = Translator(locale.map(|s| s()).unwrap_or(Locale::En));
        let server = server();
        let offline = player.offline_only() || server.offline_only;
        let client = studio.http_client();
        async move {
            if offline {
                return Err(t.discover_offline_only_active().to_string());
            }
            let Some(base) = server.base_url else {
                return Err(t.discover_connect_server_sound().to_string());
            };
            crate::vibe_api::fetch_your_sound_portrait(&client, &base, server.auth.as_ref()).await
        }
    });

    let guard = portrait_res.read();
    let (portrait, loading, error) = match &*guard {
        None => (None, true, None),
        Some(Ok(p)) => (Some(p.clone()), false, None),
        Some(Err(e)) => (None, false, Some(e.clone())),
    };
    drop(guard);

    rsx! {
        YourSoundPortraitPanel {
            portrait,
            loading,
            error,
            offline_mode: offline_only,
            cover_mode: CoverArtMode::Desktop,
            on_retry: move |_| refresh_tick += 1,
            on_open_play_a_mood: move |filter| {
                studio.vibe_editing_mix.set(None);
                studio.vibe_initial_filter.set(Some(filter));
                studio.discover_panel.set(DiscoverSubPanel::PlayAMood);
            },
            on_click_artist: Some(EventHandler::new(move |artist: String| {
                studio.open_artist_by_name(artist);
            })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_header_explains_why_refresh_is_disabled() {
        for (locale, off) in [
            (Locale::En, false),
            (Locale::En, true),
            (Locale::Fr, true),
            (Locale::De, true),
            (Locale::Es, true),
            (Locale::Ru, true),
        ] {
            let mut dom = VirtualDom::new_with_props(
                |(locale, off): (Locale, bool)| {
                    soulbeet_i18n::use_provide_i18n(locale);
                    rsx! {
                        DiscoveryHeader {
                            discovery_off: off,
                            is_generating: false,
                            syncing: false,
                            offline_only: false,
                            on_refresh: |_| {},
                            on_settings: |_| {},
                        }
                    }
                },
                (locale, off),
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            let button = html.split_once("<button").unwrap().1;
            let button = button.split_once('>').unwrap().0;
            assert_eq!(button.contains(" disabled="), off, "{html}");
            assert_eq!(
                button.contains(r#"aria-describedby="discovery-disabled""#),
                off
            );
            assert_eq!(html.contains(r#"id="discovery-disabled""#), off);
            let t = Translator(locale);
            let reason = t.discover_desktop_disabled();
            assert!(reason.contains(t.settings_tab_discovery()));
            assert_eq!(
                html.replace("&#38;", "&").replace("&#39;", "'").contains(reason),
                off,
                "{locale:?}"
            );
        }
    }
}
