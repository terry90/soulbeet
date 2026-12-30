use super::connect::*;
use super::mix_context::*;
use super::session::*;
use super::sync_ws::*;
use super::types::*;

use std::collections::HashMap;

use dioxus::fullstack::RequestError;
use dioxus::prelude::ServerFnError;
use shared::client::{ConnectDevice, ConnectRepeatMode, PlaybackSnapshot};
use shared::download::{
    AcquireAndPlayEvent, AcquireAndPlayInitialStatus, AcquireAndPlayRequest,
    AcquireAndPlayResponse, AcquireAndPlayStage, DownloadProgress, DownloadState, JobEnd,
};
use shared::endless::QueueItemOrigin;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::navidrome::DiscoveryTrack;
use shared::replaygain::{ReplayGainInfo, ReplayGainMode};
use shared::transfers::TransferProblem;
use ui::{
    problem_text, AcquireRefusal, AcquireStageBadge, ConnectHubStatus, Locale, PendingDropQueue,
    PlaybackFailure, PlaybackStatus, PlayerState, PlayerTrack, Recovery, RepeatMode, Translator,
};

#[test]
fn another_device_can_pause_a_song_that_is_tried_again() {
    for (status, playing) in [
        (PlaybackStatus::Playing, true),
        (PlaybackStatus::Buffering, true),
        (PlaybackStatus::Recovering(Recovery::Automatic), true),
        (PlaybackStatus::Recovering(Recovery::Retry), true),
        // A tab that opens again must not take over from the device that plays.
        (PlaybackStatus::Loading, false),
        (PlaybackStatus::Paused, false),
        (PlaybackStatus::Error(PlaybackFailure::Load), false),
    ] {
        let mut state = PlayerState::default();
        state.status = status;
        let shown = build_connect_snapshot_from_parts(&state, 0.0, 200.0, 1_000);
        assert_eq!(shown.is_playing, playing, "{:?}", state.status);
    }
}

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
            queue_endless: Vec::new(),
            queue_index: 0,
            queue_window_start: 0,
            volume: 1.0,
            is_pending_discovery: false,
            starred: None,
            rating: None,
            active_play: None,
            updated_at_unix: 100,
            updated_at_ms: 100_000,
            receipt: None,
            moved_away: false,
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
fn acquisition_consumes_buffered_ready_after_leaving_search() {
    use super::studio_context::spawn_with_state;
    use dioxus::prelude::*;
    use std::{cell::Cell, rc::Rc};

    #[component]
    fn SearchRoute() -> Element {
        let route = use_context::<Rc<Cell<Option<ScopeId>>>>();
        route.set(Some(dioxus::core::current_scope_id()));
        rsx! {}
    }

    let route = Rc::new(Cell::new(None::<ScopeId>));
    let mut dom = VirtualDom::new(|| {
        let searching = use_context::<Signal<bool>>();
        rsx! {
            if searching() {
                SearchRoute {}
            }
        }
    });
    let mut searching = dom.in_scope(ScopeId::ROOT, || Signal::new(true));
    dom.provide_root_context(searching);
    dom.provide_root_context(route.clone());
    dom.rebuild_in_place();
    let page = route.get().unwrap();
    let pending = pending_acquire("catalog", true, None);
    let request = pending.request.clone();
    let mut states = dom.in_scope(ScopeId::APP, || {
        Signal::new(HashMap::from([("track".to_string(), pending)]))
    });
    let (reply, response) = futures::channel::oneshot::channel();
    dom.in_scope(page, || {
        spawn_with_state(states, async move {
            let result = response.await.unwrap();
            assert_eq!(dioxus::core::current_scope_id(), states.origin_scope());
            let effect =
                apply_acquire_response(&mut states.write(), "track", &request, result, None);
            assert!(
                matches!(effect, Some(AcquireEffect::Play { song_id, .. }) if song_id == "song-a")
            );
        });
    });
    dom.process_events();
    dom.in_scope(ScopeId::ROOT, || searching.set(false));
    dom.render_immediate(&mut dioxus::core::NoOpMutations);
    assert!(dom.get_scope(page).is_none());
    dom.in_scope(ScopeId::APP, || {
        assert!(apply_acquire_event(&mut states.write(), ready_event("a"), None).is_none());
    });
    reply.send(Ok(started_acquire("a"))).unwrap();
    dom.process_events();
    dom.in_scope(ScopeId::APP, || assert!(states.peek().is_empty()));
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

fn pending_acquire(catalog: &str, play: bool, device: Option<&str>) -> AcquireTrackState {
    AcquireTrackState::pending(
        AcquireAndPlayRequest {
            artist: "Blue Öyster Cult".into(),
            title: "(Don't Fear) The Reaper".into(),
            album: Some("Agents of Fortune".into()),
            recording_mbid: None,
            release_mbid: Some("release-1".into()),
            duration_s: Some(308),
            prefer_fast: false,
            play_now: Some(false),
            key: None,
            disc: None,
            position: None,
        },
        Some(catalog.into()),
        play,
        device.map(str::to_string),
    )
}

fn refused(reason: &str) -> AcquireRefusal {
    AcquireRefusal {
        reason: reason.into(),
        failure: None,
    }
}

fn acquire_event(id: &str, stage: AcquireAndPlayStage) -> AcquireAndPlayEvent {
    AcquireAndPlayEvent {
        request_id: id.into(),
        artist: "Blue Öyster Cult".into(),
        title: "(Don't Fear) The Reaper".into(),
        recording_mbid: None,
        stage,
    }
}

fn ready_event(id: &str) -> AcquireAndPlayEvent {
    acquire_event(
        id,
        AcquireAndPlayStage::Ready {
            navidrome_song_id: Some(format!("song-{id}")),
            codec: Some("flac".into()),
            is_lossy: false,
            already_owned: false,
            backend_id: None,
        },
    )
}

fn started_acquire(id: &str) -> AcquireAndPlayResponse {
    AcquireAndPlayResponse {
        request_id: id.into(),
        status: AcquireAndPlayInitialStatus::Started {
            batch_id: format!("batch-{id}"),
            job_id: format!("job-{id}"),
            backend_ids: vec![],
        },
    }
}

#[test]
fn acquire_key_distinguishes_deezer_tracks_without_mbid_and_correlates_ws_events() {
    let a = pending_acquire("deezer:track:111", true, None);
    let b = pending_acquire("deezer:track:222", true, None);
    let key = |state: &AcquireTrackState| {
        acquire_key(
            None,
            state.catalog_id.as_deref(),
            &state.request.artist,
            &state.request.title,
        )
    };
    let (ka, kb) = (key(&a), key(&b));
    assert_eq!(ka, "id:deezer:track:111");
    assert_eq!(kb, "id:deezer:track:222");
    let (ra, rb) = (a.request.clone(), b.request.clone());
    let mut states = HashMap::from([(ka.clone(), a), (kb.clone(), b)]);

    // All three requests have identical track metadata, including the other tab's request.
    for event in [
        ready_event("foreign"),
        ready_event("222"),
        acquire_event("111", AcquireAndPlayStage::Indexing),
        ready_event("222"),
    ] {
        assert!(apply_acquire_event(&mut states, event, None).is_none());
    }
    assert!(matches!(
        apply_acquire_response(&mut states, &kb, &rb, Ok(started_acquire("222")), None),
        Some(AcquireEffect::Play { song_id, .. }) if song_id == "song-222"
    ));
    assert!(!states.contains_key(&kb));
    assert!(
        apply_acquire_response(&mut states, &ka, &ra, Ok(started_acquire("111")), None).is_none()
    );
    assert_eq!(states[&ka].job_id.as_deref(), Some("job-111"));
    assert_eq!(states[&ka].badge, AcquireStageBadge::Indexing);
    assert!(states[&ka].early_stages.is_empty());
    assert!(apply_acquire_event(&mut states, ready_event("foreign"), None).is_none());
    assert!(matches!(
        apply_acquire_event(&mut states, ready_event("111"), None),
        Some(AcquireEffect::Play { song_id, .. }) if song_id == "song-111"
    ));
    assert!(apply_acquire_event(&mut states, ready_event("111"), None).is_none());
}

/// Two requests under way, and what is asked about once a complete list came.
fn missed() -> (HashMap<String, AcquireTrackState>, MissedRequest) {
    let mut states = HashMap::new();
    for id in ["1", "2"] {
        let state = pending_acquire(id, true, None);
        let request = state.request.clone();
        states.insert(id.to_string(), state);
        let answer = Ok(started_acquire(id));
        assert!(apply_acquire_response(&mut states, id, &request, answer, None).is_none());
    }
    states.insert("sent".into(), pending_acquire("sent", true, None));
    let moving = DownloadProgress {
        job_id: Some("job-2".into()),
        ..DownloadProgress::queued("a".into(), "peer".into(), "a.flac".into(), 1)
    };
    let listed = HashMap::from([(moving.item.clone(), moving)]);
    let mut missed = missed_requests(&states, &listed);
    assert_eq!(missed.len(), 1, "one is listed, one not answered yet");
    (states, missed.remove(0))
}

const EN: Translator = Translator(Locale::En);

#[test]
fn a_request_whose_end_was_missed_says_how_it_ended_and_plays_nothing() {
    let (mut states, one) = missed();
    assert!(apply_missed_end(&mut states, &one, "job-1", Some(JobEnd::Running), EN).is_none());
    assert!(states["1"].badge.is_in_flight());
    let ready = apply_missed_end(&mut states, &one, "job-1", Some(JobEnd::InLibrary), EN);
    assert_eq!(ready.unwrap().title, "(Don't Fear) The Reaper");
    assert!(!states.contains_key("1"), "nothing is left that could play");

    let (mut states, one) = missed();
    let end = Some(JobEnd::NeedsSource);
    assert!(apply_missed_end(&mut states, &one, "job-1", end, EN).is_none());
    let needs_source = AcquireStageBadge::NeedsManualChoice { message: None };
    assert_eq!(states["1"].badge, needs_source);
    assert!(states["1"].retry().is_some(), "Pick source starts it again");

    let (mut states, one) = missed();
    let end = Some(JobEnd::Failed(None));
    assert!(apply_missed_end(&mut states, &one, "job-1", end, EN).is_none());
    let failed = AcquireStageBadge::Failed { message: None };
    assert_eq!(states["1"].badge, failed);

    let failed_at = |code, stage| {
        let failure = Failure::new(code, stage, RetryAdvice::SameSourceLater, "raw words");
        Some(JobEnd::Failed(Some(failure)))
    };
    let (mut states, one) = missed();
    let end = failed_at(FailureCode::TransferTimedOut, Stage::Transfer);
    assert!(apply_missed_end(&mut states, &one, "job-1", end, EN).is_none());
    let AcquireStageBadge::Failed { message } = &states["1"].badge else {
        panic!("{:?}", states["1"].badge);
    };
    assert_eq!(message.as_deref(), Some(problem_text(EN, TransferProblem::TookTooLong)));

    // The rest is said by a row of the list, where it can be looked for again.
    let (mut states, one) = missed();
    let end = failed_at(FailureCode::IndexNotFoundAfterScan, Stage::Index);
    let left = apply_missed_end(&mut states, &one, "job-1", end, EN);
    assert_eq!(left.unwrap().title, "(Don't Fear) The Reaper");
    assert!(!states.contains_key("1"));

    // The listener tried again before the answer came.
    let (mut states, one) = missed();
    states.insert("1".into(), pending_acquire("1", true, None));
    let end = Some(JobEnd::InLibrary);
    assert!(apply_missed_end(&mut states, &one, "job-1", end, EN).is_none());
    assert!(states["1"].badge.is_in_flight());
}

#[test]
fn a_request_that_goes_on_as_another_download_is_followed_there() {
    let (mut states, one) = missed();
    let running = Some(JobEnd::Running);
    assert!(apply_missed_end(&mut states, &one, "job-next", running, EN).is_none());
    assert!(states["1"].badge.is_in_flight());

    let next = download_of("next", DownloadState::InProgress);
    let asked = missed_requests(&states, &next);
    assert!(asked.iter().all(|missed| missed.key != "1"), "its row stands for it: {asked:?}");
    assert_eq!(count_active_acquires(states.values(), &next), 2);
    let asked = missed_requests(&states, &HashMap::new());
    assert!(asked.iter().any(|missed| missed.job_id == "job-next"));
}

#[test]
fn only_the_server_itself_can_say_that_it_does_not_know() {
    let refused = |code| {
        Err(ServerFnError::ServerError {
            message: "refused".into(),
            code,
            details: None,
        })
    };
    let of_a_proxy = |code| {
        let status = RequestError::Status("Bad Gateway".into(), code);
        Err(ServerFnError::Request(status))
    };
    for answer in [refused(404), refused(500), of_a_proxy(500)] {
        assert!(is_answered(&answer), "{answer:?}");
    }
    let broke = RequestError::Request("the line broke".into());
    let broke = Err(ServerFnError::Request(broke));
    for silence in [of_a_proxy(502), of_a_proxy(524), refused(503), broke] {
        assert!(!is_answered(&silence), "{silence:?}");
    }
}

#[test]
fn a_request_nobody_can_say_anything_about_is_asked_for_again_with_the_next_list() {
    let (mut states, one) = missed();
    assert!(apply_missed_end(&mut states, &one, "job-1", None, EN).is_none());
    let said = match &states["1"].badge {
        AcquireStageBadge::Failed { message } => message.clone().unwrap(),
        badge => panic!("{badge:?}"),
    };
    assert!(said.starts_with("Couldn’t confirm. "), "{said}");
    assert!(said.contains("Check Transfers"), "{said}");

    let asked = missed_requests(&states, &HashMap::new());
    assert!(asked.contains(&one));
    let mut later = states.clone();
    assert!(apply_missed_end(&mut later, &one, "job-1", Some(JobEnd::Running), EN).is_none());
    assert!(later["1"].badge.is_in_flight(), "it goes on after all");
    // News that come late count, but the song does not start any more.
    let effect = apply_acquire_event(&mut states, ready_event("1"), None);
    assert!(matches!(effect, Some(AcquireEffect::Added { .. })));
}

#[test]
fn a_song_is_asked_for_once_until_it_is_there_or_has_failed() {
    use super::studio_context::begin_acquire;
    let ask = || pending_acquire("id", true, None);
    let mut states = HashMap::new();
    let first = ask();
    let request = first.request.clone();
    assert!(begin_acquire(&mut states, "track", first));
    assert!(!begin_acquire(&mut states, "track", ask()), "a double click");
    assert!(std::rc::Rc::ptr_eq(&states["track"].request, &request));
    assert!(begin_acquire(&mut states, "other", ask()));
    let error = Err(ui::AcquireRefusal {
        reason: "Could not start the download.".into(),
        failure: None,
    });
    assert!(apply_acquire_response(&mut states, "track", &request, error, None).is_none());
    assert!(begin_acquire(&mut states, "track", ask()));
}

#[test]
fn what_was_chosen_at_the_press_comes_with_a_song_that_is_there() {
    let mut state = pending_acquire("id", true, None);
    state.music_choice = Some((7, None));
    let request = state.request.clone();
    let mut states = HashMap::from([("track".into(), state)]);
    let started = started_acquire("a");
    assert!(apply_acquire_response(&mut states, "track", &request, Ok(started), None).is_none());
    assert!(matches!(
        apply_acquire_event(&mut states, ready_event("a"), None),
        Some(AcquireEffect::Play { key, music_choice: Some((7, None)), .. }) if key == "track"
    ));
}

#[test]
fn add_to_library_cannot_replace_the_local_or_another_tabs_remote_queue() {
    let add = pending_acquire("id", false, None);
    let request = add.request.clone();
    let mut a = HashMap::from([("track".into(), add)]);
    let mut b = HashMap::new();
    let started =
        apply_acquire_response(&mut a, "track", &request, Ok(started_acquire("bg")), None);
    assert!(matches!(started, Some(AcquireEffect::Toast(_))));
    for event in [
        acquire_event("bg", AcquireAndPlayStage::Importing),
        ready_event("bg"),
    ] {
        assert!(apply_acquire_event(&mut b, event.clone(), Some("car")).is_none());
        assert!(!matches!(
            apply_acquire_event(&mut a, event, None),
            Some(AcquireEffect::Play { .. })
        ));
    }
    assert!(a.is_empty() && b.is_empty());
}

#[test]
fn only_the_current_submission_on_the_original_device_may_play_an_owned_track() {
    let old = pending_acquire("id", true, Some("car"));
    let owned = AcquireAndPlayResponse {
        request_id: "owned".into(),
        status: AcquireAndPlayInitialStatus::AlreadyOwned {
            navidrome_song_id: "owned-song".into(),
            codec: None,
            is_lossy: false,
        },
    };
    for device in [Some("car"), Some("speaker"), None] {
        let new = pending_acquire("id", true, Some("car"));
        let request = new.request.clone();
        let mut states = HashMap::from([("track".into(), new)]);
        for response in [Ok(owned.clone()), Err(refused("Stale response"))] {
            assert!(
                apply_acquire_response(&mut states, "track", &old.request, response, device)
                    .is_none()
            );
        }
        let mut ready = ready_event("owned");
        if let AcquireAndPlayStage::Ready { already_owned, .. } = &mut ready.stage {
            *already_owned = true;
        }
        assert!(apply_acquire_event(&mut states, ready.clone(), device).is_none());
        let effect =
            apply_acquire_response(&mut states, "track", &request, Ok(owned.clone()), device);
        assert_eq!(
            matches!(effect, Some(AcquireEffect::Play { song_id, .. }) if song_id == "owned-song"),
            device == Some("car")
        );
        assert!(states.is_empty());
        assert!(apply_acquire_event(&mut states, ready, device).is_none());
    }
}

#[test]
fn a_song_that_is_downloaded_from_another_source_after_all_has_the_job_of_that_download() {
    let add = pending_acquire("id", true, None);
    let request = add.request.clone();
    let mut states = HashMap::from([("track".into(), add)]);
    let started = Ok(started_acquire("first"));
    assert!(apply_acquire_response(&mut states, "track", &request, started, None).is_none());
    let first = states["track"].job_id.clone();
    assert!(first.is_some());
    for (source, job_id, known) in [
        (None, None, first),
        (Some("peer"), Some("next"), Some("next".to_string())),
    ] {
        let stage = AcquireAndPlayStage::Acquiring {
            backend_id: "slskd".into(),
            backend_name: "Soulseek".into(),
            source: source.map(String::from),
            quality: None,
            job_id: job_id.map(String::from),
        };
        assert!(apply_acquire_event(&mut states, acquire_event("first", stage), None).is_none());
        assert_eq!(states["track"].job_id, known);
    }
}

#[test]
fn retry_keeps_the_original_library_request_and_quality_choice_without_playback() {
    let mut add = pending_acquire("id", false, Some("car"));
    std::rc::Rc::make_mut(&mut add.request).recording_mbid = Some("recording-1".into());
    let request = add.request.clone();
    let mut states = HashMap::from([("track".into(), add)]);
    let target = Some("car");
    let failure = acquire_event(
        "first",
        AcquireAndPlayStage::Failed {
            failure: Failure::new(
                FailureCode::RateLimited,
                Stage::SourceSearch,
                RetryAdvice::SameSourceLater,
                "Try again later",
            ),
        },
    );
    assert!(apply_acquire_event(&mut states, failure, target).is_none());
    assert!(apply_acquire_response(
        &mut states,
        "track",
        &request,
        Ok(started_acquire("first")),
        target
    )
    .is_none());
    assert!(apply_acquire_event(&mut states, ready_event("first"), target).is_none());
    let retry = states["track"].retry().unwrap();
    assert_eq!(retry.request, request);
    assert_eq!(retry.catalog_id.as_deref(), Some("id"));
    assert!(!retry.auto_play && !retry.request.prefer_fast);
    assert!(retry.request_id.is_none() && retry.job_id.is_none());
    let second = retry.request.clone();
    states.insert("track".into(), retry);
    // With only a lossy source and the user's preference set to Ask, the server asks for a choice.
    let choice = acquire_event(
        "second",
        AcquireAndPlayStage::NeedsManualChoice {
            search_id: "ask".into(),
            results: vec![],
            best_score: 1.0,
            threshold: 0.8,
        },
    );
    assert!(apply_acquire_event(&mut states, ready_event("first"), target).is_none());
    assert!(apply_acquire_event(&mut states, choice, target).is_none());
    assert!(apply_acquire_response(
        &mut states,
        "track",
        &second,
        Ok(started_acquire("second")),
        target
    )
    .is_none());
    assert!(apply_acquire_event(&mut states, ready_event("second"), target).is_none());
    assert_eq!(states["track"].manual_choice.as_ref().unwrap().0, "ask");
    assert!(!states["track"].auto_play);

    // Both transfer views also offer Retry directly from the source picker row.
    let retry = states["track"].retry().unwrap();
    assert_eq!(retry.request, request);
    assert!(retry.manual_choice.is_none());
    let third = retry.request.clone();
    states.insert("track".into(), retry);
    assert!(apply_acquire_event(&mut states, ready_event("third"), target).is_none());
    let effect =
        apply_acquire_response(&mut states, "track", &third, Ok(started_acquire("third")), target);
    assert!(matches!(effect, Some(AcquireEffect::Added { .. })));
    assert!(states.is_empty());
}

#[test]
fn a_song_the_server_did_not_start_says_why_and_keeps_its_words_for_the_details() {
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
    let t = ui::Translator(ui::Locale::De);

    let state = pending_acquire("id", true, None);
    let request = state.request.clone();
    let mut states = HashMap::from([("track".into(), state)]);
    let missing = Failure::new(
        FailureCode::FolderRequired,
        Stage::Input,
        RetryAdvice::NeedsUser,
        "Add a library folder first",
    );
    let answer = Err(ui::acquire_refusal(&api::failure_error(missing), t));
    assert!(apply_acquire_response(&mut states, "track", &request, answer, None).is_none());
    let row = crate::views::acquire_transfer_rows(&states, t).remove(0);
    assert_eq!(
        row.stage,
        ui::AcquireStage::Failed {
            reason: t.errors_code_folder_required().into(),
            told: Some("Add a library folder first".into()),
            can_pick_source: false,
        }
    );
}

#[test]
fn failed_or_dismissed_submissions_cannot_replay_an_early_ready() {
    let state = pending_acquire("id", true, None);
    let request = state.request.clone();
    let mut states = HashMap::from([("track".into(), state)]);
    assert!(apply_acquire_event(&mut states, ready_event("old"), None).is_none());
    let error = Err(refused("Could not start the download."));
    assert!(apply_acquire_response(&mut states, "track", &request, error, None).is_none());
    assert!(states["track"].early_stages.is_empty());
    let retry = states["track"].retry().unwrap();
    assert!(retry.auto_play);
    let attempt = retry.request.clone();
    states.insert("track".into(), retry);
    assert!(apply_acquire_event(&mut states, ready_event("new"), None).is_none());
    states.clear();
    let response = Ok(started_acquire("new"));
    assert!(apply_acquire_response(&mut states, "track", &attempt, response, None).is_none());
    assert!(states.is_empty());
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
fn persisted_web_session_before_resume_preserves_queue_and_position() {
    let old = r#"{"user_id":"a","queue":[{"id":"s","title":"Song","duration_secs":180}],"queue_index":0,"position_secs":42.5}"#;
    let (state, pos, _, _) =
        hydrate_initial_player_state(None, Some(serde_json::from_str(old).unwrap()), Some("a"));
    assert_eq!(state.current_track.unwrap().id, "s");
    assert_eq!(pos, 42.5);
    assert!(state.source_album_id.is_none());
    assert!(state.source_playlist_id.is_none());
}

#[test]
fn persisted_web_session_roundtrip_rederives_cover_art_and_hydrates_state() {
    let track_a = PlayerTrack {
        id: "song-a".into(),
        album_id: Some("al-99".into()),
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

    st.source_playlist_id = Some("pl-a".into());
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

    assert_eq!(hydrated.source_playlist_id.as_deref(), Some("pl-a"));
    assert_eq!(hydrated.queue[0].album_id.as_deref(), Some("al-99"));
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
            active_play: None,
            track_id: "song-b".into(),
            position_secs: 84.5,
            autoplay: true,
        })
    );
    assert_eq!(hydrated.shuffle_order_snapshot(), st.shuffle_order_snapshot());
}

