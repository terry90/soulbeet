use serde::{Deserialize, Serialize};

/// Event kind stored in `user_notifications.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationKind {
    ShareReceived,
    #[serde(other)]
    Unknown,
}

impl NotificationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            NotificationKind::ShareReceived => "share_received",
            NotificationKind::Unknown => "unknown",
        }
    }
}

/// Typed payload stored in `user_notifications.payload_json` for `NotificationKind::ShareReceived`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareNotificationPayload {
    pub batch_id: String,
    pub sender_user_id: String,
    pub sender_username: String,
    pub is_album: bool,
    pub track_count: usize,
    #[serde(default)]
    pub already_owned_count: usize,
    pub lead_title: String,
    pub lead_artist: String,
    pub lead_album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_song_id: Option<String>,
    /// Strictly the recipient's own `target_song_id` (or `None`), never the sender's `source_song_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
}

/// Wire DTO for a single notification in the user's inbox or over WebSocket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UserNotificationDto {
    pub id: String,
    pub kind: NotificationKind,
    pub title: String,
    pub body: String,
    pub payload: serde_json::Value,
    /// RFC 3339 UTC timestamp.
    pub created_at: String,
    /// RFC 3339 UTC timestamp when read, or `None` while unread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_at: Option<String>,
}

impl UserNotificationDto {
    /// Parses `self.payload` as [`ShareNotificationPayload`] when `kind == NotificationKind::ShareReceived`.
    pub fn share_payload(&self) -> Option<ShareNotificationPayload> {
        if self.kind != NotificationKind::ShareReceived {
            return None;
        }
        serde_json::from_value(self.payload.clone()).ok()
    }

    pub fn is_unread(&self) -> bool {
        self.read_at.is_none()
    }
}

/// Paginated response from `GET /api/notifications`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct NotificationListPage {
    #[serde(default)]
    pub items: Vec<UserNotificationDto>,
    #[serde(default)]
    pub unread_count: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// The last notification that arrived, also when it is dismissed. `None` from an older server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest_id: Option<String>,
}

/// Response from `GET /api/notifications/unread-count`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreadCountResponse {
    pub unread_count: u64,
}

/// Response from `GET /api/notifications/push/vapid-key`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VapidPublicKeyResponse {
    /// Base64url-encoded (no padding) uncompressed P-256 public key (65 raw bytes).
    pub public_key: String,
}

/// Availability status of a track within a shared batch for the requesting user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShareBatchTrackStatus {
    Ready,
    Indexing,
    Removed,
}

impl ShareBatchTrackStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            ShareBatchTrackStatus::Ready => "ready",
            ShareBatchTrackStatus::Indexing => "indexing",
            ShareBatchTrackStatus::Removed => "removed",
        }
    }
}

/// One track row inside [`ShareBatchDetailDto`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareBatchTrackDto {
    pub share_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub song_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
    pub status: ShareBatchTrackStatus,
}

/// Role-safe batch preview returned by `GET /api/shares/batch/{batch_id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareBatchDetailDto {
    pub batch_id: String,
    pub sender_username: String,
    #[serde(default)]
    pub recipient_usernames: Vec<String>,
    pub is_recipient: bool,
    pub created_at: String,
    pub is_album: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
    #[serde(default)]
    pub already_owned_count: usize,
    #[serde(default)]
    pub indexing_count: usize,
    #[serde(default)]
    pub tracks: Vec<ShareBatchTrackDto>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_notification_kind_deserializes_gracefully() {
        let raw = r#"{
            "id": "n-1",
            "kind": "future_kind",
            "title": "Hello",
            "body": "World",
            "payload": {"foo": "bar"},
            "created_at": "2026-12-12T12:00:00Z"
        }"#;
        let dto: UserNotificationDto = serde_json::from_str(raw).unwrap();
        assert_eq!(dto.kind, NotificationKind::Unknown);
        assert!(dto.share_payload().is_none());
        assert!(dto.is_unread());
    }

    #[test]
    fn a_page_of_an_older_server_names_no_newest_message() {
        let page: NotificationListPage =
            serde_json::from_str(r#"{"items":[],"unread_count":3}"#).unwrap();
        assert_eq!(page.unread_count, 3);
        assert_eq!(page.newest_id, None);
        assert_eq!(
            serde_json::to_string(&page).unwrap(),
            r#"{"items":[],"unread_count":3}"#
        );
    }

    #[test]
    fn share_notification_round_trips_and_extracts_payload() {
        let payload = ShareNotificationPayload {
            batch_id: "batch-1".into(),
            sender_user_id: "u-alice".into(),
            sender_username: "alice".into(),
            is_album: true,
            track_count: 8,
            already_owned_count: 2,
            lead_title: "Teardrop".into(),
            lead_artist: "Massive Attack".into(),
            lead_album: "Mezzanine".into(),
            lead_song_id: Some("song-1".into()),
            cover_art_id: Some("song-1".into()),
        };
        let dto = UserNotificationDto {
            id: "n-2".into(),
            kind: NotificationKind::ShareReceived,
            title: "alice shared an album".into(),
            body: "Mezzanine · Massive Attack (8 new tracks)".into(),
            payload: serde_json::to_value(&payload).unwrap(),
            created_at: "2026-12-12T12:00:00Z".into(),
            read_at: None,
        };
        let encoded = serde_json::to_string(&dto).unwrap();
        let decoded: UserNotificationDto = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, dto);
        assert_eq!(decoded.share_payload(), Some(payload));
    }
}
