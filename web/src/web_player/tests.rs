use super::connect::*;
use super::mix_context::*;
use super::session::*;
use super::sync_ws::*;
use super::types::*;

use std::collections::HashMap;

use shared::client::{ConnectDevice, ConnectRepeatMode, PlaybackSnapshot};
use shared::download::{AcquireAndPlayEvent, AcquireAndPlayStage, DownloadProgress};
use shared::endless::QueueItemOrigin;
use shared::navidrome::DiscoveryTrack;
use shared::replaygain::{ReplayGainInfo, ReplayGainMode};
use ui::{
    AcquireStageBadge, ConnectHubStatus, PendingDropQueue, PlaybackStatus, PlayerState,
    PlayerTrack, RepeatMode,
};

#[test]
fn connect_device_visible_equality_ignores_keepalive_timestamps() {
    let base = ConnectDevice {
        device_id: "d1".into(),
        name: "Web Studio".into(),
        platform: shared::client::DevicePlatform::Web,
        is_active: true,
        last_seen_unix: 100,
        snapshot: Some(PlaybackSnapshot {
            song_id: Some("s1".into()),
            title: Some("Song".into()),
            artist: Some("Artist".into()),
            album: None,
            cover_art_id: None,
            is_playing: true,
            position_ms: 10_000,
            duration_ms: 180_000,
            queue_song_ids: vec!["s1".into()],
            queue_index: 0,
            queue_window_start: 0,
            volume: 1.0,
            is_pending_discovery: false,
            updated_at_unix: 100,
            updated_at_ms: 100_000,
            shuffle: false,
            repeat_mode: ConnectRepeatMode::Off,
            muted: false,
            queue_tracks: Vec::new(),
            queue_tracks_offset: 0,
            endless: true,
            suffix: None,
            content_type: None,
        }),
    };
    let mut heartbeat_update = base.clone();
    heartbeat_update.last_seen_unix = 125;
    if let Some(ref mut snap) = heartbeat_update.snapshot {
        snap.updated_at_unix = 125;
    }
    assert!(connect_devices_visibly_equal(
        std::slice::from_ref(&base),
        &[heartbeat_update]
    ));

    let mut active_changed = base.clone();
    active_changed.is_active = false;
    assert!(!connect_devices_visibly_equal(&[base], &[active_changed]));
}

#[test]
fn connect_status_marks_hub_unavailable_after_repeated_failures() {
    assert_eq!(connect_status_after_disconnect(0), ConnectHubStatus::Connecting);
    assert_eq!(connect_status_after_disconnect(1), ConnectHubStatus::Connecting);
    assert_eq!(connect_status_after_disconnect(2), ConnectHubStatus::Unavailable);
    assert_eq!(connect_status_after_disconnect(5), ConnectHubStatus::Unavailable);
}

#[test]
fn js_day_to_iso_weekday_maps_sunday_to_seven_and_mon_to_sat_directly() {
    assert_eq!(js_day_to_iso_weekday(0), 7);
    assert_eq!(js_day_to_iso_weekday(1), 1);
    assert_eq!(js_day_to_iso_weekday(2), 2);
    assert_eq!(js_day_to_iso_weekday(3), 3);
    assert_eq!(js_day_to_iso_weekday(4), 4);
    assert_eq!(js_day_to_iso_weekday(5), 5);
    assert_eq!(js_day_to_iso_weekday(6), 6);
}

#[test]
fn round_coord_tenth_rounds_to_nearest_tenth_degree() {
    assert!((round_coord_tenth(48.8582) - 48.9).abs() < 1e-9);
    assert!((round_coord_tenth(2.3387) - 2.3).abs() < 1e-9);
    assert!((round_coord_tenth(-33.8688) - (-33.9)).abs() < 1e-9);
    assert!((round_coord_tenth(0.04) - 0.0).abs() < 1e-9);
    assert!((round_coord_tenth(45.75) - 45.8).abs() < 1e-9);
    assert!(!round_coord_tenth(-0.04).is_sign_negative());
    assert!(!round_coord_tenth(-0.0).is_sign_negative());
    assert_eq!(sanitize_browser_coords(0.0, 0.0), None);
    assert_eq!(sanitize_browser_coords(f64::NAN, 2.3), None);
    assert_eq!(sanitize_browser_coords(91.0, 2.3), None);
    assert_eq!(sanitize_browser_coords(45.75, 4.84), Some((45.8, 4.8)));
}

#[test]
fn acquire_key_distinguishes_same_title_recordings_by_mbid() {
    let studio_rec = acquire_key(
        Some("11111111-1111-1111-1111-111111111111"),
        None,
        "Blue Öyster Cult",
        "(Don't Fear) The Reaper",
    );
    let live_rec = acquire_key(
        Some("22222222-2222-2222-2222-222222222222"),
        None,
        "Blue Öyster Cult",
        "(Don't Fear) The Reaper",
    );
    assert_ne!(studio_rec, live_rec);
    assert_eq!(studio_rec, "mbid:11111111-1111-1111-1111-111111111111");

    // Blank or missing MBID and catalog_id falls back to normalized artist::title
    assert_eq!(
        acquire_key(
            Some("  "),
            Some("   "),
            " Blue Öyster Cult ",
            " (Don't Fear) The Reaper "
        ),
        acquire_key(None, None, "blue öyster cult", "(don't fear) the reaper")
    );
}

