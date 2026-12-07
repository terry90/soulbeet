//! Discover 2.0 view: Clean Discover header with on-demand refresh & progress,
//! Active Seasonal Hero with live steering, interactive Fast Triage Deck
//! (Card Stack & List modes with 5-second Undo), Contextual & Rolling Mixes,
//! Seed Radio starter, and Taste DNA editor (`UserCultureProfile`).

use dioxus::prelude::*;
use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase};
use shared::recommendation::{
    ContextualMixKind, CultureSteering, SeedRadioRequest, UpdateCultureProfileRequest,
};
use shared::system::NavidromeStatus;
use ui::{
    format_mix_subtitle, format_mix_title, format_mix_window_badge, friendly_error,
    normalize_mix_slug, use_player, web_cover_art_url, ArtFallbackKind, CoverImage, IconCheck,
    IconLoader, IconPause, IconPlay, IconRadio, IconRefreshCw, IconSkipForward, IconSparkles,
    IconThumbsDown, MixSleeveShelves, PlayerTrack, SeasonalHeroCard, TasteDnaBar, TrackRow,
    TrackRowState,
};

use crate::auth::use_auth;
use crate::web_player::{
    fetch_browser_coarse_coords, fetch_contextual_mixes_with_context, local_browser_hour,
    local_browser_weekday, use_studio,
};
use crate::Route;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriageLayout {
    Deck,
    List,
}

fn format_relative_time(ts: &str) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(ts).or_else(|_| {
        chrono::NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M:%S")
            .map(|naive| naive.and_utc().fixed_offset())
    }) else {
        return ts.to_string();
    };
    let delta = chrono::Utc::now().signed_duration_since(parsed);
    let mins = delta.num_minutes();
    if mins < 1 {
        return "just now".to_string();
    }
    if mins < 60 {
        return format!("{mins}m ago");
    }
    let hours = delta.num_hours();
    if hours < 24 {
        return format!("{hours}h ago");
    }
    let days = delta.num_days();
    format!("{days}d ago")
}

fn discovery_progress_summary(progress: &DiscoveryProgress) -> (String, u32) {
    if progress.profiles.is_empty() {
        return ("Preparing recommendations...".to_string(), 8);
    }
    let total_profiles = progress.profiles.len() as f64;
    let mut completed_units = 0.0f64;
    let mut active_label: Option<String> = None;

    for pp in &progress.profiles {
        match pp.phase {
            ProfilePhase::Done | ProfilePhase::Skipped => {
                completed_units += 1.0;
            }
            ProfilePhase::Waiting => {}
            _ => {
                let frac = if pp.total > 0 {
                    (pp.current as f64 / pp.total as f64).clamp(0.0, 1.0)
                } else {
                    0.25
                };
                completed_units += frac;
                if active_label.is_none() {
                    if pp.total > 0 {
                        active_label =
                            Some(format!("{}: {} ({}/{})", pp.profile, pp.phase, pp.current, pp.total));
                    } else {
                        active_label = Some(format!("{}: {}", pp.profile, pp.phase));
                    }
                }
            }
        }
    }

    let pct = ((completed_units / total_profiles) * 100.0)
        .round()
        .clamp(6.0, 98.0) as u32;
    let label = active_label.unwrap_or_else(|| "Generating fresh discovery tracks...".to_string());
    (label, pct)
}

/// Returns true when `progress` is a terminal snapshot belonging to a newly triggered run
/// (never a stale `Complete`/`Error` left over from before the user clicked Refresh Discovery).
fn is_fresh_terminal_progress(
    progress: &DiscoveryProgress,
    observed_running: bool,
    awaiting_new_run: bool,
    pre_click_started_at: Option<&str>,
) -> bool {
    if !progress.is_terminal() {
        return false;
    }
    observed_running || (awaiting_new_run && progress.started_at.as_deref() != pre_click_started_at)
}

/// Returns true while the Refresh Discovery button must stay non-interactive
/// (including before `get_discovery_config` resolves so it never flashes enabled then disabled).
fn is_refresh_discovery_disabled(
    is_generating: bool,
    cfg_loaded: bool,
    discovery_disabled: bool,
    nav_unlinked: bool,
) -> bool {
    is_generating || !cfg_loaded || discovery_disabled || nav_unlinked
}

