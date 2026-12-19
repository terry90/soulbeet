use std::sync::Arc;
use std::time::Duration;

use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::RwLock;

use crate::error::{CoreError, CoreResult};
use crate::models::SoulbeetAuth;

const SHARE_CONNECT_TIMEOUT_SECS: u64 = 15;
const SHARE_READ_TIMEOUT_SECS: u64 = 120;
const SHARE_TOTAL_TIMEOUT_SECS: u64 = 180;

/// Public Soulbeet user eligible to receive shared tracks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRecipient {
    pub user_id: String,
    pub username: String,
    /// When queried with `song_id` or `album_id`, how many shareable tracks of
    /// that target are already present in this recipient's personal library.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owned_track_count: Option<u32>,
    /// Total shareable tracks checked for the queried target (1 for a track, N for an album).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_track_count: Option<u32>,
}

impl ShareRecipient {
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

/// Pre-check response payload returned by `GET /api/shares/check`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ShareTargetCheck {
    #[serde(default)]
    pub recipients: Vec<ShareRecipient>,
    #[serde(default)]
    pub shareable_track_count: u32,
    #[serde(default)]
    pub unshareable_track_count: u32,
    #[serde(default)]
    pub blocked_reason: Option<String>,
    #[serde(default)]
    pub blocked_message: Option<String>,
}

/// Request payload for `POST /api/shares`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTracksRequest {
    #[serde(default)]
    pub song_ids: Vec<String>,
    #[serde(default)]
    pub album_id: Option<String>,
    pub recipient_user_ids: Vec<String>,
    #[serde(default)]
    pub dry_run: bool,
}

/// Per-track, per-recipient outcome returned by `POST /api/shares`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTrackEntry {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub status: String,
    #[serde(default)]
    pub link_mode: Option<String>,
    #[serde(default)]
    pub target_path: Option<String>,
    #[serde(default)]
    pub target_song_id: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Aggregated response from `POST /api/shares`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareTracksResponse {
    pub batch_id: String,
    pub dry_run: bool,
    pub shared_count: u64,
    pub already_in_library_count: u64,
    pub failed_count: u64,
    #[serde(default)]
    pub scan_status: Option<String>,
    #[serde(default)]
    pub entries: Vec<ShareTrackEntry>,
}

/// Filter direction for `GET /api/shares/history`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareDirection {
    #[default]
    All,
    Incoming,
    Outgoing,
}

impl ShareDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Incoming => "incoming",
            Self::Outgoing => "outgoing",
        }
    }
}

/// Single audit history row returned by `GET /api/shares/history`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareHistoryEntry {
    pub id: String,
    pub batch_id: String,
    pub sender_user_id: String,
    pub sender_username: String,
    pub recipient_user_id: String,
    pub recipient_username: String,
    pub source_song_id: String,
    #[serde(default)]
    pub target_song_id: Option<String>,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub target_path: String,
    pub artist: String,
    pub album: String,
    pub title: String,
    pub link_mode: String,
    pub origin: String,
    pub created_at: String,
}

/// Paginated response returned by `GET /api/shares/history`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ShareHistoryPage {
    #[serde(default)]
    pub entries: Vec<ShareHistoryEntry>,
    #[serde(default)]
    pub next_cursor: Option<String>,
}

#[derive(Deserialize)]
struct AcceptSharesSettingsResponse {
    accept_shares: bool,
}

/// HTTP client for Soulbeet track/album sharing and `accept_shares` settings endpoints.
///
/// Uses a dedicated long-timeout `share_http` client for `POST /api/shares`, because sharing
/// whole albums performs hardlinks/copies, beets imports, and a Navidrome scan wait that can
/// exceed the default 30-second read timeout.
#[derive(Clone)]
pub struct ShareClient {
    http: Client,
    share_http: Client,
    soulbeet_base_url: Option<String>,
    soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
}

impl ShareClient {
    pub fn new(
        http: Client,
        soulbeet_base_url: Option<String>,
        soulbeet_auth: Arc<RwLock<Option<SoulbeetAuth>>>,
    ) -> CoreResult<Self> {
        let share_http = crate::api_http_client_builder()
            .connect_timeout(Duration::from_secs(SHARE_CONNECT_TIMEOUT_SECS))
            .read_timeout(Duration::from_secs(SHARE_READ_TIMEOUT_SECS))
            .timeout(Duration::from_secs(SHARE_TOTAL_TIMEOUT_SECS))
            .build()?;
        Ok(Self {
            http,
            share_http,
            soulbeet_base_url,
            soulbeet_auth,
        })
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
        if let Some(auth) = self.soulbeet_auth.read().await.as_ref() {
            let (name, val) = auth.header_name_and_value();
            req.header(name, val)
        } else {
            req
        }
    }