#[test]
fn acquire_key_distinguishes_deezer_tracks_without_mbid_and_correlates_ws_events() {
    let edition_a = acquire_key(
        None,
        Some("deezer:track:111"),
        "Blue Öyster Cult",
        "(Don't Fear) The Reaper",
    );
    let edition_b = acquire_key(
        None,
        Some("deezer:track:222"),
        "Blue Öyster Cult",
        "(Don't Fear) The Reaper",
    );
    assert_ne!(edition_a, edition_b);
    assert_eq!(edition_a, "id:deezer:track:111");
    assert_eq!(edition_b, "id:deezer:track:222");

    // Pre-response WS event (before HTTP returns request_id) correlates to the unique in-flight entry
    let mut states = HashMap::new();
    states.insert(
        edition_a.clone(),
        AcquireTrackState {
            request_id: String::new(),
            job_id: None,
            recording_mbid: None,
            catalog_id: Some("deezer:track:111".to_string()),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            badge: AcquireStageBadge::Acquiring { label: None },
            manual_choice: None,
            auto_play: true,
        },
    );

    let early_ws = AcquireAndPlayEvent {
        request_id: "req-111".to_string(),
        artist: "Blue Öyster Cult".to_string(),
        title: "(Don't Fear) The Reaper".to_string(),
        recording_mbid: None,
        stage: AcquireAndPlayStage::Acquiring {
            backend_id: "slskd".to_string(),
            backend_name: "Soulseek".to_string(),
            source: None,
            quality: None,
        },
    };
    let (matched_key, _, _, matched_cid) = resolve_acquire_event_key(&states, &early_ws);
    assert_eq!(matched_key, edition_a);
    assert_eq!(matched_cid.as_deref(), Some("deezer:track:111"));

    // Once request_id is recorded on edition_a and edition_b starts in parallel,
    // both correlate independently without colliding.
    states.get_mut(&edition_a).unwrap().request_id = "req-111".to_string();
    states.get_mut(&edition_a).unwrap().job_id = Some("job-111".to_string());
    states.insert(
        edition_b.clone(),
        AcquireTrackState {
            request_id: String::new(),
            job_id: None,
            recording_mbid: None,
            catalog_id: Some("deezer:track:222".to_string()),
            artist: "Blue Öyster Cult".to_string(),
            title: "(Don't Fear) The Reaper".to_string(),
            badge: AcquireStageBadge::Acquiring { label: None },
            manual_choice: None,
            auto_play: true,
        },
    );

    let post_ws_a = AcquireAndPlayEvent {
        request_id: "req-111".to_string(),
        artist: "Blue Öyster Cult".to_string(),
        title: "(Don't Fear) The Reaper".to_string(),
        recording_mbid: None,
        stage: AcquireAndPlayStage::Importing,
    };
    let (key_a, job_a, _, cid_a) = resolve_acquire_event_key(&states, &post_ws_a);
    assert_eq!(key_a, edition_a);
    assert_eq!(job_a.as_deref(), Some("job-111"));
    assert_eq!(cid_a.as_deref(), Some("deezer:track:111"));

    let early_ws_b = AcquireAndPlayEvent {
        request_id: "req-222".to_string(),
        artist: "Blue Öyster Cult".to_string(),
        title: "(Don't Fear) The Reaper".to_string(),
        recording_mbid: None,
        stage: AcquireAndPlayStage::Indexing,
    };
    let (key_b, job_b, _, cid_b) = resolve_acquire_event_key(&states, &early_ws_b);
    assert_eq!(key_b, edition_b);
    assert_eq!(job_b, None);
    assert_eq!(cid_b.as_deref(), Some("deezer:track:222"));
}

#[test]
fn persisted_web_prefs_roundtrip_and_sanitizes_volume_and_repeat() {
    assert_eq!(WEB_PLAYER_PREFS_STORAGE_KEY, "soulbeet.web_player.prefs.v1");
    assert_eq!(
        WEB_PLAYER_SESSION_STORAGE_KEY,
        "soulbeet.web_player.session.v1"
    );
    assert_eq!(
        WEB_PLAYER_SESSION_FALLBACK_STORAGE_KEY,
        "soulbeet.web_player.session_fallback.v1"
    );
    let mut st = PlayerState::default();
    st.volume = 0.65;
    st.muted = true;
    st.shuffle = true;
    st.repeat = RepeatMode::One;

    let prefs = PersistedWebPrefs::from_state(&st);
    let json = serde_json::to_string(&prefs).unwrap();
    assert!(json.contains("\"repeat\":\"one\""));

    let decoded: PersistedWebPrefs = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded.sanitized_volume(), 0.65);
    assert!(decoded.muted);
    assert!(decoded.shuffle);
    assert_eq!(decoded.repeat_mode(), RepeatMode::One);

    // Out-of-range volume and unknown repeat values sanitize cleanly
    let edge: PersistedWebPrefs = serde_json::from_str(
        r#"{"volume": 4.2, "muted": false, "shuffle": false, "repeat": "bogus"}"#,
    )
    .unwrap();
    assert_eq!(edge.sanitized_volume(), 1.0);
    assert_eq!(edge.repeat_mode(), RepeatMode::Off);

    let negative = PersistedWebPrefs {
        volume: -0.5,
        muted: false,
        shuffle: false,
        repeat: "ALL".into(),
        replay_gain_mode: "auto".into(),
        replay_gain_preamp_db: 9.0,
    };
    assert_eq!(negative.sanitized_volume(), 0.0);
    assert_eq!(negative.repeat_mode(), RepeatMode::All);
    assert_eq!(negative.replay_gain_mode(), ReplayGainMode::Auto);
    assert_eq!(negative.sanitized_replay_gain_preamp_db(), 6.0);

    let nan_vol = PersistedWebPrefs {
        volume: f32::NAN,
        replay_gain_preamp_db: f32::NAN,
        ..Default::default()
    };
    assert_eq!(nan_vol.sanitized_volume(), 1.0);
    assert_eq!(nan_vol.replay_gain_mode(), ReplayGainMode::Track);
    assert_eq!(nan_vol.sanitized_replay_gain_preamp_db(), 0.0);
}

#[test]
fn web_effective_gain_uses_album_context_in_auto_mode() {
    let mut st = PlayerState::default();
    st.volume = 0.8;
    st.replay_gain_mode = ReplayGainMode::Auto;
    st.replay_gain_preamp_db = 0.0;
    let track = PlayerTrack {
        id: "t1".into(),
        album: Some("OutRun".into()),
        replay_gain: Some(ReplayGainInfo {
            track_gain: Some(-12.0),
            album_gain: Some(-6.0),
            track_peak: Some(0.9),
            album_peak: Some(0.9),
        }),
        ..Default::default()
    };
    st.current_track = Some(track.clone());
    st.queue = vec![track];
    st.queue_index = Some(0);
    st.source_album_id = Some("al-1".into());

    let (rg_album, eff_album) = compute_web_effective_gain(&st);
    let expected_album = 10f32.powf(-6.0 / 20.0);
    assert!((rg_album - expected_album).abs() < 1e-4);
    assert!((eff_album - 0.8f32.powi(3) * expected_album).abs() < 1e-4);

    // Enabling shuffle switches Auto from album gain to track gain
    st.shuffle = true;
    let (rg_shuf, _) = compute_web_effective_gain(&st);
    let expected_track = 10f32.powf(-12.0 / 20.0);
    assert!((rg_shuf - expected_track).abs() < 1e-4);

    // Cubic perceptual curve checks with ReplayGain off
    st.replay_gain_mode = ReplayGainMode::Off;
    for (slider, expected) in [(0.0f32, 0.0f32), (0.5, 0.125), (1.0, 1.0)] {
        st.volume = slider;
        let (rg, eff) = compute_web_effective_gain(&st);
        assert!((rg - 1.0).abs() < 1e-6);
        assert!((eff - expected).abs() < 1e-6);
    }
    st.muted = true;
    let (_, eff_muted) = compute_web_effective_gain(&st);
    assert_eq!(eff_muted, 0.0);
}

