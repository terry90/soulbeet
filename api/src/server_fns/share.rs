use crate::models::track_share::{ShareDirection, ShareHistoryPage};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
use axum::http::HeaderMap;
#[cfg(feature = "server")]
use std::path::Path;
#[cfg(feature = "server")]
use std::sync::Arc;

#[cfg(feature = "server")]
use super::{bad_request_error, failure_error, forbidden_error, is_cross_site_fetch, server_error};
#[cfg(feature = "server")]
use crate::core::delete_guard::{Guard, LiveListeners};
#[cfg(feature = "server")]
use crate::core::index::ServerNavidrome;
#[cfg(feature = "server")]
use crate::core::tracks::migrate_legacy::{
    legacy_migration_tracker, list_legacy_groups, start_detached_legacy_migration,
    LegacyMigrationState, MigrateLegacyReport, MigrateLegacyRequest,
};
#[cfg(feature = "server")]
use crate::core::tracks::share::{
    check_share_target_with_status, list_recipients_with_status, share_tracks, ShareBlockReason,
    ShareTracksRequest,
};
#[cfg(feature = "server")]
use crate::core::tracks::TrackSelection;
#[cfg(feature = "server")]
use crate::import_queue::IMPORT_QUEUE;
#[cfg(feature = "server")]
use crate::models::legacy_folder::LegacyFolder;
#[cfg(feature = "server")]
use crate::models::track_share::{LinkMode, ShareOrigin, TrackShareRow};
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};

/// Shared client/server wire types for track sharing and legacy migration.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRecipientDto {
    pub user_id: String,
    pub username: String,
    /// When queried with `song_id` or `album_id`, how many shareable tracks of
    /// that target are already present in this recipient's personal library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_track_count: Option<usize>,
    /// Total shareable tracks checked for the queried target (1 for a track, N for an album).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_track_count: Option<usize>,
}

impl ShareRecipientDto {
    /// True when the server confirmed this recipient already owns every shareable
    /// track of the queried target.
    pub fn already_has_all(&self) -> bool {
        matches!(
            (self.owned_track_count, self.total_track_count),
            (Some(owned), Some(total)) if total > 0 && owned >= total
        )
    }

    /// True when the server confirmed this recipient owns some, but not all,
    /// tracks of a multi-track target (e.g. an album).
    pub fn has_partial(&self) -> bool {
        matches!(
            (self.owned_track_count, self.total_track_count),
            (Some(owned), Some(total)) if owned > 0 && owned < total
        )
    }
}

/// Wire reason explaining why a track or album (or part of an album) cannot be shared.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareBlockReasonDto {
    LegacyFolder,
    PendingDiscovery,
    OtherUsersLibrary,
    OutsideLibrary,
    FileUnavailable,
    NotAudio,
    NotFound,
}

#[cfg(feature = "server")]
impl From<ShareBlockReason> for ShareBlockReasonDto {
    fn from(reason: ShareBlockReason) -> Self {
        match reason {
            ShareBlockReason::LegacyFolder => Self::LegacyFolder,
            ShareBlockReason::PendingDiscovery => Self::PendingDiscovery,
            ShareBlockReason::OtherUsersLibrary => Self::OtherUsersLibrary,
            ShareBlockReason::OutsideLibrary => Self::OutsideLibrary,
            ShareBlockReason::FileUnavailable => Self::FileUnavailable,
            ShareBlockReason::NotAudio => Self::NotAudio,
            ShareBlockReason::NotFound => Self::NotFound,
        }
    }
}

