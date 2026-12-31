//! Concrete Web HTML5 `<audio>` player host, Soulbeet Connect WebSocket client,
//! Acquire & Play live handoff manager, OpenSubsonic scrobble tracker, and unified
//! curation/discovery state context.

mod clips;
mod connect;
mod curation;
mod device_moves;
mod favorites;
mod hearts;
mod library_imports;
mod list_freshness;
mod mix_context;
mod music_server;
mod player_host;
pub mod resume;
mod session;
mod share_inbox;
#[cfg(any(feature = "web", test))]
mod stream_end;
mod studio_context;
mod sync_ws;
mod triage;
mod types;
mod waiting_removals;

#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dioxus::logger::tracing::warn;
use dioxus::prelude::*;
use futures::channel::mpsc::UnboundedSender;
use shared::client::{ClientBootstrap, ConnectClientMessage, ConnectDevice, DeleteGuardPreview, TrackLyrics};
use shared::download::{ArchivalUpgradeJob, DownloadProgress};
use shared::endless::EndlessFeel;
use shared::events::{DomainRevisions, StateDomain};
use shared::navidrome::{DiscoveryProgress, DiscoveryTrack};
use shared::recommendation::{ContextualMixDefinition, ContextualMixSummary, UserCultureProfile};
use shared::vibe::{TrackSoundProfile, VibeFilter};
use ui::{
    use_offline_only_memo, AlbumDeletions, AutoDownloadSignal, ConnectHubStatus, DrawerTab,
    PlayerCommand, PlayerContext, PlayerState, PlayerTrack, ShareModalTarget,
};

use crate::auth::use_auth;
use crate::navidrome_web::{
    fetch_playlists, fetch_recent_albums, SubsonicAlbumSummary,
    SubsonicPlaylistSummary,
};

pub use mix_context::{
    fetch_browser_coarse_coords, fetch_contextual_mixes_at, fetch_contextual_mixes_with_context,
    BrowserGeoResult,
};
pub use favorites::FavoritesState;
pub use session::clear_persisted_web_session;
pub use share_inbox::use_shared_songs_requests;
pub use studio_context::{play_inspected, use_studio, WebStudioContext};
#[cfg(test)]
pub(crate) use types::{count_acquire_needs_attention, count_total_needs_attention};
pub(crate) use types::{is_player_track_hidden_by_pending_drop, is_shown_in_mix};
pub use types::{
    acquire_key, AcquireTrackState, GuardModalState, ManualChoiceModalState, PlaylistModalState,
    TrackCurationOverride,
};

use hearts::Hearts;
use connect::{load_or_create_device_id, load_or_detect_device_name};
use mix_context::load_live_weather_location;
use session::{
    hydrate_initial_player_state, load_web_prefs, load_web_session,
    persisted_session_matches_user,
};
use types::LocalPlaybackBackup;

/// Shared reactive playback and endless-refill signals passed into player/connect hooks.
#[derive(Clone, Copy)]
struct PlaybackSignals {
    pub player_state: Signal<PlayerState>,
    pub position_secs: Signal<f64>,
    pub duration_secs: Signal<f64>,
    pub seek_revision: Signal<u64>,
    pub resume_on_endless_append: Signal<Option<u64>>,
    pub endless_in_flight: Signal<bool>,
    pub endless_cooldown: Signal<Option<(u64, EndlessFeel, i64)>>,
    pub endless_empty_key: Signal<Option<(u64, String, EndlessFeel)>>,
    pub last_synced_endless_settings: Signal<Option<(bool, EndlessFeel)>>,
}

/// Shared reactive Soulbeet Connect remote-control signals passed into hooks.
#[derive(Clone, Copy)]
struct ConnectSignals {
    pub controlled_device_id: Signal<Option<String>>,
    pub left_devices: Signal<ui::LeftDevices>,
    /// The controlled device as it was before it left the list.
    pub last_seen_device: Signal<Option<ConnectDevice>>,
    pub taken_music: Signal<Option<ui::TakenMusic>>,
    pub remote_queue_window_offset: Signal<usize>,
    pub local_backup: Signal<Option<LocalPlaybackBackup>>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub remote_vol_debounce_gen: Signal<u64>,
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub local_vol_publish_gen: Signal<u64>,
}