#[test]
fn persisted_web_session_roundtrip_rederives_cover_art_and_hydrates_state() {
    let track_a = PlayerTrack {
        id: "song-a".into(),
        title: "Nightcall".into(),
        artist: "Kavinsky".into(),
        album: Some("OutRun".into()),
        cover_art_url: Some("https://ephemeral-creds.example/old".into()),
        cover_art_id: Some("al-99".into()),
        duration_secs: Some(258),
        is_discovery: false,
        starred: true,
        rating: 5,
        codec_badge: Some("FLAC 16/44.1".into()),
        ..Default::default()
    };
    let track_b = PlayerTrack {
        id: "song-b".into(),
        title: "Staged Cut".into(),
        artist: "New Act".into(),
        album: None,
        cover_art_url: None,
        cover_art_id: None,
        duration_secs: Some(200),
        is_discovery: true,
        discovery_track_id: Some("dt-7".into()),
        days_remaining: Some(11),
        reason_label: Some("Fresh Picks".into()),
        ..Default::default()
    };

    let mut st = PlayerState::default();
    st.volume = 0.72;
    st.shuffle = true;
    st.repeat = RepeatMode::All;
    st.hydrate_restored_session(
        vec![track_a.clone(), track_b.clone()],
        1,
        PlaybackStatus::Playing,
    );

    let session = build_persisted_web_session(
        "user-a",
        &st,
        84.5,
        200.0,
        false,
        false,
        1_700_000_000_000,
    )
    .expect("non-empty queue should produce a session");
    assert_eq!(session.user_id, "user-a");
    let json = serde_json::to_string(&session).unwrap();
    // Ephemeral cover_art_url must never be serialized
    assert!(!json.contains("ephemeral-creds.example"));

    let decoded: PersistedWebSession = serde_json::from_str(&json).unwrap();
    let prefs = PersistedWebPrefs::from_state(&st);
    let (hydrated, pos, dur, pending) =
        hydrate_initial_player_state(Some(prefs), Some(decoded), Some("user-a"));

    assert_eq!(hydrated.volume, 0.72);
    assert!(hydrated.shuffle);
    assert_eq!(hydrated.repeat, RepeatMode::All);
    assert_eq!(hydrated.queue.len(), 2);
    assert_eq!(hydrated.queue_index, Some(1));
    assert_eq!(hydrated.status, PlaybackStatus::Loading);
    assert!(!hydrated.autoplay_blocked);
    assert_eq!(pos, 84.5);
    assert_eq!(dur, 200.0);

    // Cover art URL is re-derived cleanly from cover_art_id (and falls back to id)
    assert_eq!(
        hydrated.queue[0].cover_art_url.as_deref(),
        Some("/api/cover-art/al-99?size=256")
    );
    assert_eq!(
        hydrated.queue[1].cover_art_url.as_deref(),
        Some("/api/cover-art/song-b?size=256")
    );
    let cur = hydrated.current_track.as_ref().unwrap();
    assert_eq!(cur.id, "song-b");
    assert!(cur.is_discovery);
    assert_eq!(cur.discovery_track_id.as_deref(), Some("dt-7"));
    assert_eq!(cur.days_remaining, Some(11));

    assert_eq!(
        pending,
        Some(PendingRestore {
            track_id: "song-b".into(),
            position_secs: 84.5,
            autoplay: true,
        })
    );
    assert_eq!(hydrated.shuffle_order_snapshot(), st.shuffle_order_snapshot());
}

#[test]
fn persisted_web_session_roundtrips_shuffle_order_and_falls_back_on_invalid_order() {
    let tracks: Vec<PlayerTrack> = (0..4)
        .map(|i| PlayerTrack {
            id: format!("s{i}"),
            title: format!("Song {i}"),
            artist: "Artist".into(),
            duration_secs: Some(180),
            ..Default::default()
        })
        .collect();
    let mut st = PlayerState::default();
    st.shuffle = true;
    st.hydrate_restored_session_with_shuffle_order(
        tracks,
        2,
        PlaybackStatus::Paused,
        Some(&[2, 0, 3, 1]),
    );
    let session = build_persisted_web_session("user-a", &st, 12.0, 180.0, false, false, 1000)
        .expect("session built");
    assert_eq!(session.shuffle_order, vec![2, 0, 3, 1]);

    let json = serde_json::to_string(&session).unwrap();
    let decoded: PersistedWebSession = serde_json::from_str(&json).unwrap();
    let prefs = PersistedWebPrefs::from_state(&st);
    let (hydrated, _, _, _) =
        hydrate_initial_player_state(Some(prefs.clone()), Some(decoded), Some("user-a"));
    assert_eq!(hydrated.shuffle_order_snapshot(), vec![2, 0, 3, 1]);
    assert_eq!(hydrated.effective_cursor(), Some(0));

    // Corrupted shuffle_order falls back cleanly to a valid permutation anchored at active track 2.
    let mut bad_session = session;
    bad_session.shuffle_order = vec![0, 0, 2, 99];
    let (fallback, _, _, _) =
        hydrate_initial_player_state(Some(prefs), Some(bad_session), Some("user-a"));
    assert_eq!(fallback.shuffle_order_snapshot().len(), 4);
    assert_eq!(fallback.shuffle_order_snapshot()[0], 2);
}