#[test]
fn web_restore_scopes_active_play_and_tolerates_legacy_or_malformed_history() {
    let mut session = serde_json::json!({
        "user_id": "a",
        "queue": [{"id": "p", "is_discovery": true, "duration_secs": 200}],
        "queue_index": 0,
        "position_secs": 160.0,
        "was_playing": true,
    });
    let restore = |value: &serde_json::Value| {
        let session = serde_json::from_value::<PersistedWebSession>(value.clone()).unwrap();
        let (state, position, _, pending) =
            hydrate_initial_player_state(None, Some(session), Some("a"));
        assert_eq!(state.current_track.unwrap().id, "p");
        assert_eq!(position, 160.0);
        pending.unwrap().active_play
    };
    assert!(restore(&session).is_none());
    session["active_play"] = serde_json::json!({"song_id": "p", "listened_ms": -1});
    assert!(restore(&session).is_none());
    session["active_play"] = serde_json::json!({
        "play_id": "one",
        "song_id": "p",
        "discovery_track_id": "preview",
        "started_at_ms": 1000,
        "expected_server": "https://music.example.test",
        "expected_user_id": "a",
        "generation": 3,
        "is_preview": true,
        "listened_ms": 60000,
        "submitted": false,
    });
    let play = restore(&session).unwrap();
    assert_eq!(play.listened_ms, 60_000);
    assert_eq!(play.generation, Some(3));
    session["active_play"]["expected_user_id"] = "b".into();
    assert!(restore(&session).is_none());
    session["active_play"]["expected_user_id"] = "a".into();
    session["active_play"]["song_id"] = "other".into();
    assert!(restore(&session).is_none());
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
            active_play: None,
            track_id: "s1".into(),
            position_secs: 42.0,
            autoplay: false,
        })
    );
}

