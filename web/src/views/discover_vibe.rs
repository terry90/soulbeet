//! Web containers wiring shared `ui::components::vibe::*` panels to Dioxus server functions
//! (`Play a Mood`, `Living Mixes Studio`, and `Your Sound`) inside `/discover?panel=...`.

use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixTrack, SetMixEnabledRequest, UpsertContextualMixRequest,
};
use shared::vibe::{SaveVibeMixRequest, VibeFilter, VibePreviewRequest, VibePreviewResponse};
use ui::soulbeet_i18n::use_locale_signal;
use ui::{
    friendly_error, use_player, CoverArtMode, LivingMixesStudio, Locale, PlayAMoodPanel,
    PlayerTrack, Translator, YourSoundPortraitPanel,
};

fn peek_translator(locale: Option<Signal<Locale>>) -> Translator {
    Translator(locale.map(|s| *s.peek()).unwrap_or(Locale::En))
}

use crate::auth::use_auth;
use crate::web_player::use_studio;
use crate::Route;

#[component]
pub(super) fn WebPlayAMoodView() -> Element {
    let locale = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();

    let mut caps_tick = use_signal(|| 0u64);
    let caps_res = use_resource(move || {
        let _ = caps_tick();
        async move { auth.call(api::get_vibe_capabilities()).await }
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

    // Apply any new pre-filter arriving while Play a Mood is already mounted.
    use_effect(move || {
        if let Some(incoming) = (studio.vibe_initial_filter)() {
            studio.vibe_initial_filter.set(None);
            filter.set(incoming);
        }
    });

    // 140 ms debounced live preview with monotonic `req_id` guard.
    use_effect(move || {
        let current_filter = filter();
        let offline = player.offline_only();
        if offline {
            preview_loading.set(false);
            return;
        }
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
            let result = auth.call(api::preview_vibe_mix(req)).await;
            if *preview_req_id.peek() != next_req {
                return;
            }
            match result {
                Ok(resp) => {
                    preview.set(Some(resp));
                    preview_error.set(None);
                }
                Err(e) => {
                    preview_error.set(Some(friendly_error(&e)));
                }
            }
            preview_loading.set(false);
        });
    });

    let caps_loaded = caps_res.read();
    let (capabilities, capabilities_loading, capabilities_error) = match &*caps_loaded {
        None => (None, true, None),
        Some(Ok(c)) => (Some(c.clone()), false, None),
        Some(Err(e)) => (None, false, Some(friendly_error(e))),
    };
    drop(caps_loaded);

    let editing_mix = (studio.vibe_editing_mix)();

    let on_play_now = move |active_filter: VibeFilter| {
        if *playing_now.peek() {
            return;
        }
        if player.offline_only() {
            studio.show_toast(peek_translator(locale).discover_offline_mood_toast());
            return;
        }
        playing_now.set(true);
        spawn(async move {
            let t = peek_translator(locale);
            let seed = chrono::Utc::now().timestamp_millis().unsigned_abs();
            let req = VibePreviewRequest {
                filter: active_filter,
                limit: Some(50),
                shuffle_seed: Some(seed),
            };
            match auth.call(api::preview_vibe_mix(req)).await {
                Ok(resp) => {
                    let tracks: Vec<PlayerTrack> = resp
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_contextual(t))
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast(t.discover_no_mood_matches_toast());
                    } else {
                        let count = tracks.len();
                        let label = if resp.generated_title.trim().is_empty() {
                            t.discover_mood_mix_fallback().to_string()
                        } else {
                            resp.generated_title
                        };
                        player.play_queue(tracks, 0);
                        studio.show_toast(t.discover_playing_mood_toast(count as u64, &label));
                    }
                }
                Err(e) => {
                    studio.show_toast(t.discover_start_mix_failed(friendly_error(&e)));
                }
            }
            playing_now.set(false);
        });
    };

    let on_play_preview_track = move |track: ContextualMixTrack| {
        let pt = studio.track_from_contextual(&track);
        player.play_track(pt);
    };

    let on_save_living_mix = move |req: SaveVibeMixRequest| {
        if *saving_mix.peek() {
            return;
        }
        saving_mix.set(true);
        save_error.set(None);
        spawn(async move {
            match auth.call(api::save_vibe_as_living_mix(req)).await {
                Ok(def) => {
                    let name = def
                        .custom_name
                        .clone()
                        .unwrap_or_else(|| def.slug.clone());
                    studio.vibe_editing_mix.set(None);
                    studio.trigger_contextual_mixes_refresh();
                    let next_tick = save_success_tick.peek().wrapping_add(1);
                    save_success_tick.set(next_tick);
                    studio.show_toast(
                        peek_translator(locale).discover_saved_living_mix_toast(&name),
                    );
                }
                Err(e) => {
                    save_error.set(Some(friendly_error(&e)));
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
            offline_mode: player.offline_only(),
            cover_mode: CoverArtMode::Web,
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
pub(super) fn WebLivingMixesView() -> Element {
    let locale = use_locale_signal();
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut refresh_tick = use_signal(|| 0u64);
    let mut local_defs = use_signal(|| None::<Vec<ContextualMixDefinition>>);
    let mut toggling_slug = use_signal(|| None::<String>);
    let mut mutating = use_signal(|| false);
    let mut mutation_error = use_signal(|| None::<String>);
    let mut mutation_success_tick = use_signal(|| 0u64);

    let defs_res = use_resource(move || {
        let _ = refresh_tick();
        let _ = (studio.mixes_rev)();
        async move { auth.call(api::list_contextual_mix_definitions()).await }
    });

    use_effect(move || {
        if let Some(Ok(list)) = defs_res.read().as_ref() {
            local_defs.set(Some(list.clone()));
        }
    });

    let defs_guard = defs_res.read();
    let (definitions, loading, error) = match (&*local_defs.read(), &*defs_guard) {
        (Some(list), _) => (list.clone(), false, None),
        (None, None) => (Vec::new(), true, None),
        (None, Some(Ok(list))) => (list.clone(), false, None),
        (None, Some(Err(e))) => (Vec::new(), false, Some(friendly_error(e))),
    };
    drop(defs_guard);

    let on_toggle_enabled = move |(slug, enabled): (String, bool)| {
        if toggling_slug.peek().is_some() {
            return;
        }
        toggling_slug.set(Some(slug.clone()));
        mutation_error.set(None);
        spawn(async move {
            let req = SetMixEnabledRequest {
                slug: slug.clone(),
                enabled,
            };
            match auth.call(api::set_contextual_mix_enabled(req)).await {
                Ok(updated) => {
                    if let Some(ref mut list) = *local_defs.write() {
                        if let Some(slot) = list.iter_mut().find(|d| d.slug == updated.slug) {
                            *slot = updated.clone();
                        }
                    }
                    studio.trigger_contextual_mixes_refresh();
                    let t = peek_translator(locale);
                    studio.show_toast(if enabled {
                        t.discover_living_mix_enabled_toast()
                    } else {
                        t.discover_living_mix_muted_toast()
                    });
                }
                Err(e) => {
                    mutation_error.set(Some(friendly_error(&e)));
                }
            }
            toggling_slug.set(None);
        });
    };

    let on_upsert_definition = move |req: UpsertContextualMixRequest| {
        if *mutating.peek() {
            return;
        }
        mutating.set(true);
        mutation_error.set(None);
        spawn(async move {
            match auth.call(api::upsert_contextual_mix_definition(req)).await {
                Ok(saved) => {
                    let name = saved
                        .custom_name
                        .clone()
                        .unwrap_or_else(|| saved.slug.clone());
                    let next_ok = mutation_success_tick.peek().wrapping_add(1);
                    mutation_success_tick.set(next_ok);
                    refresh_tick += 1;
                    studio.trigger_contextual_mixes_refresh();
                    studio.show_toast(
                        peek_translator(locale).discover_saved_living_mix_toast(&name),
                    );
                }
                Err(e) => {
                    mutation_error.set(Some(friendly_error(&e)));
                }
            }
            mutating.set(false);
        });
    };

    let on_delete_definition = move |slug: String| {
        if *mutating.peek() {
            return;
        }
        mutating.set(true);
        mutation_error.set(None);
        spawn(async move {
            match auth.call(api::delete_contextual_mix_definition(slug.clone())).await {
                Ok(()) => {
                    if let Some(ref mut list) = *local_defs.write() {
                        list.retain(|d| d.slug != slug);
                    }
                    let next_ok = mutation_success_tick.peek().wrapping_add(1);
                    mutation_success_tick.set(next_ok);
                    refresh_tick += 1;
                    studio.trigger_contextual_mixes_refresh();
                    studio.show_toast(peek_translator(locale).discover_living_mix_removed_toast());
                }
                Err(e) => {
                    mutation_error.set(Some(friendly_error(&e)));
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
            is_admin: auth.is_admin(),
            current_user_id: auth.user_id(),
            offline_mode: player.offline_only(),
            toggling_slug: toggling_slug(),
            mutating: mutating(),
            mutation_error: mutation_error(),
            mutation_success_tick: mutation_success_tick(),
            on_toggle_enabled,
            on_play_mix: move |slug| studio.play_contextual_mix(auth, player, slug),
            on_tune_in_mixer: move |(def, filter)| {
                studio.vibe_editing_mix.set(Some(def));
                studio.vibe_initial_filter.set(Some(filter));
                nav.replace(Route::DiscoverPage {
                    panel: Some("mood".to_string()),
                });
            },
            on_upsert_definition,
            on_delete_definition,
            on_new_in_mixer: move |_| {
                studio.vibe_editing_mix.set(None);
                studio.vibe_initial_filter.set(Some(VibeFilter::default()));
                nav.replace(Route::DiscoverPage {
                    panel: Some("mood".to_string()),
                });
            },
            on_retry: move |_| refresh_tick += 1,
        }
    }
}

#[component]
pub(super) fn WebYourSoundView() -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut refresh_tick = use_signal(|| 0u64);
    let portrait_res = use_resource(move || {
        let _ = refresh_tick();
        async move { auth.call(api::get_your_sound_portrait()).await }
    });

    let guard = portrait_res.read();
    let (portrait, loading, error) = match &*guard {
        None => (None, true, None),
        Some(Ok(p)) => (Some(p.clone()), false, None),
        Some(Err(e)) => (None, false, Some(friendly_error(e))),
    };
    drop(guard);

    rsx! {
        YourSoundPortraitPanel {
            portrait,
            loading,
            error,
            offline_mode: player.offline_only(),
            cover_mode: CoverArtMode::Web,
            on_retry: move |_| refresh_tick += 1,
            on_open_play_a_mood: move |filter| {
                studio.vibe_editing_mix.set(None);
                studio.vibe_initial_filter.set(Some(filter));
                nav.replace(Route::DiscoverPage {
                    panel: Some("mood".to_string()),
                });
            },
            on_click_artist: Some(EventHandler::new(move |artist: String| {
                studio.navigate_to_artist(nav, artist);
            })),
        }
    }
}
