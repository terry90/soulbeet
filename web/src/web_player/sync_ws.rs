//! Acquire & Play event correlation and `/api/downloads/updates` WebSocket handler
//! (download progress, library imports, discovery progress, and reactive domain invalidation).

use std::collections::HashMap;
#[cfg(feature = "web")]
use std::collections::HashSet;
use std::rc::Rc;

#[cfg(feature = "web")]
use dioxus::prelude::*;
#[cfg(any(feature = "web", test))]
use shared::download::AcquireAndPlayEvent;
#[cfg(feature = "web")]
use shared::download::DownloadEvent;
use shared::download::{
    AcquireAndPlayInitialStatus, AcquireAndPlayRequest, AcquireAndPlayResponse, AcquireAndPlayStage,
};
#[cfg(any(feature = "web", test))]
use shared::events::StateDomain;
#[cfg(feature = "web")]
use shared::navidrome::{GenerationStatus, ProfilePhase};
use shared::transfers::misses_in_library;
use ui::i18n::active_translator;
use ui::AcquireStageBadge;
#[cfg(feature = "web")]
use ui::{Auth, PlayerContext};

#[cfg(feature = "web")]
use crate::navidrome_web::{fetch_playlists, fetch_recent_albums};

#[cfg(feature = "web")]
use super::mix_context::fetch_contextual_mixes_with_context;
#[cfg(feature = "web")]
use super::studio_context::WebStudioContext;
use super::types::{AcquireTrackState, MusicChoice};
#[cfg(feature = "web")]
use super::{ConnectSignals, PlaybackSignals};

/// Side effects run only after releasing the acquisition and device signal borrows.
#[derive(Debug)]
pub(super) enum AcquireEffect {
    Play {
        key: String,
        request: Rc<AcquireAndPlayRequest>,
        song_id: String,
        codec: Option<String>,
        /// None when nothing speaks against it.
        music_choice: Option<MusicChoice>,
        /// It was there before it was asked for.
        already_owned: bool,
    },
    /// It is in the library and nobody waits to hear it.
    Added {
        key: String,
        request: Rc<AcquireAndPlayRequest>,
        song_id: Option<String>,
        codec: Option<String>,
        already_owned: bool,
    },
    Toast(String),
}

/// Only the HTTP response identifies which user-wide events belong to this tab.
/// An older response must not complete or overwrite a newer submission for the same row.
pub(super) fn apply_acquire_response(
    states: &mut HashMap<String, AcquireTrackState>,
    key: &str,
    attempt: &Rc<AcquireAndPlayRequest>,
    response: Result<AcquireAndPlayResponse, String>,
    device: Option<&str>,
) -> Option<AcquireEffect> {
    let state = states.get_mut(key)?;
    if !Rc::ptr_eq(&state.request, attempt)
        || state.request_id.is_some()
        || !state.badge.is_in_flight()
    {
        return None;
    }
    let mut early = std::mem::take(&mut state.early_stages);
    let response = match response {
        Ok(response) => response,
        Err(message) => {
            state.badge = AcquireStageBadge::Failed {
                message: Some(message),
            };
            return None;
        }
    };
    let stage = match response.status {
        AcquireAndPlayInitialStatus::AlreadyOwned {
            navidrome_song_id,
            codec,
            is_lossy,
        } => AcquireAndPlayStage::Ready {
            navidrome_song_id: Some(navidrome_song_id),
            codec,
            is_lossy,
            already_owned: true,
            backend_id: None,
        },
        AcquireAndPlayInitialStatus::Started { job_id, .. } => {
            let stage = early.remove(&response.request_id);
            state.request_id = Some(response.request_id);
            state.job_id = Some(job_id);
            let Some(stage) = stage else {
                return (!state.auto_play).then(|| {
                    let title = &state.request.title;
                    AcquireEffect::Toast(active_translator().search_queued_item_download(title))
                });
            };
            Rc::unwrap_or_clone(stage)
        }
    };
    apply_acquire_stage(states, key, stage, device)
}