    /// Calls `GET /api/shares/recipients[?song_id=...][?album_id=...]` to list users
    /// who accept shares and have a library folder, optionally annotated with whether
    /// they already own the queried track or album.
    pub async fn list_share_recipients(
        &self,
        song_id: Option<&str>,
        album_id: Option<&str>,
    ) -> CoreResult<Vec<ShareRecipient>> {
        let url = format!("{}/api/shares/recipients", self.base_url()?);
        let mut params: Vec<(&'static str, &str)> = Vec::new();
        if let Some(aid) = album_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("album_id", aid));
        } else if let Some(sid) = song_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("song_id", sid));
        }
        let client = if params.is_empty() {
            &self.http
        } else {
            &self.share_http
        };
        let mut builder = client.get(&url);
        if !params.is_empty() {
            builder = builder.query(&params);
        }
        let req = self.attach_auth(builder).await;
        let resp = req.send().await?;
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

    /// Calls `GET /api/shares/check[?song_id=...][?album_id=...]` to evaluate
    /// source-track shareability and per-recipient ownership before sharing.
    pub async fn check_share_target(
        &self,
        song_id: Option<&str>,
        album_id: Option<&str>,
    ) -> CoreResult<ShareTargetCheck> {
        let url = format!("{}/api/shares/check", self.base_url()?);
        let mut params: Vec<(&'static str, &str)> = Vec::new();
        if let Some(aid) = album_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("album_id", aid));
        } else if let Some(sid) = song_id.map(str::trim).filter(|s| !s.is_empty()) {
            params.push(("song_id", sid));
        }
        let client = if params.is_empty() {
            &self.http
        } else {
            &self.share_http
        };
        let mut builder = client.get(&url);
        if !params.is_empty() {
            builder = builder.query(&params);
        }
        let req = self.attach_auth(builder).await;
        let resp = req.send().await?;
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

    /// Calls `POST /api/shares` using the long-timeout HTTP client (`read_timeout=120s`, `timeout=180s`).
    pub async fn share_tracks(
        &self,
        request: &ShareTracksRequest,
    ) -> CoreResult<ShareTracksResponse> {
        let normalized_album_id = request
            .album_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if request.recipient_user_ids.is_empty()
            || request
                .recipient_user_ids
                .iter()
                .any(|id| id.trim().is_empty())
        {
            return Err(CoreError::InvalidInput(
                "recipient_user_ids must contain at least one non-empty user id".into(),
            ));
        }
        if normalized_album_id.is_none() && request.song_ids.is_empty() {
            return Err(CoreError::InvalidInput(
                "either song_ids or album_id must be provided".into(),
            ));
        }
        if normalized_album_id.is_none()
            && request.song_ids.iter().any(|id| id.trim().is_empty())
        {
            return Err(CoreError::InvalidInput(
                "song_ids must not contain empty values".into(),
            ));
        }

        let url = format!("{}/api/shares", self.base_url()?);
        let body = json!({
            "input": {
                "song_ids": request.song_ids,
                "album_id": normalized_album_id,
                "recipient_user_ids": request.recipient_user_ids,
                "dry_run": request.dry_run,
            }
        });
        let req = self
            .attach_auth(self.share_http.post(&url).json(&body))
            .await;
        let resp = req.send().await?;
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

    /// Calls `GET /api/shares/history?direction=...[&limit=...][&offset=...]`.
    pub async fn get_share_history(
        &self,
        direction: ShareDirection,
        limit: Option<u32>,
        offset: Option<u32>,
    ) -> CoreResult<ShareHistoryPage> {
        let url = format!("{}/api/shares/history", self.base_url()?);
        let mut params: Vec<(&'static str, String)> =
            vec![("direction", direction.as_str().to_string())];
        if let Some(limit) = limit {
            params.push(("limit", limit.to_string()));
        }
        if let Some(offset) = offset {
            params.push(("offset", offset.to_string()));
        }
        let req = self.attach_auth(self.http.get(&url).query(&params)).await;
        let resp = req.send().await?;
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

    /// Calls `GET /api/settings` and returns the user's `accept_shares` preference.
    pub async fn get_accept_shares(&self) -> CoreResult<bool> {
        let url = format!("{}/api/settings", self.base_url()?);
        let req = self.attach_auth(self.http.get(&url)).await;
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let parsed: AcceptSharesSettingsResponse = resp.json().await?;
        Ok(parsed.accept_shares)
    }

    /// Calls `POST /api/settings` with `{"update": {"accept_shares": ...}}` and returns the persisted value.
    pub async fn set_accept_shares(&self, accept_shares: bool) -> CoreResult<bool> {
        let url = format!("{}/api/settings", self.base_url()?);
        let req = self
            .attach_auth(self.http.post(&url).json(&json!({
                "update": {
                    "accept_shares": accept_shares,
                }
            })))
            .await;
        let resp = req.send().await?;
        let status = resp.status();
        if !status.is_success() {
            let body = resp.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body,
            });
        }
        let parsed: AcceptSharesSettingsResponse = resp.json().await?;
        Ok(parsed.accept_shares)
    }
}
