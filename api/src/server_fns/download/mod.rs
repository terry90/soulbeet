use dioxus::fullstack::{WebSocketOptions, Websocket};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use shared::download::{
    DiscardOutcome, DiscardPreview, DownloadEvent, DownloadableItem, ImportChoice, LibraryLook,
    LibraryLookAnswer, MatchChoices, QueuedDownload, SentFile, SentFileState,
};

#[cfg(feature = "server")]
use dioxus::logger::tracing::{info, warn};
#[cfg(feature = "server")]
use shared::download::{DownloadProgress, MAX_LIBRARY_LOOKS};
#[cfg(feature = "server")]
use tokio::sync::broadcast;

#[cfg(feature = "server")]
use crate::{
    base_url::{BaseUrl, BaseUrlError},
    server_fns::{
        bad_request_error, failure_error, forbidden_error, import_refusal_error, refusal_error,
        server_error,
    },
    AuthSession,
};
#[cfg(feature = "server")]
use axum::http::{HeaderMap, Uri};
#[cfg(feature = "server")]
use tower_cookies::Cookies;

#[cfg(feature = "server")]
use crate::globals::{cleanup_stale_channels, USER_CHANNELS};

// Local modules
pub mod acquire_play;
pub use acquire_play::{acquire_and_play, list_archival_upgrades, trigger_archival_upgrade};
pub mod auto_download;
pub use auto_download::{
    auto_download, download_catalog_album, AutoDownloadRequest, AutoDownloadResult,
    DownloadCatalogAlbumRequest,
};
pub mod diagnostics;
pub use diagnostics::get_job_diagnostics;
pub mod waiting;
pub use waiting::{dismiss_waiting, waiting_requests, waiting_sources};

#[cfg(feature = "server")]
pub mod enqueue;
#[cfg(feature = "server")]
pub mod failover;
#[cfg(feature = "server")]
pub mod monitor;
#[cfg(feature = "server")]
pub mod process;
#[cfg(feature = "server")]
pub mod utils;

// Shared with the tests of sibling modules outside `download`, so it cannot
// stay private to this one.
#[cfg(all(test, feature = "server"))]
pub(crate) mod test_support;

#[cfg(feature = "server")]
use crate::auth::UserId;

/// How often an open download socket checks that its session still counts.
#[cfg(feature = "server")]
const SESSION_RECHECK: std::time::Duration = std::time::Duration::from_secs(15);

/// Whether a socket upgrade may come from the page its `Origin` names: a
/// page on the host and port the request was sent to, so a page opened at
/// any of Soulbeet's addresses works, or on the address `public_url` (a
/// usable `PUBLIC_URL`) declares, for a proxy that cannot pass the public
/// name. The scheme is not compared, since a proxy may end TLS. A request
/// with no `Origin` is not from a browser page, so no other site can be
/// riding on the user's cookie. A refusal says which addresses were compared.
#[cfg(all(test, feature = "server"))]
pub(crate) fn origin_allowed(
    headers: &HeaderMap,
    uri: &Uri,
    public_url: Option<&BaseUrl>,
) -> Result<Result<(), String>, BaseUrlError> {
    origin_allowed_with_proxy(headers, uri, public_url, true)
}

#[cfg(feature = "server")]
pub(crate) fn origin_allowed_with_proxy(
    headers: &HeaderMap,
    uri: &Uri,
    public_url: Option<&BaseUrl>,
    trust_proxy: bool,
) -> Result<Result<(), String>, BaseUrlError> {
    let Some(origin) = headers.get(axum::http::header::ORIGIN) else {
        return Ok(Ok(()));
    };
    let page = origin.to_str().ok().and_then(|o| BaseUrl::parse(o).ok());
    if page
        .as_ref()
        .is_some_and(|page| public_url.is_some_and(|pin| page.same_host(pin)))
    {
        return Ok(Ok(()));
    }
    let addressed = crate::base_url::addressed_to_with_proxy(headers, uri, trust_proxy)?;
    if page.as_ref().is_some_and(|page| page.same_host(&addressed)) {
        return Ok(Ok(()));
    }
    let shown = String::from_utf8_lossy(origin.as_bytes()).into_owned();
    let pin = match public_url {
        Some(pin) => format!("PUBLIC_URL names {}", pin.host_str()),
        None => "PUBLIC_URL is not set".to_string(),
    };
    Ok(Err(format!(
        "its page is at {shown}, the request was sent to {} and {pin}. A reverse proxy must pass \
         the public name in Host or X-Forwarded-Host, or PUBLIC_URL must name it",
        addressed.host_str()
    )))
}

