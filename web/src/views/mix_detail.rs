//! Dedicated Mix Detail route (`/mix/:slug`): procedural sleeve header, Play, Shuffle,
//! Refresh Mix, Save as Playlist, Seasonal Culture Steering pills, and full TrackRow list.

use dioxus::prelude::*;
use shared::navidrome::ProfilePhase;
use shared::recommendation::{
    ContextualMixKind, ContextualMixPlaylist, CultureSteering, SteerSeasonalPackRequest,
};
use ui::{
    format_duration, format_mix_sleeve_tag, format_mix_subtitle, format_mix_title, friendly_error,
    mix_sleeve_theme, render_mix_sleeve_stage, restore_focus_to_trigger, use_player, IconListPlus,
    IconMoreHorizontal, IconPlay, IconRefreshCw, IconShuffle, MenuTriggerRef, MixSleeveLayout,
    PlayerTrack, StudioMenu, TrackRow, TrackRowState,
};

use super::detail_views::{DetailBackPill, DetailPageSkeleton};
use crate::auth::use_auth;
use crate::web_player::{is_player_track_hidden_by_pending_drop, use_studio};
use crate::Route;

#[component]
pub fn MixDetailPage(slug: String) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut target_slug = use_signal(|| slug.clone());
    let route_just_changed = *target_slug.peek() != slug;
    if route_just_changed {
        target_slug.set(slug.clone());
    }

    let mut playlist = use_signal(|| None::<ContextualMixPlaylist>);
    let mut loading = use_signal(|| true);
    let mut last_loaded_slug = use_signal(|| None::<String>);
    let mut refreshing = use_signal(|| false);
    let mut steering_busy = use_signal(|| false);
    let mut mix_menu_open = use_signal(|| false);
    let mut mix_menu_trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let mut error = use_signal(|| None::<String>);
    let mut req_id = use_signal(|| 0u64);
    let mut reload_tick = use_signal(|| 0u64);
    let mut last_seen_mix_refresh_tick = use_signal(|| *studio.mix_refresh_tick.peek());
    let mut last_observed_summary_count = use_signal(|| {
        let target = target_slug.peek().clone();
        studio
            .contextual_mixes
            .peek()
            .iter()
            .find(|m| m.slug == target)
            .map(|m| (target, m.track_count))
    });

    use_effect(move || {
        let target = target_slug();
        let _tick = reload_tick();
        if last_loaded_slug.peek().as_deref() != Some(target.as_str()) {
            last_loaded_slug.set(Some(target.clone()));
        }
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        mix_menu_open.set(false);
        playlist.set(None);
        error.set(None);
        refreshing.set(false);
        steering_busy.set(false);
        loading.set(true);
        spawn(async move {
            match auth
                .call(api::get_contextual_mix_playlist(target.clone(), Some(false)))
                .await
            {
                Ok(data) => {
                    if *req_id.peek() == next_req {
                        let summary = data.summary.clone();
                        playlist.set(Some(data));
                        loading.set(false);
                        {
                            let mut mixes = studio.contextual_mixes.write();
                            if let Some(slot) = mixes.iter_mut().find(|m| m.slug == target) {
                                *slot = summary;
                            }
                        }
                    }
                }
                Err(err) => {
                    if *req_id.peek() == next_req {
                        error.set(Some(friendly_error(&err)));
                        loading.set(false);
                    }
                }
            }
        });
    });

    // Silently refresh when a pending or permanent drop commits so the tracklist, track
    // count, and any server-side auto-refilled tracks update without a loading flash or
    // manual reload.
    use_effect(move || {
        let tick = (studio.mix_refresh_tick)();
        let prev_tick = *last_seen_mix_refresh_tick.peek();
        if tick == prev_tick {
            return;
        }
        last_seen_mix_refresh_tick.set(tick);

        // Immediately prune committed drops from the local playlist snapshot so unhiding
        // them in `pending_drops` never flashes a dropped row back before refetch returns.
        let committed: Vec<(String, Option<String>)> = studio
            .committed_drops
            .peek()
            .iter()
            .filter(|(entry_tick, _, _)| *entry_tick > prev_tick && *entry_tick <= tick)
            .map(|(_, song_id, disc_id)| (song_id.clone(), disc_id.clone()))
            .collect();
        if !committed.is_empty() {
            if let Some(pl) = playlist.write().as_mut() {
                let before = pl.tracks.len();
                pl.tracks.retain(|t| {
                    !committed.iter().any(|(song_id, disc_id)| {
                        let match_song = !song_id.is_empty() && t.song_id == *song_id;
                        let match_disc = disc_id
                            .as_deref()
                            .filter(|d| !d.is_empty())
                            .is_some_and(|did| t.discovery_track_id.as_deref() == Some(did));
                        match_song || match_disc
                    })
                });
                if pl.tracks.len() != before {
                    pl.summary.track_count = pl.tracks.len() as u32;
                }
            }
        }

        let target = target_slug.peek().clone();
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        refreshing.set(false);
        steering_busy.set(false);
        spawn(async move {
            if let Ok(data) = auth
                .call(api::get_contextual_mix_playlist(target.clone(), Some(false)))
                .await
            {
                if *req_id.peek() == next_req && *target_slug.peek() == target {
                    let summary = data.summary.clone();
                    playlist.set(Some(data));
                    loading.set(false);
                    {
                        let mut mixes = studio.contextual_mixes.write();
                        if let Some(slot) = mixes.iter_mut().find(|m| m.slug == target) {
                            *slot = summary;
                        }
                    }
                }
            }
        });
    });

    // Silently revalidate in-place whenever `studio.mixes_rev` advances (e.g. seasonal refill,
    // curation, or clock/weather boundary) without flashing skeletons or polling loops.
    let mut last_seen_mixes_rev = use_signal(|| *studio.mixes_rev.peek());
    use_effect(move || {
        let rev = (studio.mixes_rev)();
        if *last_seen_mixes_rev.peek() == rev {
            return;
        }
        last_seen_mixes_rev.set(rev);
        if *loading.peek() || *refreshing.peek() || *steering_busy.peek() || playlist.peek().is_none()
        {
            return;
        }
        let target = target_slug.peek().clone();
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        spawn(async move {
            if let Ok(data) = auth
                .call(api::get_contextual_mix_playlist(target.clone(), Some(false)))
                .await
            {
                if *req_id.peek() == next_req && *target_slug.peek() == target {
                    let unchanged = playlist.peek().as_ref().is_some_and(|cur| {
                        cur.summary.same_display_content(&data.summary)
                            && cur.tracks == data.tracks
                    });
                    if !unchanged {
                        playlist.set(Some(data));
                    }
                }
            }
        });
    });

    // React when root-scoped `contextual_mixes` reports an updated track count for this
    // slug (for example after a background discovery generation or auto-refill completes).
    use_effect(move || {
        let target = target_slug();
        let summary_count = studio
            .contextual_mixes
            .read()
            .iter()
            .find(|m| m.slug == target)
            .map(|m| m.track_count);
        let Some(next_count) = summary_count else {
            return;
        };
        let next_key = (target.clone(), next_count);
        if *last_observed_summary_count.peek() == Some(next_key.clone()) {
            return;
        }
        last_observed_summary_count.set(Some(next_key));
        let loaded_count = playlist
            .peek()
            .as_ref()
            .filter(|pl| pl.summary.slug == target)
            .map(|pl| pl.summary.track_count);
        if loaded_count.is_some_and(|cur| cur != next_count)
            && !*loading.peek()
            && !*refreshing.peek()
            && !*steering_busy.peek()
        {
            let next_req = req_id.peek().wrapping_add(1);
            req_id.set(next_req);
            spawn(async move {
                if let Ok(data) = auth
                    .call(api::get_contextual_mix_playlist(target.clone(), Some(false)))
                    .await
                {
                    if *req_id.peek() == next_req && *target_slug.peek() == target {
                        playlist.set(Some(data));
                    }
                }
            });
        }
    });

    let handle_refresh = move |_| {
        if refreshing() {
            return;
        }
        let target = target_slug.peek().clone();
        let next_req = req_id.peek().wrapping_add(1);
        req_id.set(next_req);
        refreshing.set(true);
        steering_busy.set(false);
        error.set(None);
        spawn(async move {
            match auth.call(api::refresh_contextual_mix(target.clone())).await {
                Ok(data) => {
                    if *req_id.peek() == next_req {
                        let summary = data.summary.clone();
                        playlist.set(Some(data));
                        studio.show_toast("Mix refreshed");
                        refreshing.set(false);
                        {
                            let mut mixes = studio.contextual_mixes.write();
                            if let Some(slot) = mixes.iter_mut().find(|m| m.slug == target) {
                                *slot = summary;
                            }
                        }
                    }
                }
                Err(err) => {
                    if *req_id.peek() == next_req {
                        studio.show_toast(format!("Refresh failed: {}", friendly_error(&err)));
                        refreshing.set(false);
                    }
                }
            }
        });
    };

    let offline_only = player.offline_only();
    let culture = studio.culture_profile.read().clone();
    let local_code = culture
        .effective_country()
        .unwrap_or("LOCAL")
        .to_ascii_uppercase();

    let is_stale = route_just_changed || last_loaded_slug.read().as_deref() != Some(slug.as_str());

    rsx! {
        div { class: "space-y-6",
            // Back bar
            div { class: "flex items-center justify-between gap-2",
                DetailBackPill {
                    fallback_route: Some(Route::DiscoverPage {}),
                    fallback_label: Some("Discover"),
                }
            }

            if is_stale || loading() {
                DetailPageSkeleton { label: "Loading mix tracklist".to_string() }
            } else if let Some(err) = error() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center space-y-3",
                    p { class: "text-[14px] font-semibold text-beet-text-primary",
                        "Could not load mix"
                    }
                    p { class: "text-[13px] text-beet-text-secondary", "{err}" }
                    button {
                        r#type: "button",
                        class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer",
                        onclick: move |_| {
                            error.set(None);
                            loading.set(true);
                            reload_tick += 1;
                        },
                        IconRefreshCw { size: 14 }
                        span { "Try Again" }
                    }
                }
            } else if let Some(data) = playlist.read().clone() {
                {
                    let live_progress = studio.discovery_progress.read().clone();
                    let summary =
                        ui::overlay_single_mix_preparation(&data.summary, live_progress.as_ref());
                    let summary = &summary;
                    let is_preparing = summary.is_preparing();
                    let is_active_prep = summary.is_actively_preparing();
                    let is_queued = summary.is_queued();
                    let prep_status = summary.preparation_status_label();
                    let (prep_pill_cls, prep_dot_cls, prep_meta_cls) = if is_active_prep {
                        (
                            "border-beet-accent/40 text-beet-text-primary",
                            "bg-beet-accent animate-pulse motion-reduce:animate-none",
                            "text-beet-accent-text",
                        )
                    } else if is_queued {
                        (
                            "border-beet-accent/30 text-beet-text-primary",
                            "bg-beet-accent",
                            "text-beet-accent-text",
                        )
                    } else {
                        (
                            "border-beet-border-default text-beet-text-secondary",
                            "bg-beet-text-tertiary",
                            "text-beet-text-secondary",
                        )
                    };
                    let theme = mix_sleeve_theme(&summary.slug);
                    let title = format_mix_title(summary);
                    let subtitle = format_mix_subtitle(summary);
                    let tag = format_mix_sleeve_tag(summary);
                    let pending_drops = studio.pending_drops.read();
                    let committed_drops = studio.committed_drops.read();
                    let tracks: Vec<PlayerTrack> = data
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_contextual(t))
                        .filter(|t| {
                            !is_player_track_hidden_by_pending_drop(&pending_drops, t)
                                && !committed_drops.iter().any(|(_, song_id, disc_id)| {
                                    (!song_id.is_empty() && t.id == *song_id)
                                        || disc_id.as_deref().is_some_and(|did| {
                                            !did.is_empty()
                                                && t.discovery_track_id.as_deref() == Some(did)
                                        })
                                })
                        })
                        .collect();
                    drop(committed_drops);
                    drop(pending_drops);
                    let playable_ids: Vec<String> = tracks
                        .iter()
                        .map(|t| t.id.clone())
                        .filter(|id| !id.trim().is_empty())
                        .collect();
                    let total_secs: u32 = tracks.iter().filter_map(|t| t.duration_secs).sum();
                    let track_count = tracks.len();
                    let tracks_for_play = tracks.clone();
                    let tracks_for_shuffle = tracks.clone();
                    let slug_for_play = summary.slug.clone();
                    let slug_for_shuffle = summary.slug.clone();
                    let slug_for_rows = summary.slug.clone();
                    let save_title = title.clone();
                    let save_ids = playable_ids.clone();
                    let is_seasonal = summary.kind == ContextualMixKind::Seasonal;
                    let cur_steering = summary.steering.unwrap_or(CultureSteering::Balanced);
                    let country_code = summary
                        .country_code
                        .clone()
                        .unwrap_or_else(|| local_code.clone())
                        .to_ascii_uppercase();
                    let more_local = if country_code.is_empty() || country_code == "LOCAL" {
                        "More Local".to_string()
                    } else {
                        format!("More {country_code}")
                    };
                    let steering_opts = [
                        (CultureSteering::MoreLocal, more_local),
                        (CultureSteering::Balanced, "Balanced".to_string()),
                        (CultureSteering::MoreInternational, "More Intl".to_string()),
                    ];

                    rsx! {
                        // Mix Header Card: full-bleed procedural graphic backdrop without redundant square badge
                        section {
                            class: "relative rounded-[16px] border p-5 sm:p-7",
                            style: "background:{theme.background};border-color:{theme.border};",
                            div {
                                class: "absolute inset-0 overflow-hidden rounded-[16px] pointer-events-none",
                                aria_hidden: "true",
                                {render_mix_sleeve_stage(
                                    &summary.slug,
                                    &format!("mix-hdr-{}", summary.slug),
                                    MixSleeveLayout::Wide,
                                    true,
                                    false,
                                )}
                                div {
                                    class: "absolute inset-0",
                                    style: "background:linear-gradient(95deg, color-mix(in srgb, var(--beet-canvas) 84%, transparent) 0%, color-mix(in srgb, var(--beet-canvas) 54%, transparent) 58%, color-mix(in srgb, var(--beet-canvas) 10%, transparent) 100%);",
                                }
                            }

                            div { class: "relative flex-1 min-w-0 space-y-3",
                                div { class: "flex items-center gap-1.5 flex-wrap",
                                    span {
                                        class: "inline-flex items-center px-2.5 py-0.5 rounded-full border tabular-nums-mono text-[10px] font-semibold uppercase tracking-wider",
                                        style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                                        "{tag}"
                                    }
                                    if let Some(ref status_label) = prep_status {
                                        span { class: "inline-flex items-center gap-1.5 min-w-0 max-w-full px-2.5 py-0.5 rounded-full bg-black/55 backdrop-blur-sm border {prep_pill_cls} tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em]",
                                            span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                                            span { class: "truncate", "{status_label}" }
                                        }
                                    }
                                }
                                div { class: "space-y-1",
                                    h1 { class: "text-2xl sm:text-[32px] font-bold tracking-[-0.025em] leading-[1.12] text-beet-text-primary",
                                        "{title}"
                                    }
                                    p { class: "text-[14px] text-beet-text-secondary max-w-2xl",
                                        "{subtitle}"
                                    }
                                }
                                div { class: "flex flex-wrap items-center gap-2 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    if track_count == 0 && is_preparing {
                                        span { class: "{prep_meta_cls} font-medium",
                                            if is_active_prep {
                                                if let (Some(cur), Some(tot)) = (summary.preparation_current, summary.preparation_total) {
                                                    if tot > 0 {
                                                        "{cur}/{tot} READY"
                                                    } else if summary.target_tracks > 0 {
                                                        "Preparing · 0/{summary.target_tracks}"
                                                    } else {
                                                        {prep_status.as_deref().unwrap_or("Preparing")}
                                                    }
                                                } else if summary.target_tracks > 0 {
                                                    "Preparing · 0/{summary.target_tracks}"
                                                } else {
                                                    {prep_status.as_deref().unwrap_or("Preparing")}
                                                }
                                            } else if is_queued {
                                                if summary.target_tracks > 0 {
                                                    "Queued · 0/{summary.target_tracks}"
                                                } else {
                                                    "Queued"
                                                }
                                            } else {
                                                "Awaiting first fill"
                                            }
                                        }
                                    } else {
                                        span {
                                            if track_count == 1 {
                                                "1 TRACK"
                                            } else {
                                                "{track_count} TRACKS"
                                            }
                                        }
                                    }
                                    if total_secs > 0 {
                                        span { "· {format_duration(total_secs)}" }
                                    }
                                    if summary.owned_pct > 0 {
                                        span { "· {summary.owned_pct}% IN LIBRARY" }
                                    }
                                }

                                // Primary & secondary actions (mobile collapses Refresh/Save into overflow menu for a calm 1-row bar)
                                {
                                    let save_title_menu = save_title.clone();
                                    let save_ids_menu = save_ids.clone();
                                    let mut handle_refresh_menu = handle_refresh;
                                    rsx! {
                                        div { class: "flex flex-wrap items-center gap-2.5 pt-1",
                                            button {
                                                r#type: "button",
                                                disabled: tracks.is_empty(),
                                                class: "inline-flex items-center justify-center gap-2 min-h-[40px] py-2 px-5 rounded-full border border-transparent bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-[color,background-color,border-color,filter] cursor-pointer",
                                                onclick: move |_| {
                                                    if !tracks_for_play.is_empty() {
                                                        player.play_queue(tracks_for_play.clone(), 0);
                                                        player.set_playback_source(Some(slug_for_play.clone()), None);
                                                    }
                                                },
                                                IconPlay { size: 15, filled: true, class: "ml-0.5".to_string() }
                                                span { "Play" }
                                            }
                                            button {
                                                r#type: "button",
                                                disabled: tracks.is_empty(),
                                                class: "inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high/90 border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                onclick: move |_| {
                                                    if !tracks_for_shuffle.is_empty() {
                                                        if !player.snapshot().shuffle {
                                                            player.toggle_shuffle();
                                                        }
                                                        player.play_queue(tracks_for_shuffle.clone(), 0);
                                                        player.set_playback_source(Some(slug_for_shuffle.clone()), None);
                                                    }
                                                },
                                                IconShuffle { size: 14 }
                                                span { "Shuffle" }
                                            }
                                            button {
                                                r#type: "button",
                                                disabled: refreshing(),
                                                class: "hidden sm:inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high/90 border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                onclick: handle_refresh,
                                                IconRefreshCw {
                                                    size: 14,
                                                    class: if refreshing() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                                }
                                                span { if refreshing() { "Refreshing..." } else { "Refresh Mix" } }
                                            }
                                            button {
                                                r#type: "button",
                                                disabled: save_ids.is_empty(),
                                                class: "hidden sm:inline-flex items-center justify-center gap-1.5 min-h-[40px] py-2 px-4 rounded-full bg-beet-surface-high/90 border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest text-[13px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                onclick: move |_| {
                                                    studio.open_create_playlist(save_title.clone(), save_ids.clone());
                                                },
                                                IconListPlus { size: 14 }
                                                span { "Save as Playlist" }
                                            }
                                            div {
                                                class: "relative sm:hidden",
                                                button {
                                                    r#type: "button",
                                                    aria_label: "More mix actions",
                                                    aria_haspopup: "menu",
                                                    aria_expanded: if mix_menu_open() { "true" } else { "false" },
                                                    title: "More actions",
                                                    class: "min-w-[40px] min-h-[40px] w-[40px] h-[40px] rounded-full bg-beet-surface-high/90 border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest flex items-center justify-center transition-colors cursor-pointer",
                                                    onmounted: move |evt| mix_menu_trigger_el.set(Some(MenuTriggerRef(evt.data()))),
                                                    onkeydown: move |evt: KeyboardEvent| {
                                                        if evt.key() == Key::ArrowDown && !mix_menu_open() {
                                                            evt.prevent_default();
                                                            mix_menu_open.set(true);
                                                        } else if evt.key() == Key::Escape && mix_menu_open() {
                                                            evt.prevent_default();
                                                            mix_menu_open.set(false);
                                                            restore_focus_to_trigger(mix_menu_trigger_el.read().clone());
                                                        }
                                                    },
                                                    onclick: move |_| {
                                                        let next = !*mix_menu_open.peek();
                                                        mix_menu_open.set(next);
                                                    },
                                                    IconMoreHorizontal { size: 18 }
                                                }
                                                if mix_menu_open() {
                                                    StudioMenu {
                                                        aria_label: "Mix actions".to_string(),
                                                        popover_class: "absolute left-0 sm:left-auto sm:right-0 top-full mt-2 z-50 w-52".to_string(),
                                                        trigger_el: mix_menu_trigger_el.read().clone(),
                                                        on_close: move |_| mix_menu_open.set(false),
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: refreshing(),
                                                            class: "w-full min-h-[38px] px-3 py-2 rounded-[8px] text-left text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest flex items-center gap-2.5 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                            onclick: move |evt| {
                                                                mix_menu_open.set(false);
                                                                handle_refresh_menu(evt);
                                                            },
                                                            IconRefreshCw {
                                                                size: 14,
                                                                class: if refreshing() { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                                                            }
                                                            span { if refreshing() { "Refreshing..." } else { "Refresh Mix" } }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            role: "menuitem",
                                                            disabled: save_ids_menu.is_empty(),
                                                            class: "w-full min-h-[38px] px-3 py-2 rounded-[8px] text-left text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest flex items-center gap-2.5 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none transition-colors cursor-pointer",
                                                            onclick: move |_| {
                                                                mix_menu_open.set(false);
                                                                studio.open_create_playlist(save_title_menu.clone(), save_ids_menu.clone());
                                                            },
                                                            IconListPlus { size: 14 }
                                                            span { "Save as Playlist" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }

                                // Seasonal Culture Steering Pills
                                if is_seasonal {
                                    div {
                                        role: "group",
                                        aria_label: "Culture mix steering",
                                        class: "flex sm:inline-flex w-full sm:w-auto items-center gap-1 p-1 rounded-full bg-beet-sunken/80 border border-beet-border-subtle mt-1",
                                        for (opt, label) in steering_opts {
                                            {
                                                let active = cur_steering == opt;
                                                let cls = if active {
                                                    "bg-beet-accent-surface text-beet-accent-text border-beet-accent/40"
                                                } else {
                                                    "bg-transparent text-beet-text-secondary border-transparent hover:text-beet-text-primary hover:bg-beet-surface-high/70"
                                                };
                                                let steer_slug = summary.slug.clone();
                                                rsx! {
                                                    button {
                                                        key: "{opt.as_str()}",
                                                        r#type: "button",
                                                        disabled: steering_busy(),
                                                        aria_pressed: if active { "true" } else { "false" },
                                                        class: "flex-1 sm:flex-initial inline-flex items-center justify-center whitespace-nowrap min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] sm:text-[13px] font-medium transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none {cls}",
                                                        onclick: move |_| {
                                                            if steering_busy() {
                                                                return;
                                                            }
                                                            let next_req = req_id.peek().wrapping_add(1);
                                                            req_id.set(next_req);
                                                            steering_busy.set(true);
                                                            refreshing.set(false);
                                                            let target = steer_slug.clone();
                                                            spawn(async move {
                                                                match auth
                                                                    .call(api::steer_seasonal_pack(SteerSeasonalPackRequest {
                                                                        slug: target.clone(),
                                                                        steering: opt,
                                                                    }))
                                                                    .await
                                                                {
                                                                    Ok(updated) => {
                                                                        if *req_id.peek() == next_req {
                                                                            {
                                                                                let mut mixes = studio.contextual_mixes.write();
                                                                                if let Some(slot) = mixes.iter_mut().find(|m| m.slug == target) {
                                                                                    *slot = updated;
                                                                                }
                                                                            }
                                                                            if let Ok(fresh) = auth
                                                                                .call(api::get_contextual_mix_playlist(target, Some(false)))
                                                                                .await
                                                                            {
                                                                                if *req_id.peek() == next_req {
                                                                                    playlist.set(Some(fresh));
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    Err(err) => {
                                                                        if *req_id.peek() == next_req {
                                                                            studio.show_toast(format!("Steering failed: {}", friendly_error(&err)));
                                                                        }
                                                                    }
                                                                }
                                                                if *req_id.peek() == next_req {
                                                                    steering_busy.set(false);
                                                                }
                                                            });
                                                        },
                                                        "{label}"
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Tracklist
                        if tracks.is_empty() && is_preparing {
                            if is_active_prep {
                                {
                                    let phase_detail = match summary.preparation_phase {
                                        Some(ProfilePhase::PullingCandidates) => {
                                            "Scanning listening history".to_string()
                                        }
                                        Some(ProfilePhase::GeneratingRecommendations) => {
                                            "Curating recommendations".to_string()
                                        }
                                        Some(ProfilePhase::SearchingSoulseek) => {
                                            "Searching Soulseek".to_string()
                                        }
                                        Some(ProfilePhase::Downloading) => {
                                            match (summary.preparation_current, summary.preparation_total)
                                            {
                                                (Some(cur), Some(tot)) if tot > 0 => {
                                                    format!("Downloading {cur} of {tot}")
                                                }
                                                _ => "Downloading tracks".to_string(),
                                            }
                                        }
                                        Some(ProfilePhase::Importing) => {
                                            match (summary.preparation_current, summary.preparation_total)
                                            {
                                                (Some(cur), Some(tot)) if tot > 0 => {
                                                    format!("Importing {cur} of {tot}")
                                                }
                                                _ => "Importing into your library".to_string(),
                                            }
                                        }
                                        _ => "Preparing tracks".to_string(),
                                    };
                                    let determinate_pct =
                                        match (summary.preparation_current, summary.preparation_total) {
                                            (Some(cur), Some(tot)) if tot > 0 => Some(
                                                ((cur as f64 / tot as f64) * 100.0)
                                                    .round()
                                                    .clamp(4.0, 100.0)
                                                    as u32,
                                            ),
                                            _ => None,
                                        };
                                    rsx! {
                                        div { class: "rounded-[12px] bg-beet-surface border border-beet-accent/30 p-6 sm:p-7 space-y-4",
                                            div { class: "flex items-center justify-between gap-3 flex-wrap",
                                                div { class: "flex items-center gap-2.5 min-w-0",
                                                    span { class: "w-2 h-2 rounded-full bg-beet-accent animate-pulse motion-reduce:animate-none shrink-0" }
                                                    h2 { class: "text-[16px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                                        "Preparing this mix"
                                                    }
                                                }
                                                span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-accent-text",
                                                    if let Some(pct) = determinate_pct {
                                                        "{phase_detail} · {pct}%"
                                                    } else {
                                                        "{phase_detail}"
                                                    }
                                                }
                                            }
                                            div { class: "h-1.5 w-full rounded-full bg-beet-surface-high overflow-hidden",
                                                if let Some(pct) = determinate_pct {
                                                    div {
                                                        class: "h-full rounded-full bg-beet-accent-text transition-[width] duration-300",
                                                        style: "width: {pct}%;",
                                                    }
                                                } else {
                                                    div {
                                                        class: "h-full w-2/5 rounded-full bg-beet-accent-text animate-pulse motion-reduce:animate-none",
                                                    }
                                                }
                                            }
                                            p { class: "text-[13px] text-beet-text-secondary",
                                                "Tracks will appear here automatically as they finish importing."
                                            }
                                        }
                                    }
                                }
                            } else if is_queued {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-accent/30 p-6 sm:p-7 space-y-3",
                                    div { class: "flex items-center justify-between gap-3 flex-wrap",
                                        div { class: "flex items-center gap-2.5 min-w-0",
                                            span { class: "w-2 h-2 rounded-full bg-beet-accent shrink-0" }
                                            h2 { class: "text-[16px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                                "Queued to prepare"
                                            }
                                        }
                                        span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-accent-text",
                                            "Queued"
                                        }
                                    }
                                    p { class: "text-[13px] text-beet-text-secondary",
                                        "Waiting for the current discovery run to finish."
                                    }
                                }
                            } else {
                                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-default p-6 sm:p-7 space-y-3",
                                    div { class: "flex items-center justify-between gap-3 flex-wrap",
                                        div { class: "flex items-center gap-2.5 min-w-0",
                                            span { class: "w-2 h-2 rounded-full bg-beet-text-tertiary shrink-0" }
                                            h2 { class: "text-[16px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                                "Awaiting first fill"
                                            }
                                        }
                                        span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-secondary",
                                            "Pending"
                                        }
                                    }
                                    p { class: "text-[13px] text-beet-text-secondary",
                                        "Tracks will be fetched automatically on the next Discovery refresh, or click Refresh Mix."
                                    }
                                }
                            }
                        } else if tracks.is_empty() {
                            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-8 text-center text-[13px] text-beet-text-secondary",
                                "No ready tracks in this mix yet. Try Refresh Mix or generate Discovery tracks."
                            }
                        } else {
                            div { class: "space-y-1", role: "list", aria_label: "Mix tracks",
                                for (idx, track) in tracks.iter().enumerate() {
                                    {
                                        let all = tracks.clone();
                                        let slug_for_row = slug_for_rows.clone();
                                        let t_next = track.clone();
                                        let t_queue = track.clone();
                                        let t_pl = track.clone();
                                        let t_star = track.clone();
                                        let t_keep = track.clone();
                                        let t_drop = track.clone();
                                        let t_rate = track.clone();
                                        let t_share = track.clone();
                                        let t_inspect = track.clone();
                                        let row_state = if offline_only && !track.is_offline_cached {
                                            TrackRowState::OfflineUnavailable
                                        } else if track.is_discovery {
                                            TrackRowState::PendingDiscovery {
                                                days_remaining: track.days_remaining,
                                                reason_label: track.reason_label.clone(),
                                                rating: track.rating,
                                            }
                                        } else {
                                            TrackRowState::Owned {
                                                is_offline_cached: track.is_offline_cached,
                                                starred: track.starred,
                                                rating: track.rating,
                                            }
                                        };
                                        rsx! {
                                            TrackRow {
                                                key: "mix-trk-{idx}-{track.id}",
                                                track_number: Some((idx + 1) as u32),
                                                title: track.title.clone(),
                                                artist: track.artist.clone(),
                                                album: track.album.clone(),
                                                cover_art_url: track.cover_art_url.clone(),
                                                duration_secs: track.duration_secs,
                                                codec_badge: track.codec_badge.clone(),
                                                is_playing: !track.id.is_empty() && player.is_track_playing(&track.id),
                                                state: row_state,
                                                on_play: move |_| {
                                                    player.play_queue(all.clone(), idx);
                                                    player.set_playback_source(Some(slug_for_row.clone()), None);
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
                                                    studio.open_add_to_playlist(
                                                        t_pl.title.clone(),
                                                        vec![t_pl.id.clone()],
                                                    );
                                                },
                                                on_artist_click: move |artist| studio.navigate_to_artist(nav, artist),
                                                on_album_click: move |album| studio.navigate_to_album(nav, album),
                                                on_keep: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                                on_drop: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                                on_star: move |next| studio.star_track(auth, player, t_star.clone(), next),
                                                on_rate: move |r| studio.rate_track(auth, player, t_rate.clone(), r),
                                                on_share: move |_| studio.open_share_track(&t_share),
                                                on_inspect: move |_| studio.inspect_track(auth, t_inspect.clone()),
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