/// Host provider mounting `PlayerContext`, `WebStudioContext`, HTML5 `<audio>`,
/// `WS /api/downloads/updates`, `WS /api/ws/connect`, and initial bootstrap/discovery data.
#[component]
pub fn WebStudioProvider(children: Element) -> Element {
    let auth = use_auth();

    // Hydrate persisted preferences (localStorage) and per-tab playback session (sessionStorage)
    // synchronously BEFORE Connect pushes its initial snapshot so other devices never see the
    // queue vanish across a page reload. Reject and clear any session owned by a different user.
    let initial_hydrated = use_hook(|| {
        let prefs = load_web_prefs();
        let current_uid = auth.peek_user_id();
        let session = match load_web_session() {
            Some(sess) if persisted_session_matches_user(&sess, current_uid.as_deref()) => {
                Some(sess)
            }
            Some(_) => {
                clear_persisted_web_session();
                None
            }
            None => None,
        };
        Rc::new(std::cell::RefCell::new(Some(hydrate_initial_player_state(
            prefs,
            session,
            current_uid.as_deref(),
        ))))
    });
    let mut init_taken = initial_hydrated.borrow_mut().take();
    let player_state = use_signal(|| {
        init_taken
            .as_mut()
            .map(|b| std::mem::take(&mut b.0))
            .unwrap_or_default()
    });
    let position_secs = use_signal(|| init_taken.as_ref().map(|b| b.1).unwrap_or(0.0));
    let duration_secs = use_signal(|| init_taken.as_ref().map(|b| b.2).unwrap_or(0.0));
    let offline_only = use_offline_only_memo(player_state);
    let active_play = use_signal(|| init_taken.as_ref()?.3.as_ref()?.active_play.clone());
    #[cfg(feature = "web")]
    let initial_pending_restore = init_taken.and_then(|b| b.3);

    let bootstrap = use_signal(|| None::<ClientBootstrap>);
    let bootstrap_loaded = use_signal(|| false);
    let server_question = use_signal(music_server::ServerQuestion::default);
    let browse_loaded = use_signal(|| false);
    let triage_loaded = use_signal(|| false);
    let mixes_loaded = use_signal(|| false);
    let culture_loaded = use_signal(|| false);
    let upgrades_loaded = use_signal(|| false);
    let list_freshness = list_freshness::use_list_freshness();
    let connect_devices = use_signal(Vec::<ConnectDevice>::new);
    let connect_status = use_signal(|| ConnectHubStatus::Connecting);
    let local_device_id = use_signal(load_or_create_device_id);
    let local_device_name = use_signal(load_or_detect_device_name);
    let member_volume = use_signal(|| None);
    let mut controlled_device_id = use_signal(|| None::<String>);
    let connect_outbound = use_signal(|| None::<UnboundedSender<ConnectClientMessage>>);
    let connect_ui_action = use_signal(|| None::<Callback<ui::DeviceAct>>);
    let device_moves = ui::use_device_moves();
    let mut left_devices = use_signal(ui::LeftDevices::default);
    let mut last_seen_device = use_signal(|| None::<ConnectDevice>);
    let mut taken_music = ui::use_taken_music(player_state);
    let remote_queue_window_offset = use_signal(|| 0usize);
    let mut local_backup = use_signal(|| None::<LocalPlaybackBackup>);
    let remote_vol_debounce_gen = use_signal(|| 0u64);
    let local_vol_publish_gen = use_signal(|| 0u64);
    let downloads = use_signal::<HashMap<String, DownloadProgress>>(HashMap::new);
    let downloads_drawer_open = use_signal(|| false);
    let downloads_toggle_ref = use_signal(|| None::<Rc<MountedData>>);
    let inbox = share_inbox::use_web_share_inbox(auth);
    let outdated = use_signal(|| false);
    let acquire_states = use_signal::<HashMap<String, AcquireTrackState>>(HashMap::new);
    let acquired_songs = use_signal(HashMap::<String, PlayerTrack>::new);
    let manual_choice_modal = use_signal(|| None::<ManualChoiceModalState>);
    let pending_drops = ui::use_pending_drops();
    let guard_modal = use_signal(|| None::<GuardModalState>);
    let album_deletions = use_signal(AlbumDeletions::default);
    let deleted_song_ids = use_signal(Vec::<String>::new);
    let deleted_album_ids = use_signal(Vec::<String>::new);
    let playlist_modal = use_signal(|| None::<PlaylistModalState>);
    let undo = ui::use_undo_host();
    let ratings = ui::use_ratings(undo);
    let decisions = ui::use_decisions_provider();
    let share_modal = use_signal(|| None::<ShareModalTarget>);
    let inspected_track = use_signal(|| None::<PlayerTrack>);
    let drawer_tab = use_signal(|| None::<DrawerTab>);
    let sheet_lyrics = use_signal(|| false);
    let cmdk_open = use_signal(|| false);
    let shortcuts_modal_open = use_signal(|| false);
    let retag_modal_song_id = use_signal(|| None::<String>);
    let library_care_backfill = use_signal(|| None::<shared::library_care::BackfillJobStatus>);
    let notices = ui::use_notices();
    let kept_imports = ui::use_kept_imports();
    let playlists = use_signal(Vec::<SubsonicPlaylistSummary>::new);
    let playlists_refresh_tick = use_signal(|| 0u64);
    let selected_playlist_id = use_signal(|| None::<String>);
    let recent_albums = use_signal(Vec::<SubsonicAlbumSummary>::new);
    let first_songs_link = use_signal(String::new);
    let starred_tracks = use_signal(Vec::<PlayerTrack>::new);
    let favorites = use_signal(FavoritesState::default);
    let favorites_request = use_signal(|| 0u64);
    let hearts = use_signal(Hearts::default);
    let triage_tracks = use_signal(Vec::<DiscoveryTrack>::new);
    let triage_loaded_for = use_signal(|| None::<String>);
    let triage_request = use_signal(|| 0u64);
    let pending_discovery_songs = use_signal(HashMap::new);
    let discovery_lifetimes = use_signal::<HashMap<String, u32>>(HashMap::new);
    let contextual_mixes = use_signal(Vec::<ContextualMixSummary>::new);
    let contextual_mixes_gen = use_signal(|| 0u64);
    let contextual_mixes_refresh_tick = use_signal(|| 0u64);
    let mix_refresh_tick = use_signal(|| 0u64);
    let committed_drops = use_signal(Vec::<(u64, String, Option<String>)>::new);
    let culture_profile = use_signal(UserCultureProfile::default);
    let curation_overrides = use_signal::<HashMap<String, TrackCurationOverride>>(HashMap::new);
    let lyrics = use_signal(Vec::<TrackLyrics>::new);
    let lyrics_song_id = use_signal(|| None::<String>);
    let lyrics_loading = use_signal(|| false);
    let lyrics_fetched = use_signal(|| false);
    let lyrics_req_id = use_signal(|| 0u64);
    let lyrics_error = use_signal(|| None::<String>);
    let seek_revision = use_signal(|| 0u64);
    let inspector_guard_preview = use_signal(|| None::<DeleteGuardPreview>);
    let inspector_guard_song_id = use_signal(|| None::<String>);
    let inspector_guard_loading = use_signal(|| false);
    let guard_preview_req_id = use_signal(|| 0u64);
    let inspector_sound_profile = use_signal(|| None::<TrackSoundProfile>);
    let inspector_sound_profile_song_id = use_signal(|| None::<String>);
    let inspector_sound_profile_loading = use_signal(|| false);
    let inspector_sound_profile_error = use_signal(|| None::<String>);
    let sound_profile_req_id = use_signal(|| 0u64);
    let vibe_initial_filter = use_signal(|| None::<VibeFilter>);
    let vibe_editing_mix = use_signal(|| None::<ContextualMixDefinition>);
    let connect_queue_rev = use_signal(|| 0u64);
    let transfer_gen = use_signal(|| 0u64);
    let connect_hydration_gen = use_signal(|| None::<u64>);
    let pending_connect_transfer = use_signal(|| None);
    let connect_queue_edits = use_signal(ui::ConnectQueueEdits::default);
    let radio_req_gen = use_signal(|| 0u64);
    let search_query_override = use_signal(|| None::<String>);
    let archival_upgrades = use_signal(Vec::<ArchivalUpgradeJob>::new);
    let library_imports = library_imports::use_library_import_list(auth);
    let live_weather_location = use_signal(load_live_weather_location);
    let ws_connected = use_signal(|| false);
    let server_epoch = use_signal(|| None::<String>);
    let applied_revisions = use_signal(DomainRevisions::default);
    let dirty_domains = use_signal(HashSet::<StateDomain>::new);
    let library_rev = use_signal(|| 0u64);
    let playlists_rev = use_signal(|| 0u64);
    let mixes_rev = use_signal(|| 0u64);
    let discovery_rev = use_signal(|| 0u64);
    let curation_rev = use_signal(|| 0u64);
    let settings_rev = use_signal(|| 0u64);
    let discovery_progress = use_signal(|| None::<DiscoveryProgress>);
    let mixes_valid_until_unix_ms = use_signal(|| None::<i64>);
    let mixes_last_local_clock = use_signal(|| None::<(u8, u8)>);
    let session_gen = use_signal(|| 0u64);
    let settings_ctx = try_use_context::<ui::Settings>();
    let resume_on_endless_append = use_signal(|| None::<u64>);
    let endless_in_flight = use_signal(|| false);
    let endless_cooldown = use_signal(|| None::<(u64, EndlessFeel, i64)>);
    let endless_empty_key = use_signal(|| None::<(u64, String, EndlessFeel)>);
    let last_synced_endless_settings = use_signal(|| None::<(bool, EndlessFeel)>);

    let auto_download_signal = use_signal(Vec::<shared::download::AutoDownloadEvent>::new);
    use_context_provider(|| AutoDownloadSignal(auto_download_signal));

    #[cfg(feature = "web")]
    let redial = use_hook(crate::websocket::Redial::default);
    let attempt = use_callback({
        #[cfg(feature = "web")]
        let redial = redial.clone();
        move |()| -> ui::Attempt {
            #[cfg(feature = "web")]
            return Box::pin(redial.now());
            #[cfg(not(feature = "web"))]
            return Box::pin(async {});
        }
    });
    ui::use_transfers_link_provider(list_freshness.shown(), attempt);
    ui::use_outdated_page_provider(outdated.into());

    let studio = use_context_provider(|| WebStudioContext {
        bootstrap,
        bootstrap_loaded,
        server_question,
        browse_loaded,
        triage_loaded,
        mixes_loaded,
        culture_loaded,
        upgrades_loaded,
        list_freshness,
        connect_devices,
        connect_status,
        local_device_id,
        local_device_name,
        member_volume,
        controlled_device_id,
        connect_outbound,
        connect_ui_action,
        device_moves,
        downloads,
        downloads_drawer_open,
        downloads_toggle_ref,
        inbox,
        outdated,
        acquire_states,
        acquired_songs,
        manual_choice_modal,
        pending_drops,
        decisions,
        guard_modal,
        album_deletions,
        deleted_song_ids,
        deleted_album_ids,
        playlist_modal,
        undo,
        ratings,
        share_modal,
        inspected_track,
        drawer_tab,
        sheet_lyrics,
        cmdk_open,
        shortcuts_modal_open,
        retag_modal_song_id,
        library_care_backfill,
        notices,
        kept_imports,
        playlists,
        playlists_refresh_tick,
        selected_playlist_id,
        recent_albums,
        first_songs_link,
        starred_tracks,
        favorites,
        favorites_request,
        hearts,
        triage_tracks,
        triage_loaded_for,
        triage_request,
        active_play,
        pending_discovery_songs,
        discovery_lifetimes,
        contextual_mixes,
        contextual_mixes_gen,
        contextual_mixes_refresh_tick,
        mix_refresh_tick,
        committed_drops,
        culture_profile,
        curation_overrides,
        lyrics,
        lyrics_song_id,
        lyrics_loading,
        lyrics_fetched,
        lyrics_req_id,
        lyrics_error,
        inspector_guard_preview,
        inspector_guard_song_id,
        inspector_guard_loading,
        guard_preview_req_id,
        inspector_sound_profile,
        inspector_sound_profile_song_id,
        inspector_sound_profile_loading,
        inspector_sound_profile_error,
        sound_profile_req_id,
        vibe_initial_filter,
        vibe_editing_mix,
        connect_queue_rev,
        transfer_gen,
        connect_hydration_gen,
        pending_connect_transfer,
        connect_queue_edits,
        radio_req_gen,
        search_query_override,
        archival_upgrades,
        library_imports,
        live_weather_location,
        ws_connected,
        server_epoch,
        applied_revisions,
        dirty_domains,
        library_rev,
        playlists_rev,
        mixes_rev,
        discovery_rev,
        curation_rev,
        settings_rev,
        discovery_progress,
        mixes_valid_until_unix_ms,
        mixes_last_local_clock,
        session_gen,
        settings: settings_ctx,
    });


    let playback = PlaybackSignals {
        player_state,
        position_secs,
        duration_secs,
        seek_revision,
        resume_on_endless_append,
        endless_in_flight,
        endless_cooldown,
        endless_empty_key,
        last_synced_endless_settings,
    };
    let connect = ConnectSignals {
        controlled_device_id,
        left_devices,
        last_seen_device,
        taken_music,
        remote_queue_window_offset,
        local_backup,
        remote_vol_debounce_gen,
        local_vol_publish_gen,
    };

    let clip_slot = use_hook(clips::ClipSlot::default);
    #[cfg(feature = "web")]
    let (dispatcher_slot, audio_handle) =
        player_host::use_web_audio_engine(auth, studio, playback, initial_pending_restore, clip_slot.clone());

    #[cfg(feature = "web")]
    player_host::use_replay_gain_source_effect(playback, &audio_handle);

    player_host::use_pending_discovery_sync_effect(
        #[cfg(feature = "web")]
        auth,
        studio,
        playback,
        #[cfg(feature = "web")]
        &audio_handle,
    );

    // Top-level command router: forwards to Connect remote control or local HTML5 audio host.
    #[cfg(feature = "web")]
    let audio_for_cmd = Rc::clone(&audio_handle);
    let dispatcher = use_callback(move |cmd: PlayerCommand| {
        let controlled = connect.controlled_device_id.peek().clone();
        let here = match controlled {
            Some(target_id) => {
                connect::press_while_controlling(studio, playback, connect, target_id, cmd)
            }
            None => Some(cmd),
        };
        if let Some(cmd) = here {
            player_host::dispatch_local_player_command(
                #[cfg(feature = "web")]
                auth,
                studio,
                playback,
                #[cfg(feature = "web")]
                &audio_for_cmd,
                cmd,
            );
        }
    });

    let player_ctx = PlayerContext::new(
        player_state,
        position_secs,
        duration_secs,
        offline_only,
        dispatcher,
    )
    .with_queue_notices(notices, controlled_device_id);

    clips::use_clips(
        auth,
        studio,
        player_ctx,
        clip_slot,
        #[cfg(feature = "web")]
        &audio_handle,
    );

    favorites::use_favorites(auth, studio, player_ctx);
    ui::use_queue_undo_host(player_ctx, undo);
    let mut listener = use_hook(|| CopyValue::new(auth.peek_user_id().unwrap_or_default()));
    #[cfg(feature = "web")]
    crate::beacon::use_page_leave(move || studio.leave_removals(auth, &listener.peek()));
    // Also when the session ends without signing out.
    use_drop(move || studio.leave_removals(auth, &listener.peek()));
    // The socket is up again as soon as the server can be reached.
    use_effect(move || {
        if ws_connected() && auth.user_id().is_some() {
            spawn(studio.settle_waiting_removals(auth, player_ctx));
        }
    });
    use_effect(move || {
        studio.library_rev.read();
        spawn(studio.find_returned(auth));
    });
    // Media keys and the lock screen start music like the buttons of the page do.
    #[cfg(feature = "web")]
    {
        let from_engine = use_callback(move |cmd: PlayerCommand| player_ctx.dispatch(cmd));
        use_hook(move || {
            *dispatcher_slot.borrow_mut() = Some(from_engine);
        });
    }

    resume::use_recorder(auth, studio, player_ctx);
    player_host::use_endless_effects(auth, studio, playback, connect, dispatcher);

    #[cfg(feature = "web")]
    player_host::use_media_session_and_restore_effect(auth, studio, playback, &audio_handle);
    use_effect(move || {
        music_server::forget_missing_server(studio.bootstrap, player_state, connect.local_backup);
    });

    connect::use_connect_ui_action(
        auth,
        studio,
        playback,
        connect,
        player_ctx,
        #[cfg(feature = "web")]
        &audio_handle,
    );

    // Reset per-slice loading flags and user-scoped data cleanly if the signed-in user
    // logs out or switches accounts while `WebStudioProvider` is mounted (without firing
    // on same-user metadata updates such as `auth.set_navidrome_status`).
    let mut last_user_id = use_signal(|| auth.peek_user_id());
    let mut boot_gen = use_signal(|| 0u64);

    // Fetch bootstrap + initial Discovery 2.0 & Navidrome library data in parallel on mount
    // (and on in-place user switch via `boot_future.restart()`).
    #[cfg(feature = "web")]
    let audio_for_bootstrap = Rc::clone(&audio_handle);
    let mut boot_future = use_future(move || {
        let my_boot_gen = *boot_gen.peek();
        #[cfg(feature = "web")]
        let audio_for_bootstrap = Rc::clone(&audio_for_bootstrap);
        async move {
            if auth.peek_user_id().is_none() {
                return;
            }

            // Launch all independent API slices immediately in parallel with bootstrap so
            // slow Navidrome browse calls never block triage, mixes, culture, upgrades, or config.
            spawn(studio.refresh_pending_tracks(auth));

            #[cfg_attr(not(feature = "web"), allow(unused_mut))]
            let mut studio_mix = studio;
            let auth_mix = auth;
            spawn(async move {
                let gen = studio_mix.next_contextual_mixes_gen();
                let live_location = *studio_mix.live_weather_location.peek();
                let (mix_res, perm_denied) =
                    fetch_contextual_mixes_with_context(&auth_mix, live_location).await;
                if *boot_gen.peek() != my_boot_gen {
                    return;
                }
                if perm_denied {
                    studio_mix.set_live_weather_location(false);
                }
                let applied = match mix_res {
                    Ok(mixes) => studio_mix.apply_contextual_mixes_if_current(gen, mixes),
                    Err(_) => false,
                };
                #[cfg(not(feature = "web"))]
                let _ = applied;
                if !*studio_mix.mixes_loaded.peek() {
                    studio_mix.mixes_loaded.set(true);
                }
                // If playlists already finished loading and user has > 25 playlists, resolve
                // live counts for any matched contextual mix playlists.
                #[cfg(feature = "web")]
                if applied && studio_mix.playlists.peek().len() > 25 {
                    if let Some(nav) = studio_mix.navidrome_info() {
                        studio_context::spawn_mix_playlist_live_count_sync(studio_mix, nav, boot_gen, my_boot_gen);
                    }
                }
            });

            let mut studio_culture = studio;
            let auth_culture = auth;
            spawn(async move {
                if let Ok(profile) = auth_culture.call(api::get_culture_profile()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_culture.culture_profile.set(profile);
                    }
                }
                if *boot_gen.peek() == my_boot_gen {
                    studio_culture.culture_loaded.set(true);
                }
            });

            let mut studio_upgrades = studio;
            let auth_upgrades = auth;
            spawn(async move {
                if let Ok(upgrades) = auth_upgrades.call(api::list_archival_upgrades()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_upgrades.archival_upgrades.set(upgrades);
                    }
                }
                if *boot_gen.peek() == my_boot_gen {
                    studio_upgrades.upgrades_loaded.set(true);
                }
            });

            let mut studio_cfg = studio;
            let auth_cfg = auth;
            spawn(async move {
                if let Ok(cfg) = auth_cfg.call(api::get_discovery_config()).await {
                    if *boot_gen.peek() == my_boot_gen {
                        studio_cfg.discovery_lifetimes.set(cfg.lifetime_days);
                    }
                }
            });

            studio.inbox.reload();

            // Bootstrap (OpenSubsonic coordinates + capabilities).
            music_server::ask_where_the_music_is(auth, studio, player_state).await;

            // Initiate deferred reload audio restore as soon as Subsonic credentials arrive
            // (do not wait for slow browse fetches like `getPlaylists`). Keep `pending_restore`
            // intact while in Remote Control Mode so exiting remote mode restores cleanly.
            #[cfg(feature = "web")]
            if let Some(engine) = audio_for_bootstrap.as_ref() {
                if *boot_gen.peek() == my_boot_gen
                    && studio.controlled_device_id.peek().is_none()
                {
                    if let Some(ref nav) = studio.navidrome_info() {
                        if let Some(restore) = engine.take_pending_restore() {
                            let mut st_sig = player_state;
                            player_host::start_web_audio_restore(
                                auth,
                                engine,
                                restore,
                                nav,
                                &studio,
                                &mut st_sig,
                                position_secs,
                                duration_secs,
                            );
                        }
                    }
                }
            }
        }
    });

    // The lists of the library load once, with the first answer that names a music server.
    // Placeholders end with that answer, or when no answer is on its way.
    let mut lists_of = use_signal(|| None::<u64>);
    use_effect(move || {
        let mut studio = studio;
        let settled = studio.server_question.read().is_settled();
        if let Some(nav) = studio.navidrome_info() {
            studio.end_placeholders();
            let my_boot_gen = *boot_gen.peek();
            if lists_of.replace(Some(my_boot_gen)) == Some(my_boot_gen) {
                return;
            }
            spawn(async move {
                let (pl_res, alb_res) = futures::future::join(
                    fetch_playlists(&nav),
                    fetch_recent_albums(&nav, 12),
                )
                .await;
                if *boot_gen.peek() != my_boot_gen {
                    return;
                }
                let mut nav_err: Option<String> = None;
                match pl_res {
                    Ok(mut pls) => {
                        let mixes = studio.contextual_mixes.peek().clone();
                        studio_context::classify_playlists_in_place(&mut pls, &mixes);
                        #[cfg(feature = "web")]
                        let should_sync_counts =
                            pls.len() > 25 && *studio.mixes_loaded.peek();
                        studio.playlists.set(pls);
                        #[cfg(feature = "web")]
                        if should_sync_counts {
                            studio_context::spawn_mix_playlist_live_count_sync(
                                studio,
                                nav.clone(),
                                boot_gen,
                                my_boot_gen,
                            );
                        }
                    }
                    Err(e) => {
                        warn!("Navidrome getPlaylists failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                match alb_res {
                    Ok(albs) => studio.recent_albums.set(albs),
                    Err(e) => {
                        warn!("Navidrome getAlbumList2 failed: {e}");
                        nav_err.get_or_insert(e);
                    }
                }
                if let Some(err) = nav_err {
                    studio
                        .show_toast(crate::views::active_translator().library_err_load_albums(err));
                }
                studio.browse_loaded.set(true);
            });
        } else if settled {
            studio.end_placeholders();
            studio.browse_loaded.set(true);
        }
    });

    // Reset per-slice loading flags, active playback, and restart bootstrap if the signed-in
    // user logs out or switches accounts while `WebStudioProvider` stays mounted.
    #[cfg(feature = "web")]
    let audio_for_user_switch = Rc::clone(&audio_handle);
    use_effect(move || {
        let current_uid = auth.user_id();
        if current_uid != *last_user_id.peek() {
            last_user_id.set(current_uid.clone());
            controlled_device_id.set(None);
            local_backup.set(None);
            device_moves.reset();
            left_devices.write().clear();
            last_seen_device.set(None);
            taken_music.set(None);
            #[cfg(feature = "web")]
            if let Some(engine) = audio_for_user_switch.as_ref() {
                let _ = engine.take_pending_restore();
                player_host::clear_web_audio(engine);
            }
            studio.leave_removals(auth, &listener.peek());
            undo.withdraw_all();
            listener.set(current_uid.clone().unwrap_or_default());
            ratings.forget_all();
            dispatcher.call(PlayerCommand::ClearQueue);
            let mut s = studio;
            s.reset_session_slices();
            let next = boot_gen.peek().wrapping_add(1);
            boot_gen.set(next);
            if current_uid.is_some() {
                boot_future.restart();
            }
        }
    });

    use_effect(move || {
        let mut studio = studio;
        studio.leave_requests_to_downloads();
    });

    // Clear stale lyrics immediately on track change (even when Lyrics tab is closed),
    // and auto-fetch when the Lyrics tab is open.
    use_effect(move || {
        let mut studio = studio;
        let tab = (studio.drawer_tab)();
        let current = player_ctx.current_track();
        let current_id = current
            .as_ref()
            .filter(|t| !t.id.is_empty())
            .map(|t| t.id.clone());

        if *studio.lyrics_song_id.peek() != current_id {
            let next_req = studio.lyrics_req_id.peek().wrapping_add(1);
            studio.lyrics_req_id.set(next_req);
            studio.lyrics.set(Vec::new());
            studio.lyrics_error.set(None);
            studio.lyrics_loading.set(false);
            studio.lyrics_fetched.set(false);
            studio.lyrics_song_id.set(None);
        }

        if tab == Some(DrawerTab::Lyrics) || (studio.sheet_lyrics)() {
            if let Some(track) = current {
                if !track.id.is_empty()
                    && studio.lyrics_song_id.peek().as_deref() != Some(track.id.as_str())
                {
                    studio.fetch_lyrics_for(auth, track);
                }
            }
        }
    });

    // Reactively refresh Track Inspector household protection whenever Inspector is open
    // (covers `I` hotkey, Inspector tab switch, Command Palette, track changes, and online recovery).
    use_effect(move || {
        let mut studio = studio;
        let tab = (studio.drawer_tab)();
        let inspected = (studio.inspected_track)();
        let current = player_ctx.current_track();
        let offline = player_ctx.offline_only();
        let target = inspected.or(current);

        if tab != Some(DrawerTab::Inspector) || offline {
            return;
        }
        let Some(track) = target else {
            return;
        };
        if track.is_discovery || track.id.is_empty() {
            return;
        }
        if studio.inspector_guard_song_id.peek().as_deref() != Some(track.id.as_str()) {
            studio.fetch_guard_preview(auth, track.id.clone());
        }
        if studio.inspector_sound_profile_song_id.peek().as_deref() != Some(track.id.as_str())
            || studio.inspector_sound_profile_error.peek().is_some()
        {
            studio.fetch_sound_profile(auth, track.id);
        }
    });


    connect::use_connect_state_push_effects(studio, playback, connect, player_ctx);

    #[cfg(feature = "web")]
    connect::use_remote_position_ticker(studio, playback, connect);

    #[cfg(feature = "web")]
    sync_ws::use_downloads_and_state_sync_ws(
        auth,
        studio,
        playback,
        player_ctx,
        auto_download_signal,
        redial,
    );

    #[cfg(feature = "web")]
    mix_context::use_mix_boundary_scheduler(auth, studio);

    #[cfg(feature = "web")]
    connect::use_connect_ws(auth, studio, playback, connect, player_ctx, &audio_handle);

    // Register the Web Push Service Worker (`/sw.js`), drain any pre-WASM
    // `OPEN_SHARED_BATCH` message, and listen for live notification-click messages
    // while keeping the listener handle scoped to this provider's lifetime.
    #[cfg(feature = "web")]
    {
        let handle_shared_batch_msg = move |msg: crate::push_bridge::SharedBatchMessage| {
            let mut s = studio;
            if let Some(expected_uid) = msg.recipient_user_id.as_deref() {
                if auth.peek_user_id().as_deref() != Some(expected_uid) {
                    s.show_toast(crate::views::active_translator().share_other_account());
                    return;
                }
            }
            s.open_shared_batch(msg.batch_id, msg.notification_id, None);
        };

        use_hook(move || {
            spawn(async {
                let _ = crate::push_bridge::register_service_worker().await;
            });
            if let Some(pending) = crate::push_bridge::take_pending_shared_batch() {
                handle_shared_batch_msg(pending);
            }
            let runtime = dioxus::core::Runtime::current();
            let scope_id = dioxus::core::current_scope_id();
            Rc::new(crate::push_bridge::on_shared_batch_message(move |msg| {
                runtime.in_scope(scope_id, || {
                    handle_shared_batch_msg(msg);
                });
            }))
        });
    }

    // Publish the configured player, including the listener's queue feedback.
    use_context_provider(|| player_ctx);
    use_context_provider(move || ui::MemberRemote {
        account: Rc::new(move || auth.user_id()),
        access: Rc::new(move |account| {
            Box::pin(async move { auth.call(api::member_access(account)).await.map_err(|_| ()) })
        }),
        grant: Rc::new(move |account, revision, device_id, username| {
            Box::pin(async move {
                auth.call(api::grant_member(account, revision, device_id, username))
                    .await
                    .map_err(|_| ())
            })
        }),
        revoke: Rc::new(move |account, revision, grant_id| {
            Box::pin(async move {
                auth.call(api::revoke_member(account, revision, grant_id))
                    .await
                    .map_err(|_| ())
            })
        }),
        players: Rc::new(move |account| {
            Box::pin(async move { auth.call(api::member_players(account)).await.map_err(|_| ()) })
        }),
        control: Rc::new(move |account, grant_id, session, action| {
            Box::pin(async move {
                auth.call(api::control_member(account, grant_id, session, action))
                    .await
                    .map_err(|_| ())
            })
        }),
    });
    ui::use_queue_after_preview(player_ctx, move || {
        (studio.connect_hydration_gen)() == Some((studio.transfer_gen)())
    });
    rsx! { {children} }
}