/// Whether the socket's token still gives `user` a session: not signed out,
/// no credential change since, the account still there.
#[cfg(feature = "server")]
pub(crate) async fn session_still_valid(
    token: Option<&str>,
    db: &sqlx::SqlitePool,
    key: &crate::secret_key::SecretKey,
    user: &UserId,
) -> bool {
    super::guard::load_session(token, db, key)
        .await
        .is_ok_and(|ctx| ctx.id() == *user)
}

#[cfg(feature = "server")]
fn hello_frame(user: &UserId) -> DownloadEvent {
    DownloadEvent::Hello {
        build_id: crate::build_id::BUILD_ID.to_string(),
        server_epoch: crate::events::server_epoch().to_string(),
        revisions: crate::events::current_revisions(user),
        checks_library: true,
    }
}

#[cfg(feature = "server")]
fn is_reactive_sync_event(event: &DownloadEvent) -> bool {
    matches!(
        event,
        DownloadEvent::Hello { .. }
            | DownloadEvent::DomainChanged { .. }
            | DownloadEvent::DiscoveryProgress(_)
            | DownloadEvent::LibraryCareProgress(_)
            | DownloadEvent::Notification { .. }
    )
}

#[cfg(feature = "server")]
fn is_notification_event(event: &DownloadEvent) -> bool {
    matches!(
        event,
        DownloadEvent::Notification { .. }
            | DownloadEvent::DomainChanged {
                domain: shared::events::StateDomain::Notifications,
                ..
            }
    )
}

/// What a new download socket sends before the live events. A frame goes only to a client that
/// asked for it: a bundle older than the variant does not ask, since it cannot decode it and
/// would reconnect on every try. The build frame comes first, then a Hello frame when
/// `events=true`, then the user's unfinished files as a snapshot (or progress rows for older
/// bundles).
#[cfg(feature = "server")]
fn first_frames(
    build_frame: Option<bool>,
    snapshot: Option<bool>,
    events: Option<bool>,
    user: &UserId,
    rows: Vec<DownloadProgress>,
) -> Vec<DownloadEvent> {
    let build = (build_frame == Some(true))
        .then(|| DownloadEvent::Build(crate::build_id::BUILD_ID.to_string()));
    let hello = (events == Some(true)).then(|| hello_frame(user));
    let rows = if snapshot == Some(true) {
        Some(DownloadEvent::Snapshot(rows))
    } else {
        (!rows.is_empty()).then_some(DownloadEvent::Progress(rows))
    };
    build.into_iter().chain(hello).chain(rows).collect()
}

/// What a socket sends for one receive from `user`'s channel, or why it closes. Events carry
/// changed rows only, and the ones a lag skipped may hold a file's last row or a domain
/// invalidation, so after a lag a client that asked for snapshots gets the snapshot again (plus
/// fresh revisions via `Hello` when `events=true`); the events kept after the skipped ones still
/// follow it. Reactive sync events (`Hello`, `DomainChanged`, `DiscoveryProgress`) are filtered
/// out for legacy clients that did not opt in with `events=true`.
#[cfg(feature = "server")]
async fn frames_for(
    received: Result<DownloadEvent, broadcast::error::RecvError>,
    snapshot: Option<bool>,
    events: Option<bool>,
    notifications: Option<bool>,
    db: &sqlx::SqlitePool,
    user: &UserId,
) -> Result<Vec<DownloadEvent>, String> {
    let wants_events = events == Some(true);
    let wants_notifications = wants_events && notifications == Some(true);
    match received {
        Ok(event) => {
            if (!wants_events && is_reactive_sync_event(&event))
                || (!wants_notifications && is_notification_event(&event))
            {
                Ok(Vec::new())
            } else {
                Ok(vec![event])
            }
        }
        Err(broadcast::error::RecvError::Lagged(skipped)) => {
            warn!("Download updates of user {user} lagged, {skipped} events skipped");
            if snapshot != Some(true) {
                return Err("it lagged and its client takes no snapshot".to_string());
            }
            let snap = crate::ledger::store::open_rows(db, user)
                .await
                .map(DownloadEvent::Snapshot)
                .map_err(|e| {
                    warn!("Could not read the unfinished downloads of user {user}: {e}");
                    "its snapshot could not be read".to_string()
                })?;
            let mut out = Vec::with_capacity(2);
            if wants_events {
                out.push(hello_frame(user));
            }
            out.push(snap);
            Ok(out)
        }
        Err(broadcast::error::RecvError::Closed) => Err("the broadcast channel closed".to_string()),
    }
}