#[test]
fn needs_attention_counts_skipped_failed_and_manual_choice() {
    use shared::download::SkipKind;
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
    assert_eq!(shared::transfers::attention_count(&shared::transfers::transfer_cards(downloads.values())), 2);

    let mut acquires = HashMap::new();
    for (key, badge) in [
        (
            "acq-manual",
            AcquireStageBadge::NeedsManualChoice { message: None },
        ),
        (
            "acq-failed",
            AcquireStageBadge::Failed {
                message: Some("No sources".into()),
            },
        ),
        ("acq-importing", AcquireStageBadge::Importing),
    ] {
        let mut state = pending_acquire(key, true, None);
        state.badge = badge;
        acquires.insert(key.to_string(), state);
    }
    assert_eq!(
        count_acquire_needs_attention(acquires.values(), &downloads),
        2
    );
    assert_eq!(count_total_needs_attention(&downloads, &acquires), 4);
}

/// The download the server made for the request `id`.
fn download_of(id: &str, state: DownloadState) -> HashMap<String, DownloadProgress> {
    let mut row = DownloadProgress::queued("d".into(), "p".into(), "x/The Reaper.flac".into(), 1)
        .with_state(state);
    row.job_id = Some(format!("job-{id}"));
    HashMap::from([(row.item.clone(), row)])
}

