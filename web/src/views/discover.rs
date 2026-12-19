//! Discover view: Consolidated header with Taste & Weather modal and refresh,
//! Section 01 Right Now (slim Seasonal Spotlight + max 3 active Moments + All Moments modal),
//! Section 02 Your Sound (adaptive Daily Mixes + compact Fresh Discovery Triage Strip + 3 Rolling mini-sleeves),
//! and Section 03 From Your Vault (Forgotten Gems, Fresh Arrivals, and Time Capsules modal).

use dioxus::prelude::*;
use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase};
use shared::recommendation::UpdateCultureProfileRequest;
use shared::system::NavidromeStatus;
use ui::i18n::{
    format_profile_phase_short_localized, format_relative_timestamp_localized,
    format_rolling_profile_label_localized,
};
use ui::soulbeet_i18n::use_locale_signal;
use ui::{
    friendly_error, normalize_mix_slug, partition_discover_mixes, use_i18n, use_player,
    ArtFallbackKind, CoverImage, DiscoverSubPanel, IconCheck, IconChevronRight, IconDiscover,
    IconLoader, IconPause, IconPlay, IconRefreshCw, IconSkipForward, IconSlidersHorizontal,
    IconThumbsDown, Locale, Modal, TasteDnaBar, Translator,
};

use super::discover_cards::{
    DailyMixCard, MixSheetPreviewModal, MomentSleeveCard, RollingMiniSleeve,
    SeasonalSpotlightStrip, TimeCapsulesHubCard, VaultSleeveCard,
};
use super::discover_vibe::{WebLivingMixesView, WebPlayAMoodView, WebYourSoundView};
use crate::auth::use_auth;
use crate::web_player::{
    fetch_browser_coarse_coords, fetch_contextual_mixes_at, fetch_contextual_mixes_with_context,
    use_studio,
};
use crate::Route;

fn peek_translator(locale: Option<Signal<Locale>>) -> Translator {
    Translator(locale.map(|s| *s.peek()).unwrap_or(Locale::En))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DailyMixTab {
    Core,
    Specialty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveDiscoverModal {
    TasteAndWeather,
    AllMoments,
    TimeCapsules,
}

fn discovery_progress_summary_localized(
    progress: &DiscoveryProgress,
    t: Translator,
) -> (String, u32) {
    if progress.profiles.is_empty() {
        return (t.discover_preparing_recs().to_string(), 8);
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
                    let display_profile = if pp.profile.starts_with("Seasonal:") {
                        pp.profile.as_str()
                    } else {
                        format_rolling_profile_label_localized(&pp.profile, t)
                    };
                    let phase_label = format_profile_phase_short_localized(pp.phase, t);
                    if pp.total > 0 {
                        active_label = Some(format!(
                            "{}: {} ({}/{})",
                            display_profile, phase_label, pp.current, pp.total
                        ));
                    } else {
                        active_label = Some(format!("{}: {}", display_profile, phase_label));
                    }
                }
            }
        }
    }

    let pct = ((completed_units / total_profiles) * 100.0)
        .round()
        .clamp(6.0, 98.0) as u32;
    let label = active_label.unwrap_or_else(|| t.discover_generating_fresh().to_string());
    (label, pct)
}

#[cfg(test)]
fn discovery_progress_summary(progress: &DiscoveryProgress) -> (String, u32) {
    discovery_progress_summary_localized(progress, Translator(Locale::En))
}

/// Returns true when `progress` is a terminal snapshot belonging to a newly triggered run
/// (never a stale `Complete`/`Error` left over from before the user clicked Refresh).
fn is_fresh_terminal_progress(
    progress: &DiscoveryProgress,
    observed_running: bool,
    awaiting_new_run: bool,
    pre_click_started_at: Option<&str>,
) -> bool {
    if !progress.is_terminal() {
        return false;
    }
    observed_running
        || (awaiting_new_run && progress.started_at.as_deref() != pre_click_started_at)
}

/// Returns true while the Refresh button must stay non-interactive
/// (including before `get_discovery_config` resolves so it never flashes enabled then disabled).
fn is_refresh_discovery_disabled(
    is_generating: bool,
    cfg_loaded: bool,
    discovery_disabled: bool,
    nav_unlinked: bool,
) -> bool {
    is_generating || !cfg_loaded || discovery_disabled || nav_unlinked
}

fn render_triage_strip_skeleton(t: Translator) -> Element {
    rsx! {
        div {
            role: "status",
            aria_label: "{t.discover_loading_triage_aria()}",
            class: "rounded-[15px] bg-beet-surface border border-beet-border-subtle p-3.5 sm:px-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3 animate-pulse motion-reduce:animate-none",
            div { class: "flex items-center gap-3 min-w-0 flex-1",
                div { class: "w-12 h-12 rounded-[10px] bg-beet-surface-high shrink-0" }
                div { class: "flex-1 min-w-0 space-y-2",
                    div { class: "h-4 w-44 max-w-[65%] rounded bg-beet-surface-high" }
                    div { class: "h-3 w-32 max-w-[45%] rounded bg-beet-surface-high/70" }
                }
            }
            div { class: "grid grid-cols-3 sm:flex items-center gap-2 shrink-0",
                div { class: "h-10 sm:w-20 rounded-[8px] bg-beet-surface-high" }
                div { class: "h-10 sm:w-20 rounded-[8px] bg-beet-surface-high" }
                div { class: "h-10 sm:w-20 rounded-[8px] bg-beet-surface-high" }
            }
        }
    }
}