#[test]
fn persisted_web_session_rejects_mismatched_or_missing_user_id() {
    let mut st = PlayerState::default();
    st.volume = 0.55;
    st.hydrate_restored_session(
        vec![PlayerTrack {
            id: "secret-song".into(),
            title: "Private Track".into(),
            artist: "User A Artist".into(),
            duration_secs: Some(190),
            ..Default::default()
        }],
        0,
        PlaybackStatus::Playing,
    );

    // Empty user_id cannot produce a persisted session
    assert_eq!(
        build_persisted_web_session("", &st, 30.0, 190.0, false, false, 123),
        None
    );
    assert_eq!(
        build_persisted_web_session("   ", &st, 30.0, 190.0, false, false, 123),
        None
    );

    let user_a_session =
        build_persisted_web_session("user-a", &st, 30.0, 190.0, false, false, 123).unwrap();
    let prefs = PersistedWebPrefs::from_state(&st);

    // Matching user hydrates cleanly
    assert!(persisted_session_matches_user(
        &user_a_session,
        Some("user-a")
    ));
    let (ok_state, ok_pos, _, ok_pending) = hydrate_initial_player_state(
        Some(prefs.clone()),
        Some(user_a_session.clone()),
        Some("user-a"),
    );
    assert_eq!(ok_state.queue.len(), 1);
    assert_eq!(ok_pos, 30.0);
    assert!(ok_pending.is_some());

    // Different user in the same tab is rejected (prefs still apply, queue/restore discarded)
    assert!(!persisted_session_matches_user(
        &user_a_session,
        Some("user-b")
    ));
    let (rejected_state, rej_pos, rej_dur, rej_pending) = hydrate_initial_player_state(
        Some(prefs.clone()),
        Some(user_a_session.clone()),
        Some("user-b"),
    );
    assert_eq!(rejected_state.volume, 0.55);
    assert!(rejected_state.queue.is_empty());
    assert!(rejected_state.current_track.is_none());
    assert_eq!(rejected_state.status, PlaybackStatus::Idle);
    assert_eq!(rej_pos, 0.0);
    assert_eq!(rej_dur, 0.0);
    assert!(rej_pending.is_none());

    // Missing/empty current user or legacy session with empty user_id is rejected
    assert!(!persisted_session_matches_user(&user_a_session, None));
    assert!(!persisted_session_matches_user(&user_a_session, Some("")));
    let mut legacy_session = user_a_session;
    legacy_session.user_id.clear();
    assert!(!persisted_session_matches_user(
        &legacy_session,
        Some("user-a")
    ));
    let (legacy_state, _, _, legacy_pending) =
        hydrate_initial_player_state(Some(prefs), Some(legacy_session), Some("user-a"));
    assert!(legacy_state.queue.is_empty());
    assert!(legacy_pending.is_none());
}

#[test]
fn remote_connect_active_prevents_persisting_was_playing_and_empty_queue_clears() {
    let local_dev = ConnectDevice {
        device_id: "web-1".into(),
        name: "Web Studio".into(),
        platform: shared::client::DevicePlatform::Web,
        is_active: false,
        last_seen_unix: 100,
        snapshot: None,
    };
    let remote_dev = ConnectDevice {
        device_id: "android-1".into(),
        name: "Phone".into(),
        platform: shared::client::DevicePlatform::Android,
        is_active: true,
        last_seen_unix: 100,
        snapshot: None,
    };

    assert!(is_remote_connect_device_active(
        &[local_dev.clone(), remote_dev.clone()],
        "web-1"
    ));
    assert!(!is_remote_connect_device_active(&[local_dev], "web-1"));
    assert!(!is_remote_connect_device_active(
        &[remote_dev],
        "android-1"
    ));

    // Empty queue returns None (clears sessionStorage)
    let empty = PlayerState::default();
    assert_eq!(
        build_persisted_web_session("user-a", &empty, 0.0, 0.0, false, false, 123),
        None
    );

    // Active remote Connect device forces was_playing = false
    let mut playing_state = PlayerState::default();
    playing_state.hydrate_restored_session(
        vec![PlayerTrack {
            id: "s1".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            duration_secs: Some(180),
            ..Default::default()
        }],
        0,
        PlaybackStatus::Playing,
    );
    let remote_session =
        build_persisted_web_session("user-a", &playing_state, 42.0, 180.0, true, true, 123)
            .unwrap();
    assert!(!remote_session.was_playing);
    assert_eq!(remote_session.position_secs, 42.0);

    // Hydrating a paused session keeps status Paused and pending.autoplay = false
    let (hydrated, pos, _, pending) =
        hydrate_initial_player_state(None, Some(remote_session), Some("user-a"));
    assert_eq!(hydrated.status, PlaybackStatus::Paused);
    assert_eq!(pos, 42.0);
    assert_eq!(
        pending,
        Some(PendingRestore {
            track_id: "s1".into(),
            position_secs: 42.0,
            autoplay: false,
        })
    );
}

#[test]
fn needs_attention_counts_skipped_failed_and_manual_choice() {
    use shared::download::{DownloadState, SkipKind};
    let mut downloads = HashMap::new();
    // 2 skipped rows sharing 1 album batch count as 1 album needing attention
    let mut a1 = DownloadProgress::queued("1".into(), "p".into(), "A/01.flac".into(), 1)
        .with_state(DownloadState::ImportSkipped)
        .with_batch("batch-a".into(), "Album A".into());
    a1.retryable = true;
    let mut a2 = DownloadProgress::queued("2".into(), "p".into(), "A/02.flac".into(), 1)
        .with_state(DownloadState::ImportSkipped)
        .with_batch("batch-a".into(), "Album A".into());
    a2.retryable = true;
    // Already-in-library skip does NOT need attention
    let mut already =
        DownloadProgress::queued("2b".into(), "p".into(), "Lib/01.flac".into(), 1)
            .with_state(DownloadState::ImportSkipped);
    already.skip = Some(SkipKind::AlreadyInLibrary);
    // 1 standalone failed track counts as 1
    let f1 = DownloadProgress::queued("3".into(), "p".into(), "Solo/01.flac".into(), 1)
        .with_state(DownloadState::Failed("offline".into()));
    // 1 active + 1 imported do not need attention
    let ok = DownloadProgress::queued("4".into(), "p".into(), "Done/01.flac".into(), 1)
        .with_state(DownloadState::Imported);
    for d in [a1, a2, already, f1, ok] {
        downloads.insert(d.item.clone(), d);
    }
    assert_eq!(ui::downloads_needs_attention_count(&downloads), 2);

    let mut acquires = HashMap::new();
    acquires.insert(
        "acq-manual".into(),
        AcquireTrackState {
            request_id: "r1".into(),
            job_id: None,
            recording_mbid: None,
            catalog_id: None,
            artist: "Artist".into(),
            title: "Track 1".into(),
            badge: AcquireStageBadge::NeedsManualChoice { message: None },
            manual_choice: None,
            auto_play: true,
        },
    );
    acquires.insert(
        "acq-failed".into(),
        AcquireTrackState {
            request_id: "r2".into(),
            job_id: None,
            recording_mbid: None,
            catalog_id: None,
            artist: "Artist".into(),
            title: "Track 2".into(),
            badge: AcquireStageBadge::Failed {
                message: Some("No sources".into()),
            },
            manual_choice: None,
            auto_play: true,
        },
    );
    acquires.insert(
        "acq-importing".into(),
        AcquireTrackState {
            request_id: "r3".into(),
            job_id: None,
            recording_mbid: None,
            catalog_id: None,
            artist: "Artist".into(),
            title: "Track 3".into(),
            badge: AcquireStageBadge::Importing,
            manual_choice: None,
            auto_play: true,
        },
    );
    assert_eq!(count_acquire_needs_attention(acquires.values()), 2);
    assert_eq!(count_total_needs_attention(&downloads, &acquires), 4);
}