fn failed_with(code: FailureCode, stage: Stage) -> AcquireAndPlayStage {
    AcquireAndPlayStage::Failed {
        failure: Failure::new(code, stage, RetryAdvice::SameSourceLater, "raw words"),
    }
}

#[test]
fn a_song_the_library_does_not_show_is_left_to_its_download() {
    let request = pending_acquire("id", true, None);
    let attempt = request.request.clone();
    let mut states = HashMap::from([("track".to_string(), request)]);
    apply_acquire_response(
        &mut states,
        "track",
        &attempt,
        Ok(started_acquire("r")),
        None,
    );
    let missed = failed_with(FailureCode::IndexNotFoundAfterScan, Stage::Index);
    assert!(apply_acquire_event(&mut states, acquire_event("r", missed), None).is_none());
    assert!(states.is_empty(), "{states:?}");
}

#[test]
fn a_request_and_its_download_count_once() {
    let request = pending_acquire("id", true, None);
    let attempt = request.request.clone();
    let mut states = HashMap::from([("track".to_string(), request)]);
    apply_acquire_response(
        &mut states,
        "track",
        &attempt,
        Ok(started_acquire("r")),
        None,
    );
    let active =
        |states: &HashMap<_, _>, rows: &HashMap<_, _>| count_active_acquires(states.values(), rows);
    assert_eq!(active(&states, &HashMap::new()), 1);
    assert_eq!(
        active(&states, &download_of("r", DownloadState::InProgress)),
        0
    );

    let failed = failed_with(FailureCode::TransferTimedOut, Stage::Transfer);
    apply_acquire_event(&mut states, acquire_event("r", failed), None);
    let gone = download_of("r", DownloadState::Failed("no".into()));
    assert_eq!(count_total_needs_attention(&gone, &states), 1);
    assert_eq!(count_total_needs_attention(&HashMap::new(), &states), 1);
    let other = download_of("other", DownloadState::Failed("no".into()));
    assert_eq!(count_total_needs_attention(&other, &states), 2);

    // A download that left nothing behind starts over with its request.
    assert!(!states["track"].is_left_to_its_download(&gone));
    let mut kept = download_of("r", DownloadState::ImportSkipped);
    kept.values_mut().for_each(|row| row.retryable = true);
    for rows in [
        kept,
        download_of("r", DownloadState::Cancelled),
        download_of("r", DownloadState::InProgress),
    ] {
        assert!(states["track"].is_left_to_its_download(&rows), "{rows:?}");
    }
}

#[test]
fn take_pending_restore_releases_borrow_before_if_let_body() {
    let cell = std::cell::RefCell::new(Some(PendingRestore {
        active_play: None,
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

    // Both stay Discovery songs in the player, but only the rolling one is put to Keep and Drop.
    for (pick, waits) in [(&seasonal_by_slug, false), (&rolling_balanced, true)] {
        let mut track = PlayerTrack { id: "song".into(), ..Default::default() };
        let known = PendingPick::new(pick, &lifetimes);
        assert!(!known.is_marked_on(&track));
        known.mark(&mut track);
        assert!(known.is_marked_on(&track) && track.is_discovery);
        assert_eq!(track.discovery_track_id.as_deref(), Some(pick.id.as_str()));
        assert_eq!(track.waits_for_decision(), waits);
    }
}

#[test]
fn player_track_pending_drop_predicate_hides_and_restores_by_song_or_discovery_id() {
    let mut queue = PendingDropQueue::default();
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
    let item = ui::PendingDropItem {
        song_id: track.id.clone(),
        discovery_track_id: track.discovery_track_id.clone(),
        title: track.title.clone(),
    };
    queue.hide(item.clone(), ui::Removal::Drop);
    assert!(is_player_track_hidden_by_pending_drop(&queue, &track));
    assert!(is_player_track_hidden_by_pending_drop(&queue, &disc_only));
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &unrelated));

    queue.show(&item);
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &track));
    assert!(!is_player_track_hidden_by_pending_drop(&queue, &disc_only));
}

#[test]
fn a_seasonal_song_stays_in_its_mix_when_it_is_added_and_leaves_it_when_it_is_removed() {
    let mut pending = PendingDropQueue::default();
    let carol = PlayerTrack {
        id: "carol".into(),
        is_discovery: true,
        is_seasonal: true,
        discovery_track_id: Some("pick".into()),
        ..Default::default()
    };
    let mut added = PlayerState::default();
    added.queue = vec![carol.clone()];
    added.apply_curation_update("carol", None, None, true);
    added.finalize_promoted_discovery("carol", Some("pick"));
    let added = &added.queue[0];
    assert!(!added.is_discovery && is_shown_in_mix(&pending, &[], added));

    let item = ui::PendingDropItem::from(&carol);
    pending.hide(item.clone(), ui::Removal::drop_of(&carol));
    assert!(!is_shown_in_mix(&pending, &[], &carol));
    pending.show(&item);
    assert!(is_shown_in_mix(&pending, &[], &carol), "undone");
    for gone in [(1, "carol".into(), None), (1, String::new(), Some("pick".into()))] {
        assert!(!is_shown_in_mix(&pending, &[gone], &carol));
    }
    assert!(is_shown_in_mix(&pending, &[(1, String::new(), Some(String::new()))], &carol));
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
    queue[551].origin = QueueItemOrigin::Endless;
    st.hydrate_restored_session(queue, 550, PlaybackStatus::Playing);

    let snap = build_connect_snapshot_from_parts(&st, 30.0, 180.0, 1_700_000_000_000);
    // queue_song_ids is windowed to 500 items: [100..600]
    assert_eq!(snap.queue_song_ids.len(), 500);
    assert_eq!(snap.queue_window_start, 100);
    assert_eq!(snap.queue_index, 450); // 550 - 100
    assert_eq!(snap.true_queue_index(), 550);
    assert_eq!(snap.queue_song_ids[0], "song-100");
    assert_eq!(snap.queue_song_ids[snap.queue_index], "song-550");
    assert_eq!(snap.queue_endless.len(), 500);
    assert!(snap.queue_endless[451]);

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
    assert_eq!(mirrored.queue[50].origin, QueueItemOrigin::Manual);
    assert_eq!(mirrored.queue[51].origin, QueueItemOrigin::Endless);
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
    assert_eq!(transferred.queue_endless, snap.queue_endless);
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
        queue_endless: Vec::new(),
        queue_index: 0,
        queue_window_start: 0,
        volume: 1.0,
        is_pending_discovery: false,
        starred: None,
        rating: None,
        active_play: None,
        updated_at_unix: 1_700_000_000,
        updated_at_ms: 1_700_000_000_000,
        receipt: None,
        moved_away: false,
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
    let mut left = ui::LeftDevices::default();
    left.leave(&[desktop_active.clone(), web_idle.clone()], "web-1", Some("desktop-1"));
    assert!(left.has("desktop-1"));

    // 2. In-flight PlaybackUpdated from desktop-1 before DeviceList confirms ClaimActive:
    //    blocked by suppression!
    assert!(!should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_active,
        &playing_snap,
        false,
        &left,
    ));

    // 3. Server sends DeviceList confirming active_device_id == web-1 -> active_remote is None
    //    so suppression clears cleanly.
    let mut desktop_inactive = desktop_active.clone();
    desktop_inactive.is_active = false;
    let mut web_active = web_idle.clone();
    web_active.is_active = true;
    let confirmed = [desktop_inactive.clone(), web_active];
    assert!(resolve_active_remote_device(&confirmed, Some("web-1"), "web-1").is_none());
    left.hear(&confirmed);
    assert_eq!(left, ui::LeftDevices::default());

    // 4. Late in-flight PlaybackUpdated { is_playing: true } from non-active desktop-1
    //    (awaiting pause ack) even after suppression cleared -> blocked because !dev.is_active!
    assert!(!should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_inactive,
        &playing_snap,
        false,
        &left,
    ));

    // 5. Genuine active remote device playing without suppression -> auto-enters Remote Control Mode.
    assert!(should_auto_enter_remote_on_playback_update(
        None,
        "web-1",
        &desktop_active,
        &playing_snap,
        false,
        &left,
    ));
}