/// Response payload for `GET /api/shares/check`: eligible recipients plus source shareability
/// counts and any blocking/partial-skip explanation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTargetCheckDto {
    pub recipients: Vec<ShareRecipientDto>,
    pub shareable_track_count: usize,
    pub unshareable_track_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<ShareBlockReasonDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_message: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTracksInput {
    #[serde(default)]
    pub song_ids: Vec<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    pub recipient_user_ids: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareResultEntryDto {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub status: String,
    pub link_mode: Option<String>,
    pub target_path: Option<String>,
    pub target_song_id: Option<String>,
    pub error: Option<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShareTracksResponseDto {
    pub batch_id: String,
    pub dry_run: bool,
    pub shared_count: usize,
    pub already_in_library_count: usize,
    pub failed_count: usize,
    pub scan_status: Option<String>,
    pub entries: Vec<ShareResultEntryDto>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyGroupRecipientDto {
    pub legacy_id: String,
    pub user_id: String,
    pub username: String,
    pub target_folder_id: String,
    pub target_path: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyFolderGroupDto {
    pub path: String,
    pub was_shared: bool,
    pub recipients: Vec<LegacyGroupRecipientDto>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MigrateLegacyResponseDto {
    pub legacy_path: String,
    pub dry_run: bool,
    pub total_audio_files: usize,
    pub target_users: Vec<String>,
    pub linked_count: usize,
    pub already_present_count: usize,
    pub failed_count: usize,
    pub removed_source_count: usize,
    pub hardlink_count: usize,
    pub reflink_count: usize,
    pub copy_count: usize,
    pub annotations_restored: usize,
    pub warnings: Vec<String>,
}

/// Status of a legacy folder migration request or background job.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LegacyMigrationStatusDto {
    Idle,
    Running {
        legacy_path: String,
        remove_source_after: bool,
    },
    Completed(MigrateLegacyResponseDto),
    Failed {
        legacy_path: String,
        error: String,
    },
}

#[cfg(feature = "server")]
impl From<MigrateLegacyReport> for MigrateLegacyResponseDto {
    fn from(report: MigrateLegacyReport) -> Self {
        Self {
            legacy_path: report.legacy_path,
            dry_run: report.dry_run,
            total_audio_files: report.total_audio_files,
            target_users: report.target_users,
            linked_count: report.linked_count,
            already_present_count: report.already_present_count,
            failed_count: report.failed_count,
            removed_source_count: report.removed_source_count,
            hardlink_count: report.hardlink_count,
            reflink_count: report.reflink_count,
            copy_count: report.copy_count,
            annotations_restored: report.annotations_restored,
            warnings: report.warnings,
        }
    }
}

#[cfg(feature = "server")]
impl From<LegacyMigrationState> for LegacyMigrationStatusDto {
    fn from(state: LegacyMigrationState) -> Self {
        match state {
            LegacyMigrationState::Running {
                legacy_path,
                remove_source_after,
            } => Self::Running {
                legacy_path,
                remove_source_after,
            },
            LegacyMigrationState::Completed(report) => Self::Completed(report.into()),
            LegacyMigrationState::Failed { legacy_path, error } => {
                Self::Failed { legacy_path, error }
            }
        }
    }
}

#[get("/api/shares/recipients?song_id&album_id", auth: AuthSession)]
pub async fn get_share_recipients(
    song_id: Option<String>,
    album_id: Option<String>,
) -> Result<Vec<ShareRecipientDto>, ServerFnError> {
    let trim_non_empty = |opt: Option<String>| {
        opt.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
    };
    let selection = trim_non_empty(album_id)
        .map(TrackSelection::Album)
        .or_else(|| trim_non_empty(song_id).map(|sid| TrackSelection::Songs(vec![sid])));

    let list = list_recipients_with_status(&auth.0, selection)
        .await
        .map_err(failure_error)?;
    Ok(list
        .into_iter()
        .map(|r| ShareRecipientDto {
            user_id: r.user_id,
            username: r.username,
            owned_track_count: r.owned_track_count,
            total_track_count: r.total_track_count,
        })
        .collect())
}

#[get("/api/shares/check?song_id&album_id", auth: AuthSession)]
pub async fn check_share_target(
    song_id: Option<String>,
    album_id: Option<String>,
) -> Result<ShareTargetCheckDto, ServerFnError> {
    let trim_non_empty = |opt: Option<String>| {
        opt.and_then(|s| {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
    };
    let selection = trim_non_empty(album_id)
        .map(TrackSelection::Album)
        .or_else(|| trim_non_empty(song_id).map(|sid| TrackSelection::Songs(vec![sid])));

    let checked = check_share_target_with_status(&auth.0, selection)
        .await
        .map_err(failure_error)?;
    Ok(ShareTargetCheckDto {
        recipients: checked
            .recipients
            .into_iter()
            .map(|r| ShareRecipientDto {
                user_id: r.user_id,
                username: r.username,
                owned_track_count: r.owned_track_count,
                total_track_count: r.total_track_count,
            })
            .collect(),
        shareable_track_count: checked.shareable_track_count,
        unshareable_track_count: checked.unshareable_track_count,
        blocked_reason: checked.blocked_reason.map(Into::into),
        blocked_message: checked.blocked_message,
    })
}

#[post("/api/shares", auth: AuthSession, headers: HeaderMap)]
pub async fn share_tracks_fn(input: ShareTracksInput) -> Result<ShareTracksResponseDto, ServerFnError> {
    if is_cross_site_fetch(&headers) {
        return Err(forbidden_error("Cross-site requests are not allowed."));
    }
    let selection = if let Some(album_id) = input.album_id.filter(|s| !s.trim().is_empty()) {
        TrackSelection::Album(album_id)
    } else {
        TrackSelection::Songs(input.song_ids)
    };
    let request = ShareTracksRequest {
        selection,
        recipient_user_ids: input.recipient_user_ids,
        dry_run: input.dry_run,
        origin: ShareOrigin::Ui,
    };
    let report = if request.dry_run {
        let guard = Guard::live();
        share_tracks(&guard, &ServerNavidrome, &IMPORT_QUEUE, &auth.0, request)
            .await
            .map_err(failure_error)?
    } else {
        // Detach non-dry-run execution so a mid-request HTTP disconnect cannot abort
        // audit row insertion, notification persistence, or WebSocket/Web Push delivery.
        let ctx = auth.0.clone();
        let handle = tokio::spawn(async move {
            let guard = Guard::live();
            let res = share_tracks(&guard, &ServerNavidrome, &IMPORT_QUEUE, &ctx, request).await;
            if let Ok(ref report) = res {
                for (recipient_user_id, dto) in &report.created_notifications {
                    crate::events::notify_notification(
                        &crate::auth::UserId::new(recipient_user_id),
                        dto.clone(),
                    );
                    tokio::spawn(crate::core::push::dispatch_notification_push(
                        recipient_user_id.clone(),
                        dto.clone(),
                    ));
                }
            }
            res
        });
        handle
            .await
            .map_err(|e| server_error(format!("Share task stopped unexpectedly: {e}")))?
            .map_err(failure_error)?
    };

    let is_admin = auth.0.role.is_admin();
    Ok(ShareTracksResponseDto {
        batch_id: report.batch_id,
        dry_run: report.dry_run,
        shared_count: report.shared_count,
        already_in_library_count: report.already_in_library_count,
        failed_count: report.failed_count,
        scan_status: report.scan_status,
        entries: report
            .entries
            .into_iter()
            .map(|e| ShareResultEntryDto {
                song_id: e.song_id,
                title: e.title,
                artist: e.artist,
                album: e.album,
                recipient_user_id: e.recipient_user_id,
                recipient_username: e.recipient_username,
                status: match e.status {
                    crate::core::tracks::share::ShareItemStatus::Shared => "shared",
                    crate::core::tracks::share::ShareItemStatus::WouldShare => "would_share",
                    crate::core::tracks::share::ShareItemStatus::AlreadyInLibrary => {
                        "already_in_library"
                    }
                    crate::core::tracks::share::ShareItemStatus::Failed => "failed",
                }
                .to_string(),
                link_mode: e.link_mode.map(|m: LinkMode| m.as_str().to_string()),
                target_path: if is_admin { e.target_path } else { None },
                target_song_id: e.target_song_id,
                error: e.failure.map(|f| f.message),
                warnings: e.warnings,
            })
            .collect(),
    })
}

#[cfg(feature = "server")]
async fn share_history_page_in(
    db: &sqlx::SqlitePool,
    user: &crate::auth::UserCtx,
    direction: Option<ShareDirection>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<ShareHistoryPage, ServerFnError> {
    let offset = offset.unwrap_or(0);
    if i64::try_from(offset).is_err() {
        return Err(bad_request_error("Offset is out of range."));
    }
    let mut page = TrackShareRow::page_for_user_in(
        db,
        &user.user_id,
        direction.unwrap_or(ShareDirection::All),
        limit.unwrap_or(50),
        offset,
    )
    .await
    .map_err(server_error)?;

    if !user.role.is_admin() {
        for entry in &mut page.entries {
            if entry.sender_user_id != user.user_id {
                entry.source_path.clear();
            }
            if entry.recipient_user_id != user.user_id {
                entry.target_path.clear();
            }
        }
    }

    Ok(page)
}

#[get("/api/shares/history?direction&limit&offset", auth: AuthSession)]
pub async fn get_share_history(
    direction: Option<ShareDirection>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<ShareHistoryPage, ServerFnError> {
    share_history_page_in(&crate::db::DB, &auth.0, direction, limit, offset).await
}

#[get("/api/admin/folders/legacy", _: AdminSession)]
pub async fn get_legacy_folders() -> Result<Vec<LegacyFolderGroupDto>, ServerFnError> {
    let groups = list_legacy_groups().await.map_err(failure_error)?;
    Ok(groups
        .into_iter()
        .map(|g| LegacyFolderGroupDto {
            path: g.path,
            was_shared: g.was_shared,
            recipients: g
                .recipients
                .into_iter()
                .map(|r| LegacyGroupRecipientDto {
                    legacy_id: r.legacy_id,
                    user_id: r.user_id,
                    username: r.username,
                    target_folder_id: r.target_folder_id,
                    target_path: r.target_path,
                })
                .collect(),
        })
        .collect())
}

#[post("/api/admin/folders/legacy/migrate", auth: AdminSession)]
pub async fn migrate_legacy_folder_fn(
    legacy_path: String,
    remove_source_after: bool,
    dry_run: bool,
) -> Result<LegacyMigrationStatusDto, ServerFnError> {
    let state = start_detached_legacy_migration(
        legacy_migration_tracker(),
        crate::db::DB.clone(),
        Arc::new(LiveListeners),
        Arc::new(ServerNavidrome),
        crate::config::CONFIG
            .navidrome_music_path()
            .map(Path::to_path_buf),
        IMPORT_QUEUE.clone(),
        auth.0.clone(),
        MigrateLegacyRequest {
            legacy_path,
            remove_source_after,
            dry_run,
        },
    )
    .await
    .map_err(failure_error)?;

    Ok(state.into())
}

#[get("/api/admin/folders/legacy/status?legacy_path", _: AdminSession)]
pub async fn get_legacy_migration_status(
    legacy_path: String,
) -> Result<LegacyMigrationStatusDto, ServerFnError> {
    Ok(match legacy_migration_tracker().status(&legacy_path) {
        Some(state) => state.into(),
        None => LegacyMigrationStatusDto::Idle,
    })
}

#[get("/api/admin/folders/legacy/statuses", _: AdminSession)]
pub async fn get_legacy_migration_statuses() -> Result<Vec<LegacyMigrationStatusDto>, ServerFnError>
{
    Ok(legacy_migration_tracker()
        .all_statuses()
        .into_iter()
        .map(Into::into)
        .collect())
}

#[post("/api/admin/folders/legacy/dismiss", _: AdminSession)]
pub async fn dismiss_legacy_folder(legacy_id: String) -> Result<(), ServerFnError> {
    LegacyFolder::dismiss(&legacy_id)
        .await
        .map_err(server_error)?;
    tokio::spawn(async {
        let _ = crate::core::navidrome_libraries::sync_all_user_libraries().await;
    });
    Ok(())
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::auth::{Role, UserCtx};
    use crate::models::track_share::NewTrackShare;
    use axum::body::{to_bytes, Body};
    use axum::http::{Request, StatusCode};
    use axum::routing::get;
    use axum::{Json, Router};
    use dioxus::fullstack::payloads::Query;
    use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
    use std::str::FromStr;
    use tower::ServiceExt;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct ShareHistoryQuery {
        direction: Option<ShareDirection>,
        limit: Option<usize>,
        offset: Option<usize>,
    }

    async fn test_pool() -> sqlx::SqlitePool {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::from_str("sqlite::memory:")
                    .unwrap()
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        crate::db::MIGRATOR.run(&pool).await.unwrap();
        pool
    }

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct ShareRecipientsQuery {
        song_id: Option<String>,
        album_id: Option<String>,
    }

    #[tokio::test]
    async fn share_recipients_query_params_parse_via_dioxus_query_extractor() {
        let app = Router::new().route(
            "/api/shares/recipients",
            get(|Query(params): Query<ShareRecipientsQuery>| async move { Json(params) }),
        );

        let cases = [
            (
                "/api/shares/recipients",
                ShareRecipientsQuery {
                    song_id: None,
                    album_id: None,
                },
            ),
            (
                "/api/shares/recipients?song_id=s-1",
                ShareRecipientsQuery {
                    song_id: Some("s-1".into()),
                    album_id: None,
                },
            ),
            (
                "/api/shares/recipients?album_id=alb-1",
                ShareRecipientsQuery {
                    song_id: None,
                    album_id: Some("alb-1".into()),
                },
            ),
            (
                "/api/shares/recipients?song_id=&album_id=",
                ShareRecipientsQuery {
                    song_id: None,
                    album_id: None,
                },
            ),
            (
                "/api/shares/recipients?song_id=s-1&album_id=",
                ShareRecipientsQuery {
                    song_id: Some("s-1".into()),
                    album_id: None,
                },
            ),
        ];

        for (uri, expected) in cases {
            let resp = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "failed for {uri}");
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let parsed: ShareRecipientsQuery = serde_json::from_slice(&body).unwrap();
            assert_eq!(parsed, expected, "mismatch for {uri}");
        }
    }

    #[tokio::test]
    async fn share_history_query_params_parse_via_dioxus_query_extractor() {
        let app = Router::new().route(
            "/api/shares/history",
            get(|Query(params): Query<ShareHistoryQuery>| async move { Json(params) }),
        );

        let cases = [
            (
                "/api/shares/history?direction=incoming&limit=10&offset=0",
                ShareHistoryQuery {
                    direction: Some(ShareDirection::Incoming),
                    limit: Some(10),
                    offset: Some(0),
                },
            ),
            (
                "/api/shares/history?direction=outgoing&limit=25&offset=5",
                ShareHistoryQuery {
                    direction: Some(ShareDirection::Outgoing),
                    limit: Some(25),
                    offset: Some(5),
                },
            ),
            (
                "/api/shares/history?direction=all",
                ShareHistoryQuery {
                    direction: Some(ShareDirection::All),
                    limit: None,
                    offset: None,
                },
            ),
            (
                "/api/shares/history",
                ShareHistoryQuery {
                    direction: None,
                    limit: None,
                    offset: None,
                },
            ),
        ];

        for (uri, expected) in cases {
            let resp = app
                .clone()
                .oneshot(Request::get(uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "failed for {uri}");
            let body = to_bytes(resp.into_body(), usize::MAX).await.unwrap();
            let parsed: ShareHistoryQuery = serde_json::from_slice(&body).unwrap();
            assert_eq!(parsed, expected, "mismatch for {uri}");
        }

        for bad_uri in [
            "/api/shares/history?direction=invalid",
            "/api/shares/history?limit=abc",
            "/api/shares/history?offset=abc",
        ] {
            let resp = app
                .clone()
                .oneshot(Request::get(bad_uri).body(Body::empty()).unwrap())
                .await
                .unwrap();
            assert!(
                !resp.status().is_success(),
                "expected failure for {bad_uri}, got {}",
                resp.status()
            );
        }
    }

    #[tokio::test]
    async fn share_history_page_in_filters_defaults_and_redacts_paths() {
        let pool = test_pool().await;
        for (id, username) in [("u-alice", "alice"), ("u-bob", "bob")] {
            sqlx::query("INSERT INTO users (id, username, password_hash) VALUES (?, ?, 'x')")
                .bind(id)
                .bind(username)
                .execute(&pool)
                .await
                .unwrap();
        }

        TrackShareRow::insert_in(
            &pool,
            &NewTrackShare {
                batch_id: "batch-1",
                sender_user_id: "u-alice",
                recipient_user_id: "u-bob",
                source_song_id: "s-1",
                target_song_id: Some("t-1"),
                source_path: "/music/alice/track1.flac",
                target_path: "/music/bob/track1.flac",
                artist: "Artist A",
                album: "Album A",
                title: "Outgoing Track",
                link_mode: LinkMode::Hardlink,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        TrackShareRow::insert_in(
            &pool,
            &NewTrackShare {
                batch_id: "batch-2",
                sender_user_id: "u-bob",
                recipient_user_id: "u-alice",
                source_song_id: "s-2",
                target_song_id: Some("t-2"),
                source_path: "/music/bob/track2.flac",
                target_path: "/music/alice/track2.flac",
                artist: "Artist B",
                album: "Album B",
                title: "Incoming Track",
                link_mode: LinkMode::Hardlink,
                origin: ShareOrigin::Ui,
            },
        )
        .await
        .unwrap();

        let alice = UserCtx {
            user_id: "u-alice".to_string(),
            username: "alice".to_string(),
            role: Role::User,
        };

        // Explicit incoming direction + pagination.
        let incoming =
            share_history_page_in(&pool, &alice, Some(ShareDirection::Incoming), Some(10), Some(0))
                .await
                .unwrap();
        assert_eq!(incoming.entries.len(), 1);
        assert_eq!(incoming.entries[0].title, "Incoming Track");
        assert_eq!(incoming.entries[0].source_path, "");
        assert_eq!(incoming.entries[0].target_path, "/music/alice/track2.flac");

        // Omitted query params default to All, limit=50, offset=0.
        let all = share_history_page_in(&pool, &alice, None, None, None)
            .await
            .unwrap();
        assert_eq!(all.entries.len(), 2);
        let outgoing_entry = all
            .entries
            .iter()
            .find(|e| e.title == "Outgoing Track")
            .unwrap();
        assert_eq!(outgoing_entry.source_path, "/music/alice/track1.flac");
        assert_eq!(outgoing_entry.target_path, "");

        // Admins retain full source_path and target_path visibility.
        let admin_alice = UserCtx {
            user_id: "u-alice".to_string(),
            username: "alice".to_string(),
            role: Role::Admin,
        };
        let admin_page = share_history_page_in(
            &pool,
            &admin_alice,
            Some(ShareDirection::Incoming),
            Some(10),
            Some(0),
        )
        .await
        .unwrap();
        assert_eq!(admin_page.entries.len(), 1);
        assert_eq!(admin_page.entries[0].source_path, "/music/bob/track2.flac");
        assert_eq!(admin_page.entries[0].target_path, "/music/alice/track2.flac");

        // Admin who migrated a legacy folder for multiple users sees only their own migrated
        // tracks once under All, and zero migration rows under Incoming or Outgoing.
        for (recip, dst) in [
            ("u-alice", "/music/alice/migrated.flac"),
            ("u-bob", "/music/bob/migrated.flac"),
        ] {
            TrackShareRow::insert_in(
                &pool,
                &NewTrackShare {
                    batch_id: "batch-mig",
                    sender_user_id: "u-alice",
                    recipient_user_id: recip,
                    source_song_id: "s-mig",
                    target_song_id: None,
                    source_path: "/music/common/migrated.flac",
                    target_path: dst,
                    artist: "Legacy Artist",
                    album: "Legacy Album",
                    title: "Migrated Song",
                    link_mode: LinkMode::Hardlink,
                    origin: ShareOrigin::Migration,
                },
            )
            .await
            .unwrap();
        }

        let admin_all = share_history_page_in(&pool, &admin_alice, Some(ShareDirection::All), Some(50), Some(0))
            .await
            .unwrap();
        let mig_rows: Vec<_> = admin_all
            .entries
            .iter()
            .filter(|e| e.origin == ShareOrigin::Migration)
            .collect();
        assert_eq!(mig_rows.len(), 1);
        assert_eq!(mig_rows[0].recipient_user_id, "u-alice");
        assert_eq!(mig_rows[0].artist, "Legacy Artist");
        assert_eq!(mig_rows[0].title, "Migrated Song");

        let admin_in = share_history_page_in(&pool, &admin_alice, Some(ShareDirection::Incoming), Some(50), Some(0))
            .await
            .unwrap();
        assert!(admin_in.entries.iter().all(|e| e.origin != ShareOrigin::Migration));

        let admin_out = share_history_page_in(&pool, &admin_alice, Some(ShareDirection::Outgoing), Some(50), Some(0))
            .await
            .unwrap();
        assert!(admin_out.entries.iter().all(|e| e.origin != ShareOrigin::Migration));
    }

    #[tokio::test]
    async fn share_history_page_in_rejects_out_of_range_offset_and_accepts_i64_max() {
        let pool = test_pool().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('u-alice', 'alice', 'x')")
            .execute(&pool)
            .await
            .unwrap();
        let alice = UserCtx {
            user_id: "u-alice".to_string(),
            username: "alice".to_string(),
            role: Role::User,
        };

        let err = share_history_page_in(&pool, &alice, None, Some(10), Some(usize::MAX))
            .await
            .unwrap_err();
        assert!(
            matches!(err, ServerFnError::ServerError { code: 400, .. }),
            "expected 400 for usize::MAX, got {err:?}"
        );

        let page = share_history_page_in(&pool, &alice, None, Some(10), Some(i64::MAX as usize))
            .await
            .unwrap();
        assert!(page.entries.is_empty());
        assert_eq!(page.next_cursor, None);
    }
}