#[cfg(any(feature = "web", test))]
pub(super) fn apply_acquire_event(
    states: &mut HashMap<String, AcquireTrackState>,
    ev: AcquireAndPlayEvent,
    device: Option<&str>,
) -> Option<AcquireEffect> {
    if ev.request_id.is_empty() {
        return None;
    }
    let matched = states.iter().find_map(|(key, state)| {
        (state.request_id.as_deref() == Some(ev.request_id.as_str()) && state.badge.is_in_flight())
            .then(|| key.clone())
    });
    if let Some(key) = matched {
        return apply_acquire_stage(states, &key, ev.stage, device);
    }

    // Same-title editions and other tabs can race the HTTP call. Keep candidate stages
    // only while their requests are pending. A title or MBID never authorizes playback.
    let stage = Rc::new(ev.stage);
    for state in states.values_mut().filter(|state| {
        state.request_id.is_none()
            && state.badge.is_in_flight()
            && state.request.artist.trim() == ev.artist.trim()
            && state.request.title.trim() == ev.title.trim()
    }) {
        let entry = state.early_stages.entry(ev.request_id.clone());
        entry
            .and_modify(|previous| {
                if matches!(
                    **previous,
                    AcquireAndPlayStage::Acquiring { .. }
                        | AcquireAndPlayStage::Importing
                        | AcquireAndPlayStage::Indexing
                ) {
                    *previous = Rc::clone(&stage);
                }
            })
            .or_insert_with(|| Rc::clone(&stage));
    }
    None
}

fn apply_acquire_stage(
    states: &mut HashMap<String, AcquireTrackState>,
    key: &str,
    stage: AcquireAndPlayStage,
    device: Option<&str>,
) -> Option<AcquireEffect> {
    match stage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            codec,
            already_owned,
            ..
        } => {
            // Consume the local intent before dispatching any command, including to Connect.
            let state = states.remove(key)?;
            let (key, request) = (key.to_string(), state.request);
            let plays = state.auto_play && state.playback_device_id.as_deref() == device;
            Some(match navidrome_song_id.filter(|id| !id.trim().is_empty()) {
                Some(song_id) if plays => AcquireEffect::Play {
                    key,
                    request,
                    song_id,
                    codec,
                    music_choice: state.music_choice,
                    already_owned,
                },
                song_id => AcquireEffect::Added {
                    key,
                    request,
                    song_id,
                    codec,
                    already_owned,
                },
            })
        }
        AcquireAndPlayStage::NeedsManualChoice {
            search_id, results, ..
        } => {
            let state = states.get_mut(key)?;
            state.badge = AcquireStageBadge::NeedsManualChoice {
                message: Some("Choose the version you want to download.".to_string()),
            };
            state.manual_choice = Some((search_id, results));
            None
        }
        // Its download is on the Transfers list, which is the only way on from here.
        AcquireAndPlayStage::Failed { failure } if misses_in_library(&failure) => {
            states.remove(key);
            None
        }
        other => {
            let state = states.get_mut(key)?;
            state.badge = AcquireStageBadge::from_stage(&other)?;
            if let AcquireAndPlayStage::Failed { failure } = other {
                state.failure = Some(failure);
            }
            None
        }
    }
}

#[cfg(any(feature = "web", test))]
fn history_only(domain: StateDomain, previous: u64, rev: u64, resource_id: Option<&str>) -> bool {
    domain == StateDomain::Settings
        && previous.checked_add(1) == Some(rev)
        && resource_id == Some("scrobble_discovery_previews")
}