#[test]
fn connect_updates_during_hydration_keep_the_window_and_live_transport() {
    let mut tracks: Vec<_> = (0..600)
        .map(|i| PlayerTrack {
            id: format!("song-{i}"),
            ..Default::default()
        })
        .collect();
    tracks[550].id = tracks[510].id.clone();
    tracks[550].origin = QueueItemOrigin::Endless;
    let mut state = PlayerState::default();
    state.hydrate_restored_session(tracks, 550, PlaybackStatus::Playing);
    let accepted = build_connect_snapshot_from_parts(&state, 30.0, 180.0, 1_000);
    let mut edits = ui::ConnectQueueEdits::default();
    edits.begin_load(42);
    let pending = PendingConnectTransfer::hydrating(42, accepted.clone());
    assert!(PendingConnectTransfer::defer_local(
        &mut edits,
        42,
        &ui::PlayerCommand::Next
    ));
    assert!(PendingConnectTransfer::defer_local(
        &mut edits,
        42,
        &ui::PlayerCommand::EnqueueLast(state.queue[0].clone())
    ));
    assert!(!PendingConnectTransfer::defer_local(
        &mut edits,
        42,
        &ui::PlayerCommand::TogglePlayPause
    ));
    assert_eq!(
        edits.finish_load(42, 42),
        [ui::PlayerCommand::EnqueueLast(state.queue[0].clone())]
    );

    // The local audio engine only knows the active track when a volume change, position
    // timer, reconnect or another transfer asks for a snapshot.
    let active = state.queue[550].clone();
    state.hydrate_restored_session(vec![active], 0, PlaybackStatus::Paused);
    state.volume = 0.25;
    let partial = build_connect_snapshot_from_parts(&state, 35.0, 180.0, 6_000);
    let mut update = partial.clone();
    preserve_pending_transfer_queue(&mut update, 42, Some(&pending));
    assert_eq!(update.queue_song_ids, accepted.queue_song_ids);
    assert_eq!(update.queue_endless, accepted.queue_endless);
    assert_eq!(update.queue_tracks, accepted.queue_tracks);
    assert_eq!(update.queue_tracks_offset, 500);
    assert_eq!(update.true_queue_index(), 550);
    assert!(update.queue_endless[update.queue_index]);
    assert_eq!(update.position_ms, 35_000);
    assert_eq!(update.updated_at_ms, 6_000);
    assert_eq!(update.volume, 0.25);
    assert!(!update.is_playing);

    // A newer command can select the very same song in a different queue.
    let mut replacement = partial.clone();
    preserve_pending_transfer_queue(&mut replacement, 43, Some(&pending));
    assert_eq!(replacement, partial);
}

#[test]
fn remote_queue_edits_during_transfer_follow_the_original_occurrence() {
    use shared::client::ConnectCommand;
    use ui::PlayerCommand;

    let tracks = ["missing", "a", "b", "a", "c"].map(|id| PlayerTrack {
        id: id.into(),
        ..Default::default()
    });
    let mut state = PlayerState::default();
    state.hydrate_restored_session(tracks.to_vec(), 2, PlaybackStatus::Playing);
    let mut snapshot = build_connect_snapshot_from_parts(&state, 0.0, 0.0, 0);
    snapshot.queue_window_start = 100;
    let mut edits = ui::ConnectQueueEdits::default();
    edits.begin_move(1, snapshot.queue_window_start, snapshot.queue_song_ids.clone());
    let transfer = PendingConnectTransfer::hydrating(1, snapshot);
    for cmd in [
        ConnectCommand::JumpToQueueIndex { index: 103 },
        ConnectCommand::RemoveFromQueue { index: 101, song_id: None },
        ConnectCommand::JumpToQueueIndex { index: 103 },
        ConnectCommand::RemoveFromQueue { index: 100, song_id: None }, // unavailable
        ConnectCommand::RemoveFromQueue { index: 101, song_id: None }, // already removed
        ConnectCommand::JumpToQueueIndex { index: 99 }, // outside the transferred window
    ] {
        assert!(PendingConnectTransfer::defer_remote_index(
            &mut edits,
            1,
            &cmd
        ));
    }
    state.hydrate_restored_session(tracks[1..].to_vec(), 1, PlaybackStatus::Playing);
    let mut slots = TransferSlots::new(transfer.hydrating_snapshot(1).unwrap(), &state.queue);
    let mut applied = Vec::new();
    for cmd in edits.finish_load(1, 1) {
        if let Some(cmd) = slots.translate(&state, cmd) {
            state.apply_local_command(&cmd, &mut 0.0, &mut 0.0);
            applied.push(cmd);
        }
    }
    assert_eq!(
        applied,
        [
            PlayerCommand::SelectQueueIndex(2),
            PlayerCommand::RemoveFromQueue(0),
            PlayerCommand::SelectQueueIndex(1),
        ]
    );
}

#[test]
fn transferred_rows_survive_insertions_and_generated_song_removal() {
    use ui::PlayerCommand::*;
    let track = |id: &str| PlayerTrack {
        id: id.into(),
        ..Default::default()
    };
    let mut tracks = ["a", "b", "c", "a"].map(track);
    tracks[2].origin = QueueItemOrigin::Endless;
    let mut state = PlayerState::default();
    state.hydrate_restored_session(tracks.to_vec(), 0, PlaybackStatus::Playing);
    let snapshot = build_connect_snapshot_from_parts(&state, 0.0, 0.0, 0);
    let mut slots = TransferSlots::new(&snapshot, &state.queue);
    for cmd in [
        EnqueueNextBatch(vec![track("b"), track("x")]),
        EnqueueLast(track("y")),
        RemoveFromQueue(1), // the original b, even though a second b now occupies row 1
        SetEndless(false),
        SelectQueueIndex(3),
    ] {
        let cmd = slots.translate(&state, cmd).unwrap();
        state.apply_local_command(&cmd, &mut 0.0, &mut 0.0);
    }
    assert_eq!(
        state
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "x", "y", "a"]
    );
    assert_eq!(state.queue_index, Some(4));
    assert_eq!(slots.translate(&state, RemoveFromQueue(2)), None);
}

#[test]
fn connect_hydrates_full_order_from_warm_partial_and_cold_caches() {
    for size in [150, 500] {
        let ids: Vec<_> = (0..size).map(|i| format!("song-{i}")).collect();
        let track = |id: String| PlayerTrack { id, ..Default::default() };
        for start in [0, size - 2] {
            for cached in [0, size - 1, size] {
                let cache = ids
                    .iter()
                    .take(cached)
                    .map(|id| (id.clone(), track(id.clone())))
                    .collect();
                let calls = std::cell::Cell::new(0);
                let (tracks, cursor) = futures::executor::block_on(hydrate_connect_queue(
                    ids.clone(),
                    cache,
                    Vec::new(),
                    start,
                    |id| {
                        calls.set(calls.get() + 1);
                        std::future::ready(Some(track(id)))
                    },
                ));
                assert_eq!(calls.get(), size - cached);
                assert_eq!(cursor, start);
                assert!(tracks.iter().map(|t| &t.id).eq(ids.iter()));
                assert!(tracks.iter().all(|t| t.origin == QueueItemOrigin::Manual));
            }
        }
    }
}

#[test]
fn connect_hydration_preserves_duplicate_cursor_after_unavailable_entries() {
    let ids = ["a", "missing", "b", "a"].map(String::from).to_vec();
    let calls = std::cell::Cell::new(0);
    let (hydrated, cursor) = futures::executor::block_on(hydrate_connect_queue(
        ids,
        HashMap::new(),
        vec![false, false, false, true],
        3,
        |id| {
            calls.set(calls.get() + 1);
            std::future::ready((id != "missing").then_some(PlayerTrack { id, ..Default::default() }))
        },
    ));
    assert_eq!(calls.get(), 3);
    assert_eq!(cursor, 2);
    assert_eq!(resolve_hydrated_queue_index(&hydrated, cursor, Some("a")), Some(2));
    assert_eq!(hydrated[0].origin, QueueItemOrigin::Manual);
    assert_eq!(hydrated[2].origin, QueueItemOrigin::Endless);
    let active = hydrated[2].clone();
    let (reconciled, idx) = reconcile_transfer_hydrated_queue(hydrated, cursor, &active);
    assert_eq!(idx, 2);
    assert_eq!(reconciled[idx].id, "a");

    let absent = PlayerTrack { id: "absent".into(), ..Default::default() };
    let (injected, idx) = reconcile_transfer_hydrated_queue(reconciled, cursor, &absent);
    assert_eq!(idx, cursor);
    assert_eq!(injected[idx].id, "absent");
}

