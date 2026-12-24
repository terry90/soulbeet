//! Optional per-user publishing of track likes and dislikes to ListenBrainz
//! (`POST /1/feedback/recording-feedback`).
//!
//! Publishing is strictly opt-in (`user_settings.listenbrainz_publish_feedback`), requires a
//! saved ListenBrainz token and a valid MusicBrainz recording UUID, and runs asynchronously per
//! user so ListenBrainz outages or rate limits never block or fail local curation actions.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, PoisonError};

use shared::navidrome::{DiscoveryStatus, DiscoveryTrack};
use soulbeet::knowledge::KnowledgeHosts;
use soulbeet::listenbrainz::client::ListenBrainzClient;
use soulbeet::listenbrainz::models::FeedbackScore;
use soulbeet::polite::{Pace, RemoteError};
use sqlx::SqlitePool;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::models::user_settings::UserSettings;

/// Maximum pending ListenBrainz feedback updates buffered per user.
const MAX_QUEUED_PER_USER: usize = 256;

/// Effective ListenBrainz feedback state implied by a track's local curation state.
/// Mirrors `NavidromeHistory::disliked` (`rating` 1..=2) and `NavidromeHistory::favourites`
/// (`!disliked && (starred || rating >= 4)`).
pub(crate) fn effective_feedback_state(starred: bool, rating: Option<u8>) -> Option<FeedbackScore> {
    let rating = rating.filter(|&r| r > 0);
    if matches!(rating, Some(1 | 2)) {
        Some(FeedbackScore::Hate)
    } else if starred || matches!(rating, Some(4 | 5)) {
        Some(FeedbackScore::Love)
    } else {
        None
    }
}

/// Computes the ListenBrainz score to publish when a track's state changes from
/// `(prev_starred, prev_rating)` to `(next_starred, next_rating)`.
///
/// Returns `None` when the implied ListenBrainz feedback state did not change (for example,
/// neutral to neutral, 4★ to 5★, or unstarring a track that is still rated 5★).
/// Returns `Some(FeedbackScore::Clear)` only when transitioning out of Love or Hate into neutral.
pub(crate) fn feedback_transition(
    prev_starred: bool,
    prev_rating: Option<u8>,
    next_starred: bool,
    next_rating: Option<u8>,
) -> Option<FeedbackScore> {
    let prev = effective_feedback_state(prev_starred, prev_rating);
    let next = effective_feedback_state(next_starred, next_rating);
    if prev == next {
        return None;
    }
    Some(next.unwrap_or(FeedbackScore::Clear))
}

