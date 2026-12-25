//! The discovery tools: the caller's discovery, a run started now, and keeping or removing a
//! pending track.

use rmcp::model::{CallToolResult, JsonObject};
use serde_json::{json, Map, Value};
use shared::failure::{cut_json, Failure, FailureCode, TEXT_MAX_CHARS};
use shared::navidrome::{
    DiscoveryProgress, DiscoveryTrack, GenerationStatus, LastRun, ProfilePhase, DAILY_APP_DELETIONS,
};
use shared::recommendation::DiscoveryProfile;

use super::args::Args;
use super::contract::{answer, failed, success, upstream_error, NextCall, ToolError};
use super::keys::{keyed, request_key, Keyed};
use super::paging::{leave_out, length, Keep, RESULT_MAX_CHARS};
use super::refs::request_key_schema;
use super::server::{common_codes, ToolSpec, NAVIDROME_CODES};
use super::McpCaller;
use crate::connection::ConnectionState;
use crate::core::curation::{keep_pick_in, KeepPick, LiveCurationNavidrome};
use crate::core::delete_guard::{Guard, Origin};
use crate::core::discovery::{
    self, lifetime_of, parse_profiles, NotDone, Overview, Replace,
};
use crate::core::time;
use crate::models::user_settings::UserSettings;

/// The most pending tracks get_discovery lists: three profiles of at most 50 tracks.
const PENDING_MAX: usize = 150;

const RUN_DISCOVERY_ARGS: &[&str] = &["request_key"];

const TRACK_ARGS: &[&str] = &["track_id", "request_key"];

pub(crate) const GET_DISCOVERY: ToolSpec = ToolSpec {
    name: "get_discovery",
    title: "Discovery status",
    description: |calls_a_minute| {
        let common = common_codes(calls_a_minute);
        format!("Shows this user's discovery: whether it is on, whether seasonal mixes are on (seasonal_enabled), its folder, each profile's track count, lifetime and Navidrome playlist, the promote threshold, the current run or one that ended in the last 5 minutes, the last recommendation run, and the pending tracks (at most 150, soonest to expire first) with when each expires; the automation removes an expired track at its next round. A run that ended in error has its failure in run.failure. last_run is the newest recommendation run, also the automatic one every 6 hours: its state (no_listening_data means nothing played or added to favorites yet and every listening history answered: tell the user to play music or add songs to favorites), the sources it used and those that failed. Track ids stay valid; only pending tracks can be kept or removed. Takes no arguments. Failure codes: {common}.")
    },
    input_schema: r#"{"type":"object","properties":{},"additionalProperties":false}"#,
    read_only: true,
    destructive: false,
    idempotent: true,
    open_world: false,
    call: |state, caller, args| Box::pin(get_discovery(state, caller, args)),
};

pub(crate) const RUN_DISCOVERY: ToolSpec = ToolSpec {
    name: "run_discovery",
    title: "Run discovery now",
    description: |calls_a_minute| {
        let common = common_codes(calls_a_minute);
        format!("Starts a discovery run for this user: recommendations from the user's Navidrome plays and favorites, ListenBrainz when a username is saved, data about music from ListenBrainz and MusicBrainz, and Deezer when the user turned it on; then Soulseek searches, downloads into the discovery folder, imports, and the profile playlists. Returns at once with the run's progress. Failure codes: {common} (invalid_input also when discovery is off for this user), folder_required (no discovery folder), already_running (a run for this user is going, or a call with this request_key still runs). A run takes minutes: call get_discovery until run.status is complete or error. A run that cannot build recommendations ends with run.status error, and get_discovery shows why in run.failure until 5 minutes after it ends: no_listening_data (nothing played or added to favorites yet and every listening history answered; user action listen_in_navidrome), metadata_unavailable (no listening data to start from while a listening history such as ListenBrainz failed, the message names it; retry later), navidrome_not_linked or navidrome_unreachable (the Navidrome library could not be read).")
    },
    input_schema: concat!(
        r#"{"type": "object", "additionalProperties": false, "properties": {"#,
        request_key_schema!(),
        "}}"
    ),
    read_only: false,
    destructive: false,
    idempotent: false,
    open_world: true,
    call: |state, caller, args| Box::pin(run_discovery(state, caller, args)),
};

pub(crate) const PROMOTE_DISCOVERY_TRACK: ToolSpec = ToolSpec {
    name: "promote_discovery_track",
    title: "Keep a discovery track",
    description: |calls_a_minute| {
        let common = common_codes(calls_a_minute);
        format!("Moves a pending discovery track into this user's library folder through beets, as rating it at the promote threshold would at the next rating sync, except that without file management switched on for this app an earlier library copy of the song is never replaced: the promote then ends import_already_in_library, the track stays pending, and next offers removing the staged copy. With the switch on, an earlier copy is replaced without a preview, as this app's deletion: counted in the {DAILY_APP_DELETIONS} tracks a day connected apps may delete and named in the deletion history. A one-star rating of the track is cleared first, since the rating sync could delete the kept song for it: while Navidrome does not answer, nothing is moved. track_id comes from get_discovery. Takes seconds to a minute. Failure codes: {common}, {NAVIDROME_CODES}, unknown_handle (no pending track of this user has this id), expired_handle (no longer pending: promoted, removed or being promoted), import_files_gone (the staged file is gone; next offers its removal), the import_* codes, already_running.")
    },
    input_schema: concat!(
        r#"{"type": "object", "additionalProperties": false, "required": ["track_id"], "properties": {"track_id": {"type": "string", "minLength": 1, "maxLength": 500}, "#,
        request_key_schema!(),
        "}}"
    ),
    read_only: false,
    destructive: true,
    idempotent: false,
    open_world: false,
    call: |state, caller, args| Box::pin(promote_discovery_track(state, caller, args)),
};