#[test]
fn take_pending_restore_releases_borrow_before_if_let_body() {
    let cell = std::cell::RefCell::new(Some(PendingRestore {
        track_id: "track-paused-1".into(),
        position_secs: 42.5,
        autoplay: false,
    }));

    let mut restored_id = None;
    if let Some(restore) = take_pending_restore(&cell) {
        // Downstream `persist_from_engine` calls `pending_restore.borrow()` while
        // handling a paused restore; this must never panic with `BorrowError`.
        assert!(cell.borrow().is_none());
        restored_id = Some(restore.track_id);
    }

    assert_eq!(restored_id.as_deref(), Some("track-paused-1"));
    assert!(take_pending_restore(&cell).is_none());
}

#[test]
fn seasonal_discovery_tracks_have_no_per_track_countdown_while_rolling_profiles_keep_it() {
    let now_iso = chrono::Utc::now().to_rfc3339();
    let mut lifetimes = HashMap::new();
    lifetimes.insert("Conservative".to_string(), 21);
    lifetimes.insert("Balanced".to_string(), 14);
    lifetimes.insert("Adventurous".to_string(), 10);

    let make_dt = |id: &str, profile: &str, pack_slug: Option<&str>| DiscoveryTrack {
        id: id.to_string(),
        song_id: Some(format!("song-{id}")),
        title: "Track".to_string(),
        artist: "Artist".to_string(),
        album: "Album".to_string(),
        path: "/music/Discovery/track.flac".to_string(),
        folder_id: "folder-1".to_string(),
        profile: profile.to_string(),
        rating: None,
        status: shared::navidrome::DiscoveryStatus::Pending,
        created_at: now_iso.clone(),
        exclude_from_core_taste: pack_slug.is_some(),
        reason: None,
        culture_bucket: None,
        pack_slug: pack_slug.map(str::to_string),
    };

    let seasonal_by_slug = make_dt("s1", "Seasonal:winter_holiday", Some("winter_holiday"));
    let seasonal_by_slug_only = make_dt("s2", "CustomPack", Some("summer"));
    let seasonal_by_profile_only = make_dt("s3", "Seasonal:halloween", None);
    let rolling_balanced = make_dt("r1", "Balanced", None);
    let rolling_conservative = make_dt("r2", "Conservative", Some("  "));
    let rolling_default = make_dt("r3", "UnknownRolling", None);

    assert!(is_seasonal_discovery_track(&seasonal_by_slug));
    assert!(is_seasonal_discovery_track(&seasonal_by_slug_only));
    assert!(is_seasonal_discovery_track(&seasonal_by_profile_only));
    assert!(!is_seasonal_discovery_track(&rolling_balanced));
    assert!(!is_seasonal_discovery_track(&rolling_conservative));

    assert_eq!(discovery_track_days_remaining(&seasonal_by_slug, &lifetimes), None);
    assert_eq!(discovery_track_days_remaining(&seasonal_by_slug_only, &lifetimes), None);
    assert_eq!(discovery_track_days_remaining(&seasonal_by_profile_only, &lifetimes), None);
    assert_eq!(discovery_track_days_remaining(&rolling_balanced, &lifetimes), Some(14));
    assert_eq!(discovery_track_days_remaining(&rolling_conservative, &lifetimes), Some(21));
    assert_eq!(discovery_track_days_remaining(&rolling_default, &lifetimes), Some(14));
}

#[test]
fn player_track_pending_drop_predicate_hides_and_restores_by_song_or_discovery_id() {
    let mut queue = PendingDropQueue::new();
    let track = PlayerTrack {
        id: "song-99".into(),
        title: "Winter Song".into(),
        artist: "Festive Act".into(),
        is_discovery: true,
        discovery_track_id: Some("dt-99".into()),
        ..Default::default()
    };
    let disc_only = PlayerTrack {
        id: String::new(),
        discovery_track_id: Some("dt-99".into()),
        ..track.clone()
    };
    let unrelated = PlayerTrack {
        id: "song-100".into(),
        discovery_track_id: Some("dt-100".into()),
        ..track.clone()
    };

    assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
    queue.stage_drop(
        track.id.clone(),
        track.discovery_track_id.clone(),
        track.title.clone(),
        track.artist.clone(),
    );
    assert!(is_player_track_hidden_by_pending_drop(&queue, &track));
    assert!(is_player_track_hidden_by_pending_drop(&queue, &disc_only));
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &unrelated));

    assert!(queue.undo_active().is_some());
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &disc_only));
}

#[test]
fn detect_browser_device_name_parses_major_browsers_and_platforms() {
    assert_eq!(
        detect_browser_device_name(
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36"
        ),
        "Chrome on Linux"
    );
    assert_eq!(
        detect_browser_device_name(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10.15; rv:131.0) Gecko/20100101 Firefox/131.0"
        ),
        "Firefox on macOS"
    );
    assert_eq!(
        detect_browser_device_name(
            "Mozilla/5.0 (iPhone; CPU iPhone OS 17_6 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Mobile/15E148 Safari/604.1"
        ),
        "Safari on iPhone"
    );
    assert_eq!(
        detect_browser_device_name(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0"
        ),
        "Edge on Windows"
    );
    assert_eq!(
        detect_browser_device_name(
            "Mozilla/5.0 (Linux; Android 14; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36"
        ),
        "Chrome on Android"
    );
    assert_eq!(detect_browser_device_name(""), "Web Studio");
}

