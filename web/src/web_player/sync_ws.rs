//! Acquire & Play event correlation and `/api/downloads/updates` WebSocket handler
//! (download progress, library imports, discovery progress, and reactive domain invalidation).

#[cfg(any(feature = "web", test))]
use std::collections::HashMap;
#[cfg(feature = "web")]
use std::collections::HashSet;

#[cfg(feature = "web")]
use dioxus::prelude::*;
#[cfg(any(feature = "web", test))]
use shared::download::AcquireAndPlayEvent;
#[cfg(feature = "web")]
use shared::download::{AcquireAndPlayStage, DownloadEvent};
#[cfg(feature = "web")]
use shared::events::StateDomain;
#[cfg(feature = "web")]
use shared::navidrome::{GenerationStatus, ProfilePhase};
#[cfg(feature = "web")]
use ui::{web_cover_art_url, AcquireStageBadge, Auth, PlayerContext, PlayerTrack};

#[cfg(feature = "web")]
use crate::navidrome_web::{fetch_playlists, fetch_recent_albums, fetch_starred_tracks};

#[cfg(feature = "web")]
use super::mix_context::fetch_contextual_mixes_with_context;
#[cfg(feature = "web")]
use super::studio_context::WebStudioContext;
#[cfg(any(feature = "web", test))]
use super::types::{acquire_key, AcquireTrackState};
#[cfg(feature = "web")]
use super::{ConnectSignals, PlaybackSignals};

/// Resolves the `acquire_states` map key and preserved metadata for an incoming WS
/// `AcquireAndPlayEvent`:
/// 1. Matches by `ev.request_id` (primary post-response correlation).
/// 2. Falls back to direct `acquire_key(recording_mbid, None, artist, title)` match.
/// 3. Falls back to the unique pending (`request_id.is_empty()` and in-flight) entry
///    without an MBID whose normalized `(artist, title)` matches, covering WS events
///    that race ahead of the HTTP `Started` response for `catalog_id`-keyed tracks.
#[cfg(any(feature = "web", test))]
pub(super) fn resolve_acquire_event_key(
    states: &HashMap<String, AcquireTrackState>,
    ev: &AcquireAndPlayEvent,
) -> (String, Option<String>, Option<String>, Option<String>) {
    if !ev.request_id.is_empty() {
        if let Some((k, s)) = states.iter().find(|(_, s)| s.request_id == ev.request_id) {
            return (
                k.clone(),
                s.job_id.clone(),
                s.recording_mbid.clone(),
                s.catalog_id.clone(),
            );
        }
    }

    let direct_key = acquire_key(ev.recording_mbid.as_deref(), None, &ev.artist, &ev.title);
    if let Some(existing) = states.get(&direct_key) {
        return (
            direct_key,
            existing.job_id.clone(),
            existing.recording_mbid.clone(),
            existing.catalog_id.clone(),
        );
    }

    let ev_artist = ev.artist.trim().to_lowercase();
    let ev_title = ev.title.trim().to_lowercase();
    let mut in_flight_matches = states.iter().filter(|(_, s)| {
        s.request_id.is_empty()
            && s.badge.is_in_flight()
            && s.recording_mbid
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
                .is_none()
            && s.artist.trim().to_lowercase() == ev_artist
            && s.title.trim().to_lowercase() == ev_title
    });
    if let (Some((k, s)), None) = (in_flight_matches.next(), in_flight_matches.next()) {
        return (
            k.clone(),
            s.job_id.clone(),
            s.recording_mbid.clone(),
            s.catalog_id.clone(),
        );
    }

    (direct_key, None, None, None)
}