pub(crate) const REMOVE_DISCOVERY_TRACK: ToolSpec = ToolSpec {
    name: "remove_discovery_track",
    title: "Remove a discovery track",
    description: |calls_a_minute| {
        let common = common_codes(calls_a_minute);
        format!("Deletes a pending discovery track's file from the discovery folder and marks it removed, as the Remove button does. The file was never in the library. track_id comes from get_discovery. Failure codes: {common}, unknown_handle (no pending track of this user has this id), expired_handle (no longer pending), delete_outside_library (the stored file is not inside its profile folder), delete_failed, already_running.")
    },
    input_schema: concat!(
        r#"{"type": "object", "additionalProperties": false, "required": ["track_id"], "properties": {"track_id": {"type": "string", "minLength": 1, "maxLength": 500}, "#,
        request_key_schema!(),
        "}}"
    ),
    read_only: false,
    destructive: true,
    idempotent: true,
    open_world: false,
    call: |state, caller, args| Box::pin(remove_discovery_track(state, caller, args)),
};

/// `get_discovery`, which takes no arguments.
async fn get_discovery(
    state: &ConnectionState,
    caller: &McpCaller,
    args: Option<JsonObject>,
) -> CallToolResult {
    let args = Args::new(GET_DISCOVERY.name, args, &[]);
    answer(
        async {
            args.finish()?;
            let overview = discovery::overview_in(&state.db, state.discovery.as_ref(), &caller.ctx)
                .await
                .map_err(|f| upstream_error(f, Map::new(), args.same_call()))?;
            Ok(overview_fields(&overview))
        }
        .await,
    )
}

/// The get_discovery document. Every profile value is the one discovery runs with. The pending
/// tracks that do not fit in one answer are left out from the end and counted.
fn overview_fields(o: &Overview) -> Map<String, Value> {
    let s = &o.settings;
    let active = parse_profiles(&s.discovery_profiles);
    let lifetimes = s.parse_lifetime_days();
    let profiles: Vec<Value> = DiscoveryProfile::ALL
        .iter()
        .map(|profile| {
            let name = profile.to_string();
            json!({
                "profile": name,
                "active": active.contains(profile),
                "track_count": s.track_count_for_profile(&name),
                "lifetime_days": lifetime_of(&lifetimes, &name),
                "playlist_name": UserSettings::get_playlist_name_for_profile(&s.discovery_playlist_name, &name),
                "navidrome_playlist_id": UserSettings::get_playlist_id_for_profile(&s.discovery_navidrome_playlist_id, &name),
            })
        })
        .collect();
    let pending: Vec<Value> = (o.pending.iter().take(PENDING_MAX))
        .map(|(track, expires)| {
            let cut = |text: &str| cut_json(text.to_string(), TEXT_MAX_CHARS);
            json!({
                "track_id": track.id,
                "profile": track.profile,
                "artist": cut(&track.artist),
                "title": cut(&track.title),
                "album": cut(&track.album),
                "song_id": track.song_id,
                "rating": track.rating,
                "created_at": time::text(&track.created_at),
                "expires_at": expires.map(time::at),
            })
        })
        .collect();
    let folder = (o.folder.as_ref()).map(|f| json!({"folder_id": f.id, "name": f.name}));
    let Value::Object(mut fields) = json!({
        "enabled": s.discovery_enabled,
        "seasonal_enabled": s.discovery_seasonal_enabled,
        "folder": folder,
        "promote_threshold": s.discovery_promote_threshold,
        "last_generated_at": s.discovery_last_generated_at.as_deref().map(time::text),
        "profiles": profiles,
        "run": o.run.as_ref().map(run_fields),
        "last_run": o.last_run.as_ref().map(last_run_fields),
        "pending": pending,
        "pending_total": o.pending.len(),
    }) else {
        unreachable!("an object literal is an object");
    };
    // As `success` sends it.
    let sent = length(&fields) + r#""ok":true,"#.len();
    leave_out(
        &mut fields,
        "pending",
        Keep::First,
        sent.saturating_sub(RESULT_MAX_CHARS),
    );
    fields
}

/// The last recommendation run as get_discovery shows it.
fn last_run_fields(r: &LastRun) -> Value {
    let errors: Vec<Value> = (r.source_errors.iter())
        .map(|e| {
            json!({
                "source": e.source,
                "message": cut_json(e.message.clone(), TEXT_MAX_CHARS),
                "failures": e.failures,
            })
        })
        .collect();
    json!({
        "created_at": time::text(&r.created_at),
        "state": r.state,
        "sources": r.sources,
        "source_errors": errors,
    })
}