#[test]
fn connect_snapshot_window_and_remote_mirroring_preserve_state_and_interpolation() {
    let mut queue = Vec::new();
    for i in 0..140 {
        queue.push(PlayerTrack {
            id: format!("song-{i}"),
            title: format!("Track {i}"),
            artist: format!("Artist {i}"),
            album: Some("Big Album".into()),
            cover_art_id: Some(format!("cov-{i}")),
            duration_secs: Some(200),
            ..Default::default()
        });
    }
    let mut st = PlayerState::default();
    st.volume = 0.65;
    st.muted = true;
    st.shuffle = true;
    st.repeat = RepeatMode::One;
    st.hydrate_restored_session(queue, 80, PlaybackStatus::Playing);

    let snap = build_connect_snapshot_from_parts(&st, 42.0, 200.0, 1_700_000_000_000);
    assert_eq!(snap.updated_at_ms, 1_700_000_000_000);
    assert_eq!(snap.updated_at_unix, 1_700_000_000);
    assert!(snap.shuffle);
    assert!(snap.muted);
    assert_eq!(snap.repeat_mode, ConnectRepeatMode::One);
    assert_eq!(snap.queue_song_ids.len(), 140);
    assert_eq!(snap.queue_tracks.len(), 100);
    // Window starts at 80 - 25 = 55..155 clamped to 40..140
    assert_eq!(snap.queue_tracks[0].song_id, "song-40");
    assert_eq!(resolve_remote_queue_window_offset(&snap), 40);

    let remote_dev = ConnectDevice {
        device_id: "desktop-1".into(),
        name: "Studio Desktop".into(),
        platform: shared::client::DevicePlatform::Desktop,
        is_active: true,
        last_seen_unix: 1_700_000_000,
        snapshot: Some(snap),
    };
    // +5s later -> interpolated position is 47.0s
    let (mirrored, pos, dur, win_offset) = build_mirrored_player_state(
        &remote_dev,
        Some("Studio Desktop".into()),
        1_700_000_005_000,
    );
    assert_eq!(win_offset, 40);
    assert_eq!(mirrored.remote_device_id.as_deref(), Some("desktop-1"));
    assert_eq!(mirrored.remote_device_name.as_deref(), Some("Studio Desktop"));
    assert_eq!(
        mirrored.remote_device_platform,
        Some(shared::client::DevicePlatform::Desktop)
    );
    assert_eq!(mirrored.status, PlaybackStatus::Playing);
    assert_eq!(mirrored.queue.len(), 100);
    assert_eq!(mirrored.queue_index, Some(40)); // 80 - 40 = 40
    assert_eq!(mirrored.current_track.as_ref().unwrap().id, "song-80");
    assert!(mirrored.muted);
    assert!(mirrored.shuffle);
    assert_eq!(mirrored.repeat, RepeatMode::One);
    assert!((pos - 47.0).abs() < 0.01);
    assert!((dur - 200.0).abs() < 0.01);
}

#[test]
fn collect_playable_song_ids_skips_empty_ids_and_adjusts_start_index() {
    let tracks = vec![
        PlayerTrack {
            id: String::new(),
            ..Default::default()
        },
        PlayerTrack {
            id: "s1".into(),
            ..Default::default()
        },
        PlayerTrack {
            id: "s2".into(),
            ..Default::default()
        },
    ];
    let (ids, start) = collect_playable_song_ids(&tracks, 2);
    assert_eq!(ids, vec!["s1".to_string(), "s2".to_string()]);
    assert_eq!(start, 1);
}

#[test]
fn connect_snapshot_600_track_window_sets_offsets_and_maps_remote_indices() {
    let mut queue = Vec::new();
    for i in 0..600 {
        queue.push(PlayerTrack {
            id: format!("song-{i}"),
            title: format!("Track {i}"),
            artist: format!("Artist {i}"),
            album: Some("Mega Playlist".into()),
            cover_art_id: Some(format!("cov-{i}")),
            duration_secs: Some(180),
            ..Default::default()
        });
    }
    let mut st = PlayerState::default();
    st.hydrate_restored_session(queue, 550, PlaybackStatus::Playing);

    let snap = build_connect_snapshot_from_parts(&st, 30.0, 180.0, 1_700_000_000_000);
    // queue_song_ids is windowed to 500 items: [100..600]
    assert_eq!(snap.queue_song_ids.len(), 500);
    assert_eq!(snap.queue_window_start, 100);
    assert_eq!(snap.queue_index, 450); // 550 - 100
    assert_eq!(snap.true_queue_index(), 550);
    assert_eq!(snap.queue_song_ids[0], "song-100");
    assert_eq!(snap.queue_song_ids[snap.queue_index], "song-550");

    // queue_tracks is windowed to 100 items: [500..600]
    assert_eq!(snap.queue_tracks.len(), 100);
    assert_eq!(snap.queue_tracks_offset, 500);
    assert_eq!(snap.queue_tracks[0].song_id, "song-500");
    assert_eq!(snap.active_queue_track_row(), Some(50));
    assert_eq!(snap.remote_index_for_track_row(51), 551);
    assert_eq!(resolve_remote_queue_window_offset(&snap), 500);
    assert_eq!(resolve_remote_queue_index(Some(&snap), 0, 51), 551);

    let remote_dev = ConnectDevice {
        device_id: "desktop-1".into(),
        name: "Studio Desktop".into(),
        platform: shared::client::DevicePlatform::Desktop,
        is_active: true,
        last_seen_unix: 1_700_000_000,
        snapshot: Some(snap.clone()),
    };
    let (mirrored, pos, _dur, win_offset) = build_mirrored_player_state(
        &remote_dev,
        Some("Studio Desktop".into()),
        1_700_000_004_000,
    );
    assert_eq!(win_offset, 500);
    assert_eq!(mirrored.queue.len(), 100);
    assert_eq!(mirrored.queue_index, Some(50));
    assert_eq!(mirrored.current_track.as_ref().unwrap().id, "song-550");
    assert!((pos - 34.0).abs() < 0.01);

    // H5: Transferring while in Remote Control Mode preserves the full 500-track window
    // from the controlled remote device's snapshot with interpolated position & refreshed timestamps.
    let transferred = build_transfer_snapshot(
        Some("desktop-1"),
        &[remote_dev],
        &mirrored,
        pos,
        180.0,
        1_700_000_010_000,
    );
    assert_eq!(transferred.queue_song_ids.len(), 500);
    assert_eq!(transferred.queue_window_start, 100);
    assert_eq!(transferred.queue_index, 450);
    assert_eq!(transferred.queue_tracks_offset, 500);
    assert_eq!(transferred.position_ms, 40_000);
    assert_eq!(transferred.updated_at_ms, 1_700_000_010_000);
    assert_eq!(transferred.updated_at_unix, 1_700_000_010);

    // Legacy sender fallback: when both queue_window_start == 0 and queue_tracks_offset == 0,
    // heuristic resolves the offset inside queue_song_ids cleanly.
    let mut legacy = snap;
    legacy.queue_window_start = 0;
    legacy.queue_tracks_offset = 0;
    assert_eq!(resolve_remote_queue_window_offset(&legacy), 400);
    assert_eq!(resolve_remote_queue_index(Some(&legacy), 400, 51), 451);
}