fn render_discover_loading_skeleton(t: Translator) -> Element {
    rsx! {
        div {
            role: "status",
            aria_label: "{t.discover_loading_feed_aria()}",
            class: "space-y-8 animate-pulse motion-reduce:animate-none",
            section { class: "space-y-3.5",
                div { class: "h-5 w-32 rounded bg-beet-surface-high" }
                div { class: "h-[112px] w-full rounded-[15px] bg-beet-surface border border-beet-border-subtle" }
                div { class: "grid grid-cols-1 md:grid-cols-3 gap-3",
                    for i in 0..3 {
                        div {
                            key: "disc-skel-moment-{i}",
                            class: "h-[144px] rounded-[15px] bg-beet-surface border border-beet-border-subtle",
                        }
                    }
                }
            }
            section { class: "space-y-3.5",
                div { class: "h-5 w-36 rounded bg-beet-surface-high" }
                {render_triage_strip_skeleton(t)}
                div { class: "grid grid-cols-1 md:grid-cols-3 gap-2.5",
                    for i in 0..3 {
                        div {
                            key: "disc-skel-roll-{i}",
                            class: "h-16 rounded-[12px] bg-beet-surface border border-beet-border-subtle",
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn DiscoverPage(#[props(default)] panel: Option<String>) -> Element {
    let t = use_i18n();
    let locale = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut deck_cursor = use_signal(|| 0usize);
    let mut daily_tab = use_signal(|| DailyMixTab::Core);
    let mut active_modal = use_signal(|| None::<ActiveDiscoverModal>);
    let mut country_input = use_signal(String::new);
    let mut langs_input = use_signal(String::new);
    let mut weather_city_input = use_signal(String::new);
    let mut ratio_pct = use_signal(|| 45u8);

    // Open Taste & Weather directly when navigated via `/discover?panel=taste` (e.g. top-bar culture pill).
    // Subscribe to `studio.culture_loaded` so cold-loading `/discover?panel=taste` hydrates the real profile.
    use_effect(use_reactive(&panel, move |p| {
        let _ = (studio.culture_loaded)();
        if p.as_deref() == Some("taste") {
            let culture = studio.culture_profile.peek().clone();
            country_input.set(culture.home_country.clone().unwrap_or_default());
            langs_input.set(culture.preferred_languages.join(", "));
            weather_city_input.set(culture.weather_city.clone().unwrap_or_default());
            ratio_pct.set((culture.local_culture_ratio.clamp(0.0, 1.0) * 100.0).round() as u8);
            if *active_modal.peek() != Some(ActiveDiscoverModal::TasteAndWeather) {
                active_modal.set(Some(ActiveDiscoverModal::TasteAndWeather));
            }
        }
    }));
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

    // Fallback poll every 2.5s only while generation is active and live WebSocket is disconnected.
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

    // React to server progress transitions (Running -> Complete / Error).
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
                        auth.call(api::list_pending_discovery_tracks()),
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
                    let t_toast = peek_translator(locale);
                    studio.show_toast(t_toast.discover_refreshed_toast(u64::from(total_new)));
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
                    .unwrap_or_else(|| {
                        peek_translator(locale)
                            .discover_generation_failed()
                            .to_string()
                    });
                refresh_error.set(Some(msg));
            }
            _ => {}
        }
    });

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
        .map(|ts| t.discover_updated_ago(format_relative_timestamp_localized(ts, t)));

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

    let mixes = {
        let raw_mixes = studio.contextual_mixes.read();
        ui::overlay_mix_preparation(&raw_mixes, current_progress.as_ref())
    };
    let awaiting_initial_mixes = !mixes_loaded && mixes.is_empty();
    let groups = partition_discover_mixes(&mixes);

    let culture = studio.culture_profile.read().clone();
    let local_code = culture
        .effective_country()
        .map(|c| c.to_ascii_uppercase())
        .unwrap_or_else(|| t.discover_culture_local_short().to_string());
    let local_ratio_display =
        (culture.local_culture_ratio.clamp(0.0, 1.0) * 100.0).round() as u8;

    let visible_triage = studio.visible_triage_tracks();
    let triage_loading = !triage_loaded && visible_triage.is_empty();
    let active_mix_norm = player.active_mix_slug().map(|s| normalize_mix_slug(&s));
    let is_mix_active = |slug: &str| {
        active_mix_norm
            .as_deref()
            .is_some_and(|a| a == normalize_mix_slug(slug))
    };

    let open_taste_modal = {
        let culture = culture.clone();
        move |_| {
            country_input.set(culture.home_country.clone().unwrap_or_default());
            langs_input.set(culture.preferred_languages.join(", "));
            weather_city_input.set(culture.weather_city.clone().unwrap_or_default());
            ratio_pct.set((culture.local_culture_ratio.clamp(0.0, 1.0) * 100.0).round() as u8);
            active_modal.set(Some(ActiveDiscoverModal::TasteAndWeather));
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
                    active_modal.set(None);
                    nav.replace(Route::DiscoverPage { panel: None });
                    studio.show_toast(peek_translator(locale).discover_taste_weather_saved());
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
                    studio.show_toast(
                        peek_translator(locale)
                            .discover_taste_weather_save_error(friendly_error(&e)),
                    );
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
            if want_enabled {
                match fetch_browser_coarse_coords(true).await {
                    crate::web_player::BrowserGeoResult::Coords(lat, lon) => {
                        studio.set_live_weather_location(true);
                        if let Ok(refreshed) =
                            fetch_contextual_mixes_at(&auth, Some((lat, lon))).await
                        {
                            studio.apply_contextual_mixes_if_current(gen, refreshed);
                        }
                        studio.show_toast(peek_translator(locale).discover_live_weather_enabled());
                    }
                    crate::web_player::BrowserGeoResult::PermissionDenied
                    | crate::web_player::BrowserGeoResult::Unavailable => {
                        studio.set_live_weather_location(false);
                        live_loc_reset_gen += 1;
                        studio.show_toast(
                            peek_translator(locale).discover_live_weather_unavailable(),
                        );
                    }
                }
            } else {
                studio.set_live_weather_location(false);
                if let Ok(refreshed) = fetch_contextual_mixes_at(&auth, None).await {
                    studio.apply_contextual_mixes_if_current(gen, refreshed);
                }
            }
            toggling_live_loc.set(false);
        });
    };

    // Determine Daily Mixes active slice (silently omitted when empty)
    let has_core_daily = !groups.core_daily_mixes.is_empty();
    let has_specialty_daily = !groups.specialty_daily_mixes.is_empty();
    let has_any_daily = has_core_daily || has_specialty_daily;
    let effective_daily_tab = if daily_tab() == DailyMixTab::Specialty && has_specialty_daily {
        DailyMixTab::Specialty
    } else if has_core_daily {
        DailyMixTab::Core
    } else {
        DailyMixTab::Specialty
    };
    let shown_daily_mixes = if effective_daily_tab == DailyMixTab::Specialty {
        &groups.specialty_daily_mixes
    } else {
        &groups.core_daily_mixes
    };

    let daily_grid_desktop = match shown_daily_mixes.len() {
        1 => "md:grid-cols-1 md:max-w-[340px]",
        2 => "md:grid-cols-2",
        _ => "md:grid-cols-3",
    };

    let moments_grid_desktop = match groups.primary_moments.len() {
        1 => "md:grid-cols-1 md:max-w-[360px]",
        2 => "md:grid-cols-2",
        _ => "md:grid-cols-3",
    };

    let has_right_now = groups.seasonal.is_some() || !groups.primary_moments.is_empty();
    let has_vault = groups.forgotten_gems.is_some()
        || groups.fresh_arrivals.is_some()
        || !groups.qualifying_decades.is_empty();
    let has_both_fg_fa = groups.forgotten_gems.is_some() && groups.fresh_arrivals.is_some();

    let pinned_moment_slugs: Vec<String> = groups
        .primary_moments
        .iter()
        .map(|m| m.slug.clone())
        .collect();

    let active_panel = DiscoverSubPanel::from_query(panel.as_deref());

    rsx! {
        div { class: "space-y-7 sm:space-y-8 min-w-0",
            // 0. Consolidated Discover Header
            header { class: "space-y-3",
                div { class: "flex flex-wrap items-center justify-between gap-2.5 min-w-0",
                    div { class: "min-w-0",
                        h1 { class: "text-[22px] sm:text-[24px] font-bold tracking-[-0.025em] leading-tight text-beet-text-primary",
                            "{t.discover_title()}"
                        }
                        if let Some(ref updated) = last_updated_label {
                            p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary mt-0.5",
                                "{updated}"
                            }
                        }
                    }

                    div { class: "flex items-center gap-2 shrink-0 max-w-full",
                        button {
                            r#type: "button",
                            title: "{t.discover_taste_weather_btn_title()}",
                            class: "inline-flex items-center gap-1.5 min-h-[44px] sm:min-h-[36px] px-3 sm:px-3.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text hover:bg-beet-accent-surface/80 hover:border-beet-accent/50 text-[12px] font-medium transition-colors cursor-pointer max-w-[240px] sm:max-w-none",
                            onclick: open_taste_modal,
                            IconSlidersHorizontal { size: 14 }
                            span { class: "truncate",
                                "{t.discover_taste_weather_pill(&local_code, local_ratio_display)}"
                            }
                        }
                        button {
                            r#type: "button",
                            disabled: refresh_disabled,
                            aria_label: if is_generating { t.discover_refreshing_aria() } else { t.discover_refresh_aria() },
                            title: "{t.discover_refresh_aria()}",
                            class: "inline-flex items-center justify-center gap-1.5 min-w-[44px] min-h-[44px] sm:min-w-0 sm:min-h-[36px] sm:px-3.5 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-strong text-[12px] font-medium disabled:opacity-45 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors shrink-0",
                            onclick: handle_refresh_discovery,
                            IconRefreshCw {
                                size: 14,
                                class: if is_generating { "animate-spin motion-reduce:animate-none".to_string() } else { String::new() },
                            }
                            span { class: "hidden sm:inline",
                                if is_generating { "{t.discover_refreshing()}" } else { "{t.discover_refresh()}" }
                            }
                        }
                    }
                }

                // Sub-navigation strip synced via `/discover?panel=...`
                nav {
                    aria_label: "{t.discover_sections_aria()}",
                    class: "flex items-center gap-1.5 overflow-x-auto no-scrollbar pb-0.5",
                    for tab in DiscoverSubPanel::ALL.iter().copied() {
                        {
                            let is_active = active_panel == tab;
                            let tab_cls = if is_active {
                                "inline-flex items-center justify-center min-h-[38px] sm:min-h-[34px] px-3.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text text-[12.5px] font-semibold whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                            } else {
                                "inline-flex items-center justify-center min-h-[38px] sm:min-h-[34px] px-3.5 rounded-full bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default text-[12.5px] font-medium whitespace-nowrap shrink-0 cursor-pointer transition-colors"
                            };
                            rsx! {
                                button {
                                    key: "disc-tab-{tab.label()}",
                                    r#type: "button",
                                    aria_current: if is_active { Some("page") } else { None },
                                    class: "{tab_cls}",
                                    onclick: move |_| {
                                        nav.replace(Route::DiscoverPage {
                                            panel: tab.query_value().map(str::to_string),
                                        });
                                    },
                                    "{tab.label_localized(t)}"
                                }
                            }
                        }
                    }
                }

                // Setup prompts when Navidrome is unlinked or Discovery is disabled
                if nav_unlinked {
                    div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-accent-surface border border-beet-accent-solid/30 px-3.5 py-2.5 text-[12px] text-beet-accent-text",
                        span { "{t.discover_connect_nav_banner()}" }
                        Link {
                            to: Route::SettingsPage {
                                tab: Some("account".to_string()),
                            },
                            class: "font-semibold underline underline-offset-2 hover:brightness-110 shrink-0",
                            "{t.discover_open_account_settings()}"
                        }
                    }
                } else if discovery_disabled {
                    div { class: "flex flex-wrap items-center justify-between gap-2 rounded-[10px] bg-beet-surface border border-beet-border-subtle px-3.5 py-2.5 text-[12px] text-beet-text-secondary",
                        span { "{t.discover_disabled_short_banner()}" }
                        Link {
                            to: Route::SettingsPage {
                                tab: Some("discovery".to_string()),
                            },
                            class: "font-semibold text-beet-leaf-text hover:underline shrink-0",
                            "{t.discover_enable_in_settings()}"
                        }
                    }
                }

                // Compact progress bar while discovery generation is running
                if is_generating {
                    {
                        let (status_label, pct) = current_progress
                            .as_ref()
                            .filter(|p| p.status == GenerationStatus::Running)
                            .map(|p| discovery_progress_summary_localized(p, t))
                            .unwrap_or_else(|| (t.discover_starting_refresh().to_string(), 8));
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

            if active_panel == DiscoverSubPanel::PlayAMood {
                WebPlayAMoodView {}
            } else if active_panel == DiscoverSubPanel::LivingMixes {
                WebLivingMixesView {}
            } else if active_panel == DiscoverSubPanel::YourSound {
                WebYourSoundView {}
            } else if awaiting_initial_mixes {
                {render_discover_loading_skeleton(t)}
            } else {
                div { class: "space-y-8 min-w-0",
                    // Section 1: Right Now
                    if has_right_now {
                        section { class: "space-y-3.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2 min-w-0",
                                div { class: "flex items-center gap-2 min-w-0",
                                    span { class: "tabular-nums-mono text-[10.5px] uppercase tracking-[0.08em] text-beet-text-tertiary shrink-0",
                                        "01"
                                    }
                                    h2 { class: "text-[17px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                                        "{t.discover_section_right_now()}"
                                    }
                                }
                                if !groups.all_moments.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1 min-h-[44px] sm:min-h-[32px] px-3 rounded-full bg-beet-surface-low border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-strong transition-colors shrink-0 cursor-pointer",
                                        onclick: move |_| active_modal.set(Some(ActiveDiscoverModal::AllMoments)),
                                        span { "{t.discover_all_moments_count(groups.all_moments.len())}" }
                                        IconChevronRight { size: 13 }
                                    }
                                }
                            }

                            if let Some(ref pack) = groups.seasonal {
                                SeasonalSpotlightStrip {
                                    pack: pack.clone(),
                                    is_active: is_mix_active(&pack.slug),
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
                                            key: "disc-rn-{idx}-{mix.slug}",
                                            mix: mix.clone(),
                                            id_prefix: format!("disc-rn-{idx}"),
                                            is_active: is_mix_active(&mix.slug),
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

                    // Section 2: Your Sound (Daily Mixes + Fresh Discovery)
                    section { class: "space-y-3.5 min-w-0",
                        div { class: "flex items-center justify-between gap-2 min-w-0",
                            div { class: "flex items-center gap-2 min-w-0",
                                span { class: "tabular-nums-mono text-[10.5px] uppercase tracking-[0.08em] text-beet-text-tertiary shrink-0",
                                    "02"
                                }
                                h2 { class: "text-[17px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                                    "{t.vibe_panel_your_sound()}"
                                }
                            }
                        }

                        // Sub-section 2a: Daily Mixes (silently omitted when empty)
                        if has_any_daily {
                            div { class: "space-y-3 min-w-0",
                                div { class: "flex items-center justify-between gap-2 min-w-0",
                                    h3 { class: "text-[13px] font-semibold tracking-[-0.01em] text-beet-text-secondary truncate",
                                        "{t.discover_daily_mixes()}"
                                    }
                                    if has_core_daily && has_specialty_daily {
                                        div {
                                            role: "tablist",
                                            aria_label: "{t.discover_daily_categories_aria()}",
                                            class: "inline-flex items-center p-0.5 rounded-full bg-beet-surface-low border border-beet-border-default shrink-0",
                                            button {
                                                r#type: "button",
                                                role: "tab",
                                                aria_selected: if effective_daily_tab == DailyMixTab::Core { "true" } else { "false" },
                                                class: if effective_daily_tab == DailyMixTab::Core {
                                                    "min-h-[44px] sm:min-h-[30px] px-3 rounded-full bg-beet-surface-highest text-beet-text-primary text-[11.5px] font-semibold transition-colors cursor-pointer"
                                                } else {
                                                    "min-h-[44px] sm:min-h-[30px] px-3 rounded-full text-beet-text-tertiary hover:text-beet-text-primary text-[11.5px] font-medium transition-colors cursor-pointer"
                                                },
                                                onclick: move |_| daily_tab.set(DailyMixTab::Core),
                                                "{t.discover_daily_tab_core()}"
                                            }
                                            button {
                                                r#type: "button",
                                                role: "tab",
                                                aria_selected: if effective_daily_tab == DailyMixTab::Specialty { "true" } else { "false" },
                                                class: if effective_daily_tab == DailyMixTab::Specialty {
                                                    "min-h-[44px] sm:min-h-[30px] px-3 rounded-full bg-beet-surface-highest text-beet-text-primary text-[11.5px] font-semibold transition-colors cursor-pointer"
                                                } else {
                                                    "min-h-[44px] sm:min-h-[30px] px-3 rounded-full text-beet-text-tertiary hover:text-beet-text-primary text-[11.5px] font-medium transition-colors cursor-pointer"
                                                },
                                                onclick: move |_| daily_tab.set(DailyMixTab::Specialty),
                                                "{t.discover_daily_tab_specialty_count(groups.specialty_daily_mixes.len())}"
                                            }
                                        }
                                    }
                                }

                                div { class: "flex md:grid {daily_grid_desktop} gap-3 overflow-x-auto md:overflow-visible snap-x snap-mandatory no-scrollbar -mx-1 px-1 pb-1 md:mx-0 md:px-0 md:pb-0",
                                    for (idx, mix) in shown_daily_mixes.iter().enumerate() {
                                        DailyMixCard {
                                            key: "disc-dm-{idx}-{mix.slug}",
                                            mix: mix.clone(),
                                            id_prefix: format!("disc-dm-{idx}"),
                                            is_active: is_mix_active(&mix.slug),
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

                        // Sub-section 2b: Fresh Discovery (Compact Triage Strip + 3 Rolling Mini-Sleeves)
                        div { class: "space-y-3 min-w-0",
                            div { class: "flex items-center justify-between gap-2 min-w-0 pt-1",
                                div { class: "flex items-center gap-2 min-w-0",
                                    h3 { class: "text-[13px] font-semibold tracking-[-0.01em] text-beet-text-secondary truncate",
                                        "{t.discover_fresh_discovery()}"
                                    }
                                    if triage_loading {
                                        span {
                                            aria_hidden: "true",
                                            class: "h-5 w-20 rounded-full bg-beet-surface-high border border-beet-border-subtle animate-pulse motion-reduce:animate-none",
                                        }
                                    } else {
                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface-low border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[10.5px] font-semibold uppercase tracking-[0.04em] shrink-0",
                                            "{t.discover_pending_pill(visible_triage.len())}"
                                        }
                                    }
                                }
                            }

                            // Compact Triage Strip
                            if triage_loading {
                                {render_triage_strip_skeleton(t)}
                            } else if visible_triage.is_empty() {
                                div { class: "rounded-[15px] bg-beet-surface-low border border-beet-border-subtle px-4 py-3.5 flex items-center gap-3 min-w-0",
                                    span { class: "w-9 h-9 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary flex items-center justify-center shrink-0",
                                        IconDiscover { size: 16 }
                                    }
                                    div { class: "min-w-0 flex-1",
                                        p { class: "text-[13.5px] font-semibold text-beet-text-primary truncate",
                                            "{t.discover_all_caught_up()}"
                                        }
                                        p { class: "text-[12px] text-beet-text-secondary truncate",
                                            "{t.discover_all_reviewed()}"
                                        }
                                    }
                                }
                            } else {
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
                                    let expiring_soon = track.days_remaining.is_some_and(|d| d <= 1);
                                    let friendly_profile = format_rolling_profile_label_localized(&active_dt.profile, t);
                                    let sub_line = match track.album.as_deref().map(str::trim).filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(&track.title)) {
                                        Some(alb) => format!("{} · {alb}", track.artist),
                                        None => track.artist.clone(),
                                    };
                                    let actions_grid = if deck_len > 1 {
                                        "grid grid-cols-[1fr_1fr_auto] sm:flex items-center gap-2 shrink-0"
                                    } else {
                                        "grid grid-cols-2 sm:flex items-center gap-2 shrink-0"
                                    };

                                    rsx! {
                                        div {
                                            class: "rounded-[15px] border border-beet-border-default p-3.5 sm:px-4 flex flex-col sm:flex-row sm:items-center justify-between gap-3 min-w-0",
                                            style: "background:linear-gradient(100deg, rgba(38, 19, 61, 0.92), rgba(22, 10, 36, 0.98));",

                                            // Left: Artwork Play/Pause + track identity
                                            div { class: "flex items-center gap-3 min-w-0 flex-1",
                                                button {
                                                    r#type: "button",
                                                    aria_label: if is_playing {
                                                        t.mix_card_pause_aria(&track.title)
                                                    } else {
                                                        t.mix_card_play_aria(&track.title)
                                                    },
                                                    class: "relative w-12 h-12 rounded-[10px] overflow-hidden bg-beet-surface-low border border-beet-border-default hover:border-beet-accent/50 shrink-0 flex items-center justify-center group cursor-pointer transition-colors",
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
                                                        icon_size: 20,
                                                    }
                                                    span { class: "absolute inset-0 bg-beet-canvas/45 group-hover:bg-beet-canvas/60 flex items-center justify-center transition-colors",
                                                        span {
                                                            class: if is_playing {
                                                                "w-7 h-7 rounded-full bg-beet-leaf-solid text-beet-leaf-ink flex items-center justify-center"
                                                            } else {
                                                                "w-7 h-7 rounded-full bg-black/60 border border-white/25 text-beet-text-primary group-hover:bg-beet-leaf-solid group-hover:text-beet-leaf-ink group-hover:border-transparent flex items-center justify-center transition-colors"
                                                            },
                                                            if is_playing {
                                                                IconPause { size: 12 }
                                                            } else {
                                                                IconPlay { size: 12, filled: true, class: "ml-0.5".to_string() }
                                                            }
                                                        }
                                                    }
                                                }

                                                div { class: "min-w-0 flex-1 space-y-0.5",
                                                    div { class: "flex items-center gap-1.5 min-w-0 overflow-hidden",
                                                        if expiring_soon {
                                                            span { class: "px-2 py-0.5 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text tabular-nums-mono text-[9.5px] font-semibold uppercase tracking-[0.05em] shrink-0",
                                                                "{t.discover_expiring_soon()}"
                                                            }
                                                        } else {
                                                            span { class: "px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text tabular-nums-mono text-[9.5px] font-semibold uppercase tracking-[0.05em] shrink-0",
                                                                "{t.discover_picked_for_you()}"
                                                            }
                                                        }
                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-subtle text-beet-text-secondary tabular-nums-mono text-[9.5px] font-semibold uppercase tracking-[0.04em] truncate",
                                                            "{friendly_profile}"
                                                        }
                                                    }
                                                    p {
                                                        class: "text-[14.5px] font-bold tracking-[-0.015em] text-beet-text-primary leading-snug truncate",
                                                        title: "{track.title}",
                                                        "{track.title}"
                                                    }
                                                    p {
                                                        class: "text-[12px] text-beet-text-secondary truncate",
                                                        title: "{sub_line}",
                                                        "{sub_line}"
                                                    }
                                                }
                                            }

                                            // Right / Bottom: Drop / Keep / Skip
                                            div { class: "{actions_grid}",
                                                button {
                                                    r#type: "button",
                                                    title: "{t.discover_drop_undo_title()}",
                                                    class: "min-w-0 inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[38px] px-2 sm:px-3.5 rounded-[8px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary text-[12px] font-semibold cursor-pointer transition-colors",
                                                    onclick: move |_| studio.drop_track(auth, player, t_drop.clone()),
                                                    IconThumbsDown { size: 13 }
                                                    span { class: "truncate", "{t.discover_drop()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    class: "min-w-0 inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[38px] px-2 sm:px-4 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold cursor-pointer transition-[filter]",
                                                    onclick: move |_| studio.keep_track(auth, player, t_keep.clone()),
                                                    IconCheck { size: 13 }
                                                    span { class: "truncate", "{t.discover_keep()}" }
                                                }
                                                if deck_len > 1 {
                                                    button {
                                                        r#type: "button",
                                                        aria_label: "{t.discover_triage_skip()}",
                                                        title: "{t.discover_triage_skip()}",
                                                        class: "min-w-[44px] min-h-[44px] w-[44px] h-[44px] sm:w-auto sm:h-auto sm:min-w-0 sm:min-h-[38px] inline-flex items-center justify-center gap-1.5 px-0 sm:px-3.5 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-strong text-[12px] font-semibold cursor-pointer transition-colors",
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
                                                        IconSkipForward { size: 13 }
                                                        span { class: "hidden sm:inline truncate", "{t.discover_triage_skip()}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // 3 Compact Rolling Mini-Sleeves (Fresh Picks, Comfort Zone, Deep Cuts)
                            if !groups.rolling_mixes.is_empty() {
                                div { class: "flex md:grid md:grid-cols-3 gap-2.5 overflow-x-auto md:overflow-visible snap-x snap-mandatory no-scrollbar -mx-1 px-1 pb-1 md:mx-0 md:px-0 md:pb-0",
                                    for (idx, mix) in groups.rolling_mixes.iter().enumerate() {
                                        RollingMiniSleeve {
                                            key: "disc-roll-{idx}-{mix.slug}",
                                            mix: mix.clone(),
                                            id_prefix: format!("disc-roll-{idx}"),
                                            is_active: is_mix_active(&mix.slug),
                                            class: "shrink-0 w-[216px] md:w-auto snap-start".to_string(),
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

                    // Section 3: From Your Vault
                    if has_vault {
                        section { class: "space-y-3.5 min-w-0",
                            div { class: "flex items-center justify-between gap-2 min-w-0",
                                div { class: "flex items-center gap-2 min-w-0",
                                    span { class: "tabular-nums-mono text-[10.5px] uppercase tracking-[0.08em] text-beet-text-tertiary shrink-0",
                                        "03"
                                    }
                                    h2 { class: "text-[17px] font-bold tracking-[-0.02em] text-beet-text-primary truncate",
                                        "{t.discover_section_vault()}"
                                    }
                                }
                            }

                            div { class: "grid grid-cols-2 md:grid-cols-3 gap-2.5 sm:gap-3",
                                if let Some(ref fg) = groups.forgotten_gems {
                                    VaultSleeveCard {
                                        mix: fg.clone(),
                                        id_prefix: "disc-vault-fg".to_string(),
                                        is_active: is_mix_active(&fg.slug),
                                        on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                                        on_open: move |slug| {
                                            nav.push(Route::MixDetailPage { slug });
                                        },
                                    }
                                }
                                if let Some(ref fa) = groups.fresh_arrivals {
                                    VaultSleeveCard {
                                        mix: fa.clone(),
                                        id_prefix: "disc-vault-fa".to_string(),
                                        is_active: is_mix_active(&fa.slug),
                                        on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                                        on_open: move |slug| {
                                            nav.push(Route::MixDetailPage { slug });
                                        },
                                    }
                                }
                                if !groups.qualifying_decades.is_empty() {
                                    TimeCapsulesHubCard {
                                        decades: groups.qualifying_decades.clone(),
                                        class: if has_both_fg_fa {
                                            "col-span-2 md:col-span-1".to_string()
                                        } else {
                                            String::new()
                                        },
                                        on_open: move |_| {
                                            active_modal.set(Some(ActiveDiscoverModal::TimeCapsules));
                                        },
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Modal 1: Taste & Weather
            if active_modal() == Some(ActiveDiscoverModal::TasteAndWeather) {
                Modal {
                    on_close: move |_| {
                        active_modal.set(None);
                        nav.replace(Route::DiscoverPage { panel: None });
                    },
                    max_width_class: Some("max-w-xl".to_string()),
                    header: rsx! {
                        div { class: "min-w-0",
                            h2 { class: "text-[17px] font-bold tracking-[-0.02em] text-beet-text-primary",
                                "{t.discover_taste_weather_title()}"
                            }
                            p { class: "text-[12px] text-beet-text-tertiary mt-0.5",
                                "{t.discover_taste_modal_subtitle()}"
                            }
                        }
                    },
                    footer: rsx! {
                        div { class: "flex items-center justify-end gap-2.5",
                            button {
                                r#type: "button",
                                class: "inline-flex items-center justify-center min-h-[44px] sm:min-h-[40px] px-4 rounded-full bg-beet-surface border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                onclick: move |_| {
                                    active_modal.set(None);
                                    nav.replace(Route::DiscoverPage { panel: None });
                                },
                                "{t.settings_cancel()}"
                            }
                            button {
                                r#type: "button",
                                disabled: saving_culture(),
                                class: "inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[40px] px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[13px] font-semibold hover:brightness-105 disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]",
                                onclick: save_culture,
                                if saving_culture() {
                                    IconLoader { size: 14 }
                                    span { "{t.vibe_modal_saving()}" }
                                } else {
                                    span { "{t.vibe_modal_save_changes()}" }
                                }
                            }
                        }
                    },

                    div { class: "space-y-4",
                        TasteDnaBar {
                            profile: culture.clone(),
                            live_weather_location: live_loc,
                        }

                        div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-4 space-y-4",
                            div { class: "space-y-1.5",
                                div { class: "flex items-center justify-between gap-2 text-[12.5px]",
                                    span { class: "font-semibold text-beet-text-primary",
                                        "{t.discover_local_music_balance()}"
                                    }
                                    span { class: "tabular-nums-mono font-semibold text-beet-accent-text",
                                        "{t.discover_culture_split(ratio_pct(), t.discover_culture_local_short(), 100u8.saturating_sub(ratio_pct()), t.discover_culture_intl_short())}"
                                    }
                                }
                                input {
                                    r#type: "range",
                                    min: "0",
                                    max: "100",
                                    value: "{ratio_pct}",
                                    class: "w-full accent-beet-leaf-solid cursor-pointer",
                                    oninput: move |evt| {
                                        if let Ok(v) = evt.value().parse::<u8>() {
                                            ratio_pct.set(v.min(100));
                                        }
                                    },
                                }
                            }

                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3",
                                label { class: "space-y-1 block",
                                    span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                        "{t.discover_home_country_label()}"
                                    }
                                    input {
                                        r#type: "text",
                                        maxlength: "2",
                                        placeholder: "{t.discover_home_country_placeholder()}",
                                        value: "{country_input}",
                                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary uppercase",
                                        oninput: move |evt| country_input.set(evt.value()),
                                    }
                                }
                                label { class: "space-y-1 block",
                                    span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                        "{t.discover_preferred_languages_label()}"
                                    }
                                    input {
                                        r#type: "text",
                                        placeholder: "{t.discover_preferred_languages_placeholder()}",
                                        value: "{langs_input}",
                                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary",
                                        oninput: move |evt| langs_input.set(evt.value()),
                                    }
                                }
                            }

                            label { class: "space-y-1 block",
                                span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary",
                                    "{t.discover_weather_city_label()}"
                                }
                                input {
                                    r#type: "text",
                                    maxlength: "100",
                                    placeholder: "{t.discover_weather_city_placeholder()}",
                                    value: "{weather_city_input}",
                                    class: "w-full h-10 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid/60 text-[13px] text-beet-text-primary",
                                    oninput: move |evt| weather_city_input.set(evt.value()),
                                }
                                p { class: "text-[11px] text-beet-text-tertiary",
                                    "{t.discover_weather_city_hint()}"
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
                                        "{t.discover_live_location_label()}"
                                    }
                                    p { class: "text-[11px] text-beet-text-tertiary",
                                        "{t.discover_live_location_hint()}"
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // Modal 2: All Moments (with track preview right below inside the same modal)
            if active_modal() == Some(ActiveDiscoverModal::AllMoments) && !groups.all_moments.is_empty() {
                MixSheetPreviewModal {
                    title: t.discover_all_moments_count(groups.all_moments.len()),
                    subtitle: t.discover_all_moments_subtitle().to_string(),
                    mixes: groups.all_moments.clone(),
                    pinned_slugs: pinned_moment_slugs,
                    is_decade_mode: false,
                    on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                    on_close: move |_| active_modal.set(None),
                }
            }

            // Modal 3: Time Capsules (qualifying decades >= 10 tracks with track preview right below)
            if active_modal() == Some(ActiveDiscoverModal::TimeCapsules) && !groups.qualifying_decades.is_empty() {
                MixSheetPreviewModal {
                    title: t.discover_time_capsules().to_string(),
                    subtitle: t.discover_time_capsules_subtitle().to_string(),
                    mixes: groups.qualifying_decades.clone(),
                    is_decade_mode: true,
                    on_play: move |slug| studio.play_contextual_mix(auth, player, slug),
                    on_close: move |_| active_modal.set(None),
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

    #[test]
    fn discovery_progress_summary_uses_friendly_profile_and_phase_labels() {
        let progress = DiscoveryProgress {
            status: GenerationStatus::Running,
            profiles: vec![shared::navidrome::ProfileProgress {
                profile: "Conservative".into(),
                phase: ProfilePhase::PullingCandidates,
                current: 0,
                total: 0,
            }],
            ..Default::default()
        };
        let (label, _) = discovery_progress_summary(&progress);
        assert_eq!(label, "Comfort Zone: Scanning");

        let seasonal = DiscoveryProgress {
            status: GenerationStatus::Running,
            profiles: vec![shared::navidrome::ProfileProgress {
                profile: "Seasonal: Cozy Winter".into(),
                phase: ProfilePhase::GeneratingRecommendations,
                current: 3,
                total: 10,
            }],
            ..Default::default()
        };
        let (seasonal_label, _) = discovery_progress_summary(&seasonal);
        assert_eq!(seasonal_label, "Seasonal: Cozy Winter: Curating (3/10)");
    }
}