/// A run as get_discovery and run_discovery show it.
fn run_fields(p: &DiscoveryProgress) -> Value {
    let status = match p.status {
        GenerationStatus::Idle => "idle",
        GenerationStatus::Running => "running",
        GenerationStatus::Complete => "complete",
        GenerationStatus::Error => "error",
    };
    let profiles: Vec<Value> = (p.profiles.iter())
        .map(|pp| {
            let phase = match pp.phase {
                ProfilePhase::Waiting => "waiting",
                ProfilePhase::PullingCandidates => "pulling_candidates",
                ProfilePhase::GeneratingRecommendations => "generating_recommendations",
                ProfilePhase::SearchingSoulseek => "searching_soulseek",
                ProfilePhase::Downloading => "downloading",
                ProfilePhase::Importing => "importing",
                ProfilePhase::Done => "done",
                ProfilePhase::Skipped => "skipped",
            };
            json!({"profile": pp.profile, "phase": phase, "current": pp.current, "total": pp.total})
        })
        .collect();
    json!({
        "status": status,
        "started_at": p.started_at.as_deref().map(time::text),
        "completed_at": p.completed_at.as_deref().map(time::text),
        "profiles": profiles,
        "result": p.result,
        "failure": p.failure,
    })
}

/// `run_discovery`: a run started for the caller, answered at once.
async fn run_discovery(
    state: &ConnectionState,
    caller: &McpCaller,
    args: Option<JsonObject>,
) -> CallToolResult {
    let args = Args::new(RUN_DISCOVERY.name, args, RUN_DISCOVERY_ARGS);
    let read = || {
        let key = request_key(&args)?;
        args.finish()?;
        Ok::<_, ToolError>(key)
    };
    let key = match read() {
        Ok(key) => key,
        Err(e) => return failed(e),
    };
    let call = args.as_value();
    let (db, effects, ctx) = (
        state.db.clone(),
        state.discovery.clone(),
        caller.ctx.clone(),
    );
    let work = async move {
        match discovery::start_in(&db, effects.as_ref(), &ctx).await {
            Ok(progress) => {
                let fields = Map::from_iter([("run".to_string(), run_fields(&progress))]);
                Keyed::Kept(success(fields))
            }
            // Every refusal comes before the run is claimed.
            Err(f) => Keyed::Released(failed(start_refused(&args, f))),
        }
    };
    keyed(&state.acquire, caller, RUN_DISCOVERY.name, key, &call, work).await
}

/// A run not started, with the call that can make one possible.
fn start_refused(args: &Args, failure: Failure) -> ToolError {
    let next = match failure.code {
        FailureCode::InvalidInput => {
            NextCall::new("update_settings", json!({"discovery_enabled": true}))
        }
        FailureCode::FolderRequired => NextCall::new("list_folders", json!({})),
        FailureCode::AlreadyRunning => NextCall::new("get_discovery", json!({})),
        _ => return upstream_error(failure, Map::new(), args.same_call()),
    };
    ToolError {
        failure,
        facts: Map::new(),
        tried: vec![],
        next: vec![next],
    }
}

/// The `track_id` and request key of a promote or removal.
fn read_track_call(args: &Args) -> Result<(String, Option<String>), ToolError> {
    let track_id = args.string("track_id")?;
    let key = request_key(args)?;
    args.finish()?;
    Ok((track_id, key))
}

/// `promote_discovery_track`: the caller's pending track moved into their library folder. An
/// earlier copy there is replaced only when the app may manage files, as the app (checked against
/// its switch and the day's room when it is removed, and named in the history).
async fn promote_discovery_track(
    state: &ConnectionState,
    caller: &McpCaller,
    args: Option<JsonObject>,
) -> CallToolResult {
    let args = Args::new(PROMOTE_DISCOVERY_TRACK.name, args, TRACK_ARGS);
    let (track_id, key) = match read_track_call(&args) {
        Ok(read) => read,
        Err(e) => return failed(e),
    };
    let replace = match caller.allow_delete {
        true => Replace::Guarded(Origin::Mcp {
            grant_id: caller.grant_id.clone(),
        }),
        false => Replace::Never,
    };
    let call = args.as_value();
    let (db, effects, ctx) = (state.db.clone(), state.discovery.clone(), caller.ctx.clone());
    let (listeners, music_path) = (state.listeners.clone(), state.navidrome_music_path.clone());
    let (navidrome, queue) = (state.navidrome.clone(), state.acquire.queue.clone());
    let work = async move {
        let guard = Guard::new(&db, listeners.as_ref(), music_path.as_deref());
        let navi = LiveCurationNavidrome(navidrome.as_ref());
        let keep = KeepPick {
            track_id: &track_id,
            target_folder_id: None,
            replace,
        };
        match keep_pick_in(&guard, &navi, &effects, &queue, &ctx, keep).await {
            Ok((track, folder, _)) => {
                let cut = |text: String| cut_json(text, TEXT_MAX_CHARS);
                let Value::Object(fields) = json!({
                    "track_id": track.id,
                    "artist": cut(track.artist),
                    "title": cut(track.title),
                    "status": "promoted",
                    "folder": {
                        "folder_id": folder.id,
                        "name": cut(folder.name),
                    },
                }) else {
                    unreachable!("an object literal is an object");
                };
                Keyed::Kept(success(fields))
            }
            Err(not_done) => track_answer(&args, &track_id, Err(not_done), "promoted"),
        }
    };
    let name = PROMOTE_DISCOVERY_TRACK.name;
    keyed(&state.acquire, caller, name, key, &call, work).await
}