#[test]
fn claim_active_suppression_and_playback_updated_prevent_snap_back() {
    let playing_snap = PlaybackSnapshot {
        song_id: Some("song-1".into()),
        title: Some("Track 1".into()),
        artist: Some("Artist 1".into()),
        album: None,
        cover_art_id: None,
        is_playing: true,
        position_ms: 15_000,
        duration_ms: 180_000,
        queue_song_ids: vec!["song-1".into()],
        queue_index: 0,
        queue_window_start: 0,
        volume: 1.0,
        is_pending_discovery: false,
        updated_at_unix: 1_700_000_000,
        updated_at_ms: 1_700_000_000_000,
        shuffle: false,
        repeat_mode: ConnectRepeatMode::Off,
        muted: false,
        queue_tracks: Vec::new(),
        queue_tracks_offset: 0,
        endless: true,
        suffix: None,
        content_type: None,
    };
    let desktop_active = ConnectDevice {
        device_id: "desktop-1".into(),
        name: "Desktop".into(),
        platform: shared::client::DevicePlatform::Desktop,
        is_active: true,
        last_seen_unix: 1_700_000_000,
        snapshot: Some(playing_snap.clone()),
    };
    let web_idle = ConnectDevice {
        device_id: "web-1".into(),
        name: "Web".into(),
        platform: shared::client::DevicePlatform::Web,
        is_active: false,
        last_seen_unix: 1_700_000_000,
        snapshot: None,
    };

    // 1. User clicks ClaimActive while desktop-1 is active -> suppress auto-remote for desktop-1.
    let suppressed = resolve_claim_active_suppression(
        &[desktop_active.clone(), web_idle.clone()],
        "web-1",
        Some("desktop-1"),
    );
    assert_eq!(suppressed.as_deref(), Some("desktop-1"));

    // 2. In-flight PlaybackUpdated from desktop-1 before DeviceList confirms ClaimActive:
    //    blocked by suppression!
    assert!(!should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_active,
        &playing_snap,
        false,
        suppressed.as_deref(),
    ));

    // 3. Server sends DeviceList confirming active_device_id == web-1 -> active_remote is None
    //    so suppression clears cleanly.
    let mut desktop_inactive = desktop_active.clone();
    desktop_inactive.is_active = false;
    let mut web_active = web_idle.clone();
    web_active.is_active = true;
    assert!(
        resolve_active_remote_device(
            &[desktop_inactive.clone(), web_active],
            Some("web-1"),
            "web-1"
        )
        .is_none()
    );

    // 4. Late in-flight PlaybackUpdated { is_playing: true } from non-active desktop-1
    //    (awaiting pause ack) even after suppression cleared -> blocked because !dev.is_active!
    assert!(!should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_inactive,
        &playing_snap,
        false,
        None,
    ));

    // 5. Genuine active remote device playing without suppression -> auto-enters Remote Control Mode.
    assert!(should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_active,
        &playing_snap,
        false,
        None,
    ));
}

#[test]
fn connect_hydration_window_includes_high_center_index_and_resolves_after_dropped_fetches() {
    let song_ids: Vec<String> = (0..300).map(|i| format!("song-{i}")).collect();
    let (window_start, window_ids) = select_connect_hydration_window(
        &song_ids,
        250,
        Some("song-250"),
        MAX_CONNECT_HYDRATE_WINDOW,
    );
    assert_eq!(window_ids.len(), MAX_CONNECT_HYDRATE_WINDOW);
    assert_eq!(window_start, 200);
    assert_eq!(window_ids[50], "song-250");

    // Simulate 4 tracks failing to fetch before index 250 inside the window (205..209 dropped).
    let hydrated: Vec<PlayerTrack> = window_ids
        .iter()
        .enumerate()
        .filter(|(pos, _)| !(5..9).contains(pos))
        .map(|(_, id)| PlayerTrack {
            id: id.clone(),
            title: id.clone(),
            artist: "Artist".into(),
            ..Default::default()
        })
        .collect();
    let resolved_idx =
        resolve_hydrated_queue_index(&hydrated, window_start, 250, Some("song-250"))
            .expect("resolved index");
    assert_eq!(resolved_idx, 46);
    assert_eq!(hydrated[resolved_idx].id, "song-250");

    // Reconciling a TransferPlayback queue guarantees queue[queue_index].id == active_track.id
    // both when earlier tracks fail and when the active track is missing from the hydrated slice.
    let active_track = PlayerTrack {
        id: "song-250".into(),
        title: "Track 250".into(),
        artist: "Artist".into(),
        ..Default::default()
    };
    let (reconciled, idx) =
        reconcile_transfer_hydrated_queue(hydrated.clone(), window_start, 250, &active_track);
    assert_eq!(idx, 46);
    assert_eq!(reconciled[idx].id, "song-250");

    let without_active: Vec<PlayerTrack> = hydrated
        .into_iter()
        .filter(|t| t.id != "song-250")
        .collect();
    let (injected, injected_idx) =
        reconcile_transfer_hydrated_queue(without_active, window_start, 250, &active_track);
    assert_eq!(injected[injected_idx].id, "song-250");
    assert_eq!(injected_idx, 50);
}

#[test]
fn snapshots_visibly_equal_detects_queue_window_offset_changes() {
    let base = PlaybackSnapshot {
        song_id: Some("song-1".into()),
        title: Some("Track 1".into()),
        artist: Some("Artist 1".into()),
        album: None,
        cover_art_id: None,
        is_playing: true,
        position_ms: 10_000,
        duration_ms: 180_000,
        queue_song_ids: vec!["song-1".into()],
        queue_index: 0,
        queue_window_start: 100,
        volume: 1.0,
        is_pending_discovery: false,
        updated_at_unix: 1_700_000_000,
        updated_at_ms: 1_700_000_000_000,
        shuffle: false,
        repeat_mode: ConnectRepeatMode::Off,
        muted: false,
        queue_tracks: Vec::new(),
        queue_tracks_offset: 100,
        endless: true,
        suffix: None,
        content_type: None,
    };
    assert!(snapshots_visibly_equal(Some(&base), Some(&base)));

    let mut diff_win = base.clone();
    diff_win.queue_window_start = 150;
    assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_win)));

    let mut diff_tracks_off = base.clone();
    diff_tracks_off.queue_tracks_offset = 120;
    assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_tracks_off)));

    let mut diff_endless = base.clone();
    diff_endless.endless = false;
    assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_endless)));
}

