//! HTTP client for Soulbeet user notifications and role-safe share batch previews.

use std::sync::Arc;

use reqwest::Client;
use serde_json::json;
use shared::notifications::{
    NotificationListPage, ShareBatchDetailDto, UnreadCountResponse,
};
use tokio::sync::RwLock;
use url::Url;

use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;

/// HTTP client for `/api/notifications/*` and `/api/shares/batch/{batch_id}`.
#[derive(Clone)]
pub struct NotificationsClient {
    http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

impl NotificationsClient {
    pub fn new(
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> Self {
        Self {
            http,
            soulbeet_base_url,
            soulbeet_auth,
        }
    }

    fn base_url(&self) -> CoreResult<&str> {
        self.soulbeet_base_url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.trim_end_matches('/'))
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))
    }

    async fn attach_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let mut req = req.header("Accept", "application/json");
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req = req.header(name, val);
        }
        req
    }

    /// Calls `GET /api/notifications[?limit=...][&offset=...][&unread_only=...]`.
    pub async fn list_notifications(
        &self,
        limit: Option<u32>,
        offset: Option<u32>,
        unread_only: Option<bool>,
    ) -> CoreResult<NotificationListPage> {
        let url = format!("{}/api/notifications", self.base_url()?);
        let mut params: Vec<(&'static str, String)> = Vec::new();
        if let Some(limit) = limit {
            params.push(("limit", limit.to_string()));
        }
        if let Some(offset) = offset {
            params.push(("offset", offset.to_string()));
        }
        if let Some(unread_only) = unread_only {
            params.push(("unread_only", unread_only.to_string()));
        }
        let mut builder = self.http.get(&url);
        if !params.is_empty() {
            builder = builder.query(&params);
        }
        let resp = self.attach_auth(builder).await.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        Ok(resp.json().await?)
    }

    /// Calls `GET /api/notifications/unread-count`.
    pub async fn get_unread_notification_count(&self) -> CoreResult<u64> {
        let url = format!("{}/api/notifications/unread-count", self.base_url()?);
        let resp = self.attach_auth(self.http.get(&url)).await.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let parsed: UnreadCountResponse = resp.json().await?;
        Ok(parsed.unread_count)
    }

    /// Calls `POST /api/notifications/read` with flat Dioxus JSON `{"ids": [...], "all": ...}`.
    pub async fn mark_notifications_read(&self, ids: &[String], all: bool) -> CoreResult<u64> {
        self.post_read(&json!({ "ids": ids, "all": all })).await
    }

    /// Marks every notification read that had arrived when `up_to` did. An older server passes
    /// over `up_to` and marks all of them.
    pub async fn mark_all_notifications_read(&self, up_to: Option<&str>) -> CoreResult<u64> {
        let mut body = json!({ "ids": [], "all": true });
        if let Some(up_to) = up_to {
            body["up_to"] = json!(up_to);
        }
        self.post_read(&body).await
    }

    async fn post_read(&self, body: &serde_json::Value) -> CoreResult<u64> {
        let url = format!("{}/api/notifications/read", self.base_url()?);
        let resp = self
            .attach_auth(self.http.post(&url).json(body))
            .await
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: text,
            });
        }
        let parsed: UnreadCountResponse = resp.json().await?;
        Ok(parsed.unread_count)
    }

    /// Calls `POST /api/notifications/dismiss` with flat Dioxus JSON `{"ids": [...], "all": ...}`.
    pub async fn dismiss_notifications(&self, ids: &[String], all: bool) -> CoreResult<u64> {
        let url = format!("{}/api/notifications/dismiss", self.base_url()?);
        let body = json!({
            "ids": ids,
            "all": all,
        });
        let resp = self
            .attach_auth(self.http.post(&url).json(&body))
            .await
            .send()
            .await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: text,
            });
        }
        let parsed: UnreadCountResponse = resp.json().await?;
        Ok(parsed.unread_count)
    }

    /// Calls `GET /api/shares/batch/{batch_id}[?recipient_user_id=...]`.
    pub async fn get_share_batch(
        &self,
        batch_id: &str,
        recipient_user_id: Option<&str>,
    ) -> CoreResult<ShareBatchDetailDto> {
        let trimmed = batch_id.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidInput(
                "batch_id must not be empty".to_string(),
            ));
        }
        let mut url = Url::parse(self.base_url()?)?;
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| CoreError::InvalidInput("invalid soulbeet_base_url".into()))?;
            segs.pop_if_empty();
            segs.extend(["api", "shares", "batch", trimmed]);
        }
        if let Some(recip) = recipient_user_id.map(str::trim).filter(|s| !s.is_empty()) {
            url.query_pairs_mut().append_pair("recipient_user_id", recip);
        }

        let resp = self.attach_auth(self.http.get(url)).await.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let text = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: text,
            });
        }
        Ok(resp.json().await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Path, Query};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use serde::Deserialize;
    use serde_json::Value;
    use shared::notifications::{
        NotificationKind, ShareBatchTrackDto, ShareBatchTrackStatus, ShareNotificationPayload,
        UserNotificationDto,
    };
    use tokio::net::TcpListener;

    #[derive(Deserialize)]
    struct ListQuery {
        limit: Option<u32>,
        offset: Option<u32>,
        unread_only: Option<bool>,
    }

    #[derive(Deserialize)]
    struct BatchQuery {
        recipient_user_id: Option<String>,
    }

    async fn spawn_mock_server() -> String {
        let app = Router::new()
            .route(
                "/api/notifications",
                get(|Query(q): Query<ListQuery>| async move {
                    assert_eq!(q.limit, Some(20));
                    assert_eq!(q.offset, Some(5));
                    assert_eq!(q.unread_only, Some(true));
                    let payload = ShareNotificationPayload {
                        batch_id: "b-1".into(),
                        sender_user_id: "u-a".into(),
                        sender_username: "alice".into(),
                        is_album: false,
                        track_count: 1,
                        already_owned_count: 0,
                        lead_title: "Teardrop".into(),
                        lead_artist: "Massive Attack".into(),
                        lead_album: "Mezzanine".into(),
                        lead_song_id: Some("song-1".into()),
                        cover_art_id: Some("song-1".into()),
                    };
                    Json(NotificationListPage {
                        items: vec![UserNotificationDto {
                            id: "n-1".into(),
                            kind: NotificationKind::ShareReceived,
                            title: "alice shared a track".into(),
                            body: "Teardrop · Massive Attack".into(),
                            payload: serde_json::to_value(payload).unwrap(),
                            created_at: "2026-12-12T12:00:00Z".into(),
                            read_at: None,
                        }],
                        unread_count: 1,
                        next_cursor: Some("25".into()),
                        newest_id: Some("n-1".into()),
                    })
                }),
            )
            .route(
                "/api/notifications/unread-count",
                get(|| async { Json(UnreadCountResponse { unread_count: 3 }) }),
            )
            .route(
                "/api/notifications/read",
                post(|Json(body): Json<Value>| async move {
                    let unread_count = match body {
                        body if body == json!({"ids": ["n-1"], "all": false}) => 2,
                        body if body == json!({"ids": [], "all": true, "up_to": "n-1"}) => 1,
                        body if body == json!({"ids": [], "all": true}) => 0,
                        body => panic!("{body}"),
                    };
                    Json(UnreadCountResponse { unread_count })
                }),
            )
            .route(
                "/api/notifications/dismiss",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body, json!({"ids": [], "all": true}));
                    Json(UnreadCountResponse { unread_count: 0 })
                }),
            )
            .route(
                "/api/shares/batch/{batch_id}",
                get(
                    |Path(batch_id): Path<String>, Query(q): Query<BatchQuery>| async move {
                        assert_eq!(batch_id, "batch-42");
                        assert_eq!(q.recipient_user_id.as_deref(), Some("u-bob"));
                        Json(ShareBatchDetailDto {
                            batch_id,
                            sender_username: "alice".into(),
                            recipient_usernames: vec!["bob".into()],
                            is_recipient: false,
                            created_at: "2026-12-12T12:00:00Z".into(),
                            is_album: false,
                            album_name: None,
                            album_id: Some("alb-1".into()),
                            cover_art_id: Some("song-1".into()),
                            already_owned_count: 0,
                            indexing_count: 0,
                            tracks: vec![ShareBatchTrackDto {
                                share_id: "sh-1".into(),
                                title: "Teardrop".into(),
                                artist: "Massive Attack".into(),
                                album: "Mezzanine".into(),
                                duration_s: Some(330),
                                song_id: Some("song-1".into()),
                                album_id: Some("alb-1".into()),
                                cover_art_id: Some("song-1".into()),
                                status: ShareBatchTrackStatus::Ready,
                            }],
                        })
                    },
                ),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn notifications_client_matches_server_wire_contracts() {
        let base = spawn_mock_server().await;
        let client = NotificationsClient::new(
            crate::test_http_client(),
            Some(base),
            Arc::new(RwLock::new(Some(SoulbeetAuth::Bearer("tok".into())))),
        );

        let page = client
            .list_notifications(Some(20), Some(5), Some(true))
            .await
            .unwrap();
        assert_eq!(page.unread_count, 1);
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.next_cursor.as_deref(), Some("25"));
        assert_eq!(page.newest_id.as_deref(), Some("n-1"));

        assert_eq!(client.get_unread_notification_count().await.unwrap(), 3);
        assert_eq!(
            client
                .mark_notifications_read(&["n-1".to_string()], false)
                .await
                .unwrap(),
            2
        );
        assert_eq!(
            client
                .mark_all_notifications_read(Some("n-1"))
                .await
                .unwrap(),
            1
        );
        assert_eq!(client.mark_all_notifications_read(None).await.unwrap(), 0);
        assert_eq!(client.dismiss_notifications(&[], true).await.unwrap(), 0);

        let batch = client
            .get_share_batch("batch-42", Some("u-bob"))
            .await
            .unwrap();
        assert_eq!(batch.batch_id, "batch-42");
        assert_eq!(batch.tracks.len(), 1);
        assert_eq!(batch.tracks[0].status, ShareBatchTrackStatus::Ready);
    }
}