/// `remove_discovery_track`: the caller's pending track's staged file deleted.
async fn remove_discovery_track(
    state: &ConnectionState,
    caller: &McpCaller,
    args: Option<JsonObject>,
) -> CallToolResult {
    let args = Args::new(REMOVE_DISCOVERY_TRACK.name, args, TRACK_ARGS);
    let (track_id, key) = match read_track_call(&args) {
        Ok(read) => read,
        Err(e) => return failed(e),
    };
    let call = args.as_value();
    let (db, queue, navidrome, effects, user) = (
        state.db.clone(),
        state.acquire.queue.clone(),
        state.navidrome.clone(),
        state.discovery.clone(),
        caller.ctx.id(),
    );
    let work = async move {
        let recording_mbid = crate::core::listenbrainz_feedback::lookup_discovery_recording_mbid(
            &db,
            navidrome.as_ref(),
            &user,
            &track_id,
        )
        .await;
        let removed = discovery::remove_in_with_mbid(
            &db,
            &queue,
            &user,
            &track_id,
            recording_mbid.as_deref(),
        )
        .await;
        if let Ok(track) = &removed {
            crate::core::listenbrainz_feedback::spawn_publish_drop(
                db.clone(),
                user.as_str(),
                recording_mbid.as_deref(),
                track,
            );
            crate::core::scan::spawn_quick_scan(user.clone());
            effects.refill_season(&user, track);
        }
        track_answer(&args, &track_id, removed, "removed")
    };
    let name = REMOVE_DISCOVERY_TRACK.name;
    keyed(&state.acquire, caller, name, key, &call, work).await
}