#[test]
fn connect_handoff_disabling_endless_removes_only_the_generated_occurrence() {
    let a = PlayerTrack { id: "a".into(), ..Default::default() };
    let b = PlayerTrack { id: "b".into(), ..Default::default() };
    let mut generated_a = a.clone();
    generated_a.origin = QueueItemOrigin::Endless;
    let mut sender = PlayerState::default();
    sender.endless = true;
    sender.hydrate_restored_session(
        vec![a.clone(), b.clone(), generated_a.clone()],
        0,
        PlaybackStatus::Playing,
    );
    let snapshot = build_connect_snapshot_from_parts(&sender, 0.0, 0.0, 0);
    assert_eq!(snapshot.queue_endless, [false, false, true]);
    // The metadata cache can hold the generated copy, even when the first slot was manual.
    let cache = HashMap::from([(a.id.clone(), generated_a), (b.id.clone(), b.clone())]);
    let (queue, cursor) = ui::assemble_connect_queue(
        &snapshot.queue_song_ids,
        &snapshot.queue_endless,
        snapshot.queue_index,
        |id| cache.get(id).cloned(),
    );
    let mut receiver = PlayerState::default();
    receiver.endless = snapshot.endless;
    receiver.hydrate_restored_session(queue, cursor, PlaybackStatus::Playing);
    receiver.apply_local_command(&ui::PlayerCommand::SetEndless(false), &mut 0.0, &mut 0.0);
    assert_eq!(receiver.queue, [a, b]);

    let (legacy, _) = ui::assemble_connect_queue(&snapshot.queue_song_ids, &[], 0, |id| {
        cache.get(id).cloned()
    });
    assert!(legacy.iter().all(|track| track.origin == QueueItemOrigin::Manual));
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
        queue_endless: Vec::new(),
        queue_index: 0,
        queue_window_start: 100,
        volume: 1.0,
        is_pending_discovery: false,
        starred: None,
        rating: None,
        active_play: None,
        updated_at_unix: 1_700_000_000,
        updated_at_ms: 1_700_000_000_000,
        receipt: None,
        moved_away: false,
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

    let mut diff_origin = base.clone();
    diff_origin.queue_endless = vec![true];
    assert!(!snapshots_visibly_equal(Some(&base), Some(&diff_origin)));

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
        reconcile_transfer_hydrated_queue(hydrated_unpopulated, 1, &live_active);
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
        reconcile_transfer_hydrated_queue(hydrated_shifted, 1, &live_active);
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

#[test]
fn transfer_slots_survive_injected_active_track_and_translate_following_edits() {
    use shared::client::ConnectCommand;
    use ui::PlayerCommand;

    let track = |id: &str| PlayerTrack {
        id: id.into(),
        ..Default::default()
    };
    let source_tracks = ["a", "b", "c", "d"].map(track);
    let mut sender = PlayerState::default();
    sender.hydrate_restored_session(source_tracks.to_vec(), 1, PlaybackStatus::Playing);
    let mut snapshot = build_connect_snapshot_from_parts(&sender, 0.0, 0.0, 0);
    snapshot.queue_window_start = 10;

    // Active track is absent from snapshot.queue_song_ids, so reconcile injects it at index 1.
    let injected = track("injected-active");
    let (hydrated, cursor) =
        reconcile_transfer_hydrated_queue(source_tracks.to_vec(), 1, &injected);
    assert_eq!(cursor, 1);
    assert_eq!(
        hydrated.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
        ["a", "injected-active", "b", "c", "d"]
    );

    let mut state = PlayerState::default();
    state.hydrate_restored_session(hydrated, cursor, PlaybackStatus::Playing);

    let mut edits = ui::ConnectQueueEdits::default();
    edits.begin_move(1, snapshot.queue_window_start, snapshot.queue_song_ids.clone());
    for cmd in [
        ConnectCommand::RemoveFromQueue { index: 12, song_id: None }, // "c" after injection point
        ConnectCommand::JumpToQueueIndex { index: 13 }, // "d" after injection point
        ConnectCommand::JumpToQueueIndex { index: 10 }, // "a" before injection point
    ] {
        assert!(PendingConnectTransfer::defer_remote_index(
            &mut edits, 1, &cmd
        ));
    }

    let mut slots = TransferSlots::new(&snapshot, &state.queue);
    let mut applied = Vec::new();
    for cmd in edits.finish_load(1, 1) {
        if let Some(translated) = slots.translate(&state, cmd) {
            state.apply_local_command(&translated, &mut 0.0, &mut 0.0);
            applied.push(translated);
        }
    }

    assert_eq!(
        applied,
        [
            PlayerCommand::RemoveFromQueue(3),
            PlayerCommand::SelectQueueIndex(3),
            PlayerCommand::SelectQueueIndex(0),
        ]
    );
    assert_eq!(
        state
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "injected-active", "b", "d"]
    );
    assert_eq!(state.queue_index, Some(0));
}

#[test]
fn non_superseding_queue_mutations_wake_snapshots_without_invalidating_connect_hydration() {
    use ui::PlayerCommand;

    let track = |id: &str| PlayerTrack {
        id: id.into(),
        ..Default::default()
    };

    let non_superseding = [
        PlayerCommand::AppendEndless {
            tracks: vec![track("e1")],
            expected_generation: 1,
        },
        PlayerCommand::SetEndless(true),
        PlayerCommand::SetEndless(false),
        PlayerCommand::RefreshEndless,
        PlayerCommand::RemoveUpcomingTrackFromQueue("s1".into()),
        PlayerCommand::PromoteToManual(1),
        PlayerCommand::MoveQueueItem { from: 0, to: 1 },
        PlayerCommand::RemoveFromQueue(1),
        PlayerCommand::RemoveTrackFromQueue("s1".into()),
        PlayerCommand::EnqueueNext(track("n1")),
        PlayerCommand::EnqueueLast(track("l1")),
        PlayerCommand::EnqueueNextBatch(vec![track("n2")]),
        PlayerCommand::EnqueueLastBatch(vec![track("l2")]),
        PlayerCommand::SelectQueueIndex(1),
    ];
    for cmd in &non_superseding {
        assert!(
            mutates_connect_queue(cmd),
            "expected snapshot wakeup for {cmd:?}"
        );
        assert!(
            !supersedes_connect_hydration(cmd),
            "non-superseding mutation must not invalidate Connect hydration: {cmd:?}"
        );
    }

    let superseding = [
        PlayerCommand::PlayTrack(track("p1")),
        PlayerCommand::PlayQueue {
            tracks: vec![track("p1")],
            start_index: 0,
        },
        PlayerCommand::LoadQueue {
            tracks: vec![track("p1")],
            start_index: 0,
            start_position_ms: 0,
            autoplay: false,
        },
        PlayerCommand::PlayCollection {
            tracks: vec![track("p1")],
            shuffle: true,
        },
        PlayerCommand::ReplaceUpcoming {
            tracks: vec![track("p1")],
        },
        PlayerCommand::ClearQueue,
    ];
    for cmd in &superseding {
        assert!(mutates_connect_queue(cmd));
        assert!(
            supersedes_connect_hydration(cmd),
            "queue replacement must supersede Connect hydration: {cmd:?}"
        );
    }

    // End-to-end generation check: cold LoadQueue/ReplaceUpcoming hydration + pending
    // remote EnqueueNext survive AppendEndless, SetEndless, and RemoveUpcomingTrackFromQueue.
    let mut connect_queue_rev = 0u64;
    let mut transfer_gen = 5u64;
    let hydration_gen = Some(transfer_gen);
    let mut edits = ui::ConnectQueueEdits::default();
    edits.begin_load(transfer_gen);
    let remote_ticket = edits.reserve(transfer_gen);

    for cmd in [
        PlayerCommand::AppendEndless {
            tracks: vec![track("e1")],
            expected_generation: 1,
        },
        PlayerCommand::SetEndless(false),
        PlayerCommand::RemoveUpcomingTrackFromQueue("dropped".into()),
    ] {
        if mutates_connect_queue(&cmd) {
            connect_queue_rev = connect_queue_rev.wrapping_add(1);
        }
        if supersedes_connect_hydration(&cmd) {
            transfer_gen = transfer_gen.wrapping_add(1);
        }
    }

    assert_eq!(connect_queue_rev, 3);
    assert_eq!(hydration_gen, Some(transfer_gen));
    assert!(edits.is_pending(transfer_gen, remote_ticket));

    // Cold LoadQueue installs (superseding transfer_gen from 5 -> 6) and rebases edits.
    let installed_gen = transfer_gen.wrapping_add(1);
    assert!(edits.finish_load(transfer_gen, installed_gen).is_empty());
    assert!(edits.is_pending(installed_gen, remote_ticket));
    assert_eq!(
        edits.complete(installed_gen, remote_ticket, true, vec![track("remote-1")]),
        [PlayerCommand::EnqueueNextBatch(vec![track("remote-1")])]
    );
}

