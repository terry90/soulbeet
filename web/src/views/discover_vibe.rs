//! Web containers wiring shared `ui::components::vibe::*` panels to Dioxus server functions
//! (`Play a Mood`, `Living Mixes Studio`, and `Your Sound`) inside `/discover?panel=...`.

use dioxus::prelude::*;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixTrack, SetMixEnabledRequest, UpsertContextualMixRequest,
};
use shared::vibe::{SaveVibeMixRequest, VibeFilter};
use ui::soulbeet_i18n::use_locale_signal;
use ui::{
    friendly_error, use_mood_mixer, use_player, CoverArtMode, LivingMixesStudio, Locale,
    MoodSource, MoodStart, MoodStartEnd, NoAnswer, NotSaved, PlayAMoodPanel, Translator,
    YourSoundPortraitPanel,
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

    let mut mixer = use_mood_mixer(
        || studio.vibe_initial_filter.peek().clone().unwrap_or_default(),
        move || {
            if player.offline_only() {
                MoodSource::OfflineOnly
            } else {
                MoodSource::Library("web".to_string())
            }
        },
        move || async move { auth.call(api::get_vibe_capabilities()).await.map_err(NoAnswer::from) },
        move |request| async move {
            auth.call(api::preview_vibe_mix(request)).await.map_err(NoAnswer::from)
        },
    );
    let mut saving_mix = use_signal(|| false);
    let mut save_error = use_signal(|| None::<String>);
    let mut save_success_tick = use_signal(|| 0u64);

    // Apply any new pre-filter arriving while Play a Mood is already mounted.
    use_effect(move || {
        if let Some(incoming) = (studio.vibe_initial_filter)() {
            studio.vibe_initial_filter.set(None);
            mixer.filter.set(incoming);
        }
    });

    let play = move |start: Option<MoodStart>| {
        let Some(start) = start else { return };
        let seed = chrono::Utc::now().timestamp_millis().unsigned_abs();
        let request = start.request(seed);
        let mood = start.filter.clone();
        spawn(async move {
            let reply = async {
                auth.call(api::preview_vibe_mix(request)).await.map_err(NoAnswer::from)
            };
            let t = peek_translator(locale);
            match mixer.finish_start(player, start, reply).await {
                MoodStartEnd::Play(songs) => {
                    let songs = songs.iter().map(|song| studio.track_from_contextual(song)).collect();
                    player.play_mood(songs, mood);
                }
                MoodStartEnd::Empty => studio.show_toast(t.discover_no_mood_matches_toast()),
                MoodStartEnd::Failed => studio.show_toast(t.vibe_mood_start_failed()),
                MoodStartEnd::Superseded => {}
            }
        });
    };

    let on_play_sample = move |track: ContextualMixTrack| {
        player.play_track(studio.track_from_contextual(&track));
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
                Err(error) => {
                    let words = NotSaved::from(error).words(peek_translator(locale));
                    save_error.set(Some(words.to_string()));
                }
            }
            saving_mix.set(false);
        });
    };

    rsx! {
        div { class: "[--mood-side:1rem] sm:[--mood-side:1.5rem] [--mood-above:calc(8px-1.75rem)] sm:[--mood-above:calc(8px-2rem)] [--mood-page-end:1.5rem] [--mood-below:4rem]",
            PlayAMoodPanel {
                capabilities: mixer.capabilities(),
                filter: (mixer.filter)(),
                stage: mixer.stage(),
                library_songs: mixer.library_songs(),
                starting: mixer.starting(),
                samples: mixer.samples(),
                editing_mix: (studio.vibe_editing_mix)(),
                saving_mix: saving_mix(),
                save_error: save_error(),
                save_success_tick: save_success_tick(),
                cover_mode: CoverArtMode::Web,
                on_filter_change: move |next| mixer.filter.set(next),
                on_play: move |()| play(mixer.start_current(player)),
                on_play_mood: move |mood| play(mixer.start_mood(player, mood)),
                on_play_sample,
                on_save_living_mix,
                on_retry: move |()| mixer.retry(),
                on_go_online: move |()| player.set_offline_only(false),
                on_clear_editing_mix: move |()| studio.vibe_editing_mix.set(None),
            }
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
            on_go_online: move |()| player.set_offline_only(false),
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
            on_go_online: move |()| player.set_offline_only(false),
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