/// Applies an incoming `DownloadEvent::AcquireAndPlay` to `studio.acquire_states`
/// and auto-starts playback once `Ready { navidrome_song_id: Some(id), already_owned: false }`
/// arrives (already-owned tracks already started playback with full metadata via HTTP response).
#[cfg(feature = "web")]
pub fn handle_acquire_event(
    mut studio: WebStudioContext,
    player: PlayerContext,
    ev: AcquireAndPlayEvent,
) {
    let (key, existing_job_id, existing_mbid, existing_catalog_id, existing_auto_play) = {
        let states = studio.acquire_states.read();
        let (k, job, mbid, cid) = resolve_acquire_event_key(&states, &ev);
        let auto_play = states.get(&k).is_none_or(|s| s.auto_play);
        (k, job, mbid, cid, auto_play)
    };
    let recording_mbid = ev
        .recording_mbid
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(str::to_string)
        .or(existing_mbid);
    match ev.stage {
        AcquireAndPlayStage::Ready {
            navidrome_song_id,
            codec,
            already_owned,
            ..
        } => {
            let removed = studio.acquire_states.write().remove(&key);
            let should_auto_play = removed.map_or(existing_auto_play, |s| s.auto_play);
            if already_owned {
                return;
            }
            if should_auto_play {
                if let Some(song_id) = navidrome_song_id {
                    let cover = studio
                        .navidrome_info()
                        .map(|_| web_cover_art_url(&song_id, 256));
                    let mut pt = PlayerTrack {
                        id: song_id.clone(),
                        title: ev.title.clone(),
                        artist: ev.artist.clone(),
                        cover_art_url: cover,
                        cover_art_id: Some(song_id),
                        codec_badge: codec,
                        ..Default::default()
                    };
                    studio.apply_curation_overrides(&mut pt);
                    player.play_track(pt);
                    studio.show_toast(format!("Ready: playing \"{}\"", ev.title));
                } else {
                    studio.show_toast(format!("Acquired \"{}\"", ev.title));
                }
            } else {
                studio.show_toast(format!("Added \"{}\" to your library", ev.title));
            }
        }
        AcquireAndPlayStage::NeedsManualChoice {
            search_id,
            results,
            best_score,
            threshold,
        } => {
            let badge = AcquireStageBadge::NeedsManualChoice {
                message: Some(format!(
                    "Best match {:.0}% below {:.0}%: pick a source",
                    best_score * 100.0,
                    threshold * 100.0
                )),
            };
            studio.acquire_states.write().insert(
                key,
                AcquireTrackState {
                    request_id: ev.request_id,
                    job_id: existing_job_id,
                    recording_mbid,
                    catalog_id: existing_catalog_id,
                    artist: ev.artist,
                    title: ev.title,
                    badge,
                    manual_choice: Some((search_id, results)),
                    auto_play: existing_auto_play,
                },
            );
        }
        other => {
            if let Some(badge) = AcquireStageBadge::from_stage(&other) {
                studio.acquire_states.write().insert(
                    key,
                    AcquireTrackState {
                        request_id: ev.request_id,
                        job_id: existing_job_id,
                        recording_mbid,
                        catalog_id: existing_catalog_id,
                        artist: ev.artist,
                        title: ev.title,
                        badge,
                        manual_choice: None,
                        auto_play: existing_auto_play,
                    },
                );
            }
        }
    }
}


/// Download, Acquire-and-Play & Reactive State Sync WebSocket (`/api/downloads/updates`).
#[cfg(feature = "web")]
pub(super) fn use_downloads_and_state_sync_ws(
    auth: Auth,
    studio: WebStudioContext,
    playback: PlaybackSignals,
    connect: ConnectSignals,
    player_ctx: PlayerContext,
    auto_download_signal: Signal<Option<shared::download::AutoDownloadEvent>>,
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
                    if *s.browse_loaded.peek() {
                        if let Some(info) = s.navidrome_info() {
                            if let Ok(stars) = fetch_starred_tracks(&info).await {
                                if *gen_sig.peek() == my_gen
                                    && *s.session_gen.peek() == expected_session
                                    && auth.peek_user_id().as_deref()
                                        == Some(expected_user.as_str())
                                    && *s.starred_tracks.peek() != stars
                                {
                                    s.starred_tracks.set(stars);
                                }
                            }
                        }
                    }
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
                    let (triage_res, upgrades_res) = futures::future::join(
                        auth.call(api::list_pending_discovery_tracks()),
                        auth.call(api::list_archival_upgrades()),
                    )
                    .await;
                    if *gen_sig.peek() != my_gen
                        || *s.session_gen.peek() != expected_session
                        || auth.peek_user_id().as_deref() != Some(expected_user.as_str())
                    {
                        return;
                    }
                    if let Ok(tracks) = triage_res {
                        if *s.triage_tracks.peek() != tracks {
                            s.triage_tracks.set(tracks);
                        }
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
                    if let Ok(page) = auth
                        .call(api::list_notifications(Some(30), Some(0), Some(false)))
                        .await
                    {
                        if *gen_sig.peek() == my_gen
                            && *s.session_gen.peek() == expected_session
                            && auth.peek_user_id().as_deref() == Some(expected_user.as_str())
                        {
                            if *s.notifications.peek() != page.items {
                                s.notifications.set(page.items);
                            }
                            if *s.unread_notifications.peek() != page.unread_count {
                                s.unread_notifications.set(page.unread_count);
                            }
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
                    auto_download_signal.set(Some(auto_event));
                }
                DownloadEvent::AcquireAndPlay(acquire_event) => {
                    handle_acquire_event(studio, player_ctx, acquire_event);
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
                } => {
                    if !api::build_id::is_current(&build_id) {
                        outdated_sig.set(true);
                        return;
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
                    ..
                } => {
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
                        if !*s.notifications_loaded.peek() {
                            s.notifications_loaded.set(true);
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
            if *ws_conn_sig.peek() != connected {
                ws_conn_sig.set(connected);
            }
        },
        crate::websocket::ReconnectConfig::default(),
    );
}