fn render_triage_skeleton(layout: TriageLayout) -> Element {
    match layout {
        TriageLayout::Deck => rsx! {
            div {
                role: "status",
                aria_label: "Loading discovery triage queue",
                class: "rounded-[16px] bg-beet-surface border border-beet-border-subtle p-4 sm:p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-4 animate-pulse motion-reduce:animate-none",
                div { class: "flex items-center gap-4 min-w-0 flex-1",
                    div { class: "w-20 h-20 sm:w-24 sm:h-24 rounded-[12px] bg-beet-surface-high shrink-0" }
                    div { class: "flex-1 min-w-0 space-y-2",
                        div { class: "h-5 w-48 max-w-[60%] rounded bg-beet-surface-high" }
                        div { class: "h-3.5 w-36 max-w-[40%] rounded bg-beet-surface-high/70" }
                        div { class: "h-3 w-28 rounded bg-beet-surface-high/70" }
                    }
                }
                div { class: "grid grid-cols-3 sm:flex items-center gap-3 shrink-0",
                    div { class: "h-11 w-full sm:w-24 rounded-full bg-beet-surface-high" }
                    div { class: "h-11 w-full sm:w-24 rounded-full bg-beet-surface-high" }
                    div { class: "h-11 w-full sm:w-24 rounded-full bg-beet-surface-high" }
                }
            }
        },
        TriageLayout::List => rsx! {
            div {
                role: "status",
                aria_label: "Loading discovery triage queue",
                class: "space-y-1.5",
                for i in 0..3 {
                    div {
                        key: "disc-triage-skel-{i}",
                        class: "h-14 rounded-[8px] bg-beet-surface border border-beet-border-subtle px-3 flex items-center gap-3 animate-pulse motion-reduce:animate-none",
                        div { class: "w-10 h-10 rounded-[6px] bg-beet-surface-high shrink-0" }
                        div { class: "flex-1 min-w-0 space-y-2",
                            div { class: "h-3 w-48 max-w-[60%] rounded bg-beet-surface-high" }
                            div { class: "h-2.5 w-32 max-w-[40%] rounded bg-beet-surface-high/70" }
                        }
                        div { class: "h-7 w-20 rounded-full bg-beet-surface-high shrink-0" }
                    }
                }
            }
        },
    }
}

fn render_taste_dna_skeleton() -> Element {
    rsx! {
        section {
            role: "status",
            aria_label: "Loading Taste DNA",
            class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-3.5 animate-pulse motion-reduce:animate-none",
            div { class: "flex items-center justify-between gap-3",
                div { class: "min-w-0 space-y-1.5",
                    div { class: "h-5 w-32 rounded bg-beet-surface-high" }
                    div { class: "h-3 w-36 rounded bg-beet-surface-high/70" }
                    div { class: "h-3 w-28 rounded bg-beet-surface-high/70" }
                }
                div { class: "h-9 w-24 rounded-full bg-beet-surface-high shrink-0" }
            }
            div { class: "h-2.5 w-full rounded-full bg-beet-surface-high" }
            div { class: "flex flex-wrap items-center gap-3",
                div { class: "h-3 w-12 rounded bg-beet-surface-high/70" }
                div { class: "h-3 w-12 rounded bg-beet-surface-high/70" }
                div { class: "h-3 w-12 rounded bg-beet-surface-high/70" }
            }
            div { class: "flex flex-wrap items-center gap-1.5 pt-0.5",
                div { class: "h-5 w-10 rounded-full bg-beet-surface-high" }
                div { class: "h-5 w-16 rounded-full bg-beet-surface-high/70" }
                div { class: "h-5 w-14 rounded-full bg-beet-surface-high/70" }
            }
        }
    }
}

fn render_seed_radio_skeleton() -> Element {
    rsx! {
        section {
            aria_hidden: "true",
            class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 flex flex-col justify-between gap-4 animate-pulse motion-reduce:animate-none",
            div { class: "space-y-2",
                div { class: "h-5 w-36 rounded bg-beet-surface-high" }
                div { class: "h-3.5 w-full rounded bg-beet-surface-high/70" }
                div { class: "h-3.5 w-3/5 rounded bg-beet-surface-high/70" }
            }
            div { class: "flex flex-col sm:flex-row items-stretch sm:items-center gap-2.5",
                div { class: "flex-1 h-10 rounded-full bg-beet-surface-high/70" }
                div { class: "h-10 w-full sm:w-28 rounded-full bg-beet-surface-high shrink-0" }
            }
        }
    }
}