/// The answer to a promote or removal of `track_id`. A refusal made before the track was
/// claimed lets the key go; a failure after the claim is kept.
fn track_answer(
    args: &Args,
    track_id: &str,
    result: Result<DiscoveryTrack, NotDone>,
    status: &str,
) -> Keyed {
    let not_done = match result {
        Ok(track) => {
            let cut = |text: String| cut_json(text, TEXT_MAX_CHARS);
            let Value::Object(fields) = json!({
                "track_id": track.id,
                "artist": cut(track.artist),
                "title": cut(track.title),
                "status": status,
            }) else {
                unreachable!("an object literal is an object");
            };
            return Keyed::Kept(success(fields));
        }
        Err(not_done) => not_done,
    };
    let released = matches!(not_done, NotDone::Unclaimed(_));
    let failure = not_done.into_failure();
    use FailureCode::*;
    let next = match failure.code {
        UnknownHandle | ExpiredHandle => Some(NextCall::new("get_discovery", json!({}))),
        // It deletes the staged file: the user says yes first, as for any deletion offered.
        ImportFilesGone | ImportAlreadyInLibrary => Some(
            NextCall::new("remove_discovery_track", json!({"track_id": track_id}))
                .with("requires_user_confirmation", json!(true)),
        ),
        _ => None,
    };
    let facts = Map::from_iter([("track_id".to_string(), json!(track_id))]);
    let error = match next {
        Some(next) => ToolError {
            failure,
            facts,
            tried: vec![],
            next: vec![next],
        },
        None => upstream_error(failure, facts, args.same_call()),
    };
    match released {
        true => Keyed::Released(failed(error)),
        false => Keyed::Kept(failed(error)),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use serde_json::json;
    use shared::failure::TEXT_MAX_CHARS;
    use shared::recommendation::{EngineReport, EngineState, SourceError};
    use soulbeet::{ImportOutcome, ImportResult, SkipReason};

    use crate::connection::test_util::{access_token, call_tool, document, grant_of, RESOURCE};
    use crate::connection::{router, ConnectionState};
    use crate::core::delete_guard::test_support::Library;
    use crate::core::delete_guard::Origin;
    use crate::core::discovery::test_support::TestDiscovery;
    use crate::core::discovery::Replace;
    use crate::core::recommend::store_run_in;
    use crate::import_queue::import_failure;
    use crate::import_queue::test_support::no_match;
    use crate::mcp::paging::RESULT_MAX_CHARS;
    use crate::models::user_settings::{UpdateUserSettings, UserSettings};
    use crate::test_navidrome::{
        native_song, song_body, NavidromeFor, NavidromeStub, BAD_GATEWAY, HOLY, OK,
    };

    async fn discovery_app(lib: &Library, effects: Arc<TestDiscovery>) -> (Router, String) {
        let token = access_token(&lib.db, "alice", RESOURCE).await;
        let state = ConnectionState {
            discovery: effects,
            ..ConnectionState::for_test(lib.db.clone())
        };
        (router(state), token)
    }

    #[tokio::test]
    async fn get_discovery_lists_pending_tracks_with_when_they_expire() {
        let lib = Library::new().await;
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        lib.pending_track(
            "t1",
            "alice-music",
            "Balanced",
            &lib.root.join("music/alice/Discovery/Balanced/03.flac"),
            None,
        )
        .await;
        sqlx::query(
            "UPDATE discovery_tracks SET created_at = '2026-11-15 20:00:00' WHERE id = 't1'",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let doc = document(&call_tool(app, &token, "get_discovery", json!({})).await);
        assert_eq!(
            (
                doc["pending_total"].as_u64(),
                doc["pending"][0]["track_id"].as_str(),
                doc["pending"][0]["expires_at"].as_str()
            ),
            (Some(1), Some("t1"), Some("2026-11-22T20:00:00Z"))
        );
        assert_eq!(
            (doc["folder"]["folder_id"].as_str(), doc["run"].is_null()),
            (Some("alice-music"), true)
        );
    }

    #[tokio::test]
    async fn get_discovery_shows_the_end_of_the_listeners_own_season() {
        let lib = Library::new().await;
        let mut end = Vec::new();
        for calendar in [Some(shared::recommendation::CalendarWindow::new(9, 1, 11, 30, 5)), None] {
            let mix = json!({
                "slug": "polka", "kind": "seasonal", "custom_name": "Polka",
                "theme_tags": ["polka"], "calendar_window": calendar,
            });
            let mix = serde_json::from_value(mix).unwrap();
            let alice = crate::core::test_ctx("alice");
            crate::core::contextual::upsert_mix_definition_in(&lib.db, &alice, mix).await.unwrap();
            // A new mix cannot take over a folder with songs from a deleted mix.
            if end.is_empty() {
                let staged = lib
                    .root
                    .join("music/alice/Discovery/Seasonal/polka/03.flac");
                lib.pending_track("t1", "alice-music", "Seasonal:polka", &staged, None)
                    .await;
                sqlx::query(
                    "UPDATE discovery_tracks SET created_at = '2026-09-05 20:00:00', pack_slug = 'polka'",
                )
                .execute(&lib.db)
                .await
                .unwrap();
            }
            let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
            let doc = document(&call_tool(app, &token, "get_discovery", json!({})).await);
            end.push(doc["pending"][0]["expires_at"].clone());
        }
        assert_eq!(end, [json!("2026-12-05T00:00:00Z"), json!(null)]);
    }

    #[tokio::test]
    async fn get_discovery_shows_the_callers_last_recommendation_run() {
        let lib = Library::new().await;
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let doc = document(&call_tool(app.clone(), &token, "get_discovery", json!({})).await);
        assert!(doc["last_run"].is_null(), "{doc}");

        let empty = EngineReport {
            state: EngineState::NoListeningData,
            sources: vec!["Navidrome".into()],
            ..Default::default()
        };
        store_run_in(&lib.db, "alice", "Balanced", &[], &empty)
            .await
            .unwrap();
        let bobs = EngineReport {
            sources: vec!["Navidrome".into()],
            source_errors: vec![SourceError {
                source: "ListenBrainz Labs".into(),
                message: "bob's outage".into(),
                failures: 1,
            }],
            ..Default::default()
        };
        store_run_in(&lib.db, "bob", "Balanced", &[], &bobs)
            .await
            .unwrap();
        let doc = document(&call_tool(app.clone(), &token, "get_discovery", json!({})).await);
        let run = &doc["last_run"];
        assert_eq!(
            (&run["state"], &run["sources"], &run["source_errors"]),
            (
                &json!("no_listening_data"),
                &json!(["Navidrome"]),
                &json!([])
            )
        );
        assert!(run["created_at"].is_string(), "{run}");

        let failed = EngineReport {
            sources: vec!["Navidrome".into()],
            source_errors: vec![SourceError {
                source: "Deezer".into(),
                message: "x".repeat(2 * TEXT_MAX_CHARS),
                failures: 3,
            }],
            ..Default::default()
        };
        store_run_in(&lib.db, "alice", "Adventurous", &[], &failed)
            .await
            .unwrap();
        let doc = document(&call_tool(app, &token, "get_discovery", json!({})).await);
        let run = &doc["last_run"];
        let error = &run["source_errors"][0];
        assert_eq!(
            (
                &run["state"],
                run["source_errors"].as_array().map(Vec::len),
                &error["source"],
                &error["failures"]
            ),
            (&json!("recommended"), Some(1), &json!("Deezer"), &json!(3))
        );
        assert!(error["message"]
            .as_str()
            .unwrap()
            .contains("characters left out"));
    }

    #[tokio::test]
    async fn only_the_callers_own_discovery_folder_is_listed() {
        let lib = Library::new().await;
        sqlx::query("DELETE FROM folders WHERE user_id = 'alice'")
            .execute(&lib.db)
            .await
            .unwrap();
        let staged = lib.root.join("music/bob/Discovery/Balanced/03.flac");
        lib.pending_track("t1", "bob-music", "Balanced", &staged, None)
            .await;
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let doc = document(&call_tool(app, &token, "get_discovery", json!({})).await);
        assert_eq!(
            (
                &doc["folder"],
                &doc["pending"],
                doc["pending_total"].as_u64()
            ),
            (&json!(null), &json!([]), Some(0))
        );
    }

    #[tokio::test]
    async fn at_most_150_pending_tracks_are_listed_and_a_long_list_is_cut_and_counted() {
        let lib = Library::new().await;
        let long = "x".repeat(400);
        for i in 0..151 {
            let id = format!("t{i:03}");
            let staged = lib
                .root
                .join(format!("music/alice/Discovery/Balanced/{id}.flac"));
            lib.pending_track(&id, "alice-music", "Balanced", &staged, None)
                .await;
        }
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let doc = document(&call_tool(app.clone(), &token, "get_discovery", json!({})).await);
        assert_eq!(
            (
                doc["pending"].as_array().map(Vec::len),
                doc["pending_total"].as_u64(),
                doc.get("pending_omitted")
            ),
            (Some(150), Some(151), None)
        );
        // Tags long enough that 150 tracks do not fit in one answer.
        sqlx::query("UPDATE discovery_tracks SET title = ?, artist = ?, album = ?")
            .bind(&long)
            .bind(&long)
            .bind(&long)
            .execute(&lib.db)
            .await
            .unwrap();
        let result = call_tool(app, &token, "get_discovery", json!({})).await;
        let text = result["content"][0]["text"].as_str().unwrap();
        assert!(text.chars().count() <= RESULT_MAX_CHARS);
        let doc = document(&result);
        let (shown, omitted) = (
            doc["pending"].as_array().unwrap().len() as u64,
            doc["pending_omitted"].as_u64().unwrap(),
        );
        assert_eq!(
            (shown + omitted, doc["pending_total"].as_u64()),
            (150, Some(151))
        );
        assert_eq!(doc["pending"][0]["track_id"], "t000");
    }

    #[tokio::test]
    async fn a_promote_that_fails_after_its_claim_keeps_its_key() {
        // The import is done, then the database refuses to mark the track promoted.
        let lib = Library::new().await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        sqlx::query(
            "CREATE TRIGGER refuse_promoted BEFORE UPDATE ON discovery_tracks \
             WHEN NEW.status = 'Promoted' BEGIN SELECT RAISE(FAIL, 'disk I/O error'); END",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        let effects = Arc::new(TestDiscovery::default());
        let (app, token) = discovery_app(&lib, effects.clone()).await;
        let call = json!({"track_id": "t1", "request_key": "k"});
        let first = call_tool(app.clone(), &token, "promote_discovery_track", call.clone()).await;
        assert_eq!(
            document(&first)["error"]["code"].as_str(),
            Some("settings_unreadable")
        );
        // The repeat answers the stored result instead of trying again.
        let again = call_tool(app, &token, "promote_discovery_track", call).await;
        assert_eq!(again["content"], first["content"]);
        assert_eq!(effects.imports().len(), 1);
    }

    /// Alice's staged pick, which Navidrome lists with one star, and the app on both.
    async fn one_star_pick(
        song_id: Option<&str>,
    ) -> (Library, NavidromeStub, Arc<TestDiscovery>, Router, String) {
        let lib = Library::new().await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        lib.pending_track("t1", "alice-music", "Explore", &staged, song_id)
            .await;
        let navi = NavidromeStub::start();
        navi.answer("/rest/getSong", &[&song_body(HOLY.0, "t1", Some(1), false)]);
        navi.answer("/rest/setRating", &[OK]);
        let effects = Arc::new(TestDiscovery::default());
        let token = access_token(&lib.db, "alice", RESOURCE).await;
        let app = router(ConnectionState {
            discovery: effects.clone(),
            navidrome: Arc::new(NavidromeFor(Ok(navi.client()))),
            navidrome_music_path: Some(lib.root.join("music")),
            ..ConnectionState::for_test(lib.db.clone())
        });
        (lib, navi, effects, app, token)
    }

    fn cleared(navi: &NavidromeStub) -> usize {
        let cleared = format!("id={}&rating=0", HOLY.0);
        (navi.posted("/rest/setRating").iter())
            .filter(|form| **form == cleared)
            .count()
    }

    #[tokio::test]
    async fn a_pick_kept_through_an_app_comes_into_the_library_without_its_one_star() {
        let (lib, navi, effects, app, token) = one_star_pick(Some(HOLY.0)).await;
        effects.fail_imports(import_failure(&no_match(0)).unwrap());
        let call = json!({"track_id": "t1"});
        let refused = call_tool(app.clone(), &token, "promote_discovery_track", call.clone()).await;
        assert!(document(&refused)["error"].is_object());
        assert_eq!((cleared(&navi), effects.imports().len()), (1, 1));
        assert_eq!(lib.track_status("t1").await, "Pending");

        let (lib, navi, effects, app, token) = one_star_pick(Some(HOLY.0)).await;
        let doc = document(&call_tool(app, &token, "promote_discovery_track", call).await);
        assert_eq!(doc["status"], "promoted", "{doc}");
        assert_eq!((cleared(&navi), effects.imports().len()), (1, 1));
        assert_eq!(lib.track_status("t1").await, "Promoted");
    }

    #[tokio::test]
    async fn a_seasonal_song_removed_through_an_app_gets_a_replacement() {
        let (lib, _navi, effects, app, token) = one_star_pick(None).await;
        let staged = lib.root.join("music/alice/Discovery/Seasonal/winter_holiday/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        sqlx::query("UPDATE discovery_tracks SET pack_slug = 'winter_holiday', path = ?")
            .bind(staged.to_str().unwrap())
            .execute(&lib.db)
            .await
            .unwrap();
        let call = json!({"track_id": "t1"});
        for status in [json!("removed"), json!(null)] {
            let doc = call_tool(app.clone(), &token, "remove_discovery_track", call.clone()).await;
            assert_eq!(document(&doc)["status"], status);
        }
        assert_eq!(effects.refills(), [Some("winter_holiday".to_string())]);
    }

    #[tokio::test]
    async fn an_app_keeps_nothing_while_navidrome_does_not_answer() {
        let call = json!({"track_id": "t1", "request_key": "k"});
        for silent in ["/rest/getSong", "/rest/setRating"] {
            let (lib, navi, effects, app, token) = one_star_pick(Some(HOLY.0)).await;
            navi.answer_with_status(silent, &[(502, BAD_GATEWAY)]);
            let refused =
                call_tool(app.clone(), &token, "promote_discovery_track", call.clone()).await;
            let error = &document(&refused)["error"];
            assert_eq!(error["code"], "navidrome_unreachable", "{silent}: {error}");
            assert!(effects.imports().is_empty(), "{silent}");
            assert_eq!(lib.track_status("t1").await, "Pending");

            // The key is free, so the same call works once Navidrome answers.
            navi.answer("/rest/getSong", &[&song_body(HOLY.0, "t1", Some(1), false)]);
            navi.answer("/rest/setRating", &[OK]);
            let doc = document(
                &call_tool(app, &token, "promote_discovery_track", call.clone()).await,
            );
            assert_eq!(doc["status"], "promoted", "{silent}: {doc}");
        }
    }

    #[tokio::test]
    async fn a_pick_soulbeet_has_no_song_id_for_is_found_by_its_file() {
        let (_lib, navi, effects, app, token) = one_star_pick(None).await;
        let song = native_song(HOLY.0, "Marrow Choir", "t1", 263.0, None).replace(
            "Marrow Choir/Winter Songs/03 - t1.flac",
            "alice/Discovery/Explore/03.flac",
        );
        navi.answer("/api/song", &[&format!("[{song}]")]);
        navi.header("/api/song", "X-Total-Count", "1");
        let call = json!({"track_id": "t1"});
        let doc = document(&call_tool(app, &token, "promote_discovery_track", call).await);
        assert_eq!(doc["status"], "promoted", "{doc}");
        assert_eq!((cleared(&navi), effects.imports().len()), (1, 1));
    }

    #[tokio::test]
    async fn run_discovery_refuses_when_user_has_no_folder() {
        let lib = Library::new().await;
        sqlx::query("DELETE FROM folders WHERE user_id = 'alice'")
            .execute(&lib.db)
            .await
            .unwrap();
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let effects = Arc::new(TestDiscovery::default());
        let (app, token) = discovery_app(&lib, effects.clone()).await;
        let error = &document(&call_tool(app, &token, "run_discovery", json!({})).await)["error"];
        assert_eq!(
            (error["code"].as_str(), &error["next"]),
            (
                Some("folder_required"),
                &json!([{"tool": "list_folders", "args": {}}])
            )
        );
        assert!(effects.generated().is_empty());
    }

    #[tokio::test]
    async fn run_discovery_says_what_is_missing_or_already_running() {
        let lib = Library::new().await;
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(false),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        sqlx::query("DELETE FROM folders WHERE user_id = 'alice'")
            .execute(&lib.db)
            .await
            .unwrap();
        let effects = Arc::new(TestDiscovery::default());
        let (app, token) = discovery_app(&lib, effects.clone()).await;
        let error =
            &document(&call_tool(app.clone(), &token, "run_discovery", json!({})).await)["error"];
        assert_eq!(
            (
                error["code"].as_str(),
                error["message"].as_str(),
                &error["next"]
            ),
            (
                Some("invalid_input"),
                Some("Discovery is not enabled"),
                &json!([{"tool": "update_settings", "args": {"discovery_enabled": true}}])
            )
        );
        UserSettings::upsert_in(
            &lib.db,
            "alice",
            UpdateUserSettings {
                discovery_enabled: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let error =
            &document(&call_tool(app.clone(), &token, "run_discovery", json!({})).await)["error"];
        assert_eq!(
            (
                error["code"].as_str(),
                error["user_action"]["where"].as_str(),
                &error["next"]
            ),
            (
                Some("folder_required"),
                Some("Settings > My Library"),
                &json!([{"tool": "list_folders", "args": {}}])
            )
        );
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('alice-music', 'alice', 'alice-music', ?)")
            .bind(lib.root.join("music/alice").to_string_lossy().as_ref())
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            document(&call_tool(app.clone(), &token, "run_discovery", json!({})).await)["run"]
                ["status"],
            "running"
        );
        let error = &document(&call_tool(app, &token, "run_discovery", json!({})).await)["error"];
        assert_eq!(
            (
                error["code"].as_str(),
                error["message"].as_str(),
                &error["next"]
            ),
            (
                Some("already_running"),
                Some("Discovery generation already in progress"),
                &json!([{"tool": "get_discovery", "args": {}}])
            )
        );
        assert_eq!(effects.generated(), vec!["alice".to_string()]);
    }

    #[tokio::test]
    async fn a_promote_refusal_says_what_to_call_next() {
        let lib = Library::new().await;
        lib.pending_track(
            "t1",
            "alice-music",
            "Explore",
            &lib.root.join("music/alice/Discovery/Explore/gone.flac"),
            None,
        )
        .await;
        let bobs_root = lib.root.join("music/bob/Discovery/Explore/04.flac");
        lib.pending_track("t2", "bob-music", "Explore", &bobs_root, None)
            .await;
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let error = &document(
            &call_tool(
                app.clone(),
                &token,
                "promote_discovery_track",
                json!({"track_id": "no-such"}),
            )
            .await,
        )["error"];
        assert_eq!(
            (
                error["code"].as_str(),
                error["message"].as_str(),
                &error["next"]
            ),
            (
                Some("unknown_handle"),
                Some("Discovery track not found"),
                &json!([{"tool": "get_discovery", "args": {}}])
            )
        );
        let error = &document(
            &call_tool(
                app.clone(),
                &token,
                "promote_discovery_track",
                json!({"track_id": "t1"}),
            )
            .await,
        )["error"];
        assert_eq!(
            (error["code"].as_str(), &error["facts"], &error["next"]),
            (
                Some("import_files_gone"),
                &json!({"track_id": "t1"}),
                &json!([{"tool": "remove_discovery_track", "args": {"track_id": "t1"},
                    "requires_user_confirmation": true}])
            )
        );
        let error = &document(
            &call_tool(
                app,
                &token,
                "remove_discovery_track",
                json!({"track_id": "t2"}),
            )
            .await,
        )["error"];
        assert_eq!(
            (error["code"].as_str(), error["message"].as_str()),
            (Some("unknown_handle"), Some("Discovery track not found"))
        );
        assert_eq!(lib.track_status("t2").await, "Pending");
    }

    #[tokio::test]
    async fn a_kept_track_replaces_a_library_copy_only_when_the_app_may_delete() {
        let lib = Library::new().await;
        let staged = |name: &str| {
            let staged = lib.root.join("music/alice/Discovery/Explore").join(name);
            std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
            std::fs::write(&staged, b"audio").unwrap();
            staged
        };
        let (first, second) = (staged("03.flac"), staged("04.flac"));
        lib.pending_track("t1", "alice-music", "Explore", &first, None)
            .await;
        lib.pending_track("t2", "alice-music", "Explore", &second, None)
            .await;
        let effects = Arc::new(TestDiscovery::default());
        let (app, token) = discovery_app(&lib, effects.clone()).await;
        let doc = document(
            &call_tool(
                app.clone(),
                &token,
                "promote_discovery_track",
                json!({"track_id": "t1"}),
            )
            .await,
        );
        assert_eq!(
            doc,
            json!({
                "ok": true,
                "track_id": "t1",
                "artist": "Marrow Choir",
                "title": "t1",
                "status": "promoted",
                "folder": {"folder_id": "alice-music", "name": "alice-music"}
            })
        );
        sqlx::query("UPDATE oauth_grants SET allow_delete = 1")
            .execute(&lib.db)
            .await
            .unwrap();
        let doc = document(
            &call_tool(
                app,
                &token,
                "promote_discovery_track",
                json!({"track_id": "t2"}),
            )
            .await,
        );
        assert_eq!(doc["status"], "promoted");
        let music = lib.root.join("music/alice");
        let app = Origin::Mcp {
            grant_id: grant_of(&lib.db, "alice").await,
        };
        assert_eq!(
            effects.imports(),
            vec![
                (first, music.clone(), Replace::Never),
                (second, music, Replace::Guarded(app))
            ]
        );
    }

    #[tokio::test]
    async fn a_kept_track_the_library_has_goes_back_to_pending_and_its_removal_is_offered() {
        let lib = Library::new().await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let effects = Arc::new(TestDiscovery::default());
        let skipped = ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::AlreadyInLibrary { existing: vec![] }),
            ..no_match(0)
        };
        effects.fail_imports(import_failure(&skipped).unwrap());
        let (app, token) = discovery_app(&lib, effects.clone()).await;
        let error = &document(
            &call_tool(
                app,
                &token,
                "promote_discovery_track",
                json!({"track_id": "t1"}),
            )
            .await,
        )["error"];
        assert_eq!(
            (error["code"].as_str(), &error["next"]),
            (
                Some("import_already_in_library"),
                &json!([{"tool": "remove_discovery_track", "args": {"track_id": "t1"},
                    "requires_user_confirmation": true}])
            )
        );
        assert_eq!(effects.imports()[0].2, Replace::Never);
        assert_eq!(lib.track_status("t1").await, "Pending");
        assert!(staged.exists());
    }

    #[tokio::test]
    async fn a_removed_track_is_gone_and_a_second_removal_is_refused() {
        let lib = Library::new().await;
        let staged = lib.root.join("music/alice/Discovery/Explore/03.flac");
        std::fs::create_dir_all(staged.parent().unwrap()).unwrap();
        std::fs::write(&staged, b"audio").unwrap();
        lib.pending_track("t1", "alice-music", "Explore", &staged, None)
            .await;
        let (app, token) = discovery_app(&lib, Arc::new(TestDiscovery::default())).await;
        let remove = json!({"track_id": "t1"});
        let doc = document(
            &call_tool(
                app.clone(),
                &token,
                "remove_discovery_track",
                remove.clone(),
            )
            .await,
        );
        assert_eq!(
            doc,
            json!({"ok": true, "track_id": "t1", "artist": "Marrow Choir", "title": "t1", "status": "removed"})
        );
        assert!(!staged.exists());
        let error =
            &document(&call_tool(app, &token, "remove_discovery_track", remove).await)["error"];
        assert_eq!(
            (error["code"].as_str(), &error["next"]),
            (
                Some("expired_handle"),
                &json!([{"tool": "get_discovery", "args": {}}])
            )
        );
    }
}