#[test]
fn transfer_hydration_preserves_receipt_order_across_uncached_enqueue_and_deferred_edits() {
    use shared::client::ConnectCommand;
    use ui::PlayerCommand;

    let track = |id: &str| PlayerTrack {
        id: id.into(),
        ..Default::default()
    };

    // Case A: Uncached remote EnqueueNext arrives BEFORE JumpToQueueIndex and local
    // EnqueueLast, and resolves AFTER TransferPlayback installs the hydrated queue.
    let base_tracks = ["a", "b", "c"].map(track);
    let mut sender = PlayerState::default();
    sender.hydrate_restored_session(base_tracks.to_vec(), 0, PlaybackStatus::Playing);
    let mut snapshot = build_connect_snapshot_from_parts(&sender, 0.0, 0.0, 0);
    snapshot.queue_window_start = 50;

    let mut edits = ui::ConnectQueueEdits::default();
    edits.begin_load(7);
    let pending = PendingConnectTransfer::hydrating(7, snapshot.clone());
    assert_eq!(pending.generation(), 7);
    let ticket_u1 = edits.reserve(7); // Receipt 1: uncached remote EnqueueNext(["u1"])
    assert!(PendingConnectTransfer::defer_remote_index(
        &mut edits,
        7,
        &ConnectCommand::JumpToQueueIndex { index: 52 }, // Receipt 2: jump to "c"
    ));
    assert!(PendingConnectTransfer::defer_local(
        &mut edits,
        7,
        &PlayerCommand::EnqueueLast(track("local-y")), // Receipt 3: local EnqueueLast
    ));

    let mut state = PlayerState::default();
    state.hydrate_restored_session(base_tracks.to_vec(), 0, PlaybackStatus::Playing);
    let hydrated_snapshot = pending.into_snapshot().expect("hydrating snapshot");
    let slots = TransferSlots::new(&hydrated_snapshot, &state.queue);

    // Hydration finishes while ticket_u1 is still unresolved: nothing may overtake ticket_u1.
    assert!(edits.finish_load(7, 7).is_empty());
    assert!(edits.has_pending(7));

    // Park slots in Translating state; a post-install local EnqueueLast must keep slots aligned.
    let mut parked = PendingConnectTransfer::translating(7, slots);
    assert_eq!(parked.generation(), 7);
    let post_install_local = PlayerCommand::EnqueueLast(track("post-local"));
    parked
        .slots_mut(7)
        .expect("translating slots")
        .observe_local(&state, &post_install_local);
    state.apply_local_command(&post_install_local, &mut 0.0, &mut 0.0);

    // ticket_u1 resolves: EnqueueNext(["u1"]) runs BEFORE JumpToQueueIndex(52) and EnqueueLast.
    let mut slots = parked.into_slots().expect("parked slots");
    let ready = edits.complete(7, ticket_u1, true, vec![track("u1")]);
    assert_eq!(ready.len(), 3);
    for cmd in ready {
        let translated = slots.translate(&state, cmd).expect("edit should translate");
        state.apply_local_command(&translated, &mut 0.0, &mut 0.0);
    }
    assert!(!edits.has_pending(7));
    assert_eq!(
        state
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "u1", "b", "c", "post-local", "local-y"]
    );
    // "u1" was inserted after "a" (index 1) BEFORE jumping to "c" (now index 3).
    assert_eq!(state.queue_index, Some(3));
    assert_eq!(
        state.current_track.as_ref().map(|t| t.id.as_str()),
        Some("c")
    );

    // Case B: Uncached remote EnqueueLast resolves WHILE TransferPlayback is still hydrating,
    // after a local EnqueueLast already arrived; receipt order must still be ["u2", "local-z"].
    let mut edits_b = ui::ConnectQueueEdits::default();
    edits_b.begin_load(8);
    let ticket_u2 = edits_b.reserve(8); // Receipt 1: uncached remote EnqueueLast(["u2"])
    assert!(PendingConnectTransfer::defer_local(
        &mut edits_b,
        8,
        &PlayerCommand::EnqueueLast(track("local-z")), // Receipt 2: local EnqueueLast
    ));
    // Remote enqueue resolves before TransferPlayback finishes hydrating.
    assert!(edits_b
        .complete(8, ticket_u2, false, vec![track("u2")])
        .is_empty());

    let mut state_b = PlayerState::default();
    state_b.hydrate_restored_session(base_tracks.to_vec(), 0, PlaybackStatus::Playing);
    let mut slots_b = TransferSlots::new(&snapshot, &state_b.queue);
    for cmd in edits_b.finish_load(8, 8) {
        let translated = slots_b.translate(&state_b, cmd).unwrap();
        state_b.apply_local_command(&translated, &mut 0.0, &mut 0.0);
    }
    assert_eq!(
        state_b
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "b", "c", "u2", "local-z"]
    );
}

#[test]
fn transfer_slots_observe_local_tracks_promote_to_manual_reordering() {
    use ui::PlayerCommand;

    let manual = |id: &str| PlayerTrack {
        id: id.into(),
        origin: QueueItemOrigin::Manual,
        ..Default::default()
    };
    let endless = |id: &str| PlayerTrack {
        id: id.into(),
        origin: QueueItemOrigin::Endless,
        ..Default::default()
    };

    // Queue: [a (manual), e1 (endless), e2 (endless), e3 (endless)]
    let queue = vec![manual("a"), endless("e1"), endless("e2"), endless("e3")];
    let mut state = PlayerState::default();
    state.hydrate_restored_session(queue, 0, PlaybackStatus::Playing);
    let snapshot = build_connect_snapshot_from_parts(&state, 0.0, 180.0, 1_000);
    let mut slots = TransferSlots::new(&snapshot, &state.queue);

    // Local PromoteToManual(3) moves "e3" ahead of the first upcoming endless track ("e1" at index 1).
    let promote = PlayerCommand::PromoteToManual(3);
    slots.observe_local(&state, &promote);
    state.apply_local_command(&promote, &mut 0.0, &mut 0.0);
    assert_eq!(
        state
            .queue
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        ["a", "e3", "e1", "e2"]
    );

    // A deferred remote JumpToQueueIndex(3) (targeting original "e3") must now translate to index 1.
    let translated = slots
        .translate(&state, PlayerCommand::SelectQueueIndex(3))
        .expect("promoted slot must still translate");
    assert!(matches!(translated, PlayerCommand::SelectQueueIndex(1)));
}

#[test]
fn offline_only_memo_follows_player_state_writes_from_web_dispatchers() {
    use dioxus::prelude::*;
    use futures::FutureExt;
    use std::{cell::Cell, rc::Rc};
    use ui::{use_player, PlayerCommand, PlayerProvider};

    #[derive(Clone)]
    struct Probe {
        renders: Rc<Cell<usize>>,
        offline: Rc<Cell<bool>>,
    }

    #[component]
    fn OfflineReader() -> Element {
        let probe = use_context::<Probe>();
        probe.offline.set(use_player().offline_only());
        probe.renders.set(probe.renders.get() + 1);
        rsx! {}
    }

    fn flush(dom: &mut VirtualDom) {
        for _ in 0..8 {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
            if dom.wait_for_work().now_or_never().is_none() {
                break;
            }
        }
    }

    let probe = Probe {
        renders: Rc::new(Cell::new(0)),
        offline: Rc::new(Cell::new(false)),
    };
    let mut dom = VirtualDom::new(|| {
        let player_state = use_context::<Signal<PlayerState>>();
        let position_secs = use_signal(|| 0.0f64);
        let duration_secs = use_signal(|| 0.0f64);
        rsx! {
            PlayerProvider {
                state: player_state,
                position_secs,
                duration_secs,
                on_command: move |_: PlayerCommand| {},
                OfflineReader {}
            }
        }
    });
    let mut player_state = dom.in_scope(ScopeId::ROOT, || Signal::new(PlayerState::default()));
    dom.provide_root_context(player_state);
    dom.provide_root_context(probe.clone());
    dom.rebuild_in_place();
    flush(&mut dom);
    assert_eq!((probe.renders.get(), probe.offline.get()), (1, false));

    // Playback writes leave offline_only() readers idle.
    dom.in_scope(ScopeId::ROOT, || {
        let mut w = player_state.write();
        w.status = PlaybackStatus::Playing;
        w.current_track = Some(PlayerTrack {
            id: "t1".into(),
            ..Default::default()
        });
        w.volume = 0.4;
    });
    flush(&mut dom);
    assert_eq!((probe.renders.get(), probe.offline.get()), (1, false));

    // Connect remote dispatch writes the flag directly.
    dom.in_scope(ScopeId::ROOT, || player_state.write().offline_only = true);
    flush(&mut dom);
    assert_eq!((probe.renders.get(), probe.offline.get()), (2, true));

    // Local dispatch goes through apply_local_command.
    dom.in_scope(ScopeId::ROOT, || {
        player_state.write().apply_local_command(
            &PlayerCommand::SetOfflineOnly(false),
            &mut 0.0,
            &mut 0.0,
        );
    });
    flush(&mut dom);
    assert_eq!((probe.renders.get(), probe.offline.get()), (3, false));
}

#[test]
fn songs_from_another_device_count_before_they_are_fetched() {
    use dioxus::prelude::*;
    use shared::client::ConnectCommand;

    let dom = VirtualDom::new(|| rsx! {});
    dom.in_scope(ScopeId::ROOT, || {
        let player = ui::PlayerContext::new(
            Signal::new(PlayerState::default()),
            Signal::new(0.0),
            Signal::new(0.0),
            Memo::new(|| false),
            Callback::new(|_| ()),
        );
        let chooses = |command: ConnectCommand| {
            let before = player.music_choice();
            note_connect_choice(player, &command);
            player.music_choice() != before
        };
        let song_ids = || vec!["moth".to_string()];
        assert!(chooses(ConnectCommand::EnqueueLast { song_ids: song_ids() }));
        assert!(chooses(ConnectCommand::ReplaceUpcoming { song_ids: song_ids() }));
        assert!(chooses(ConnectCommand::JumpToQueueIndex { index: 2 }));
        assert!(!chooses(ConnectCommand::SetVolume { volume: 0.4 }));
        assert!(!chooses(ConnectCommand::SetEndless { enabled: true }));
    });
}