#[test]
fn persisted_track_and_connect_snapshot_preserve_endless_state() {
    let mut t = PlayerTrack {
        id: "s-endless".into(),
        title: "Endless Song".into(),
        artist: "Artist".into(),
        origin: QueueItemOrigin::Endless,
        reason_label: Some("Sonic match".into()),
        ..Default::default()
    };
    let persisted = PersistedPlayerTrack::from(&t);
    let json = serde_json::to_string(&persisted).unwrap();
    let decoded: PersistedPlayerTrack = serde_json::from_str(&json).unwrap();
    let restored = decoded.into_player_track();
    assert_eq!(restored.origin, QueueItemOrigin::Endless);
    assert_eq!(restored.reason_label.as_deref(), Some("Sonic match"));

    t.origin = QueueItemOrigin::Manual;
    let mut st = PlayerState::default();
    st.endless = false;
    st.current_track = Some(t.clone());
    st.queue = vec![t];
    st.queue_index = Some(0);
    let snap = build_connect_snapshot_from_parts(&st, 10.0, 200.0, 1_700_000_000_000);
    assert!(!snap.endless);

    let dev = ConnectDevice {
        device_id: "remote-1".into(),
        name: "Phone".into(),
        platform: shared::client::DevicePlatform::Android,
        is_active: true,
        last_seen_unix: 1_700_000_000,
        snapshot: Some(snap),
    };
    let (mirrored, _, _, _) = build_mirrored_player_state(&dev, None, 1_700_000_000_000);
    assert!(!mirrored.endless);
}

#[test]
fn connect_snapshot_and_mirrored_state_roundtrip_codec_metadata_with_legacy_defaults() {
    // Legacy ConnectQueueItem and PlaybackSnapshot JSON without suffix/content_type must still deserialize.
    let legacy_item_json = r#"{
        "song_id": "s-leg",
        "title": "Legacy",
        "artist": "Artist",
        "album": "Album",
        "duration_ms": 180000
    }"#;
    let legacy_item: shared::client::ConnectQueueItem =
        serde_json::from_str(legacy_item_json).unwrap();
    assert_eq!(legacy_item.suffix, None);
    assert_eq!(legacy_item.content_type, None);

    // Populated PlayerTrack round-trips suffix/content_type through PlaybackSnapshot and back.
    let track = PlayerTrack {
        id: "s-codec".into(),
        title: "Lossless Track".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        suffix: Some("flac".into()),
        content_type: Some("audio/flac".into()),
        duration_secs: Some(240),
        ..Default::default()
    };
    let mut st = PlayerState::default();
    st.current_track = Some(track.clone());
    st.queue = vec![track];
    st.queue_index = Some(0);

    let snap = build_connect_snapshot_from_parts(&st, 12.0, 240.0, 1_700_000_000_000);
    assert_eq!(snap.suffix.as_deref(), Some("flac"));
    assert_eq!(snap.content_type.as_deref(), Some("audio/flac"));
    assert_eq!(snap.queue_tracks[0].suffix.as_deref(), Some("flac"));
    assert_eq!(
        snap.queue_tracks[0].content_type.as_deref(),
        Some("audio/flac")
    );

    let wire = serde_json::to_string(&snap).unwrap();
    let decoded: PlaybackSnapshot = serde_json::from_str(&wire).unwrap();
    assert_eq!(decoded.suffix.as_deref(), Some("flac"));
    assert_eq!(decoded.content_type.as_deref(), Some("audio/flac"));
    assert_eq!(decoded.queue_tracks[0].suffix.as_deref(), Some("flac"));
    assert_eq!(
        decoded.queue_tracks[0].content_type.as_deref(),
        Some("audio/flac")
    );

    let dev = ConnectDevice {
        device_id: "remote-1".into(),
        name: "Desktop".into(),
        platform: shared::client::DevicePlatform::Desktop,
        is_active: true,
        last_seen_unix: 1_700_000_000,
        snapshot: Some(decoded),
    };
    let (mirrored, _, _, _) = build_mirrored_player_state(&dev, None, 1_700_000_000_000);
    let cur = mirrored.current_track.expect("mirrored active track");
    assert_eq!(cur.suffix.as_deref(), Some("flac"));
    assert_eq!(cur.content_type.as_deref(), Some("audio/flac"));
}

#[test]
fn reconcile_transfer_hydrated_queue_preserves_hydrated_active_track_fields() {
    use shared::replaygain::ReplayGainInfo;

    let live_rg = ReplayGainInfo {
        track_gain: Some(-6.2),
        album_gain: Some(-5.5),
        track_peak: Some(0.98),
        album_peak: Some(0.99),
    };
    let live_active = PlayerTrack {
        id: "song-2".into(),
        title: "Track 2".into(),
        artist: "Artist".into(),
        replay_gain: Some(live_rg),
        suffix: Some("flac".into()),
        content_type: Some("audio/flac".into()),
        codec_badge: Some("FLAC 24/96".into()),
        ..Default::default()
    };

    // Case 1: Hydrated entry at requested_index has None for replay_gain/suffix/content_type/codec_badge.
    let hydrated_unpopulated = vec![
        PlayerTrack {
            id: "song-1".into(),
            title: "Track 1".into(),
            artist: "Artist".into(),
            ..Default::default()
        },
        PlayerTrack {
            id: "song-2".into(),
            title: "Track 2".into(),
            artist: "Artist".into(),
            ..Default::default()
        },
    ];
    let (reconciled, idx) =
        reconcile_transfer_hydrated_queue(hydrated_unpopulated, 0, 1, &live_active);
    assert_eq!(idx, 1);
    assert_eq!(reconciled[idx].replay_gain, Some(live_rg));
    assert_eq!(reconciled[idx].suffix.as_deref(), Some("flac"));
    assert_eq!(reconciled[idx].content_type.as_deref(), Some("audio/flac"));
    assert_eq!(reconciled[idx].codec_badge.as_deref(), Some("FLAC 24/96"));

    // Case 2: Earlier track dropped so active track shifted to index 0; hydrated fields still preserved,
    // while already-populated fields on the hydrated track are not overwritten.
    let hydrated_shifted = vec![PlayerTrack {
        id: "song-2".into(),
        title: "Track 2".into(),
        artist: "Artist".into(),
        suffix: Some("opus".into()),
        ..Default::default()
    }];
    let (reconciled_shifted, shifted_idx) =
        reconcile_transfer_hydrated_queue(hydrated_shifted, 0, 1, &live_active);
    assert_eq!(shifted_idx, 0);
    assert_eq!(reconciled_shifted[0].suffix.as_deref(), Some("opus"));
    assert_eq!(reconciled_shifted[0].replay_gain, Some(live_rg));
    assert_eq!(
        reconciled_shifted[0].content_type.as_deref(),
        Some("audio/flac")
    );
    assert_eq!(
        reconciled_shifted[0].codec_badge.as_deref(),
        Some("FLAC 24/96")
    );
}