#[component]
pub fn DiscoverPage() -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut triage_layout = use_signal(|| TriageLayout::Deck);
    let mut deck_cursor = use_signal(|| 0usize);
    let mut editing_culture = use_signal(|| false);
    let mut country_input = use_signal(String::new);
    let mut langs_input = use_signal(String::new);
    let mut weather_city_input = use_signal(String::new);
    let mut ratio_pct = use_signal(|| 45u8);
    let mut saving_culture = use_signal(|| false);
    let mut toggling_live_loc = use_signal(|| false);
    let mut live_loc_reset_gen = use_signal(|| 0u32);

    // Discover header refresh + progress polling
    let mut discovery_cfg =
        use_resource(move || async move { auth.call(api::get_discovery_config()).await });
    let mut poll_tick = use_signal(|| 0u32);
    let progress_res = use_resource(move || {
        let _ = poll_tick();
        async move { auth.call(api::get_discovery_progress()).await.ok().flatten() }
    });
    let mut starting_refresh = use_signal(|| false);
    let mut awaiting_new_run = use_signal(|| false);
    let mut pre_click_started_at = use_signal(|| None::<String>);
    let mut observed_running = use_signal(|| false);
    let mut refresh_error = use_signal(|| None::<String>);

    // Fallback poll every 2.5s ONLY while generation is active AND the live WebSocket is disconnected.
    use_future(move || async move {
        loop {
            gloo_timers::future::TimeoutFuture::new(2500).await;
            if *studio.ws_connected.peek() {
                continue;
            }
            #[cfg(feature = "web")]
            if web_sys::window()
                .and_then(|w| w.document())
                .map(|d| d.hidden())
                .unwrap_or(false)
            {
                continue;
            }
            let server_running = studio
                .discovery_progress
                .peek()
                .clone()
                .or_else(|| progress_res.peek().as_ref().and_then(|p| p.clone()))
                .is_some_and(|p| p.status == GenerationStatus::Running);
            if server_running || *starting_refresh.peek() || *awaiting_new_run.peek() {
                poll_tick += 1;
            }
        }
    });

    // React to server progress transitions (Running -> Complete / Error), preferring WS-pushed
    // `studio.discovery_progress` and falling back to the initial HTTP snapshot on cold mount.
    use_effect(move || {
        let current = studio
            .discovery_progress
            .read()
            .clone()
            .or_else(|| progress_res.read().as_ref().and_then(|p| p.clone()));
        let fresh_terminal = current.as_ref().is_some_and(|p| {
            is_fresh_terminal_progress(
                p,
                *observed_running.peek(),
                *awaiting_new_run.peek(),
                pre_click_started_at.peek().as_deref(),
            )
        });
        match current.as_ref().map(|p| &p.status) {
            Some(GenerationStatus::Running) => {
                if !*observed_running.peek() {
                    observed_running.set(true);
                }
                if *awaiting_new_run.peek() {
                    awaiting_new_run.set(false);
                }
                if *starting_refresh.peek() {
                    starting_refresh.set(false);
                }
            }
            Some(GenerationStatus::Complete) if fresh_terminal => {
                observed_running.set(false);
                awaiting_new_run.set(false);
                starting_refresh.set(false);
                let total_new = current
                    .as_ref()
                    .and_then(|p| p.result.as_ref())
                    .map(|r| r.total_imported)
                    .unwrap_or(0);
                discovery_cfg.restart();
                spawn(async move {
                    let gen = studio.next_contextual_mixes_gen();
                    let live_location = *studio.live_weather_location.peek();
                    let (triage_res, (mixes_res, perm_denied)) = futures::future::join(
                        auth.call(api::list_triage_queue()),
                        fetch_contextual_mixes_with_context(&auth, live_location),
                    )
                    .await;
                    if perm_denied {
                        studio.set_live_weather_location(false);
                    }
                    if let Ok(triage) = triage_res {
                        studio.triage_tracks.set(triage);
                    }
                    if let Ok(refreshed_mixes) = mixes_res {
                        studio.apply_contextual_mixes_if_current(gen, refreshed_mixes);
                    }
                    let noun = if total_new == 1 { "track" } else { "tracks" };
                    studio.show_toast(format!("Discovery refreshed: {total_new} new {noun}"));
                });
            }
            Some(GenerationStatus::Error) if fresh_terminal => {
                observed_running.set(false);
                awaiting_new_run.set(false);
                starting_refresh.set(false);
                let msg = current
                    .as_ref()
                    .and_then(|p| p.failure.as_ref())
                    .map(|f| f.message.clone())
                    .unwrap_or_else(|| "Discovery generation failed".to_string());
                refresh_error.set(Some(msg));
            }
            _ => {}
        }
    });

    // Seed Radio form
    let mut radio_artist = use_signal(String::new);
    let mut radio_loading = use_signal(|| false);

    let cfg_loaded = discovery_cfg.read().is_some();
    let cfg_info = match &*discovery_cfg.read() {
        Some(Ok(c)) => Some(c.clone()),
        _ => None,
    };
    let current_progress = studio
        .discovery_progress
        .read()
        .clone()
        .or_else(|| progress_res.read().as_ref().and_then(|p| p.clone()));
    let is_generating = starting_refresh()
        || awaiting_new_run()
        || current_progress
            .as_ref()
            .is_some_and(|p| p.status == GenerationStatus::Running);
    let nav_status = auth.navidrome_status();
    let nav_unlinked = matches!(
        nav_status,
        NavidromeStatus::NotLinked | NavidromeStatus::InvalidCredentials | NavidromeStatus::Unknown
    );
    let discovery_disabled = cfg_info.as_ref().is_some_and(|c| !c.enabled);
    let refresh_disabled = is_refresh_discovery_disabled(
        is_generating,
        cfg_loaded,
        discovery_disabled,
        nav_unlinked,
    );
    let last_updated_label = cfg_info
        .as_ref()
        .and_then(|c| c.last_generated_at.as_deref())
        .map(|ts| format!("Updated {}", format_relative_time(ts)));

    let handle_refresh_discovery = move |_| {
        if refresh_disabled {
            return;
        }
        let prev_started = studio
            .discovery_progress
            .peek()
            .clone()
            .or_else(|| progress_res.peek().as_ref().and_then(|p| p.clone()))
            .and_then(|p| p.started_at);
        pre_click_started_at.set(prev_started);
        refresh_error.set(None);
        starting_refresh.set(true);
        awaiting_new_run.set(true);
        spawn(async move {
            match auth.call(api::start_discovery_generation()).await {
                Ok(()) => {
                    poll_tick += 1;
                }
                Err(e) => {
                    starting_refresh.set(false);
                    awaiting_new_run.set(false);
                    refresh_error.set(Some(friendly_error(&e)));
                    poll_tick += 1;
                }
            }
        });
    };

    let triage_loaded = (studio.triage_loaded)();
    let mixes_loaded = (studio.mixes_loaded)();
    let culture_loaded = (studio.culture_loaded)();

    let mixes = studio.contextual_mixes.read().clone();
    let awaiting_initial_mixes = !mixes_loaded && mixes.is_empty();
    let seasonal = mixes
        .iter()
        .find(|m| m.kind == ContextualMixKind::Seasonal && m.track_count > 0)
        .cloned();
    let hero_slug = seasonal.as_ref().map(|h| h.slug.as_str());
    let other_mixes: Vec<_> = mixes
        .iter()
        .filter(|m| Some(m.slug.as_str()) != hero_slug && m.kind != ContextualMixKind::Seasonal)
        .cloned()
        .collect();

    let culture = studio.culture_profile.read().clone();
    let local_code = culture
        .effective_country()
        .unwrap_or("LOCAL")
        .to_ascii_uppercase();

    let visible_triage = studio.visible_triage_tracks();
    let triage_loading = !triage_loaded && visible_triage.is_empty();

    let open_culture_editor = {
        let culture = culture.clone();
        move |_| {
            country_input.set(culture.home_country.clone().unwrap_or_default());
            langs_input.set(culture.preferred_languages.join(", "));
            weather_city_input.set(culture.weather_city.clone().unwrap_or_default());
            ratio_pct.set((culture.local_culture_ratio.clamp(0.0, 1.0) * 100.0).round() as u8);
            editing_culture.set(true);
        }
    };

    let save_culture = move |_| {
        saving_culture.set(true);
        let country = country_input().trim().to_ascii_uppercase();
        let languages: Vec<String> = langs_input()
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let ratio = f32::from(ratio_pct()) / 100.0;
        let weather_city_trimmed = weather_city_input().trim().to_string();
        let existing_city = studio
            .culture_profile
            .peek()
            .weather_city
            .clone()
            .unwrap_or_default();
        let weather_city = if weather_city_trimmed.eq_ignore_ascii_case(existing_city.trim()) {
            None
        } else {
            Some(weather_city_trimmed)
        };
        let req = UpdateCultureProfileRequest {
            home_country: (!country.is_empty()).then_some(country),
            preferred_languages: Some(languages),
            local_culture_ratio: Some(ratio),
            weather_city,
        };
        spawn(async move {
            match auth.call(api::update_culture_profile(req)).await {
                Ok(updated) => {
                    studio.culture_profile.set(updated);
                    editing_culture.set(false);
                    studio.show_toast("Taste DNA updated");
                    let gen = studio.next_contextual_mixes_gen();
                    let live_location = *studio.live_weather_location.peek();
                    let (mixes_res, perm_denied) =
                        fetch_contextual_mixes_with_context(&auth, live_location).await;
                    if perm_denied {
                        studio.set_live_weather_location(false);
                    }
                    if let Ok(refreshed) = mixes_res {
                        studio.apply_contextual_mixes_if_current(gen, refreshed);
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Could not save Taste DNA: {}", friendly_error(&e)));
                }
            }
            saving_culture.set(false);
        });
    };

    let live_loc = (studio.live_weather_location)();

    let on_toggle_live_location = move |evt: FormEvent| {
        if *toggling_live_loc.peek() {
            return;
        }
        let want_enabled = evt.checked();
        toggling_live_loc.set(true);
        spawn(async move {
            let gen = studio.next_contextual_mixes_gen();
            let local_hour = local_browser_hour();
            let local_weekday = local_browser_weekday();
            if want_enabled {
                match fetch_browser_coarse_coords(true).await {
                    crate::web_player::BrowserGeoResult::Coords(lat, lon) => {
                        studio.set_live_weather_location(true);
                        if let Ok(refreshed) = auth
                            .call(api::list_active_contextual_mixes(
                                local_hour,
                                local_weekday,
                                Some(lat),
                                Some(lon),
                            ))
                            .await
                        {
                            studio.apply_contextual_mixes_if_current(gen, refreshed);
                        }
                        studio.show_toast("Live approximate weather enabled");
                    }
                    crate::web_player::BrowserGeoResult::PermissionDenied
                    | crate::web_player::BrowserGeoResult::Unavailable => {
                        studio.set_live_weather_location(false);
                        live_loc_reset_gen += 1;
                        studio.show_toast(
                            "Location unavailable; using saved city or IP weather",
                        );
                    }
                }
            } else {
                studio.set_live_weather_location(false);
                if let Ok(refreshed) = auth
                    .call(api::list_active_contextual_mixes(
                        local_hour,
                        local_weekday,
                        None,
                        None,
                    ))
                    .await
                {
                    studio.apply_contextual_mixes_if_current(gen, refreshed);
                }
            }
            toggling_live_loc.set(false);
        });
    };

    let launch_seed_radio = move |evt: FormEvent| {
        evt.prevent_default();
        let artist = radio_artist().trim().to_string();
        if artist.is_empty() || radio_loading() {
            return;
        }
        radio_loading.set(true);
        let req = SeedRadioRequest {
            seed_song_id: None,
            seed_artist: Some(artist.clone()),
            seed_track: None,
            seed_artist_mbid: None,
            limit: Some(25),
        };
        spawn(async move {
            match auth.call(api::start_seed_radio(req)).await {
                Ok(res) => {
                    let nav = studio.navidrome_info();
                    let tracks: Vec<PlayerTrack> = res
                        .owned_tracks
                        .into_iter()
                        .map(|t| {
                            let cover = nav
                                .as_ref()
                                .map(|_| web_cover_art_url(&t.song_id, 256));
                            let mut pt = PlayerTrack {
                                id: t.song_id.clone(),
                                title: t.title,
                                artist: t.artist,
                                album: t.album,
                                cover_art_url: cover,
                                cover_art_id: Some(t.song_id),
                                duration_secs: t.duration,
                                starred: t.starred,
                                rating: t.rating.unwrap_or(0).min(5),
                                reason_label: Some(ui::format_candidate_reason(&t.reason)),
                                ..Default::default()
                            };
                            studio.apply_curation_overrides(&mut pt);
                            pt
                        })
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast(format!("No owned tracks matched radio seed “{artist}”"));
                    } else {
                        let count = tracks.len();
                        player.play_queue(tracks, 0);
                        studio.show_toast(format!("Playing {} radio ({count} tracks)", res.seed_label));
                        radio_artist.set(String::new());
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Seed radio failed: {}", friendly_error(&e)));
                }
            }
            radio_loading.set(false);
        });
    };

    rsx! {
        div { class: "space-y-8",
            // 0. Discover Header (Refresh Discovery + Last Updated + Settings + Inline Progress)
            header { class: "space-y-3",
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    div { class: "flex flex-wrap items-baseline gap-2.5",
                        h1 { class: "text-[22px] font-bold tracking-[-0.02em] text-beet-text-primary",
                            "Discover"
                        }
                        if let Some(ref updated) = last_updated_label {
                            span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                "{updated}"
                            }
                        }
                    }

                    div { class: "flex items-center gap-2",
                        button {
                            r#type: "button",
                            disabled: refresh_disabled,
                            class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]",
                            onclick: handle_refresh_discovery,
                            IconRefreshCw {
                                size: 14,
                                class: if is_generating { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                            }
                            span {
                                if is_generating { "Refreshing..." } else { "Refresh Discovery" }
                            }
                        }
                    }
                }

                // Inline setup prompt when Navidrome is not linked or Discovery is disabled
                if nav_unlinked {
                    div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-accent-surface border border-beet-accent/30 px-3.5 py-2.5 text-[12px] text-beet-accent-text",
                        span { "Connect your Navidrome account to refresh Discovery playlists and sync your library." }
                        Link {
                            to: Route::SettingsPage {},
                            class: "font-semibold underline underline-offset-2 hover:brightness-110 shrink-0",
                            "Open Settings"
                        }
                    }
                } else if discovery_disabled {
                    div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-surface border border-beet-border-subtle px-3.5 py-2.5 text-[12px] text-beet-text-secondary",
                        span { "Discovery generation is currently turned off in your library preferences." }
                        Link {
                            to: Route::SettingsPage {},
                            class: "font-semibold text-beet-leaf-text hover:underline shrink-0",
                            "Enable in Settings"
                        }
                    }
                }

                // Compact inline progress bar while discovery generation is running
                if is_generating {
                    {
                        let (status_label, pct) = current_progress
                            .as_ref()
                            .filter(|p| p.status == GenerationStatus::Running)
                            .map(discovery_progress_summary)
                            .unwrap_or_else(|| ("Starting discovery refresh...".to_string(), 8));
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

                if let Some(ref err) = refresh_error() {
                    div { class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2 text-[12px] text-beet-crimson-text",
                        "{err}"
                    }
                }
            }

            // Body below header: wait for initial contextual mixes so SeasonalHeroCard
            // never pushes already-rendered interactive controls down on reload.
            if awaiting_initial_mixes {
                div {
                    role: "status",
                    aria_label: "Loading discovery feed",
                    class: "space-y-8",
                    section { class: "space-y-4",
                        div { class: "flex flex-wrap items-center justify-between gap-3",
                            div { class: "flex items-center gap-2.5",
                                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                    "Fast Triage Deck"
                                }
                                span {
                                    aria_hidden: "true",
                                    class: "h-5 w-20 rounded-full bg-beet-surface-high border border-beet-border-subtle animate-pulse motion-reduce:animate-none",
                                }
                            }
                            div {
                                aria_hidden: "true",
                                class: "h-11 w-36 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle animate-pulse motion-reduce:animate-none",
                            }
                        }
                        {render_triage_skeleton(triage_layout())}
                    }

                    div { class: "grid grid-cols-1 lg:grid-cols-2 gap-4",
                        {render_taste_dna_skeleton()}
                        {render_seed_radio_skeleton()}
                    }
                }
            } else {
                div {
                    class: "space-y-8",
                    // 1. Seasonal Hero Card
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
                            let hero_is_active = player
                                .active_mix_slug()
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
                                    on_play: move |_| studio.play_contextual_mix(auth, player, slug_play.clone()),
                                    on_open: move |_| {
                                        nav.push(Route::MixDetailPage { slug: slug_open.clone() });
                                    },
                                    on_steer: move |next| studio.steer_seasonal_mix(auth, slug_steer.clone(), next),
                                }
                            }
                        }
                    }

                    // 2. Fast Discovery Triage Deck (Card Stack & List views)
                    section { class: "space-y-4",
                        div { class: "flex flex-wrap items-center justify-between gap-3",
                            div { class: "flex items-center gap-2.5",
                                h2 { class: "text-[18px] font-semibold tracking-[-0.015em] text-beet-text-primary",
                                    "Fast Triage Deck"
                                }
                                if triage_loading {
                                    span {
                                        aria_hidden: "true",
                                        class: "h-5 w-20 rounded-full bg-beet-surface-high border border-beet-border-subtle animate-pulse motion-reduce:animate-none",
                                    }
                                } else {
                                    span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold",
                                        "{visible_triage.len()} PENDING"
                                    }
                                }
                            }

                            div {
                                role: "group",
                                aria_label: "Triage layout",
                                class: "inline-flex items-center gap-1 p-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle",
                                button {
                                    r#type: "button",
                                    aria_pressed: if triage_layout() == TriageLayout::Deck { "true" } else { "false" },
                                    class: if triage_layout() == TriageLayout::Deck {
                                        "inline-flex items-center justify-center min-h-[36px] px-3 rounded-[8px] bg-beet-surface-high text-beet-text-primary border border-beet-border-default text-[12px] font-medium transition-colors cursor-pointer"
                                    } else {
                                        "inline-flex items-center justify-center min-h-[36px] px-3 rounded-[8px] text-beet-text-secondary hover:text-beet-text-primary border border-transparent text-[12px] font-medium transition-colors cursor-pointer"
                                    },
                                    onclick: move |_| triage_layout.set(TriageLayout::Deck),
                                    "Card Deck"
                                }
                                button {
                                    r#type: "button",
                                    aria_pressed: if triage_layout() == TriageLayout::List { "true" } else { "false" },
                                    class: if triage_layout() == TriageLayout::List {
                                        "inline-flex items-center justify-center min-h-[36px] px-3 rounded-[8px] bg-beet-surface-high text-beet-text-primary border border-beet-border-default text-[12px] font-medium transition-colors cursor-pointer"
                                    } else {
                                        "inline-flex items-center justify-center min-h-[36px] px-3 rounded-[8px] text-beet-text-secondary hover:text-beet-text-primary border border-transparent text-[12px] font-medium transition-colors cursor-pointer"
                                    },
                                    onclick: move |_| triage_layout.set(TriageLayout::List),
                                    "List"
                                }
                            }
                        }

                        if triage_loading {
                            {render_triage_skeleton(triage_layout())}
                        } else if visible_triage.is_empty() {
                    div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-6 text-center space-y-2",
                        IconSparkles { size: 22, class: "text-beet-text-disabled mx-auto".to_string() }
                        p { class: "text-[14px] font-medium text-beet-text-primary",
                            "Triage queue is clear"
                        }
                        p { class: "text-[13px] text-beet-text-secondary",
                            "All staged discovery tracks have been reviewed. Click Refresh Discovery above whenever you are ready for a fresh batch."
                        }
                    }
                } else if triage_layout() == TriageLayout::Deck {
                    {
                        let deck_len = visible_triage.len();
                        let active_idx = deck_cursor() % deck_len;
                        let active_dt = visible_triage[active_idx].clone();
                        let track = studio.track_from_discovery(&active_dt);
                        let is_playing = !track.id.is_empty() && player.is_track_playing(&track.id);
                        let triage_for_play = visible_triage.clone();
                        let triage_for_skip = visible_triage.clone();
                        let t_play = track.clone();
                        let t_keep = track.clone();
                        let t_drop = track.clone();
                        let days_text = track.days_remaining.map(|d| match d {
                            0 => "Expires today".to_string(),
                            1 => "1 day left".to_string(),
                            n => format!("{n} days left"),
                        });
                        let verdict_grid_class = if deck_len > 1 {
                            "grid grid-cols-3 sm:flex items-center gap-3 shrink-0"
                        } else {
                            "grid grid-cols-2 sm:flex items-center gap-3 shrink-0"
                        };
                        rsx! {
                            div { class: "rounded-[16px] bg-beet-surface border border-beet-border-default p-4 sm:p-5 flex flex-col sm:flex-row sm:items-center justify-between gap-4",
                                // Left: Artwork (tap to play/pause) + calm track identity
                                div { class: "flex items-center gap-4 min-w-0 flex-1",
                                    button {
                                        r#type: "button",
                                        aria_label: if is_playing { "Pause triage track" } else { "Play triage queue" },
                                        class: "relative w-20 h-20 sm:w-24 sm:h-24 rounded-[12px] overflow-hidden bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-default shrink-0 flex items-center justify-center group cursor-pointer transition-colors",
                                        onclick: move |_| {
                                            studio.play_or_toggle_triage(
                                                player,
                                                &triage_for_play,
                                                &t_play,
                                                true,
                                            )
                                        },
                                        CoverImage {
                                            src: track.cover_art_url.clone(),
                                            alt: track.title.clone(),
                                            kind: ArtFallbackKind::Track,
                                            icon_size: 28,
                                        }
                                        span { class: "absolute inset-0 bg-beet-canvas/40 group-hover:bg-beet-canvas/50 flex items-center justify-center transition-colors",
                                            span { class: "w-10 h-10 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center group-hover:scale-105 transition-transform",
                                                if is_playing {
                                                    IconPause { size: 16 }
                                                } else {
                                                    IconPlay { size: 16, filled: true, class: "ml-0.5".to_string() }
                                                }
                                            }
                                        }
                                    }

                                    div { class: "flex-1 min-w-0 space-y-1 text-left",
                                        h3 { class: "text-[18px] sm:text-[20px] font-bold tracking-[-0.02em] text-beet-text-primary leading-tight truncate",
                                            "{track.title}"
                                        }
                                        p { class: "text-[13px] sm:text-[14px] text-beet-text-secondary truncate",
                                            "{track.artist}"
                                            if let Some(ref alb) = track.album {
                                                span { class: "text-beet-text-tertiary", " · {alb}" }
                                            }
                                        }
                                        div { class: "flex flex-wrap items-center gap-x-2 gap-y-0.5 pt-0.5 text-[12px] text-beet-text-tertiary",
                                            if is_playing {
                                                span { class: "font-medium text-beet-leaf-text", "Now playing" }
                                            }
                                            if let Some(ref reason) = track.reason_label {
                                                span { class: "truncate", "{reason}" }
                                            }
                                            if let Some(ref days) = days_text {
                                                span { class: "tabular-nums text-beet-text-tertiary/80", "{days}" }
                                            }
                                        }
                                    }
                                }

                                // Right / Bottom: 3 calm, tactile 44px verdict controls (Drop, Keep, Skip)
                                div { class: "{verdict_grid_class}",
                                    button {
                                        r#type: "button",
                                        title: "Drop track (5s undo)",
                                        class: "inline-flex items-center justify-center gap-1.5 h-11 px-3 sm:px-4 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/25 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary text-[13px] font-semibold cursor-pointer transition-colors",
                                        onclick: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                        IconThumbsDown { size: 15 }
                                        span { "Drop" }
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center gap-1.5 h-11 px-3 sm:px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[13px] font-semibold cursor-pointer transition-[filter]",
                                        onclick: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                        IconCheck { size: 15 }
                                        span { "Keep" }
                                    }
                                    if deck_len > 1 {
                                        button {
                                            r#type: "button",
                                            class: "inline-flex items-center justify-center gap-1.5 h-11 px-3 sm:px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary text-[13px] font-medium cursor-pointer transition-colors",
                                            onclick: move |_| {
                                                let next_idx = (active_idx + 1) % deck_len;
                                                deck_cursor.set(next_idx);
                                                if is_playing {
                                                    if let Some(next_dt) = triage_for_skip.get(next_idx) {
                                                        let next_track = studio.track_from_discovery(next_dt);
                                                        studio.play_or_toggle_triage(
                                                            player,
                                                            &triage_for_skip,
                                                            &next_track,
                                                            false,
                                                        );
                                                    }
                                                }
                                            },
                                            IconSkipForward { size: 14 }
                                            span { "Skip" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else {
                    div { class: "space-y-1", role: "list", aria_label: "Pending discovery triage list",
                        for dt in visible_triage.iter() {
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
                                        key: "disc-triage-{dt.id}",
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

            // 3. Taste DNA + Seed Radio (2-column desktop studio grid)
            div { class: "grid grid-cols-1 lg:grid-cols-2 gap-4",
                // Taste DNA Card + Interactive Culture Profile Editor
                div { class: "space-y-3",
                    if !culture_loaded {
                        {render_taste_dna_skeleton()}
                    } else {
                        TasteDnaBar {
                            profile: culture.clone(),
                            live_weather_location: live_loc,
                            on_edit: open_culture_editor,
                        }

                        if editing_culture() {
                        div { class: "rounded-[12px] bg-beet-surface-high border border-beet-border-default p-4 space-y-4",
                            div { class: "flex items-center justify-between",
                                h3 { class: "text-[14px] font-semibold text-beet-text-primary",
                                    "Tune Cultural Profile"
                                }
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center justify-center min-h-[36px] px-3 rounded-[8px] text-[12px] font-medium text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer",
                                    onclick: move |_| editing_culture.set(false),
                                    "Cancel"
                                }
                            }

                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3",
                                label { class: "space-y-1 block",
                                    span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                        "Home Country (ISO-2)"
                                    }
                                    input {
                                        r#type: "text",
                                        maxlength: "2",
                                        placeholder: "FR, US, JP…",
                                        value: "{country_input}",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary uppercase",
                                        oninput: move |evt| country_input.set(evt.value()),
                                    }
                                }
                                label { class: "space-y-1 block",
                                    span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                        "Languages (comma-separated)"
                                    }
                                    input {
                                        r#type: "text",
                                        placeholder: "fr, en",
                                        value: "{langs_input}",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary",
                                        oninput: move |evt| langs_input.set(evt.value()),
                                    }
                                }
                            }

                            label { class: "space-y-1 block",
                                span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                    "Weather City (optional)"
                                }
                                input {
                                    r#type: "text",
                                    maxlength: "100",
                                    placeholder: "Auto (by IP) or city, e.g. Lyon",
                                    value: "{weather_city_input}",
                                    class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary",
                                    oninput: move |evt| weather_city_input.set(evt.value()),
                                }
                                p { class: "text-[11px] text-beet-text-tertiary",
                                    "Used for Rainy / Snow / Storm / Sunny mixes. Leave blank for automatic IP weather."
                                }
                            }

                            label { class: "flex items-start gap-2.5 rounded-[8px] bg-beet-sunken border border-beet-border-default px-3 py-2.5 cursor-pointer",
                                input {
                                    key: "live-loc-{live_loc_reset_gen()}",
                                    r#type: "checkbox",
                                    checked: live_loc,
                                    disabled: toggling_live_loc(),
                                    class: "mt-0.5 h-4 w-4 rounded accent-beet-leaf-solid cursor-pointer disabled:opacity-50",
                                    onchange: on_toggle_live_location,
                                }
                                div { class: "space-y-0.5",
                                    span { class: "block text-[13px] font-medium text-beet-text-primary",
                                        "Live approximate location"
                                    }
                                    p { class: "text-[11px] text-beet-text-tertiary",
                                        "Follows your local weather as you travel (~11 km city accuracy, never stores exact GPS)"
                                    }
                                }
                            }

                            div { class: "space-y-1.5",
                                div { class: "flex items-center justify-between text-[12px]",
                                    span { class: "text-beet-text-secondary", "Local Culture Share" }
                                    span { class: "tabular-nums-mono font-semibold text-beet-accent-text",
                                        "{ratio_pct}% LOCAL · {100u8.saturating_sub(ratio_pct())}% INTL"
                                    }
                                }
                                input {
                                    r#type: "range",
                                    min: "0",
                                    max: "100",
                                    value: "{ratio_pct}",
                                    class: "w-full accent-beet-accent-solid cursor-pointer",
                                    oninput: move |evt| {
                                        if let Ok(v) = evt.value().parse::<u8>() {
                                            ratio_pct.set(v.min(100));
                                        }
                                    },
                                }
                            }

                            div { class: "flex justify-end",
                                button {
                                    r#type: "button",
                                    disabled: saving_culture(),
                                    class: "inline-flex items-center gap-1.5 h-9 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                                    onclick: save_culture,
                                    if saving_culture() {
                                        IconLoader { size: 14 }
                                        span { "Saving…" }
                                    } else {
                                        span { "Save Taste DNA" }
                                    }
                                }
                            }
                        }
                    }
                    }
                }

                // On-Demand Seed Radio Starter
                section { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 flex flex-col justify-between gap-4",
                    div { class: "space-y-1.5",
                        div { class: "flex items-center gap-2 text-beet-accent-text",
                            IconRadio { size: 17 }
                            h3 { class: "text-[16px] font-semibold text-beet-text-primary",
                                "Instant Seed Radio"
                            }
                        }
                        p { class: "text-[13px] text-beet-text-secondary",
                            "Enter any artist to launch an instant radio station blending owned library matches with similar-artist neighbors."
                        }
                    }

                    form {
                        class: "flex flex-col sm:flex-row items-stretch sm:items-center gap-2.5",
                        onsubmit: launch_seed_radio,
                        input {
                            r#type: "text",
                            value: "{radio_artist}",
                            placeholder: "Artist name (e.g. Daft Punk, Khruangbin…)",
                            class: "flex-1 min-w-0 h-10 px-3.5 rounded-full bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[14px] text-beet-text-primary placeholder:text-beet-text-tertiary",
                            oninput: move |evt| radio_artist.set(evt.value()),
                        }
                        button {
                            r#type: "submit",
                            disabled: radio_loading() || radio_artist().trim().is_empty(),
                            class: "inline-flex items-center justify-center gap-1.5 h-10 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer shrink-0",
                            if radio_loading() {
                                IconLoader { size: 14 }
                                span { "Starting…" }
                            } else {
                                IconPlay { size: 14, filled: true }
                                span { "Start Radio" }
                            }
                        }
                    }
                }
            }

            // 4. Contextual & Collection Mix Sleeves
            if !other_mixes.is_empty() {
                MixSleeveShelves {
                    mixes: other_mixes,
                    id_prefix: "disc".to_string(),
                    active_mix_slug: player.active_mix_slug(),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refresh_discovery_stays_disabled_until_config_loads() {
        assert!(is_refresh_discovery_disabled(false, false, false, false));
        assert!(!is_refresh_discovery_disabled(false, true, false, false));
        assert!(is_refresh_discovery_disabled(false, true, true, false));
        assert!(is_refresh_discovery_disabled(false, true, false, true));
        assert!(is_refresh_discovery_disabled(true, true, false, false));
    }

    #[test]
    fn stale_terminal_progress_is_ignored_until_new_run_is_observed() {
        let stale_complete = DiscoveryProgress {
            status: GenerationStatus::Complete,
            started_at: Some("2026-11-27T08:00:00Z".into()),
            ..Default::default()
        };
        // Prior Complete cached before click must NOT fire when awaiting new run.
        assert!(!is_fresh_terminal_progress(
            &stale_complete,
            false,
            true,
            Some("2026-11-27T08:00:00Z"),
        ));

        let stale_error = DiscoveryProgress {
            status: GenerationStatus::Error,
            started_at: Some("2026-11-27T08:00:00Z".into()),
            ..Default::default()
        };
        assert!(!is_fresh_terminal_progress(
            &stale_error,
            false,
            true,
            Some("2026-11-27T08:00:00Z"),
        ));

        // Instant finish of a NEW run (different started_at) IS accepted while awaiting_new_run.
        let instant_complete = DiscoveryProgress {
            status: GenerationStatus::Complete,
            started_at: Some("2026-11-27T08:02:00Z".into()),
            ..Default::default()
        };
        assert!(is_fresh_terminal_progress(
            &instant_complete,
            false,
            true,
            Some("2026-11-27T08:00:00Z"),
        ));

        // Terminal after observing Running is always accepted.
        assert!(is_fresh_terminal_progress(
            &stale_complete,
            true,
            false,
            Some("2026-11-27T08:00:00Z"),
        ));
    }
}