/// Validates and canonicalizes a non-nil MusicBrainz Recording ID to hyphenated lowercase UUID.
pub(crate) fn normalize_recording_mbid(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim();
    if trimmed.is_empty() {
        return None;
    }
    Uuid::parse_str(trimmed)
        .ok()
        .filter(|id| !id.is_nil())
        .map(|id| id.hyphenated().to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublishOutcome {
    Published,
    SkippedDisabled,
    SkippedMissingToken,
    SkippedMissingMbid,
    TokenRejected,
    UpstreamUnavailable,
    Failed,
}

impl PublishOutcome {
    /// Whether this failure indicates the rest of the current user batch would also fail
    /// (revoked token or upstream outage/rate-limit) and should be dropped rather than hammering
    /// ListenBrainz and stalling the shared host gate.
    fn should_abort_batch(self) -> bool {
        matches!(self, Self::TokenRejected | Self::UpstreamUnavailable)
    }
}

/// Cached ListenBrainz HTTP client reused across one user's drain session so `PoliteClient`'s
/// circuit breaker and connection pool stay intact across consecutive feedback writes.
struct CachedClient {
    token: String,
    client: ListenBrainzClient,
}

async fn publish_with_cached_client(
    db: &SqlitePool,
    base_url: &str,
    pace: Pace,
    user_id: &str,
    recording_mbid: Option<&str>,
    score: FeedbackScore,
    cached: &mut Option<CachedClient>,
) -> PublishOutcome {
    let Some(mbid) = normalize_recording_mbid(recording_mbid) else {
        return PublishOutcome::SkippedMissingMbid;
    };
    let settings = match UserSettings::get_in(db, user_id).await {
        Ok(settings) => settings,
        Err(e) => {
            warn!(
                "Could not read settings for ListenBrainz feedback publish (user {user_id}): {e}"
            );
            return PublishOutcome::Failed;
        }
    };
    if !settings.listenbrainz_publish_feedback {
        return PublishOutcome::SkippedDisabled;
    }
    let Some(token) = settings
        .listenbrainz_token
        .as_deref()
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string)
    else {
        return PublishOutcome::SkippedMissingToken;
    };

    let rebuild = cached.as_ref().is_none_or(|c| c.token != token);
    if rebuild {
        match ListenBrainzClient::new(base_url, Some(token.clone()), pace) {
            Ok(client) => *cached = Some(CachedClient { token, client }),
            Err(e) => {
                warn!("Could not initialize ListenBrainz client for feedback publish: {e}");
                return PublishOutcome::Failed;
            }
        }
    }
    let client = &cached.as_ref().expect("just initialized").client;

    match client.submit_recording_feedback(&mbid, score).await {
        Ok(()) => {
            debug!(
                "Published ListenBrainz feedback (score={}) for recording {}",
                score.as_i8(),
                mbid
            );
            PublishOutcome::Published
        }
        Err(RemoteError::Status { status: 401, .. }) => {
            warn!(
                "ListenBrainz rejected saved token (HTTP 401) while publishing feedback for user {user_id}"
            );
            PublishOutcome::TokenRejected
        }
        Err(
            e @ (RemoteError::Unavailable { .. }
            | RemoteError::RateLimited { .. }
            | RemoteError::Challenged { .. }),
        ) => {
            warn!(
                "ListenBrainz unavailable while publishing feedback (score={}) for recording {}: {}",
                score.as_i8(),
                mbid,
                e
            );
            PublishOutcome::UpstreamUnavailable
        }
        Err(e) => {
            warn!(
                "Failed to publish ListenBrainz feedback (score={}) for recording {}: {}",
                score.as_i8(),
                mbid,
                e
            );
            PublishOutcome::Failed
        }
    }
}

/// Publishes one feedback update to `base_url` if `user_id` has opted in, has a saved token,
/// and `recording_mbid` is a valid non-nil UUID. Never returns an error to callers.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) async fn publish_if_enabled_in(
    db: &SqlitePool,
    base_url: &str,
    pace: Pace,
    user_id: &str,
    recording_mbid: Option<&str>,
    score: FeedbackScore,
) -> PublishOutcome {
    let mut cached = None;
    publish_with_cached_client(db, base_url, pace, user_id, recording_mbid, score, &mut cached)
        .await
}

struct QueuedFeedback {
    db: SqlitePool,
    recording_mbid: String,
    score: FeedbackScore,
}

#[derive(Default)]
struct UserFeedbackQueue {
    pending: VecDeque<QueuedFeedback>,
    running: bool,
}

static FEEDBACK_QUEUES: LazyLock<Mutex<HashMap<String, UserFeedbackQueue>>> =
    LazyLock::new(Default::default);

struct DrainGuard {
    user_id: String,
    finished: bool,
}

impl Drop for DrainGuard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut queues = FEEDBACK_QUEUES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(queue) = queues.get_mut(&self.user_id) {
            queue.running = false;
            if queue.pending.is_empty() {
                queues.remove(&self.user_id);
            }
        }
    }
}

