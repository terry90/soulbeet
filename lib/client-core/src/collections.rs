//! What the menu of an album or a mix asks the server for.

use std::time::Duration;

use serde::de::{DeserializeOwned, IgnoredAny};
use serde_json::json;
use shared::client::{
    AlbumCurationResult, AlbumDeleteGuardPreview, DeleteGuardPreview, DropAlbumRequest,
};
use shared::metadata::AlbumEdition;
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::SoulbeetCore;

/// The server checks and removes the songs one after the other before it answers.
const DROP_ALBUM_READ_TIMEOUT: Duration = Duration::from_secs(120);

impl SoulbeetCore {
    /// The audio editions an album was released in.
    pub async fn album_editions(&self, artist: &str, title: &str) -> CoreResult<Vec<AlbumEdition>> {
        let input = json!({ "input": { "artist": artist, "title": title } });
        self.ask(&["api", "metadata", "editions"], |http, url| {
            http.post(url).json(&input)
        })
        .await
    }

    /// Who else listens to an album, and what deleting it would do. Changes nothing.
    pub async fn album_delete_preview(&self, album_id: &str) -> CoreResult<AlbumDeleteGuardPreview> {
        let path = ["api", "curation", "album-guard-preview", album_id];
        let preview: AlbumDeleteGuardPreview = self.ask(&path, |http, url| http.get(url)).await?;
        if preview.album_id != album_id {
            return Err(CoreError::InvalidInput("the answer is about another album".into()));
        }
        Ok(preview)
    }

    /// Who else listens to a song, and what deleting it would do. Changes nothing.
    pub async fn song_delete_preview(&self, song_id: &str) -> CoreResult<DeleteGuardPreview> {
        let path = ["api", "curation", "guard-preview", song_id];
        let preview: DeleteGuardPreview = self.ask(&path, |http, url| http.get(url)).await?;
        if preview.song_id != song_id {
            return Err(CoreError::InvalidInput("the answer is about another song".into()));
        }
        Ok(preview)
    }

    /// Deletes an album the listener confirmed. With `protect_only` no file is touched, the album
    /// is only hidden from this listener's mixes.
    pub async fn drop_album(
        &self,
        album_id: &str,
        protect_only: bool,
    ) -> CoreResult<AlbumCurationResult> {
        let body = json!({
            "req": DropAlbumRequest {
                album_id: album_id.to_string(),
                confirm_delete: true,
                protect_only,
                reason: None,
            }
        });
        let patient = crate::api_http_client_builder()
            .read_timeout(DROP_ALBUM_READ_TIMEOUT)
            .build()?;
        let done: AlbumCurationResult = self
            .ask(&["api", "curation", "drop-album"], |_, url| {
                patient
                    .post(url)
                    .header("X-Idempotency-Key", Uuid::new_v4().to_string())
                    .json(&body)
            })
            .await?;
        // The server has already done it: what is left here goes with the next sync.
        let all = !protect_only && done.protected_tracks == 0 && done.blocked_tracks == 0;
        if let Err(err) = self.forget_deleted(album_id, &done.deleted_song_ids, all).await {
            tracing::warn!("A deleted album is still listed on this device: {err}");
        }
        Ok(done)
    }

    /// Takes songs that are gone on the server out of the library here. `all` when nothing is left
    /// of their album.
    pub async fn forget_deleted(&self, album_id: &str, song_ids: &[String], all: bool) -> CoreResult<()> {
        self.delete_tracks_local(song_ids).await?;
        if all {
            self.delete_album_local(album_id).await?;
        }
        Ok(())
    }