fn songs(ids: &str) -> Vec<PlayerTrack> {
    ids.split_whitespace()
        .map(|id| PlayerTrack { id: id.into(), title: id.into(), ..Default::default() })
        .collect()
}

/// The queue of another device that plays its first song.
fn playing_there(ids: &str) -> PlaybackSnapshot {
    let mut state = PlayerState::default();
    state.hydrate_restored_session(songs(ids), 0, PlaybackStatus::Playing);
    build_connect_snapshot_from_parts(&state, 0.0, 180.0, 0)
}

fn device_with(snapshot: PlaybackSnapshot) -> ConnectDevice {
    ConnectDevice {
        device_id: "tv".into(),
        name: "TV".into(),
        platform: shared::client::DevicePlatform::Android,
        is_active: true,
        last_seen_unix: 0,
        snapshot: Some(snapshot),
    }
}

#[test]
fn a_remove_command_names_the_song_and_takes_the_last_copy_first() {
    use shared::client::ConnectCommand;
    use ui::PlayerCommand;

    let mut snapshot = playing_there("a b c b");
    snapshot.queue_window_start = 100;
    snapshot.queue_tracks_offset = 100;
    let (mirrored, _, _, offset) = build_mirrored_player_state(&device_with(snapshot.clone()), None, 0);
    let remove = |index: usize, id: &str| ConnectCommand::RemoveFromQueue {
        index,
        song_id: Some(id.into()),
    };
    for (command, sent) in [
        (PlayerCommand::RemoveFromQueue(2), vec![remove(102, "c")]),
        (PlayerCommand::RemoveTrackFromQueue("b".into()), vec![remove(103, "b"), remove(101, "b")]),
        (PlayerCommand::RemoveTrackFromQueue("gone".into()), Vec::new()),
    ] {
        assert_eq!(remote_removals(&mirrored, Some(&snapshot), offset, &command), sent);
    }
}

#[test]
fn a_named_remove_command_during_a_transfer_finds_the_song_or_does_nothing() {
    use shared::client::ConnectCommand;
    use ui::PlayerCommand;

    let mut snapshot = playing_there("a b c d");
    snapshot.queue_window_start = 100;
    for (index, song, removed) in [
        (101, "b", Some(101)),
        (101, "c", Some(102)),
        (3, "c", Some(102)),
        (101, "gone", None),
    ] {
        let mut edits = ui::ConnectQueueEdits::default();
        edits.begin_move(1, snapshot.queue_window_start, snapshot.queue_song_ids.clone());
        let command = ConnectCommand::RemoveFromQueue { index, song_id: Some(song.into()) };
        assert!(PendingConnectTransfer::defer_remote_index(&mut edits, 1, &command));
        let waiting: Vec<_> = removed.map(PlayerCommand::RemoveFromQueue).into_iter().collect();
        assert_eq!(edits.finish_load(1, 1), waiting, "{song} at {index}");
    }
}

#[test]
fn the_real_favorite_and_rating_of_a_song_on_another_device_are_shown() {
    let mut favorites = songs("a c");
    for favorite in &mut favorites {
        favorite.starred = true;
        favorite.rating = 4;
    }
    let shown = |snapshot: PlaybackSnapshot| {
        let (mut mirrored, _, _, _) = build_mirrored_player_state(&device_with(snapshot), None, 0);
        fill_favorites(mirrored.queue.iter_mut().chain(&mut mirrored.current_track), &favorites);
        let current = mirrored.current_track.clone().unwrap();
        assert_eq!((mirrored.queue[0].starred, mirrored.queue[0].rating), (current.starred, current.rating));
        let marks: Vec<_> = mirrored.queue.iter().map(|t| (t.starred, t.rating)).collect();
        marks
    };

    let mut newer = playing_there("a b c");
    (newer.starred, newer.rating) = (Some(true), Some(4));
    assert_eq!(shown(newer.clone()), [(true, 4), (false, 0), (true, 4)]);

    // The heart was just taken away there, and the list of favorites here is a little behind.
    (newer.starred, newer.rating) = (Some(false), Some(2));
    assert_eq!(shown(newer), [(false, 2), (false, 0), (true, 4)]);

    let mut older = playing_there("a b c");
    (older.starred, older.rating) = (None, None);
    assert_eq!(shown(older.clone()), [(true, 4), (false, 0), (true, 4)]);

    // Before the queue was sent with it, a device only told about its current song.
    older.queue_tracks.clear();
    (older.starred, older.rating) = (Some(true), Some(9));
    assert_eq!(shown(older)[0], (true, 5));
}

#[test]
fn a_song_from_another_device_is_not_told_as_a_no_until_its_heart_and_stars_are_known() {
    let item = playing_there("a").queue_tracks.remove(0);
    let mut state = PlayerState::default();
    let song = connect_queue_item_to_player_track(&item, false);
    state.hydrate_restored_session(vec![song], 0, PlaybackStatus::Playing);
    let told = |state: &PlayerState| {
        let snapshot = build_connect_snapshot_from_parts(state, 0.0, 0.0, 0);
        (snapshot.starred, snapshot.rating)
    };
    assert_eq!(told(&state), (None, None));

    state.apply_curation_update("a", Some(false), None, false);
    assert_eq!(told(&state), (Some(false), None), "only what was decided here");

    let mut known = songs("a").remove(0);
    (known.starred, known.rating) = (true, 3);
    state.tell_untold(&known);
    assert_eq!(told(&state), (Some(false), Some(3)));

    let kept = PersistedPlayerTrack::from(&connect_queue_item_to_player_track(&item, false));
    assert_eq!(kept.into_player_track().told_heart(), None, "also after a reload");
}

#[test]
fn this_player_tells_other_devices_about_the_heart_and_the_stars() {
    let mut song = songs("a").remove(0);
    (song.starred, song.rating) = (true, 4);
    let mut state = PlayerState::default();
    state.hydrate_restored_session(vec![song], 0, PlaybackStatus::Paused);
    let told = build_connect_snapshot_from_parts(&state, 0.0, 0.0, 0);
    assert_eq!((told.starred, told.rating), (Some(true), Some(4)));

    let device = device_with(told);
    let mut heart_gone = device.clone();
    heart_gone.snapshot.as_mut().unwrap().starred = Some(false);
    let mut stars_changed = device.clone();
    stars_changed.snapshot.as_mut().unwrap().rating = Some(1);
    for changed in [heart_gone, stars_changed] {
        assert!(!connect_devices_visibly_equal(std::slice::from_ref(&device), &[changed]));
    }
}

#[tokio::test]
async fn play_now_in_the_details_says_that_a_pick_has_no_song_and_changes_nothing() {
    use super::play_inspected;
    use dioxus::prelude::*;
    use ui::PlayerCommand;

    let mut dom = VirtualDom::new(|| {
        let notices = ui::use_notices();
        rsx! { ui::FloatingNotice { notices } }
    });
    dom.rebuild_in_place();
    let mut press = |song: &str| {
        let sent = dom.in_scope(ScopeId::APP, || {
            let sent = CopyValue::new(Vec::new());
            let player = ui::PlayerContext::new(
                Signal::new(PlayerState::default()),
                Signal::new(0.0),
                Signal::new(0.0),
                Memo::new(|| false),
                Callback::new(move |command| {
                    let mut sent = sent;
                    sent.write().push(command);
                }),
            );
            let pick = PlayerTrack {
                id: song.to_string(),
                discovery_track_id: Some("dt-1".to_string()),
                ..Default::default()
            };
            play_inspected(consume_context(), player, pick);
            let sent = sent.peek().clone();
            sent
        });
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
        (sent, dioxus::ssr::render(&dom))
    };
    let (sent, html) = press("");
    assert!(sent.is_empty(), "{sent:?}");
    assert!(html.contains("ready yet."), "{html}");
    let (sent, _) = press("song-1");
    assert!(matches!(sent.as_slice(), [PlayerCommand::PlayTrack(track)] if track.id == "song-1"), "{sent:?}");
}

#[test]
fn undo_of_an_earlier_song_leaves_an_ended_queue_waiting_for_endless() {
    use super::player_host::go_on_after_restore;
    use dioxus::prelude::*;

    let song = |id: &str| PlayerTrack {
        id: id.into(),
        ..Default::default()
    };
    VirtualDom::new(|| rsx! {}).in_scope(ScopeId::ROOT, || {
        let mut state = PlayerState::default();
        state.endless = true;
        state.hydrate_restored_session(vec![song("earlier"), song("last")], 1, PlaybackStatus::Paused);
        let mut state = Signal::new(state);
        let awaited = Signal::new(Some(7));
        let (mut pos, mut dur) = (180.0, 180.0);
        go_on_after_restore(state, awaited, &mut pos, &mut dur);
        assert_eq!(*awaited.peek(), Some(7), "the songs of Endless are still to come");

        // What was cleared behind the ended song is back.
        state.write().queue.push(song("next"));
        go_on_after_restore(state, awaited, &mut pos, &mut dur);
        assert_eq!(state.peek().current_track.as_ref().unwrap().id, "next");
        assert_eq!(*awaited.peek(), None);
    });
}