/// Queues a non-blocking, per-user FIFO ListenBrainz feedback update.
///
/// Updates for the same recording that are still waiting in the user's queue are coalesced to the
/// latest score so rapid toggles never send stale or out-of-order states.
pub(crate) fn spawn_publish_if_enabled(
    db: SqlitePool,
    user_id: impl Into<String>,
    recording_mbid: Option<&str>,
    score: FeedbackScore,
) {
    let Some(mbid) = normalize_recording_mbid(recording_mbid) else {
        return;
    };
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return;
    };
    let user_id = user_id.into();

    let should_spawn = {
        let mut queues = FEEDBACK_QUEUES
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let queue = queues.entry(user_id.clone()).or_default();
        if let Some(pos) = queue
            .pending
            .iter()
            .position(|item| item.recording_mbid == mbid)
        {
            queue.pending.remove(pos);
        } else if queue.pending.len() >= MAX_QUEUED_PER_USER {
            if let Some(evicted) = queue.pending.pop_front() {
                warn!(
                    "ListenBrainz feedback queue full for user {user_id}; dropping oldest queued update for {}",
                    evicted.recording_mbid
                );
            }
        }
        queue.pending.push_back(QueuedFeedback {
            db,
            recording_mbid: mbid,
            score,
        });
        if queue.running {
            false
        } else {
            queue.running = true;
            true
        }
    };

    if should_spawn {
        handle.spawn(async move {
            let mut guard = DrainGuard {
                user_id: user_id.clone(),
                finished: false,
            };
            let base_url = KnowledgeHosts::from_env().listenbrainz;
            let mut cached_client: Option<CachedClient> = None;
            loop {
                let next = {
                    let mut queues = FEEDBACK_QUEUES
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    match queues.get_mut(&user_id).and_then(|q| q.pending.pop_front()) {
                        Some(job) => Some(job),
                        None => {
                            // Clear `running` atomically under the same lock that observed an
                            // empty queue so a concurrent enqueue can never miss a wakeup.
                            if let Some(q) = queues.get_mut(&user_id) {
                                q.running = false;
                                if q.pending.is_empty() {
                                    queues.remove(&user_id);
                                }
                            }
                            guard.finished = true;
                            None
                        }
                    }
                };
                let Some(job) = next else {
                    break;
                };
                let outcome = publish_with_cached_client(
                    &job.db,
                    &base_url,
                    Pace::METABRAINZ_FEEDBACK,
                    &user_id,
                    Some(&job.recording_mbid),
                    job.score,
                    &mut cached_client,
                )
                .await;
                if outcome.should_abort_batch() {
                    let dropped = {
                        let mut queues = FEEDBACK_QUEUES
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        let dropped = queues
                            .get_mut(&user_id)
                            .map(|q| {
                                let n = q.pending.len();
                                q.pending.clear();
                                q.running = false;
                                n
                            })
                            .unwrap_or(0);
                        queues.remove(&user_id);
                        guard.finished = true;
                        dropped
                    };
                    if dropped > 0 {
                        warn!(
                            "Dropped {dropped} remaining queued ListenBrainz feedback update(s) for user {user_id} after {outcome:?}"
                        );
                    }
                    break;
                }
            }
        });
    }
}

/// Convenience helper for state transitions on star/rate mutations.
pub(crate) fn spawn_publish_transition(
    db: SqlitePool,
    user_id: impl Into<String>,
    recording_mbid: Option<&str>,
    prev_starred: bool,
    prev_rating: Option<u8>,
    next_starred: bool,
    next_rating: Option<u8>,
) {
    if let Some(score) =
        feedback_transition(prev_starred, prev_rating, next_starred, next_rating)
    {
        spawn_publish_if_enabled(db, user_id, recording_mbid, score);
    }
}

/// What a dropped song says about the listener's taste. A seasonal one only changes the mix.
fn drop_feedback(track: &DiscoveryTrack) -> Option<FeedbackScore> {
    (!track.is_seasonal()).then_some(FeedbackScore::Hate)
}

/// Queues the feedback for a song that `user_id` dropped, see [`spawn_publish_if_enabled`].
pub(crate) fn spawn_publish_drop(
    db: SqlitePool,
    user_id: &str,
    recording_mbid: Option<&str>,
    track: &DiscoveryTrack,
) {
    if let Some(score) = drop_feedback(track) {
        spawn_publish_if_enabled(db, user_id, recording_mbid, score);
    }
}