    /// Fills a mix again and brings its new songs here.
    pub async fn refresh_contextual_mix(&self, slug: &str) -> CoreResult<()> {
        let body = json!({ "slug": slug });
        let _: IgnoredAny = self
            .ask(&["api", "discovery", "contextual", "refresh"], |http, url| {
                http.post(url).json(&body)
            })
            .await?;
        self.sync_contextual_mixes_if_stale(true).await?;
        Ok(())
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        path: &[&str],
        request: impl FnOnce(&reqwest::Client, url::Url) -> reqwest::RequestBuilder,
    ) -> CoreResult<T> {
        if self.is_offline_only() {
            return Err(CoreError::Offline("this needs the server".into()));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let mut url = url::Url::parse(base)?;
        url.path_segments_mut()
            .map_err(|()| CoreError::NotConfigured("soulbeet_base_url"))?
            .pop_if_empty()
            .extend(path);
        let mut request = request(&self.sync.http, url);
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: response.text().await.unwrap_or_default(),
            });
        }
        Ok(response.json().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};
    use axum::extract::Path;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde_json::Value;
    use shared::failure::FailureCode;
    use std::sync::{Arc, Mutex};
    use tempfile::TempDir;

    async fn core(dir: &TempDir, router: Router, offline_only: bool) -> SoulbeetCore {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = format!("http://{}/music/", listener.local_addr().unwrap());
        let router = Router::new().nest("/music", router);
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("cookie".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only,
            cache_policy: Default::default(),
        })
        .await
        .unwrap();
        sqlx::raw_sql(
            "INSERT INTO albums (id, name, artist_id, artist_name, updated_at) VALUES
                ('n/1','Night Garden','a','Hollow Pines',1);
             INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at) VALUES
                ('t1','One','a','Hollow Pines','n/1','Night Garden',1),
                ('t2','Two','a','Hollow Pines','n/1','Night Garden',1);",
        )
        .execute(core.pool())
        .await
        .unwrap();
        core
    }

    fn preview(album_id: &str) -> Value {
        json!({
            "album_id": album_id, "album_name": "Night Garden", "artist": "Hollow Pines",
            "total_tracks": 2, "deletable_tracks": 1, "pending_discovery_tracks": 0,
            "protected_tracks": 1, "hard_blocked_tracks": 0,
        })
    }

    fn done(deleted: &[&str], protected: &[&str]) -> Value {
        json!({
            "album_id": "n/1", "album_name": "Night Garden", "deleted_tracks": deleted.len(),
            "dropped_discovery_tracks": 0, "protected_tracks": protected.len(), "blocked_tracks": 0,
            "deleted_song_ids": deleted, "protected_song_ids": protected, "message": "Done",
        })
    }

    async fn left(core: &SoulbeetCore) -> (Vec<String>, bool) {
        let songs = sqlx::query_scalar("SELECT id FROM tracks ORDER BY id")
            .fetch_all(core.pool())
            .await
            .unwrap();
        (songs, core.get_album("n/1").await.unwrap().is_some())
    }

    #[tokio::test]
    async fn an_album_is_checked_and_leaves_only_what_someone_else_listens_to() {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let answers = Arc::new(Mutex::new(vec![done(&["t2"], &[]), done(&["t1"], &["t2"])]));
        let seen = asked.clone();
        let routes = Router::new()
            .route(
                "/api/curation/album-guard-preview/{id}",
                get(|Path(id): Path<String>, headers: HeaderMap| async move {
                    assert_eq!(headers["cookie"], "auth_token=cookie");
                    Json(preview(&id))
                }),
            )
            .route(
                "/api/curation/drop-album",
                post(move |headers: HeaderMap, Json(body): Json<Value>| async move {
                    seen.lock().unwrap().push((headers["x-idempotency-key"].clone(), body));
                    Json(answers.lock().unwrap().pop().unwrap())
                }),
            );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;

        assert_eq!(core.album_delete_preview("n/1").await.unwrap().protected_tracks, 1);
        assert!(asked.lock().unwrap().is_empty());
        core.drop_album("n/1", false).await.unwrap();
        assert_eq!(left(&core).await, (vec!["t2".to_string()], true));
        core.drop_album("n/1", false).await.unwrap();
        assert_eq!(left(&core).await, (vec![], false));

        let asked = asked.lock().unwrap();
        assert_ne!(asked[0].0, asked[1].0);
        assert_eq!(
            asked[0].1,
            json!({"req": {"album_id": "n/1", "confirm_delete": true, "protect_only": false, "reason": null}})
        );
    }

    #[tokio::test]
    async fn a_box_set_has_two_minutes_to_be_deleted() {
        let routes = Router::new().route(
            "/api/curation/drop-album",
            post(|| async {
                tokio::time::pause();
                tokio::time::sleep(Duration::from_secs(100)).await;
                tokio::time::resume();
                Json(done(&["t1", "t2"], &[]))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;
        core.drop_album("n/1", false).await.unwrap();
        assert_eq!(left(&core).await, (vec![], false));
    }

    #[tokio::test]
    async fn hiding_an_album_keeps_every_song() {
        let routes = Router::new().route(
            "/api/curation/drop-album",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body["req"]["protect_only"], true);
                Json(done(&[], &["t1", "t2"]))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;
        core.drop_album("n/1", true).await.unwrap();
        assert_eq!(left(&core).await, (vec!["t1".to_string(), "t2".to_string()], true));
    }

    #[tokio::test]
    async fn a_check_that_fails_or_answers_about_another_album_is_no_permission() {
        let routes = Router::new()
            .route(
                "/api/curation/album-guard-preview/{id}",
                get(|| async { Json(preview("other")) }),
            )
            .route(
                "/api/curation/drop-album",
                post(|| async { (StatusCode::BAD_GATEWAY, "no library") }),
            );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes.clone(), false).await;
        assert!(core.album_delete_preview("n/1").await.is_err());
        assert!(matches!(
            core.drop_album("n/1", false).await,
            Err(CoreError::ServerHttp { status: 502, .. })
        ));
        assert_eq!(left(&core).await.0.len(), 2);

        let dir = TempDir::new().unwrap();
        let core = self::core(&dir, routes, true).await;
        assert!(matches!(core.drop_album("n/1", false).await, Err(CoreError::Offline(_))));
        assert!(matches!(core.album_editions("a", "b").await, Err(CoreError::Offline(_))));
    }

    #[tokio::test]
    async fn the_check_of_a_song_is_only_about_that_song() {
        let routes = Router::new().route(
            "/api/curation/guard-preview/{id}",
            get(|Path(id): Path<String>| async move {
                let song = if id == "wrong" { "t1".to_string() } else { id };
                Json(json!({
                    "song_id": song, "is_pending_discovery": false, "can_delete": true, "sole_owner": true
                }))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;
        assert!(core.song_delete_preview("t/1").await.unwrap().can_delete);
        assert!(core.song_delete_preview("wrong").await.is_err());
    }

    #[tokio::test]
    async fn only_a_refusal_tells_that_nothing_was_deleted() {
        let routes = Router::new().route(
            "/api/curation/drop-album",
            post(|Json(body): Json<Value>| async move {
                let (status, code) = body["req"]["album_id"].as_str().unwrap().split_once(' ').unwrap();
                let details = json!({ "code": code });
                let body = json!({ "data": { "ServerError": { "details": details } } });
                (StatusCode::from_u16(status.parse().unwrap()).unwrap(), Json(body))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;
        for (answer, open) in [
            ("403 ", false),
            ("409 delete_in_use", false),
            ("409 unknown_handle", true),
            ("404 ", true),
            ("410 ", true),
            ("500 ", true),
            ("504 ", true),
        ] {
            let failed = core.drop_album(answer, false).await.unwrap_err();
            assert_eq!(failed.leaves_open_what_happened(), open, "{answer}: {failed}");
        }
        let refused = core.drop_album("409 delete_in_use", false).await.unwrap_err();
        assert_eq!(refused.failure_code(), Some(FailureCode::DeleteInUse));
        let unanswered = reqwest::get("http://127.0.0.1:1/").await.unwrap_err();
        assert!(CoreError::from(unanswered).leaves_open_what_happened());
        assert!(!CoreError::Offline("no server".into()).leaves_open_what_happened());
    }

    #[tokio::test]
    async fn editions_are_asked_for_by_artist_and_title() {
        let routes = Router::new().route(
            "/api/metadata/editions",
            post(|Json(body): Json<Value>| async move {
                assert_eq!(body, json!({"input": {"artist": "Hollow Pines", "title": "Night Garden"}}));
                Json(json!([{"id": "e1", "title": "Night Garden", "track_count": 12, "format": "CD"}]))
            }),
        );
        let dir = TempDir::new().unwrap();
        let core = core(&dir, routes, false).await;
        let editions = core.album_editions("Hollow Pines", "Night Garden").await.unwrap();
        assert_eq!((editions[0].id.as_str(), editions[0].track_count), ("e1", 12));
    }
}