/// Download, Acquire-and-Play & Reactive State Sync WebSocket (`/api/downloads/updates`).
#[cfg(feature = "web")]
pub(super) fn use_downloads_and_state_sync_ws(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player_ctx: PlayerContext,
    auto_download_signal: Signal<Vec<shared::download::AutoDownloadEvent>>,
) {
    let player_state = playback.player_state;
    let mut local_backup = connect.local_backup;
    let downloads = studio.downloads;
    let downloads_loaded = studio.downloads_loaded;
    let outdated = studio.outdated;
    let library_import_event = studio.library_import_event;
    let ws_connected = studio.ws_connected;
    let mut auto_download_signal = auto_download_signal;

    let mut dl_sig = downloads;
    let mut dl_loaded_sig = downloads_loaded;
    let mut outdated_sig = outdated;
    let mut lib_import_sig = library_import_event;
    let mut ws_conn_sig = ws_connected;
    let mut completed_import_toasts = use_signal(HashSet::<String>::new);
    let settings_ctx = try_use_context::<ui::Settings>();
    use_effect(move || {
        let offline = player_ctx.offline_only();
        if let Some(settings) = settings_ctx {
            settings.set_offline(offline);
        }
    });
    use_drop(move || {
        if let Some(settings) = settings_ctx {
            settings.line_closed();
        }
    });
    // A page that slept cannot tell what it missed. While nobody sees it, it asks nothing.
    #[cfg(feature = "web")]
    use_future(move || async move {
        while let Some(settings) = settings_ctx {
            let woken = crate::websocket::sleep_or_wake_on_foreground(5_000).await;
            let hidden = (web_sys::window().and_then(|w| w.document())).is_some_and(|d| d.hidden());
            if !hidden {
                settings.stay_awake(chrono::Utc::now().timestamp_millis(), woken);
            }
        }
    });

    // Per-domain debounce generation tokens so burst invalidations coalesce cleanly into
    // one silent background refresh after ~300ms and older slow responses are discarded.
    let lib_debounce_gen = use_signal(|| 0u64);
    let pl_debounce_gen = use_signal(|| 0u64);
    let cur_debounce_gen = use_signal(|| 0u64);
    let mix_debounce_gen = use_signal(|| 0u64);
    let disc_debounce_gen = use_signal(|| 0u64);
    let set_debounce_gen = use_signal(|| 0u64);
    let notif_debounce_gen = use_signal(|| 0u64);

    let schedule_domain_refresh = move |domain: StateDomain| {
        let Some(expected_user) = auth.peek_user_id() else {
            return;
        };
        let mut s = studio;
        let expected_session = *s.session_gen.peek();
        s.dirty_domains.write().insert(domain);
        match domain {
            StateDomain::Library => {
                let mut gen_sig = lib_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Library);
                    let next_rev = s.library_rev.peek().wrapping_add(1);
                    s.library_rev.set(next_rev);
                    if *s.browse_loaded.peek() {
                        if let Some(info) = s.navidrome_info() {
                            if let Ok(albs) = fetch_recent_albums(&info, 12).await {
                                if *gen_sig.peek() == my_gen
                                    && *s.session_gen.peek() == expected_session
                                    && auth.peek_user_id().as_deref()
                                        == Some(expected_user.as_str())
                                    && *s.recent_albums.peek() != albs
                                {
                                    s.recent_albums.set(albs);
                                }
                            }
                        }
                    }
                });
            }
            StateDomain::Playlists => {
                let mut gen_sig = pl_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Playlists);
                    let next_rev = s.playlists_rev.peek().wrapping_add(1);
                    s.playlists_rev.set(next_rev);
                    if *s.browse_loaded.peek() {
                        if let Some(info) = s.navidrome_info() {
                            if let Ok(pls) = fetch_playlists(&info).await {
                                if *gen_sig.peek() == my_gen
                                    && *s.session_gen.peek() == expected_session
                                    && auth.peek_user_id().as_deref()
                                        == Some(expected_user.as_str())
                                {
                                    s.set_classified_playlists(pls);
                                }
                            }
                        }
                    }
                });
            }
            StateDomain::Curation => {
                let mut gen_sig = cur_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Curation);
                    let next_rev = s.curation_rev.peek().wrapping_add(1);
                    s.curation_rev.set(next_rev);
                    s.load_favorites(auth).await;
                });
            }
            StateDomain::Mixes => {
                let mut gen_sig = mix_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Mixes);
                    let next_rev = s.mixes_rev.peek().wrapping_add(1);
                    s.mixes_rev.set(next_rev);
                    let mix_gen = s.next_contextual_mixes_gen();
                    let live_location = *s.live_weather_location.peek();
                    let ((mix_res, perm_denied), culture_res) = futures::future::join(
                        fetch_contextual_mixes_with_context(&auth, live_location),
                        auth.call(api::get_culture_profile()),
                    )
                    .await;
                    if *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    if perm_denied {
                        s.set_live_weather_location(false);
                    }
                    if let Ok(mixes) = mix_res {
                        s.apply_contextual_mixes_if_current(mix_gen, mixes);
                    }
                    if *gen_sig.peek() == my_gen {
                        if let Ok(profile) = culture_res {
                            if *s.culture_profile.peek() != profile {
                                s.culture_profile.set(profile);
                            }
                        }
                    }
                });
            }
            StateDomain::Discovery => {
                let mut gen_sig = disc_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Discovery);
                    let next_rev = s.discovery_rev.peek().wrapping_add(1);
                    s.discovery_rev.set(next_rev);
                    let ((), upgrades_res) = futures::future::join(
                        s.refresh_pending_tracks(auth),
                        auth.call(api::list_archival_upgrades()),
                    )
                    .await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    if let Ok(upgrades) = upgrades_res {
                        if *s.archival_upgrades.peek() != upgrades {
                            s.archival_upgrades.set(upgrades);
                        }
                    }
                });
            }
            StateDomain::Settings => {
                let mut gen_sig = set_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Settings);
                    let next_rev = s.settings_rev.peek().wrapping_add(1);
                    s.settings_rev.set(next_rev);
                    if let Some(settings) = settings_ctx {
                        settings.refresh_silently();
                    }
                    if let Ok(boot) = auth.call(api::get_client_bootstrap()).await {
                        if *gen_sig.peek() == my_gen
                            && *s.session_gen.peek() == expected_session
                            && auth.peek_user_id().as_deref() == Some(expected_user.as_str())
                            && boot.user_id == expected_user
                            && s.bootstrap.peek().as_ref() != Some(&boot)
                        {
                            s.bootstrap.set(Some(boot));
                        }
                    }
                });
            }
            StateDomain::Notifications => {
                let mut gen_sig = notif_debounce_gen;
                let my_gen = gen_sig.peek().wrapping_add(1);
                gen_sig.set(my_gen);
                spawn(async move {
                    gloo_timers::future::TimeoutFuture::new(300).await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    s.dirty_domains.write().remove(&StateDomain::Notifications);
                    let known_before: HashSet<String> = s
                        .notifications
                        .peek()
                        .iter()
                        .map(|n| n.id.clone())
                        .collect();
                    if let Ok(page) = auth
                        .call(api::list_notifications(Some(30), Some(0), Some(false)))
                        .await
                    {
                        if *gen_sig.peek() == my_gen
                            && *s.session_gen.peek() == expected_session
                            && auth.peek_user_id().as_deref() == Some(expected_user.as_str())
                        {
                            s.apply_fetched_notifications_page(
                                &known_before,
                                page.items,
                                page.unread_count,
                            );
                            if !*s.notifications_loaded.peek() {
                                s.notifications_loaded.set(true);
                            }
                        }
                    }
                });
            }
        }
    };

    crate::websocket::use_resilient_websocket_with_state(
        move || {
            let mut dl_loaded_err = dl_loaded_sig;
            async move {
                let res = api::download_updates_ws(
                    Some(true),
                    Some(true),
                    Some(true),
                    Some(true),
                    dioxus::fullstack::WebSocketOptions::new(),
                )
                .await;
                if res.is_err() && !*dl_loaded_err.peek() {
                    dl_loaded_err.set(true);
                }
                res
            }
        },
        move |event: DownloadEvent| {
            if *outdated_sig.peek() {
                return;
            }
            match event {
                DownloadEvent::Progress(data) => {
                    let mut map = dl_sig.write();
                    for file in data {
                        map.insert(file.item.clone(), file);
                    }
                    if !*dl_loaded_sig.peek() {
                        dl_loaded_sig.set(true);
                    }
                }
                DownloadEvent::Snapshot(rows) => {
                    shared::download::apply_snapshot(&mut dl_sig.write(), rows);
                    let mut lists = studio.download_lists;
                    lists += 1;
                    if !*dl_loaded_sig.peek() {
                        dl_loaded_sig.set(true);
                    }
                }
                DownloadEvent::Replaced {
                    previous_item,
                    entry,
                } => {
                    let mut map = dl_sig.write();
                    map.remove(&previous_item);
                    map.insert(entry.item.clone(), *entry);
                    if !*dl_loaded_sig.peek() {
                        dl_loaded_sig.set(true);
                    }
                }
                DownloadEvent::AutoDownload(auto_event) => {
                    auto_download_signal.write().push(auto_event);
                }
                DownloadEvent::AcquireAndPlay(acquire_event) => {
                    let mut studio = studio;
                    let effect = apply_acquire_event(
                        &mut studio.acquire_states.write(),
                        acquire_event,
                        studio.controlled_device_id.peek().as_deref(),
                    );
                    studio.apply_acquire_effect(player_ctx, effect);
                }
                DownloadEvent::LibraryImport(import_event) => {
                    let ev = (*import_event).clone();
                    let should_toast = ev.batch.status
                        == shared::library_import::LibraryImportBatchStatus::Completed
                        && completed_import_toasts.write().insert(ev.batch.id.clone());
                    lib_import_sig.set(Some(ev.clone()));
                    if should_toast {
                        let mut s = studio;
                        let msg = if ev.batch.needs_decision_units > 0 {
                            format!(
                                "Library import finished: {} imported, {} need attention.",
                                ev.batch.imported_units, ev.batch.needs_decision_units
                            )
                        } else {
                            format!(
                                "Library import finished: {} imported.",
                                ev.batch.imported_units
                            )
                        };
                        s.show_toast(msg);
                    }
                }
                DownloadEvent::Build(server_build) => {
                    if !api::build_id::is_current(&server_build) {
                        outdated_sig.set(true);
                    }
                }
                DownloadEvent::Hello {
                    build_id,
                    server_epoch: incoming_epoch,
                    revisions,
                    ..
                } => {
                    if !api::build_id::is_current(&build_id) {
                        outdated_sig.set(true);
                        return;
                    }
                    if let Some(settings) = settings_ctx {
                        settings.line_opened();
                    }
                    let mut s = studio;
                    let prev_epoch = s.server_epoch.peek().clone();
                    match prev_epoch {
                        None => {
                            // First connect on boot: record baseline without duplicating boot fetches.
                            s.server_epoch.set(Some(incoming_epoch));
                            s.applied_revisions.set(revisions);
                        }
                        Some(prev) if prev != incoming_epoch => {
                            // Server restarted while disconnected: revalidate all domains silently.
                            s.server_epoch.set(Some(incoming_epoch));
                            s.applied_revisions.set(revisions);
                            for domain in StateDomain::ALL {
                                schedule_domain_refresh(domain);
                            }
                        }
                        Some(_) => {
                            // Reconnect or post-lag recovery within same epoch: revalidate missed domains only.
                            let missed = s.applied_revisions.peek().advanced_domains(&revisions);
                            if !missed.is_empty() {
                                s.applied_revisions.write().merge_max(revisions);
                                for domain in missed {
                                    schedule_domain_refresh(domain);
                                }
                            }
                        }
                    }
                }
                DownloadEvent::DomainChanged {
                    domain,
                    rev,
                    curation_patch,
                    resource_id,
                } => {
                    if let Some(settings) = settings_ctx.filter(|_| domain == StateDomain::Settings) {
                        settings.check_one_star();
                    }
                    let mut s = studio;
                    let current_rev = s.applied_revisions.peek().get(domain);
                    if rev <= current_rev {
                        return;
                    }
                    if let Some(ref patch) = curation_patch {
                        let removed_upcoming =
                            s.apply_remote_curation_patch(player_state, patch);
                        if patch.dropped == Some(true) {
                            let sid = patch.song_id.trim();
                            if !sid.is_empty() {
                                player_ctx.song_is_gone(sid);
                                let is_remote =
                                    player_state.peek().remote_device_id.is_some();
                                if is_remote {
                                    if let Some(ref mut backup) = *local_backup.write() {
                                        backup.state.remove_upcoming_track_from_queue(
                                            sid,
                                            &mut backup.position_secs,
                                            &mut backup.duration_secs,
                                        );
                                    }
                                } else if removed_upcoming {
                                    player_ctx.remove_upcoming_track_from_queue(sid);
                                }
                            }
                        }
                    }
                    s.applied_revisions.write().set(domain, rev);
                    if let Some(settings) = settings_ctx {
                        if s.server_epoch.peek().is_some()
                            && curation_patch.is_none()
                            && history_only(domain, current_rev, rev, resource_id.as_deref())
                        {
                            if !s.dirty_domains.peek().contains(&domain) {
                                settings.refresh_history();
                            }
                            return;
                        }
                    }
                    schedule_domain_refresh(domain);
                }
                DownloadEvent::DiscoveryProgress(progress) => {
                    let mut s = studio;
                    let prev = s.discovery_progress.peek().clone();
                    let next_progress = *progress;
                    let profile_became_done = next_progress.profiles.iter().any(|pp| {
                        pp.phase == ProfilePhase::Done
                            && prev.as_ref().is_none_or(|old| {
                                !old.profiles.iter().any(|op| {
                                    op.profile.eq_ignore_ascii_case(&pp.profile)
                                        && op.phase == ProfilePhase::Done
                                })
                            })
                    });
                    let became_terminal = next_progress.is_terminal()
                        && prev.as_ref().is_none_or(|old| !old.is_terminal());
                    let became_complete = next_progress.status == GenerationStatus::Complete
                        && prev
                            .as_ref()
                            .is_none_or(|old| old.status != GenerationStatus::Complete);
                    let next = Some(next_progress);
                    if prev != next {
                        s.discovery_progress.set(next);
                    }
                    if profile_became_done || became_terminal {
                        s.refresh_contextual_mixes();
                        s.refresh_playlists();
                    }
                    if became_complete {
                        schedule_domain_refresh(StateDomain::Discovery);
                    }
                }
                DownloadEvent::LibraryCareProgress(status) => {
                    let mut s = studio;
                    let next = Some(*status);
                    if *s.library_care_backfill.peek() != next {
                        s.library_care_backfill.set(next);
                    }
                }
                DownloadEvent::Notification { notification, rev } => {
                    let mut s = studio;
                    let current_rev = s.applied_revisions.peek().get(StateDomain::Notifications);
                    if rev > current_rev {
                        s.applied_revisions
                            .write()
                            .set(StateDomain::Notifications, rev);
                    }
                    let notif = *notification;
                    let already_present = s
                        .notifications
                        .peek()
                        .iter()
                        .any(|existing| existing.id == notif.id);
                    if !already_present {
                        let was_unread = notif.is_unread();
                        {
                            let mut list = s.notifications.write();
                            list.insert(0, notif.clone());
                            if list.len() > 100 {
                                list.truncate(100);
                            }
                        }
                        if was_unread {
                            let next_unread = s.unread_notifications.peek().saturating_add(1);
                            s.unread_notifications.set(next_unread);
                        }
                        s.push_live_notification_toast(&notif);
                    }
                }
            }
        },
        move |connected| {
            if let Some(settings) = settings_ctx.filter(|_| !connected) {
                settings.line_closed();
            }
            if *ws_conn_sig.peek() != connected {
                ws_conn_sig.set(connected);
            }
        },
        crate::websocket::ReconnectConfig::default(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_contiguous_history_change_can_skip_bootstrap() {
        let history = Some("scrobble_discovery_previews");
        assert!(history_only(StateDomain::Settings, 0, 1, history));
        assert!(!history_only(StateDomain::Settings, 1, 3, history));
        assert!(!history_only(StateDomain::Settings, 1, 2, None));
        assert!(!history_only(StateDomain::Settings, 1, 2, Some("locale")));
        assert!(!history_only(StateDomain::Discovery, 1, 2, history));
    }
}