/// Best-effort lookup of a pending discovery track's MusicBrainz recording ID from Navidrome
/// before its staged file is deleted. Returns `None` if the track does not belong to `user`,
/// is not pending, has no `song_id`, or Navidrome is unreachable.
pub(crate) async fn lookup_discovery_recording_mbid(
    db: &SqlitePool,
    navidrome: &dyn crate::core::index::NavidromeOf,
    user: &crate::auth::UserId,
    track_id: &str,
) -> Option<String> {
    let track = crate::models::discovery_playlist::DiscoveryTrackRow::get_by_id_in(db, track_id)
        .await
        .ok()
        .flatten()?;
    if track.status != DiscoveryStatus::Pending {
        return None;
    }
    let folder = crate::models::folder::Folder::get_by_id_in(db, &track.folder_id)
        .await
        .ok()
        .flatten()?;
    if folder.user_id != user.as_str() {
        return None;
    }
    let song_id = track
        .song_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let client = navidrome.navidrome_of(user).await.ok()?;
    let song = client.get_song(song_id).await.ok().flatten()?;
    normalize_recording_mbid(song.music_brainz_id.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_db;
    use crate::models::user_settings::UpdateUserSettings;
    use crate::security::SEEDED_ADMIN_ID;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex as StdMutex};

    const SAMPLE_MBID: &str = "45f17c9f-41d0-42b7-82d4-f2be545aadbb";

    #[test]
    fn feedback_transition_matrix_matches_curation_semantics() {
        // Neutral -> Starred => Love
        assert_eq!(
            feedback_transition(false, None, true, None),
            Some(FeedbackScore::Love)
        );
        // Starred -> Unstarred (unrated) => Clear
        assert_eq!(
            feedback_transition(true, None, false, None),
            Some(FeedbackScore::Clear)
        );
        // Starred + 5★ -> Unstarred + 5★ => still Loved (no-op)
        assert_eq!(feedback_transition(true, Some(5), false, Some(5)), None);
        // Unstarred + 4★ -> 5★ => still Loved (no-op)
        assert_eq!(feedback_transition(false, Some(4), false, Some(5)), None);
        // Unstarred + 4★ -> 3★ => Clear
        assert_eq!(
            feedback_transition(false, Some(4), false, Some(3)),
            Some(FeedbackScore::Clear)
        );
        // Starred + 4★ -> 3★ => still starred/Loved (no-op)
        assert_eq!(feedback_transition(true, Some(4), true, Some(3)), None);
        // Neutral -> 3★ => no-op
        assert_eq!(feedback_transition(false, None, false, Some(3)), None);
        // Neutral -> 1★ or 2★ => Hate
        assert_eq!(
            feedback_transition(false, None, false, Some(1)),
            Some(FeedbackScore::Hate)
        );
        assert_eq!(
            feedback_transition(false, None, false, Some(2)),
            Some(FeedbackScore::Hate)
        );
        // Starred -> 1★ => Hate (disliked takes precedence over starred, matching NavidromeHistory)
        assert_eq!(
            feedback_transition(true, None, true, Some(1)),
            Some(FeedbackScore::Hate)
        );
        // 1★ -> 2★ => still Hate (no-op)
        assert_eq!(feedback_transition(false, Some(1), false, Some(2)), None);
        // 1★ -> cleared (0/None) => Clear
        assert_eq!(
            feedback_transition(false, Some(1), false, None),
            Some(FeedbackScore::Clear)
        );
        // Rating 0 treated identically to None
        assert_eq!(feedback_transition(false, Some(0), false, None), None);
    }

    #[test]
    fn a_dropped_seasonal_song_says_nothing_about_taste() {
        let track = |profile: &str, pack_slug: Option<&str>| DiscoveryTrack {
            id: "d1".into(),
            song_id: None,
            title: "Foglight".into(),
            artist: "Vela Norte".into(),
            album: String::new(),
            path: String::new(),
            folder_id: "f1".into(),
            profile: profile.into(),
            rating: None,
            status: DiscoveryStatus::Removed,
            created_at: String::new(),
            exclude_from_core_taste: false,
            reason: None,
            culture_bucket: None,
            pack_slug: pack_slug.map(Into::into),
        };
        assert_eq!(drop_feedback(&track("Balanced", None)), Some(FeedbackScore::Hate));
        let seasonal = track("Seasonal:winter_holiday", Some("winter_holiday"));
        assert_eq!(drop_feedback(&seasonal), None);
    }

    #[test]
    fn normalize_recording_mbid_validates_and_rejects_nil_uuid() {
        assert_eq!(
            normalize_recording_mbid(Some("  45F17C9F-41D0-42B7-82D4-F2BE545AADBB \n")),
            Some(SAMPLE_MBID.to_string())
        );
        assert_eq!(
            normalize_recording_mbid(Some("00000000-0000-0000-0000-000000000000")),
            None
        );
        assert_eq!(normalize_recording_mbid(Some("")), None);
        assert_eq!(normalize_recording_mbid(Some("not-a-uuid")), None);
        assert_eq!(normalize_recording_mbid(None), None);
    }

    fn spawn_mock_lb(
        status_line: &'static str,
        response_body: &'static str,
    ) -> (String, Arc<StdMutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let captured = Arc::new(StdMutex::new(Vec::new()));
        let cap_clone = Arc::clone(&captured);
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                cap_clone
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_string());
                let reply = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response_body}",
                    response_body.len()
                );
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        (format!("http://{addr}"), captured)
    }

    #[tokio::test]
    async fn publish_skips_when_disabled_or_missing_token_or_mbid() {
        let db = test_db::migrated().await;
        let pace = Pace {
            min_interval: std::time::Duration::ZERO,
            backoff: std::time::Duration::ZERO,
            retries: 0,
            timeout: std::time::Duration::from_secs(2),
        };

        // Disabled by default -> SkippedDisabled (never contacts server).
        let out = publish_if_enabled_in(
            &db,
            "http://127.0.0.1:1",
            pace,
            SEEDED_ADMIN_ID,
            Some(SAMPLE_MBID),
            FeedbackScore::Love,
        )
        .await;
        assert_eq!(out, PublishOutcome::SkippedDisabled);

        // Missing/invalid MBID -> SkippedMissingMbid.
        let out = publish_if_enabled_in(
            &db,
            "http://127.0.0.1:1",
            pace,
            SEEDED_ADMIN_ID,
            Some("bad-mbid"),
            FeedbackScore::Love,
        )
        .await;
        assert_eq!(out, PublishOutcome::SkippedMissingMbid);

        // Enabled directly in DB without token -> atomic guard keeps flag off; SkippedDisabled.
        UserSettings::upsert_in(
            &db,
            SEEDED_ADMIN_ID,
            UpdateUserSettings {
                listenbrainz_publish_feedback: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let out = publish_if_enabled_in(
            &db,
            "http://127.0.0.1:1",
            pace,
            SEEDED_ADMIN_ID,
            Some(SAMPLE_MBID),
            FeedbackScore::Love,
        )
        .await;
        assert_eq!(out, PublishOutcome::SkippedDisabled);
    }

    #[tokio::test]
    async fn publish_sends_token_and_expected_payload_when_enabled() {
        let db = test_db::migrated().await;
        UserSettings::upsert_in(
            &db,
            SEEDED_ADMIN_ID,
            UpdateUserSettings {
                listenbrainz_token: Some("lb-secret-token".into()),
                listenbrainz_publish_feedback: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let (base, captured) = spawn_mock_lb("200 OK", r#"{"status":"ok"}"#);
        let pace = Pace {
            min_interval: std::time::Duration::ZERO,
            backoff: std::time::Duration::ZERO,
            retries: 0,
            timeout: std::time::Duration::from_secs(2),
        };

        let out = publish_if_enabled_in(
            &db,
            &base,
            pace,
            SEEDED_ADMIN_ID,
            Some(SAMPLE_MBID),
            FeedbackScore::Hate,
        )
        .await;
        assert_eq!(out, PublishOutcome::Published);

        let reqs = captured.lock().unwrap();
        assert_eq!(reqs.len(), 1);
        let raw = &reqs[0];
        assert!(
            raw.starts_with("POST /1/feedback/recording-feedback HTTP/1.1"),
            "{raw}"
        );
        let lower = raw.to_ascii_lowercase();
        assert!(lower.contains("authorization: token lb-secret-token"), "{raw}");
        assert!(
            raw.contains(r#"{"recording_mbid":"45f17c9f-41d0-42b7-82d4-f2be545aadbb","score":-1}"#),
            "{raw}"
        );
    }

    #[tokio::test]
    async fn publish_classifies_401_and_503_for_batch_abort() {
        let db = test_db::migrated().await;
        UserSettings::upsert_in(
            &db,
            SEEDED_ADMIN_ID,
            UpdateUserSettings {
                listenbrainz_token: Some("expired-token".into()),
                listenbrainz_publish_feedback: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();

        let pace = Pace {
            min_interval: std::time::Duration::ZERO,
            backoff: std::time::Duration::ZERO,
            retries: 0,
            timeout: std::time::Duration::from_secs(2),
        };

        let (base_401, _) =
            spawn_mock_lb("401 Unauthorized", r#"{"code":401,"error":"Invalid token"}"#);
        let out_401 = publish_if_enabled_in(
            &db,
            &base_401,
            pace,
            SEEDED_ADMIN_ID,
            Some(SAMPLE_MBID),
            FeedbackScore::Love,
        )
        .await;
        assert_eq!(out_401, PublishOutcome::TokenRejected);
        assert!(out_401.should_abort_batch());

        let (base_503, _) = spawn_mock_lb("503 Service Unavailable", "maintenance");
        let out_503 = publish_if_enabled_in(
            &db,
            &base_503,
            pace,
            SEEDED_ADMIN_ID,
            Some(SAMPLE_MBID),
            FeedbackScore::Love,
        )
        .await;
        assert_eq!(out_503, PublishOutcome::UpstreamUnavailable);
        assert!(out_503.should_abort_batch());
    }
}