/// WebSocket endpoint for real-time download updates.
/// Uses WebSocket instead of HTTP streaming for more reliable delivery.
/// A client that passes `build_frame=true` gets `DownloadEvent::Build` first, one that passes
/// `snapshot=true` gets `DownloadEvent::Snapshot` on opening and after a lag, and one that
/// passes `events=true` opts into reactive sync frames (`Hello`, `DomainChanged`,
/// `DiscoveryProgress`).
#[allow(clippy::too_many_arguments)]
#[get("/api/downloads/updates?build_frame&snapshot&events&notifications&account", auth: AuthSession, cookies: Cookies, headers: HeaderMap, uri: Uri)]
pub async fn download_updates_ws(
    build_frame: Option<bool>,
    snapshot: Option<bool>,
    events: Option<bool>,
    notifications: Option<bool>,
    account: Option<String>,
    options: WebSocketOptions,
) -> Result<Websocket<(), DownloadEvent>, ServerFnError> {
    super::check_account(&auth.0.user_id, account.as_deref())?;
    let user = auth.0.id();

    let public_url = crate::config::CONFIG
        .public_url()
        .and_then(|p| p.as_ref().ok());
    let allowed = origin_allowed_with_proxy(
        &headers,
        &uri,
        public_url,
        crate::config::trust_proxy_headers(),
    )
        .map_err(|e| refusal_error(format!("Cannot tell this request's address: {e}")))?;
    if let Err(why) = allowed {
        warn!("Refused a download updates socket for user {user}: {why}");
        return Err(forbidden_error(
            "Download updates can only be opened from Soulbeet's own page",
        ));
    }
    let token = super::guard::extract_session_token(Some(&cookies), &headers);

    let rx = {
        let map = USER_CHANNELS.read().await;
        if let Some(channel) = map.get(&user) {
            channel.sender.subscribe()
        } else {
            drop(map);
            let mut map = USER_CHANNELS.write().await;
            let channel = map.entry(user.clone()).or_default();
            channel.sender.subscribe()
        }
    };

    // Read after subscribing, so a row sent from here on arrives live; one sent both ways is the
    // same row twice, which the panel's map keeps once. The ledger is written behind the sends,
    // so a change sent just before the subscribe can be missing from this read too: the panel
    // then shows the slot's stored row until its next one. Without the read the socket would
    // leave the panel's rows as an earlier socket left them, so the client is refused and tries
    // again.
    let rows = crate::ledger::store::open_rows(&crate::db::DB, &user)
        .await
        .map_err(|e| {
            warn!("Could not read the unfinished downloads of user {user}: {e}");
            server_error("Could not read your downloads")
        })?;

    let user_for_upgrade = user.clone();
    Ok(options
        .on_failed_upgrade(move |err| {
            warn!("Download updates WS upgrade failed for user {user_for_upgrade}: {err}");
        })
        .on_upgrade(move |mut socket| async move {
            const KEEPALIVE_INTERVAL: std::time::Duration = std::time::Duration::from_secs(25);
            let mut rx = rx;
            info!("WebSocket connected for user: {}", user);
            for frame in first_frames(build_frame, snapshot, events, &user, rows) {
                // A client already gone ends the loop below at its first receive.
                let _ = socket.send(frame).await;
            }
            let mut recheck = tokio::time::interval_at(
                tokio::time::Instant::now() + SESSION_RECHECK,
                SESSION_RECHECK,
            );
            let mut keepalive = tokio::time::interval_at(
                tokio::time::Instant::now() + KEEPALIVE_INTERVAL,
                KEEPALIVE_INTERVAL,
            );
            keepalive.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

            loop {
                // handle broadcast messages, keepalive pings, and potential socket closure
                tokio::select! {
                    _ = recheck.tick() => {
                        let valid = session_still_valid(
                            token.as_deref(),
                            &crate::db::DB,
                            crate::secret_key::current(),
                            &user,
                        )
                        .await;
                        if !valid {
                            info!("WebSocket closed for user {}: the session ended", user);
                            break;
                        }
                    }
                    _ = keepalive.tick() => {
                        if socket
                            .send_raw(dioxus::fullstack::Message::Ping(Default::default()))
                            .await
                            .is_err()
                        {
                            info!("WebSocket closed (keepalive ping failed)");
                            break;
                        }
                    }
                    // Only the receive races the other arms: a snapshot read once a lag was taken
                    // must not be dropped for a tick.
                    result = rx.recv() => {
                        let frames = match frames_for(
                            result,
                            snapshot,
                            events,
                            notifications,
                            &crate::db::DB,
                            &user,
                        )
                        .await
                        {
                                Ok(frames) => frames,
                                Err(why) => {
                                    info!("WebSocket closed for user {}: {}", user, why);
                                    break;
                                }
                            };
                        let mut disconnected = false;
                        for frame in frames {
                            if socket.send(frame).await.is_err() {
                                info!("WebSocket closed (client disconnected)");
                                disconnected = true;
                                break;
                            }
                        }
                        if disconnected {
                            break;
                        }
                    }
                    result = socket.recv() => {
                        if result.is_err() {
                            info!("WebSocket client disconnected");
                            break;
                        }
                    }
                }
            }

            info!("WebSocket disconnected for user: {}", user);

            // Trigger cleanup of stale channels periodically
            cleanup_stale_channels().await;
        }))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CancelDownloadRequest {
    pub id: String,
    pub source: String,
    pub backend: Option<String>,
}

#[post("/api/downloads/cancel", auth: AuthSession)]
pub async fn cancel_download(req: CancelDownloadRequest) -> Result<(), ServerFnError> {
    crate::core::acquire::cancel(
        &auth.0,
        &crate::services::Registry,
        req.backend.as_deref(),
        &req.source,
        &req.id,
    )
    .await
    .map_err(failure_error)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRequest {
    pub items: Vec<DownloadableItem>,
    /// The search the items were picked from.
    pub search_id: String,
}

#[post("/api/downloads/queue", auth: AuthSession)]
pub async fn download(req: DownloadRequest) -> Result<Vec<QueuedDownload>, ServerFnError> {
    let folder = crate::core::folders::for_user(&auth.0.user_id)
        .await
        .map_err(failure_error)?;
    crate::core::acquire::download(&auth.0, &folder, req.items, &req.search_id)
        .await
        .map_err(failure_error)
}

/// Files of an earlier `/api/downloads/queue` request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SentFilesRequest {
    pub files: Vec<SentFile>,
    /// The search they were picked from.
    pub search_id: String,
}

/// What became of files the client asked for, when the answer never reached it. One state for
/// each file, in their order. It takes `MAX_SENT_FILES` at most.
#[post("/api/downloads/sent", auth: AuthSession)]
pub async fn sent_files(req: SentFilesRequest) -> Result<Vec<SentFileState>, ServerFnError> {
    crate::core::acquire::states_of_sent(&crate::db::DB, &auth.0, &req.search_id, &req.files)
        .await
        .map_err(failure_error)
}

/// Imports a failed or skipped row again, from the job kept for it, the way
/// `choice` says. With the `job` of its matches, only while that one is still kept.
#[post("/api/downloads/retry-import", auth: AuthSession)]
pub async fn retry_import(
    item: String,
    choice: ImportChoice,
    job: Option<String>,
) -> Result<(), ServerFnError> {
    crate::import_queue::retry_import_for(&auth.0.id(), &item, choice, job.as_deref())
        .await
        .map_err(import_refusal_error)
}

/// Looks in the library again for imported songs it did not list. It only asks Navidrome: nothing
/// is searched, downloaded or imported, and no file changes.
#[post("/api/downloads/check-library", auth: AuthSession)]
pub async fn check_library(looks: Vec<LibraryLook>) -> Result<LibraryLookAnswer, ServerFnError> {
    let looks = each_song_once(looks)?;
    let now = chrono::Utc::now().timestamp();
    crate::core::index::look_again(&crate::ledger::LEDGER, &auth.0.id(), looks, now)
        .await
        .map_err(server_error)
}

/// The one ledger writer goes through `looks` song by song while everybody else waits.
#[cfg(feature = "server")]
fn each_song_once(mut looks: Vec<LibraryLook>) -> Result<Vec<LibraryLook>, ServerFnError> {
    let mut seen = std::collections::HashSet::new();
    looks.retain(|look| seen.insert(look.clone()));
    match looks.len() {
        0..=MAX_LIBRARY_LOOKS => Ok(looks),
        songs => Err(bad_request_error(format!(
            "{songs} songs in one request, {MAX_LIBRARY_LOOKS} are the most"
        ))),
    }
}

/// The matches a skipped row can be imported with.
#[post("/api/downloads/import-choices", auth: AuthSession)]
pub async fn import_choices(item: String) -> Result<MatchChoices, ServerFnError> {
    crate::import_queue::import_choices_for(&auth.0.id(), &item).map_err(import_refusal_error)
}

/// What discarding the kept import of `item` would delete, for its listener to look at first.
#[post("/api/downloads/discard-preview", auth: AuthSession)]
pub async fn preview_discard(item: String) -> Result<DiscardPreview, ServerFnError> {
    crate::import_queue::preview_discard_for(&auth.0.id(), &item)
        .await
        .map_err(import_refusal_error)
}

/// Stops the kept import of `item` and deletes its downloaded files, only while `scope`, from
/// `preview_discard`, still stands for them.
#[post("/api/downloads/discard-files", auth: AuthSession)]
pub async fn discard_downloads(
    item: String,
    scope: String,
) -> Result<DiscardOutcome, ServerFnError> {
    // A confirmed discard finishes even if the client disconnects.
    let user = auth.0.id();
    tokio::spawn(
        async move { crate::import_queue::discard_reviewed_for(&user, &item, &scope).await },
    )
    .await
    .map_err(crate::server_fns::server_error)?
    .map_err(import_refusal_error)
}

/// Discards a kept import with no review, for apps older than `discard_downloads`. Returns the
/// item keys of every row it stopped.
#[post("/api/downloads/discard", auth: AuthSession)]
pub async fn discard_import_retry(item: String) -> Result<Vec<String>, ServerFnError> {
    crate::import_queue::discard_import_for(&auth.0.id(), &item)
        .await
        .map(|discarded| discarded.items)
        .map_err(import_refusal_error)
}

/// Older apps call this when they clear finished songs. Each keeps its own list, and every kept
/// import stays kept.
#[post("/api/downloads/forget-retries", _: AuthSession)]
pub async fn forget_import_retries(items: Vec<String>) -> Result<(), ServerFnError> {
    tracing::debug!("Kept every import behind {} cleared rows", items.len());
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;

    #[test]
    fn a_request_to_look_again_has_every_song_once_and_an_end() {
        let songs = |count: usize| -> Vec<LibraryLook> {
            (0..count)
                .map(|song| LibraryLook {
                    job_id: "j1".into(),
                    item: format!("{song}.flac"),
                })
                .collect()
        };
        let most = songs(MAX_LIBRARY_LOOKS);
        let twice = [most.clone(), most.clone()].concat();
        assert_eq!(each_song_once(twice).unwrap(), most);
        assert!(matches!(
            each_song_once(songs(MAX_LIBRARY_LOOKS + 1)),
            Err(ServerFnError::ServerError { code: 400, .. })
        ));
    }

    #[test]
    fn a_socket_opens_with_the_build_then_the_unfinished_rows_as_its_client_asked() {
        let row = DownloadProgress::queued("t-1".into(), "peer_a".into(), "01.flac".into(), 100);
        let alice = UserId::new("alice");
        let kinds = |frames: Vec<DownloadEvent>| {
            frames
                .into_iter()
                .map(|f| match f {
                    DownloadEvent::Build(id) => {
                        format!("build {}", id == crate::build_id::BUILD_ID)
                    }
                    DownloadEvent::Hello {
                        build_id,
                        server_epoch,
                        ..
                    } => format!(
                        "hello {} {}",
                        build_id == crate::build_id::BUILD_ID,
                        !server_epoch.is_empty()
                    ),
                    DownloadEvent::Snapshot(rows) => format!("snapshot {}", rows.len()),
                    DownloadEvent::Progress(rows) => format!("rows {}", rows.len()),
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(first_frames(
                Some(true),
                Some(true),
                Some(true),
                &alice,
                vec![row.clone()]
            )),
            vec!["build true", "hello true true", "snapshot 1"]
        );
        // Legacy clients without `events=true` must NOT receive `Hello`.
        assert_eq!(
            kinds(first_frames(
                Some(true),
                Some(true),
                None,
                &alice,
                vec![row.clone()]
            )),
            vec!["build true", "snapshot 1"]
        );
        assert_eq!(
            kinds(first_frames(
                None,
                Some(true),
                Some(true),
                &alice,
                vec![row.clone()]
            )),
            vec!["hello true true", "snapshot 1"]
        );
        // Empty, it still clears what an earlier socket left in the panel.
        assert_eq!(
            kinds(first_frames(
                Some(false),
                Some(true),
                Some(false),
                &alice,
                vec![]
            )),
            vec!["snapshot 0"]
        );
        // A bundle older than the snapshot cannot decode one.
        assert_eq!(
            kinds(first_frames(
                Some(true),
                None,
                None,
                &alice,
                vec![row.clone()]
            )),
            vec!["build true", "rows 1"]
        );
        assert_eq!(
            kinds(first_frames(None, Some(false), None, &alice, vec![row])),
            vec!["rows 1"]
        );
        assert!(first_frames(None, None, None, &alice, vec![]).is_empty());
    }

    #[tokio::test]
    async fn a_socket_that_lagged_sends_the_snapshot_then_the_events_kept() {
        use crate::ledger::{JobEvent, JobKind, JobState, Ledger, NewJob};
        use crate::server_fns::download::test_support::item;
        use shared::download::{DownloadQuery, DownloadState, JobSlot};

        let db = crate::db::test_db::migrated().await;
        let folder_id = crate::core::folder_of(&db, "alice").await;
        let ledger = Ledger::start(db.clone());
        ledger
            .create(
                NewJob {
                    id: "j1".into(),
                    user: UserId::new("alice"),
                    folder_id,
                    wanted: DownloadQuery::new(vec![]),
                    import_mode: soulbeet::ImportMode::Singleton,
                    state: JobState::Queued,
                    search_id: None,
                    picked: vec![(0, item("peer_a", "Wake Up", "dirA/aaa.flac"))],
                    kind: JobKind::Track,
                    options: None,
                },
                None,
            )
            .await
            .unwrap();
        let running =
            DownloadProgress::queued("t-1".into(), "peer_a".into(), "dirA/aaa.flac".into(), 100)
                .with_state(DownloadState::InProgress)
                .with_job(JobSlot {
                    job: "j1".into(),
                    slot: 0,
                });
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![running.clone()],
        });
        ledger.settled().await;

        let alice = UserId::new("alice");
        let (tx, mut rx) = broadcast::channel(1);
        let mut older_bundle = tx.subscribe();
        // The last row of a file, lost to the lag.
        let ended = DownloadProgress::queued("t-2".into(), "peer_a".into(), "02.flac".into(), 100)
            .with_state(DownloadState::Imported);
        tx.send(DownloadEvent::Progress(vec![ended])).unwrap();
        tx.send(DownloadEvent::Progress(vec![running.clone()]))
            .unwrap();

        match frames_for(rx.recv().await, Some(true), Some(true), None, &db, &alice).await {
            Ok(frames) => {
                assert_eq!(frames.len(), 2);
                assert!(matches!(
                    frames[0],
                    DownloadEvent::Hello {
                        checks_library: true,
                        ..
                    }
                ));
                match &frames[1] {
                    DownloadEvent::Snapshot(rows) => assert_eq!(
                        rows.iter()
                            .map(|r| (r.item.as_str(), r.state.clone()))
                            .collect::<Vec<_>>(),
                        vec![("dirA/aaa.flac", DownloadState::InProgress)]
                    ),
                    other => panic!("not a snapshot: {other:?}"),
                }
            }
            other => panic!("not hello + snapshot: {other:?}"),
        }
        match frames_for(rx.recv().await, Some(true), Some(true), None, &db, &alice).await {
            Ok(frames) => match frames.as_slice() {
                [DownloadEvent::Progress(rows)] => assert_eq!(rows, &vec![running]),
                other => panic!("not the kept event: {other:?}"),
            },
            other => panic!("not the kept event: {other:?}"),
        }
        // Legacy clients (events=None/false) filter out reactive sync frames without closing.
        let domain_ev = DownloadEvent::DomainChanged {
            domain: shared::events::StateDomain::Mixes,
            rev: 1,
            curation_patch: None,
            resource_id: None,
        };
        assert!(frames_for(Ok(domain_ev.clone()), Some(true), None, None, &db, &alice)
            .await
            .unwrap()
            .is_empty());
        assert!(
            frames_for(Ok(domain_ev.clone()), Some(true), Some(false), None, &db, &alice)
                .await
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            frames_for(Ok(domain_ev), Some(true), Some(true), None, &db, &alice)
                .await
                .unwrap()
                .len(),
            1
        );
        let prog_ev = DownloadEvent::DiscoveryProgress(Box::default());
        assert!(frames_for(Ok(prog_ev.clone()), Some(true), None, None, &db, &alice)
            .await
            .unwrap()
            .is_empty());
        assert_eq!(
            frames_for(Ok(prog_ev), Some(true), Some(true), None, &db, &alice)
                .await
                .unwrap()
                .len(),
            1
        );
        // Notification frames AND StateDomain::Notifications DomainChanged are strictly gated
        // behind events=true AND notifications=true so older clients never fail deserialization.
        let notif_ev = DownloadEvent::Notification {
            notification: Box::new(shared::notifications::UserNotificationDto {
                id: "n-1".into(),
                kind: shared::notifications::NotificationKind::ShareReceived,
                title: "bob shared a track".into(),
                body: "Teardrop · Massive Attack".into(),
                payload: serde_json::json!({}),
                created_at: "2026-12-12T12:00:00Z".into(),
                read_at: None,
            }),
            rev: 1,
        };
        let notif_domain_ev = DownloadEvent::DomainChanged {
            domain: shared::events::StateDomain::Notifications,
            rev: 2,
            curation_patch: None,
            resource_id: None,
        };
        for (ev_flag, notif_flag) in [
            (None, None),
            (Some(true), None),
            (Some(true), Some(false)),
            (None, Some(true)),
            (Some(false), Some(true)),
        ] {
            assert!(
                frames_for(Ok(notif_ev.clone()), Some(true), ev_flag, notif_flag, &db, &alice)
                    .await
                    .unwrap()
                    .is_empty(),
                "expected Notification filtered for events={ev_flag:?}, notifications={notif_flag:?}"
            );
            assert!(
                frames_for(
                    Ok(notif_domain_ev.clone()),
                    Some(true),
                    ev_flag,
                    notif_flag,
                    &db,
                    &alice
                )
                .await
                .unwrap()
                .is_empty(),
                "expected Notifications DomainChanged filtered for events={ev_flag:?}, notifications={notif_flag:?}"
            );
        }
        assert_eq!(
            frames_for(Ok(notif_ev), Some(true), Some(true), Some(true), &db, &alice)
                .await
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            frames_for(
                Ok(notif_domain_ev),
                Some(true),
                Some(true),
                Some(true),
                &db,
                &alice
            )
            .await
            .unwrap()
            .len(),
            1
        );
        // A bundle older than the snapshot cannot decode one: its socket closes instead.
        assert!(frames_for(older_bundle.recv().await, None, None, None, &db, &alice)
            .await
            .is_err());
        drop(tx);
        assert!(frames_for(rx.recv().await, Some(true), Some(true), None, &db, &alice)
            .await
            .is_err());
    }

    #[test]
    fn only_pages_on_the_address_the_socket_was_asked_at_may_open_it() {
        use axum::http::{HeaderName, HeaderValue};
        let allowed = |pairs: &[(&str, &str)]| {
            let headers: HeaderMap = pairs
                .iter()
                .map(|(k, v)| {
                    (
                        HeaderName::from_bytes(k.as_bytes()).unwrap(),
                        HeaderValue::from_str(v).unwrap(),
                    )
                })
                .collect();
            origin_allowed(&headers, &Uri::from_static("/api/downloads/updates"), None)
                .map(|allowed| allowed.is_ok())
        };
        let host = ("host", "music.example.com");

        assert_eq!(
            allowed(&[host, ("origin", "https://music.example.com")]),
            Ok(true)
        );
        assert_eq!(
            allowed(&[host, ("origin", "https://evil.example")]),
            Ok(false)
        );
        assert_eq!(
            allowed(&[host, ("origin", "https://music.example.com:8443")]),
            Ok(false)
        );
        assert_eq!(allowed(&[host, ("origin", "null")]), Ok(false));
        // Not a browser page: nothing to compare, and no address needed.
        assert_eq!(allowed(&[]), Ok(true));
        // A page opened at a LAN address talks to that address; PUBLIC_URL
        // takes no part.
        assert_eq!(
            allowed(&[
                ("host", "192.168.1.5:9765"),
                ("origin", "http://192.168.1.5:9765")
            ]),
            Ok(true)
        );
        // http://nas:9765 typed in the browser: the host derives https.
        assert_eq!(
            allowed(&[("host", "nas:9765"), ("origin", "http://nas:9765")]),
            Ok(true)
        );
        // Behind a proxy, the forwarded host is the one the page was on.
        assert_eq!(
            allowed(&[
                ("host", "soulful:9765"),
                ("x-forwarded-host", "music.example.com"),
                ("origin", "https://music.example.com"),
            ]),
            Ok(true)
        );
        assert_eq!(
            allowed(&[
                ("host", "soulful:9765"),
                ("forwarded", "host=music.example.com;proto=https"),
                ("origin", "http://soulful:9765"),
            ]),
            Ok(false)
        );
        assert_eq!(
            allowed(&[("origin", "https://music.example.com")]),
            Err(BaseUrlError::MissingHost)
        );
    }

    #[test]
    fn a_page_at_the_public_url_may_open_the_socket_through_a_proxy_that_drops_the_name() {
        use axum::http::{HeaderName, HeaderValue};
        let headers = |pairs: &[(&str, &str)]| -> HeaderMap {
            pairs
                .iter()
                .map(|(k, v)| {
                    (
                        HeaderName::from_bytes(k.as_bytes()).unwrap(),
                        HeaderValue::from_str(v).unwrap(),
                    )
                })
                .collect()
        };
        let uri = Uri::from_static("/api/downloads/updates");
        // nginx without `proxy_set_header Host $host` sends its upstream name.
        let proxied = headers(&[
            ("host", "soulbeet:9765"),
            ("origin", "https://music.example.com"),
        ]);
        let pin = BaseUrl::parse("https://music.example.com").unwrap();
        assert_eq!(origin_allowed(&proxied, &uri, Some(&pin)), Ok(Ok(())));
        assert_eq!(
            origin_allowed(&proxied, &uri, None),
            Ok(Err(
                "its page is at https://music.example.com, the request was sent to \
                 soulbeet:9765 and PUBLIC_URL is not set. A reverse proxy must pass the public \
                 name in Host or X-Forwarded-Host, or PUBLIC_URL must name it"
                    .to_string()
            ))
        );
        let other = BaseUrl::parse("https://other.example.com").unwrap();
        let refused = origin_allowed(&proxied, &uri, Some(&other))
            .unwrap()
            .unwrap_err();
        assert!(
            refused.contains("PUBLIC_URL names other.example.com"),
            "{refused}"
        );
        // The page's own address still works with PUBLIC_URL set elsewhere.
        let lan = headers(&[
            ("host", "192.168.1.5:9765"),
            ("origin", "http://192.168.1.5:9765"),
        ]);
        assert_eq!(origin_allowed(&lan, &uri, Some(&pin)), Ok(Ok(())));

        // When TRUST_PROXY_HEADERS=false, spoofed X-Forwarded-Host does not bypass origin checks.
        let spoofed = headers(&[
            ("host", "192.168.1.5:9765"),
            ("x-forwarded-host", "evil.example.com"),
            ("origin", "https://evil.example.com"),
        ]);
        assert_eq!(
            origin_allowed_with_proxy(&spoofed, &uri, None, true),
            Ok(Ok(()))
        );
        assert!(origin_allowed_with_proxy(&spoofed, &uri, None, false)
            .unwrap()
            .is_err());
    }

    #[tokio::test]
    async fn the_socket_session_ends_with_the_session() {
        use crate::models::revoked_session::RevokedSession;
        use crate::secret_key::SecretKey;

        let db = crate::db::test_db::migrated().await;
        let key = SecretKey::new("k".repeat(32));
        let ann = crate::models::user::User::create_in(&db, "ann", "pw")
            .await
            .unwrap();
        let id = UserId::new(&ann.id);
        let token = crate::auth::create_token(&key, &ann.id, 0).unwrap();
        let valid = |t: &str| {
            let (db, key, id, t) = (db.clone(), &key, id.clone(), t.to_string());
            async move { session_still_valid(Some(&t), &db, key, &id).await }
        };
        assert!(valid(&token).await);
        assert!(!session_still_valid(None, &db, &key, &id).await);
        assert!(!session_still_valid(Some(&token), &db, &key, &UserId::new("other")).await);

        // Signed out.
        let jti = crate::auth::verify_token(&key, &token).unwrap().jti;
        RevokedSession::revoke_in(&db, &jti, i64::MAX, 0)
            .await
            .unwrap();
        assert!(!valid(&token).await);

        // Password changed.
        let token = crate::auth::create_token(&key, &ann.id, 0).unwrap();
        assert!(valid(&token).await);
        crate::models::user::User::update_password_in(&db, &ann.id, "new")
            .await
            .unwrap();
        assert!(!valid(&token).await);

        // Account deleted.
        let token = crate::auth::create_token(&key, &ann.id, 1).unwrap();
        assert!(valid(&token).await);
        crate::models::user::User::delete_in(&db, &ann.id)
            .await
            .unwrap();
        assert!(!valid(&token).await);
    }
}
