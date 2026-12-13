use std::collections::{HashMap, HashSet};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Utc};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::db::{
    hydrate_tracks_discovery_flags, load_playback_session, save_playback_session,
    NON_SEASONAL_DISCOVERY_DT_SQL,
};
use crate::error::CoreResult;
use crate::models::{
    AutoBrowseKind, AutoBrowseNode, LocalAlbum, LocalArtist, LocalPlaylist, LocalTrack,
    PersistedPlaybackSession, VoiceMatchKind, VoiceMatchResult,
};
use crate::search::build_fts5_query;

pub const AUTO_ROOT_ID: &str = "root";
pub const AUTO_TAB_FOR_YOU: &str = "tab:for_you";
pub const AUTO_TAB_PLAYLISTS: &str = "tab:playlists";
pub const AUTO_TAB_LIBRARY: &str = "tab:library";
pub const AUTO_TAB_RADIO: &str = "tab:radio";

pub const AUTO_FOR_YOU_DRIVE_MIX: &str = "for_you:drive_mix";
pub const AUTO_FOR_YOU_TRIAGE: &str = "for_you:triage";
pub const AUTO_PLAYLIST_STARRED: &str = "playlist:starred";

pub const AUTO_LIB_OFFLINE: &str = "lib:offline";
pub const AUTO_LIB_RECENT: &str = "lib:recent";
pub const AUTO_LIB_RECENT_ARTISTS: &str = "lib:recent_artists";

pub const AUTO_RADIO_SHUFFLE: &str = "radio:shuffle";
pub const AUTO_RADIO_MOOD_UPBEAT: &str = "radio:mood:upbeat";
pub const AUTO_RADIO_MOOD_CHILL: &str = "radio:mood:chill";
pub const AUTO_RADIO_MOOD_LATE_NIGHT: &str = "radio:mood:late_night";

pub const AUTO_FOR_YOU_LIMIT: usize = 16;
pub const AUTO_PLAYLISTS_LIMIT: usize = 24;
pub const AUTO_RECENT_LIMIT: usize = 25;
pub const AUTO_RADIO_LIMIT: usize = 16;
pub const AUTO_BUCKET_ARTISTS_LIMIT: usize = 50;
pub const AUTO_BUCKET_ALBUMS_LIMIT: usize = 50;
pub const AUTO_DRIVE_MIX_LIMIT: usize = 30;
pub const AUTO_CONTINUE_LISTENING_LIMIT: usize = 4;

const AUTO_FOR_YOU_SQL_LIMIT: i64 = 48;
const AUTO_DRIVE_MIX_POOL_LIMIT: i64 = 300;
const AUTO_MOOD_POOL_LIMIT: i64 = 500;
const AUTO_MOOD_TRACK_LIMIT: usize = 50;
const AUTO_MAX_PER_ARTIST: usize = 2;

pub const GROUP_RIGHT_NOW: &str = "Right Now";
pub const GROUP_DAILY_MIXES: &str = "Daily Mixes";
pub const GROUP_DISCOVER: &str = "Discover";
pub const GROUP_CONTINUE_LISTENING: &str = "Continue Listening";
pub const GROUP_QUICK_STATIONS: &str = "Quick Stations";
pub const GROUP_GENRES: &str = "Genres";
pub const GROUP_ARTIST_RADIO: &str = "Artist Radio";
pub const GROUP_ARTISTS: &str = "Artists (A-Z)";
pub const GROUP_ALBUMS: &str = "Albums (A-Z)";

pub const AZ_BUCKETS: [(&str, &str, char, char); 6] = [
    ("az:a-d", "A–D", 'A', 'D'),
    ("az:e-h", "E–H", 'E', 'H'),
    ("az:i-l", "I–L", 'I', 'L'),
    ("az:m-p", "M–P", 'M', 'P'),
    ("az:q-t", "Q–T", 'Q', 'T'),
    ("az:u-z", "U–Z / #", 'U', 'Z'),
];

pub const AZ_ALBUM_BUCKETS: [(&str, &str, char, char); 6] = [
    ("az_album:a-d", "A–D", 'A', 'D'),
    ("az_album:e-h", "E–H", 'E', 'H'),
    ("az_album:i-l", "I–L", 'I', 'L'),
    ("az_album:m-p", "M–P", 'M', 'P'),
    ("az_album:q-t", "Q–T", 'Q', 'T'),
    ("az_album:u-z", "U–Z / #", 'U', 'Z'),
];

/// Pure local SQLite engine backing Android Auto's strictly bounded 4-tab browse tree,
/// `<10ms` local voice search resolver, and persisted playback resumption on car ignition.
#[derive(Clone)]
pub struct AutoBrowseEngine {
    pool: SqlitePool,
}

impl AutoBrowseEngine {
    pub fn new(pool: SqlitePool) -> Self {
        Self { pool }
    }

    /// Returns the 4 fixed Android Auto root tabs (`For You`, `Playlists`, `Library`, `Radio`).
    pub fn root_tabs(&self) -> Vec<AutoBrowseNode> {
        vec![
            folder_node(AUTO_TAB_FOR_YOU, "For You", None, AutoBrowseKind::Tab),
            folder_node(AUTO_TAB_PLAYLISTS, "Playlists", None, AutoBrowseKind::Tab),
            folder_node(AUTO_TAB_LIBRARY, "Library", None, AutoBrowseKind::Tab),
            folder_node(AUTO_TAB_RADIO, "Radio", None, AutoBrowseKind::Tab),
        ]
    }

    /// Resolves children for any browse node using strictly bounded local SQLite queries (zero network).
    pub async fn children(
        &self,
        parent_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        match parent_id {
            AUTO_ROOT_ID => Ok(self.root_tabs()),
            AUTO_TAB_FOR_YOU => self.for_you_nodes(offline_only).await,
            AUTO_TAB_PLAYLISTS => self.playlist_nodes(offline_only).await,
            AUTO_TAB_LIBRARY => self.library_root_nodes().await,
            AUTO_TAB_RADIO => self.radio_nodes(offline_only).await,
            AUTO_LIB_OFFLINE => self.offline_track_nodes().await,
            AUTO_LIB_RECENT => self.recent_album_nodes(offline_only).await,
            AUTO_LIB_RECENT_ARTISTS => self.recent_artist_nodes(offline_only).await,
            AUTO_FOR_YOU_DRIVE_MIX => self.drive_mix_track_nodes(offline_only).await,
            AUTO_FOR_YOU_TRIAGE => self.pending_triage_nodes(offline_only).await,
            AUTO_PLAYLIST_STARRED => self.starred_track_nodes(offline_only).await,
            AUTO_RADIO_SHUFFLE => self.shuffle_track_nodes(offline_only).await,
            id if id.starts_with("radio:mood:") => {
                let mood = &id["radio:mood:".len()..];
                self.mood_radio_track_nodes(mood, offline_only).await
            }
            id if id.starts_with("radio:genre:") => {
                let genre = &id["radio:genre:".len()..];
                self.genre_radio_track_nodes(genre, offline_only).await
            }
            id if id.starts_with("az_album:") => {
                self.az_bucket_albums(id, offline_only).await
            }
            id if id.starts_with("az:") => self.az_bucket_artists(id, offline_only).await,
            id if id.starts_with("playlist:") => {
                let pl_id = &id["playlist:".len()..];
                self.playlist_track_nodes(pl_id, offline_only).await
            }
            id if id.starts_with("artist:") => {
                let artist_id = &id["artist:".len()..];
                self.artist_album_nodes(artist_id, offline_only).await
            }
            id if id.starts_with("album:") => {
                let album_id = &id["album:".len()..];
                self.album_track_nodes(album_id, offline_only).await
            }
            _ => Ok(Vec::new()),
        }
    }

    async fn for_you_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut nodes = Vec::new();
        let offline_playlists = self.offline_playlist_set().await?;

        // Fetch a broad pool of contextual/seasonal/moment/discovery playlists (filtering offline_only
        // BEFORE LIMIT) so up to 9 Daily Mixes never starve Discover or Continue Listening.
        let playlists = if offline_only {
            sqlx::query_as::<_, LocalPlaylist>(
                r#"
                SELECT DISTINCT
                    p.id,
                    p.name,
                    p.comment,
                    p.owner,
                    CASE
                        WHEN EXISTS (SELECT 1 FROM playlist_tracks pt2 INNER JOIN offline_downloads od2 ON od2.track_id = pt2.track_id WHERE pt2.playlist_id = p.id)
                            THEN (SELECT COUNT(DISTINCT pt2.track_id) FROM playlist_tracks pt2 INNER JOIN offline_downloads od2 ON od2.track_id = pt2.track_id WHERE pt2.playlist_id = p.id)
                        ELSE p.song_count
                    END AS song_count,
                    p.duration_secs,
                    p.cover_art_id,
                    p.is_smart,
                    p.kind,
                    p.slug,
                    p.changed_at,
                    p.offline_priority,
                    p.updated_at
                FROM playlists p
                INNER JOIN playlist_tracks pt ON pt.playlist_id = p.id
                INNER JOIN offline_downloads od ON od.track_id = pt.track_id
                WHERE p.kind IN ('seasonal', 'moment', 'discovery', 'rolling')
                ORDER BY
                    CASE
                        WHEN LOWER(COALESCE(p.slug, '')) IN ('drive', 'drive_mix', 'drive-mix') THEN 0
                        WHEN p.offline_priority = 1 THEN 1
                        WHEN p.kind = 'seasonal' THEN 2
                        WHEN LOWER(COALESCE(p.slug, '')) LIKE 'taste_island_%' THEN 4
                        WHEN p.kind = 'moment' THEN 3
                        ELSE 5
                    END ASC,
                    p.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_FOR_YOU_SQL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalPlaylist>(
                r#"
                SELECT
                    p.id,
                    p.name,
                    p.comment,
                    p.owner,
                    CASE
                        WHEN EXISTS (SELECT 1 FROM playlist_tracks pt2 WHERE pt2.playlist_id = p.id)
                            THEN (SELECT COUNT(1) FROM playlist_tracks pt2 WHERE pt2.playlist_id = p.id)
                        ELSE p.song_count
                    END AS song_count,
                    p.duration_secs,
                    p.cover_art_id,
                    p.is_smart,
                    p.kind,
                    p.slug,
                    p.changed_at,
                    p.offline_priority,
                    p.updated_at
                FROM playlists p
                WHERE p.kind IN ('seasonal', 'moment', 'discovery', 'rolling')
                  AND (
                      p.kind NOT IN ('seasonal', 'moment')
                      OR EXISTS (SELECT 1 FROM playlist_tracks pt2 WHERE pt2.playlist_id = p.id)
                      OR p.song_count > 0
                  )
                ORDER BY
                    CASE
                        WHEN LOWER(COALESCE(p.slug, '')) IN ('drive', 'drive_mix', 'drive-mix') THEN 0
                        WHEN p.offline_priority = 1 THEN 1
                        WHEN p.kind = 'seasonal' THEN 2
                        WHEN LOWER(COALESCE(p.slug, '')) LIKE 'taste_island_%' THEN 4
                        WHEN p.kind = 'moment' THEN 3
                        ELSE 5
                    END ASC,
                    p.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_FOR_YOU_SQL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        };

        let art_map = self
            .cover_art_map_for(playlists.iter().filter_map(|p| p.cover_art_id.as_deref()))
            .await?;

        let mut right_now_playlists: Vec<(LocalPlaylist, Option<String>)> = Vec::new();
        let mut daily_mix_playlists: Vec<(LocalPlaylist, Option<String>)> = Vec::new();
        let mut discover_playlists: Vec<(LocalPlaylist, Option<String>)> = Vec::new();
        let mut has_synced_drive = false;

        for pl in playlists {
            let sleeve = resolve_playlist_sleeve_slug(&pl);
            if sleeve.as_deref() == Some("drive") {
                has_synced_drive = true;
            }
            if pl.kind == "discovery" || pl.kind == "rolling" {
                discover_playlists.push((pl, sleeve));
            } else if is_daily_mix_playlist(&pl, sleeve.as_deref()) {
                daily_mix_playlists.push((pl, sleeve));
            } else {
                right_now_playlists.push((pl, sleeve));
            }
        }

        // Order Daily Mixes consistently: Daily Mix 1..6 first, then specialty worlds.
        daily_mix_playlists.sort_by(|(a, sa), (b, sb)| {
            daily_mix_sort_key(a, sa.as_deref())
                .cmp(&daily_mix_sort_key(b, sb.as_deref()))
                .then_with(|| b.updated_at.cmp(&a.updated_at))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });

        let synthetic_drive = if !has_synced_drive {
            let (drive_count, drive_offline_count) = self.drive_mix_counts(offline_only).await?;
            (drive_count > 0).then_some((drive_count, drive_offline_count))
        } else {
            None
        };

        let pending_count: i64 = if offline_only {
            let sql = format!(
                r#"
                SELECT COUNT(1)
                FROM discovery_tracks dt
                INNER JOIN tracks t ON t.id = dt.song_id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}
                "#
            );
            sqlx::query_scalar(&sql).fetch_one(&self.pool).await?
        } else {
            let sql = format!(
                r#"
                SELECT COUNT(1)
                FROM discovery_tracks dt
                INNER JOIN tracks t ON t.id = dt.song_id
                WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}
                "#
            );
            sqlx::query_scalar(&sql).fetch_one(&self.pool).await?
        };
        let offline_pending: i64 = if pending_count <= 0 {
            0
        } else if offline_only {
            pending_count
        } else {
            let sql = format!(
                r#"
                SELECT COUNT(1)
                FROM discovery_tracks dt
                INNER JOIN tracks t ON t.id = dt.song_id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}
                "#
            );
            sqlx::query_scalar(&sql).fetch_one(&self.pool).await?
        };
        let has_triage = pending_count > 0;

        let continue_albums = self
            .continue_listening_album_nodes(AUTO_CONTINUE_LISTENING_LIMIT, offline_only)
            .await?;

        let want_right_now = right_now_playlists.len() + usize::from(synthetic_drive.is_some());
        let want_daily = daily_mix_playlists.len();
        let want_discover = discover_playlists.len() + usize::from(has_triage);
        let want_continue = continue_albums.len();

        let (rn_take, dm_take, disc_take, cont_take) = allocate_for_you_slots(
            want_right_now,
            want_daily,
            want_discover,
            want_continue,
            AUTO_FOR_YOU_LIMIT,
        );

        // --- Group 1: "Right Now" (Drive Mix always #1, then active seasonal & moment mixes) ---
        let mut rn_added = 0usize;
        if let Some((drive_count, drive_offline_count)) = synthetic_drive {
            if rn_added < rn_take {
                let subtitle = if drive_offline_count > 0 {
                    format!("Offline-first · {drive_count} tracks")
                } else {
                    format!("Instant car mix · {drive_count} tracks")
                };
                nodes.push(AutoBrowseNode {
                    id: AUTO_FOR_YOU_DRIVE_MIX.to_string(),
                    title: "Drive Mix".to_string(),
                    subtitle: Some(subtitle),
                    kind: AutoBrowseKind::Playlist,
                    playable: true,
                    browsable: true,
                    cover_art_id: None,
                    cover_art_local_path: None,
                    is_offline_ready: drive_offline_count > 0,
                    is_pending_discovery: false,
                    group_title: Some(GROUP_RIGHT_NOW.to_string()),
                    sleeve_slug: Some("drive".to_string()),
                });
                rn_added += 1;
            }
        }

        for (pl, sleeve) in right_now_playlists {
            if rn_added >= rn_take {
                break;
            }
            let offline_ready = offline_only || offline_playlists.contains(&pl.id);
            let subtitle = format_for_you_subtitle(&pl, sleeve.as_deref(), offline_ready);
            let use_sleeve = sleeve.is_some();
            nodes.push(AutoBrowseNode {
                id: format!("playlist:{}", pl.id),
                title: pl.name,
                subtitle: Some(subtitle),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_local_path: if use_sleeve {
                    None
                } else {
                    pl.cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned()
                },
                cover_art_id: if use_sleeve { None } else { pl.cover_art_id },
                is_offline_ready: offline_ready,
                is_pending_discovery: pl.kind == "seasonal",
                group_title: Some(GROUP_RIGHT_NOW.to_string()),
                sleeve_slug: sleeve,
            });
            rn_added += 1;
        }

        // --- Group 2: "Daily Mixes" (balanced between Right Now and Discover) ---
        for (pl, sleeve) in daily_mix_playlists.into_iter().take(dm_take) {
            let offline_ready = offline_only || offline_playlists.contains(&pl.id);
            let subtitle = format_for_you_subtitle(&pl, sleeve.as_deref(), offline_ready);
            let use_sleeve = sleeve.is_some();
            nodes.push(AutoBrowseNode {
                id: format!("playlist:{}", pl.id),
                title: pl.name,
                subtitle: Some(subtitle),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_local_path: if use_sleeve {
                    None
                } else {
                    pl.cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned()
                },
                cover_art_id: if use_sleeve { None } else { pl.cover_art_id },
                is_offline_ready: offline_ready,
                is_pending_discovery: false,
                group_title: Some(GROUP_DAILY_MIXES.to_string()),
                sleeve_slug: sleeve,
            });
        }

        // --- Group 3: "Discover" (Weekly Radar, Comfort Mix, Deep Cuts + Discovery Triage) ---
        let discover_pl_cap = if has_triage && disc_take > 0 {
            disc_take.saturating_sub(1)
        } else {
            disc_take
        };
        let mut disc_added = 0usize;
        for (pl, raw_sleeve) in discover_playlists.into_iter().take(discover_pl_cap) {
            let offline_ready = offline_only || offline_playlists.contains(&pl.id);
            let sleeve = raw_sleeve.or_else(|| Some("weekly_radar".to_string()));
            let subtitle = format_for_you_subtitle(&pl, sleeve.as_deref(), offline_ready);
            nodes.push(AutoBrowseNode {
                id: format!("playlist:{}", pl.id),
                title: pl.name,
                subtitle: Some(subtitle),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_local_path: None,
                cover_art_id: None,
                is_offline_ready: offline_ready,
                is_pending_discovery: true,
                group_title: Some(GROUP_DISCOVER.to_string()),
                sleeve_slug: sleeve,
            });
            disc_added += 1;
        }

        // Discovery Triage sits cleanly in "Discover" with a dedicated sleeve and 1-tap playability.
        if has_triage && disc_added < disc_take {
            nodes.push(AutoBrowseNode {
                id: AUTO_FOR_YOU_TRIAGE.to_string(),
                title: "Discovery Triage".to_string(),
                subtitle: Some(format!("{pending_count} pending picks")),
                kind: AutoBrowseKind::Folder,
                playable: true,
                browsable: true,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: offline_pending > 0,
                is_pending_discovery: true,
                group_title: Some(GROUP_DISCOVER.to_string()),
                sleeve_slug: Some("triage".to_string()),
            });
        }

        // --- Group 4: "Continue Listening" (up to 4 recent albums rendered as wide list rows) ---
        nodes.extend(continue_albums.into_iter().take(cont_take));

        Ok(nodes)
    }

    async fn continue_listening_album_nodes(
        &self,
        limit: usize,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let albums = if offline_only {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT DISTINCT a.*
                FROM albums a
                INNER JOIN tracks t ON t.album_id = a.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                ORDER BY COALESCE(a.created_at, '') DESC, a.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT * FROM albums
                ORDER BY COALESCE(created_at, '') DESC, updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(limit as i64)
            .fetch_all(&self.pool)
            .await?
        };

        let art_map = self
            .cover_art_map_for(albums.iter().filter_map(|a| a.cover_art_id.as_deref()))
            .await?;
        let offline_albums = self.offline_album_set().await?;
        Ok(albums
            .into_iter()
            .map(|a| {
                let is_off = offline_only || offline_albums.contains(&a.id);
                let subtitle = if is_off {
                    format!("{} · Offline · {} tracks", a.artist_name, a.song_count)
                } else if a.song_count > 0 {
                    format!("{} · {} tracks", a.artist_name, a.song_count)
                } else {
                    a.artist_name.clone()
                };
                AutoBrowseNode {
                    id: format!("album:{}", a.id),
                    title: a.name,
                    subtitle: Some(subtitle),
                    kind: AutoBrowseKind::Album,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: a
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: a.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: Some(GROUP_CONTINUE_LISTENING.to_string()),
                    sleeve_slug: None,
                }
            })
            .collect())
    }

    async fn playlist_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut nodes = Vec::new();

        // Pin Starred Favorites at #1 when starred tracks exist.
        let starred_count: i64 = if offline_only {
            sqlx::query_scalar(
                r#"
                SELECT COUNT(1)
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.starred = 1
                "#,
            )
            .fetch_one(&self.pool)
            .await?
        } else {
            sqlx::query_scalar("SELECT COUNT(1) FROM tracks WHERE starred = 1")
                .fetch_one(&self.pool)
                .await?
        };
        if starred_count > 0 {
            let starred_offline: i64 = if offline_only {
                starred_count
            } else {
                sqlx::query_scalar(
                    r#"
                    SELECT COUNT(1)
                    FROM tracks t
                    INNER JOIN offline_downloads od ON od.track_id = t.id
                    WHERE t.starred = 1
                    "#,
                )
                .fetch_one(&self.pool)
                .await?
            };
            let subtitle = if starred_offline > 0 {
                format!("Offline-ready · {starred_count} favorites")
            } else {
                format!("{starred_count} favorites")
            };
            nodes.push(AutoBrowseNode {
                id: AUTO_PLAYLIST_STARRED.to_string(),
                title: "Starred Favorites".to_string(),
                subtitle: Some(subtitle),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: starred_offline > 0,
                is_pending_discovery: false,
                group_title: None,
                sleeve_slug: Some("starred".to_string()),
            });
        }

        let remaining_limit = AUTO_PLAYLISTS_LIMIT.saturating_sub(nodes.len()) as i64;
        if remaining_limit <= 0 {
            return Ok(nodes);
        }

        let playlists = if offline_only {
            sqlx::query_as::<_, LocalPlaylist>(
                r#"
                SELECT DISTINCT
                    p.id,
                    p.name,
                    p.comment,
                    p.owner,
                    CASE
                        WHEN EXISTS (SELECT 1 FROM playlist_tracks pt2 INNER JOIN offline_downloads od2 ON od2.track_id = pt2.track_id WHERE pt2.playlist_id = p.id)
                            THEN (SELECT COUNT(DISTINCT pt2.track_id) FROM playlist_tracks pt2 INNER JOIN offline_downloads od2 ON od2.track_id = pt2.track_id WHERE pt2.playlist_id = p.id)
                        ELSE p.song_count
                    END AS song_count,
                    p.duration_secs,
                    COALESCE(
                        NULLIF(TRIM(p.cover_art_id), ''),
                        (
                            SELECT t3.cover_art_id
                            FROM playlist_tracks pt3
                            INNER JOIN tracks t3 ON t3.id = pt3.track_id
                            INNER JOIN offline_downloads od3 ON od3.track_id = pt3.track_id
                            WHERE pt3.playlist_id = p.id
                              AND t3.cover_art_id IS NOT NULL
                              AND TRIM(t3.cover_art_id) != ''
                            ORDER BY pt3.position ASC
                            LIMIT 1
                        )
                    ) AS cover_art_id,
                    p.is_smart,
                    p.kind,
                    p.slug,
                    p.changed_at,
                    p.offline_priority,
                    p.updated_at
                FROM playlists p
                INNER JOIN playlist_tracks pt ON pt.playlist_id = p.id
                INNER JOIN offline_downloads od ON od.track_id = pt.track_id
                WHERE p.kind IN ('user', 'smart')
                ORDER BY p.updated_at DESC, p.name COLLATE NOCASE ASC
                LIMIT ?
                "#,
            )
            .bind(remaining_limit)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalPlaylist>(
                r#"
                SELECT
                    p.id,
                    p.name,
                    p.comment,
                    p.owner,
                    CASE
                        WHEN EXISTS (SELECT 1 FROM playlist_tracks pt2 WHERE pt2.playlist_id = p.id)
                            THEN (SELECT COUNT(1) FROM playlist_tracks pt2 WHERE pt2.playlist_id = p.id)
                        ELSE p.song_count
                    END AS song_count,
                    p.duration_secs,
                    COALESCE(
                        NULLIF(TRIM(p.cover_art_id), ''),
                        (
                            SELECT t3.cover_art_id
                            FROM playlist_tracks pt3
                            INNER JOIN tracks t3 ON t3.id = pt3.track_id
                            WHERE pt3.playlist_id = p.id
                              AND t3.cover_art_id IS NOT NULL
                              AND TRIM(t3.cover_art_id) != ''
                            ORDER BY pt3.position ASC
                            LIMIT 1
                        )
                    ) AS cover_art_id,
                    p.is_smart,
                    p.kind,
                    p.slug,
                    p.changed_at,
                    p.offline_priority,
                    p.updated_at
                FROM playlists p
                WHERE p.kind IN ('user', 'smart')
                ORDER BY
                    CASE WHEN EXISTS (
                        SELECT 1 FROM offline_pins op
                        WHERE op.target_kind = 'playlist' AND op.target_id = p.id
                    ) THEN 0 ELSE 1 END ASC,
                    p.updated_at DESC,
                    p.name COLLATE NOCASE ASC
                LIMIT ?
                "#,
            )
            .bind(remaining_limit)
            .fetch_all(&self.pool)
            .await?
        };

        let art_map = self
            .cover_art_map_for(playlists.iter().filter_map(|p| p.cover_art_id.as_deref()))
            .await?;
        let offline_playlists = self.offline_playlist_set().await?;
        for pl in playlists {
            let offline_ready = offline_only || offline_playlists.contains(&pl.id);
            let sleeve = resolve_playlist_sleeve_slug(&pl);
            let use_sleeve = sleeve.is_some();
            let subtitle = if pl.is_smart {
                format!("Smart · {} tracks", pl.song_count)
            } else if offline_ready {
                format!("Offline · {} tracks", pl.song_count)
            } else {
                format!("{} tracks", pl.song_count)
            };
            nodes.push(AutoBrowseNode {
                id: format!("playlist:{}", pl.id),
                title: pl.name,
                subtitle: Some(subtitle),
                kind: AutoBrowseKind::Playlist,
                playable: true,
                browsable: true,
                cover_art_local_path: if use_sleeve {
                    None
                } else {
                    pl.cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned()
                },
                cover_art_id: if use_sleeve { None } else { pl.cover_art_id },
                is_offline_ready: offline_ready,
                is_pending_discovery: false,
                group_title: None,
                sleeve_slug: sleeve,
            });
        }
        Ok(nodes)
    }

    async fn library_root_nodes(&self) -> CoreResult<Vec<AutoBrowseNode>> {
        let offline_count: i64 = sqlx::query_scalar(
            r#"
            SELECT COUNT(1)
            FROM offline_downloads od
            INNER JOIN tracks t ON t.id = od.track_id
            "#,
        )
        .fetch_one(&self.pool)
        .await?;

        let mut nodes = Vec::with_capacity(3 + AZ_BUCKETS.len() + AZ_ALBUM_BUCKETS.len());
        nodes.push(AutoBrowseNode {
            id: AUTO_LIB_OFFLINE.to_string(),
            title: "Offline Downloaded".to_string(),
            subtitle: Some(format!("{offline_count} tracks ready")),
            kind: AutoBrowseKind::Folder,
            playable: offline_count > 0,
            browsable: true,
            cover_art_id: None,
            cover_art_local_path: None,
            is_offline_ready: offline_count > 0,
            is_pending_discovery: false,
            group_title: None,
            sleeve_slug: Some("offline".to_string()),
        });
        nodes.push(folder_node(
            AUTO_LIB_RECENT,
            "Recently Added",
            Some(format!("Up to {AUTO_RECENT_LIMIT} albums")),
            AutoBrowseKind::Folder,
        ));
        nodes.push(folder_node(
            AUTO_LIB_RECENT_ARTISTS,
            "Recent Artists",
            Some(format!("Top {AUTO_RECENT_LIMIT} artists")),
            AutoBrowseKind::Folder,
        ));
        for (bucket_id, label, _, _) in AZ_BUCKETS {
            let mut n = folder_node(
                bucket_id,
                label,
                Some("Artists".to_string()),
                AutoBrowseKind::Folder,
            );
            n.group_title = Some(GROUP_ARTISTS.to_string());
            nodes.push(n);
        }
        for (bucket_id, label, _, _) in AZ_ALBUM_BUCKETS {
            let mut n = folder_node(
                bucket_id,
                label,
                Some("Albums".to_string()),
                AutoBrowseKind::Folder,
            );
            n.group_title = Some(GROUP_ALBUMS.to_string());
            nodes.push(n);
        }
        Ok(nodes)
    }

    async fn offline_track_nodes(&self) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM offline_downloads od
            INNER JOIN tracks t ON t.id = od.track_id
            ORDER BY od.pinned DESC, od.last_accessed_at DESC
            LIMIT 100
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;

        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| track_to_node(t, &art_map, true))
            .collect())
    }

    async fn drive_mix_counts(&self, offline_only: bool) -> CoreResult<(usize, usize)> {
        let tracks = self.drive_mix_tracks(offline_only).await?;
        if tracks.is_empty() {
            return Ok((0, 0));
        }
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        let offline_count = if offline_only {
            tracks.len()
        } else {
            tracks.iter().filter(|t| offline_set.contains(&t.id)).count()
        };
        Ok((tracks.len(), offline_count))
    }

    /// Returns deterministic daily Drive Mix track IDs from the local SQLite mirror.
    pub async fn drive_mix_track_ids(&self, offline_only: bool) -> CoreResult<Vec<String>> {
        let tracks = self.drive_mix_tracks(offline_only).await?;
        Ok(tracks.into_iter().map(|t| t.id).collect())
    }

    /// Returns deterministic daily Drive Mix track IDs for offline pinning, strictly independent
    /// of `offline_downloads` so cached tracks cannot cause incumbency lock or mid-batch unpinning.
    pub async fn drive_mix_track_ids_for_pin(&self) -> CoreResult<Vec<String>> {
        let day_seed = Utc::now().date_naive().num_days_from_ce() as u64;
        let tracks = self.drive_mix_tracks_for_day(false, false, day_seed).await?;
        Ok(tracks.into_iter().map(|t| t.id).collect())
    }

    async fn drive_mix_tracks(&self, offline_only: bool) -> CoreResult<Vec<LocalTrack>> {
        let day_seed = Utc::now().date_naive().num_days_from_ce() as u64;
        self.drive_mix_tracks_for_day(offline_only, true, day_seed)
            .await
    }

    async fn drive_mix_tracks_for_day(
        &self,
        offline_only: bool,
        prefer_offline: bool,
        day_seed: u64,
    ) -> CoreResult<Vec<LocalTrack>> {
        let candidates = if offline_only {
            sqlx::query_as::<_, ScoredTrackRow>(
                r#"
                SELECT
                    t.*,
                    1 AS is_offline,
                    COALESCE(od.pinned, 0) AS is_pinned,
                    m.energy AS sonic_energy,
                    m.bpm AS sonic_bpm
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                LEFT JOIN track_sonic_meta m ON m.song_id = t.id
                WHERE t.user_rating NOT IN (1, 2)
                ORDER BY
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    od.pinned DESC,
                    t.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_DRIVE_MIX_POOL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        } else if prefer_offline {
            sqlx::query_as::<_, ScoredTrackRow>(
                r#"
                SELECT
                    t.*,
                    CASE WHEN od.track_id IS NOT NULL THEN 1 ELSE 0 END AS is_offline,
                    COALESCE(od.pinned, 0) AS is_pinned,
                    m.energy AS sonic_energy,
                    m.bpm AS sonic_bpm
                FROM tracks t
                LEFT JOIN offline_downloads od ON od.track_id = t.id
                LEFT JOIN track_sonic_meta m ON m.song_id = t.id
                WHERE t.user_rating NOT IN (1, 2)
                ORDER BY
                    CASE WHEN od.track_id IS NOT NULL THEN 0 ELSE 1 END ASC,
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    t.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_DRIVE_MIX_POOL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, ScoredTrackRow>(
                r#"
                SELECT
                    t.*,
                    0 AS is_offline,
                    0 AS is_pinned,
                    m.energy AS sonic_energy,
                    m.bpm AS sonic_bpm
                FROM tracks t
                LEFT JOIN track_sonic_meta m ON m.song_id = t.id
                WHERE t.user_rating NOT IN (1, 2)
                ORDER BY
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    t.updated_at DESC,
                    t.id ASC
                LIMIT ?
                "#,
            )
            .bind(AUTO_DRIVE_MIX_POOL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        };

        let mut scored: Vec<(f64, LocalTrack)> = candidates
            .into_iter()
            .map(|row| {
                let score = score_drive_candidate(&row, day_seed, prefer_offline);
                (score, row.track)
            })
            .collect();

        scored.sort_by(|(sa, ta), (sb, tb)| {
            sb.total_cmp(sa).then_with(|| ta.id.cmp(&tb.id))
        });

        let ranked: Vec<LocalTrack> = scored.into_iter().map(|(_, t)| t).collect();
        Ok(apply_artist_diversity_cap(
            ranked,
            AUTO_DRIVE_MIX_LIMIT,
            AUTO_MAX_PER_ARTIST,
        ))
    }

    async fn drive_mix_track_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = self.drive_mix_tracks(offline_only).await?;
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_only || offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn starred_track_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.starred = 1
                ORDER BY t.play_count DESC, t.updated_at DESC
                LIMIT 100
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT * FROM tracks
                WHERE starred = 1
                ORDER BY play_count DESC, updated_at DESC
                LIMIT 100
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_only || offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn shuffle_track_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.user_rating != 1
                ORDER BY RANDOM()
                LIMIT 50
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT * FROM tracks
                WHERE user_rating != 1
                ORDER BY RANDOM()
                LIMIT 50
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_only || offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn mood_radio_track_nodes(
        &self,
        mood: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        if !matches!(mood, "upbeat" | "chill" | "late_night") {
            return self.shuffle_track_nodes(offline_only).await;
        }

        let candidates = if offline_only {
            sqlx::query_as::<_, ScoredTrackRow>(
                r#"
                SELECT
                    t.*,
                    1 AS is_offline,
                    COALESCE(od.pinned, 0) AS is_pinned,
                    m.energy AS sonic_energy,
                    m.bpm AS sonic_bpm
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                LEFT JOIN track_sonic_meta m ON m.song_id = t.id
                WHERE t.user_rating NOT IN (1, 2)
                ORDER BY
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    t.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_MOOD_POOL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, ScoredTrackRow>(
                r#"
                SELECT
                    t.*,
                    CASE WHEN od.track_id IS NOT NULL THEN 1 ELSE 0 END AS is_offline,
                    COALESCE(od.pinned, 0) AS is_pinned,
                    m.energy AS sonic_energy,
                    m.bpm AS sonic_bpm
                FROM tracks t
                LEFT JOIN offline_downloads od ON od.track_id = t.id
                LEFT JOIN track_sonic_meta m ON m.song_id = t.id
                WHERE t.user_rating NOT IN (1, 2)
                ORDER BY
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    t.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_MOOD_POOL_LIMIT)
            .fetch_all(&self.pool)
            .await?
        };

        if candidates.is_empty() {
            return self.shuffle_track_nodes(offline_only).await;
        }

        let session_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mood_seed = hash_str_u64(session_seed, mood);

        let mut matching: Vec<(f64, LocalTrack)> = Vec::new();
        let mut all_scored: Vec<(f64, LocalTrack)> = Vec::with_capacity(candidates.len());

        for row in candidates {
            let (fit, total) = score_mood_candidate(&row, mood, mood_seed);
            if fit > 0.0 {
                matching.push((total, row.track));
            } else {
                all_scored.push((total, row.track));
            }
        }

        let mut selected_pool = if !matching.is_empty() {
            matching
        } else {
            all_scored
        };
        selected_pool.sort_by(|(sa, ta), (sb, tb)| {
            sb.total_cmp(sa).then_with(|| ta.id.cmp(&tb.id))
        });

        let ranked: Vec<LocalTrack> = selected_pool.into_iter().map(|(_, t)| t).collect();
        let mut tracks =
            apply_artist_diversity_cap(ranked, AUTO_MOOD_TRACK_LIMIT, AUTO_MAX_PER_ARTIST);
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_only || offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn genre_radio_track_nodes(
        &self,
        genre: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE LOWER(TRIM(COALESCE(t.genre, ''))) = LOWER(TRIM(?)) AND t.user_rating != 1
                ORDER BY t.starred DESC, RANDOM()
                LIMIT 50
                "#,
            )
            .bind(genre)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT * FROM tracks
                WHERE LOWER(TRIM(COALESCE(genre, ''))) = LOWER(TRIM(?)) AND user_rating != 1
                ORDER BY starred DESC, RANDOM()
                LIMIT 50
                "#,
            )
            .bind(genre)
            .fetch_all(&self.pool)
            .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_only || offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn recent_album_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let albums = if offline_only {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT DISTINCT a.*
                FROM albums a
                INNER JOIN tracks t ON t.album_id = a.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                ORDER BY COALESCE(a.created_at, '') DESC, a.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_RECENT_LIMIT as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT * FROM albums
                ORDER BY COALESCE(created_at, '') DESC, updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_RECENT_LIMIT as i64)
            .fetch_all(&self.pool)
            .await?
        };

        let art_map = self
            .cover_art_map_for(albums.iter().filter_map(|a| a.cover_art_id.as_deref()))
            .await?;
        let offline_albums = self.offline_album_set().await?;
        Ok(albums
            .into_iter()
            .map(|a| {
                let is_off = offline_only || offline_albums.contains(&a.id);
                AutoBrowseNode {
                    id: format!("album:{}", a.id),
                    title: a.name,
                    subtitle: Some(a.artist_name),
                    kind: AutoBrowseKind::Album,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: a
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: a.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: None,
                    sleeve_slug: None,
                }
            })
            .collect())
    }

    async fn recent_artist_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let artists = if offline_only {
            sqlx::query_as::<_, LocalArtist>(
                r#"
                SELECT DISTINCT ar.*
                FROM artists ar
                INNER JOIN tracks t ON t.artist_id = ar.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                ORDER BY ar.starred DESC, ar.updated_at DESC, ar.album_count DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_RECENT_LIMIT as i64)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalArtist>(
                r#"
                SELECT * FROM artists
                ORDER BY starred DESC, updated_at DESC, album_count DESC
                LIMIT ?
                "#,
            )
            .bind(AUTO_RECENT_LIMIT as i64)
            .fetch_all(&self.pool)
            .await?
        };

        let art_map = self
            .cover_art_map_for(artists.iter().filter_map(|ar| ar.cover_art_id.as_deref()))
            .await?;
        let offline_artists = self.offline_artist_set().await?;
        Ok(artists
            .into_iter()
            .map(|artist| {
                let is_off = offline_only || offline_artists.contains(&artist.id);
                AutoBrowseNode {
                    id: format!("artist:{}", artist.id),
                    title: artist.name,
                    subtitle: Some(format!("{} albums", artist.album_count)),
                    kind: AutoBrowseKind::Artist,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: artist
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: artist.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: None,
                    sleeve_slug: None,
                }
            })
            .collect())
    }

    async fn az_bucket_artists(
        &self,
        bucket_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let Some(&(_, _, start_ch, end_ch)) = AZ_BUCKETS.iter().find(|b| b.0 == bucket_id) else {
            return Ok(Vec::new());
        };

        let artists = if offline_only {
            sqlx::query_as::<_, LocalArtist>(
                r#"
                SELECT DISTINCT ar.*
                FROM artists ar
                INNER JOIN tracks t ON t.artist_id = ar.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalArtist>("SELECT * FROM artists")
                .fetch_all(&self.pool)
                .await?
        };

        let is_last_bucket = bucket_id == "az:u-z";
        // Filter into this A-Z bucket and sort by article-stripped, diacritic-folded sort key
        // BEFORE applying the 50-item cap so artists like "The Beatles" sort under "B" and are
        // never pushed past the limit by raw SQL "T..." ordering.
        let mut bucketed: Vec<(String, LocalArtist)> = artists
            .into_iter()
            .filter_map(|artist| {
                let sort_key = artist_sort_key(&artist.name);
                let first = sort_key
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or('#');
                let matches = if is_last_bucket {
                    (first >= start_ch && first <= end_ch) || !first.is_ascii_alphabetic()
                } else {
                    first >= start_ch && first <= end_ch
                };
                matches.then_some((sort_key, artist))
            })
            .collect();

        bucketed.sort_by(|(ka, a), (kb, b)| {
            ka.cmp(kb)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        bucketed.truncate(AUTO_BUCKET_ARTISTS_LIMIT);

        let art_map = self
            .cover_art_map_for(
                bucketed
                    .iter()
                    .filter_map(|(_, ar)| ar.cover_art_id.as_deref()),
            )
            .await?;
        let offline_artists = self.offline_artist_set().await?;
        let nodes = bucketed
            .into_iter()
            .map(|(_, artist)| {
                let is_off = offline_only || offline_artists.contains(&artist.id);
                AutoBrowseNode {
                    id: format!("artist:{}", artist.id),
                    title: artist.name,
                    subtitle: Some(format!("{} albums", artist.album_count)),
                    kind: AutoBrowseKind::Artist,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: artist
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: artist.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: None,
                    sleeve_slug: None,
                }
            })
            .collect();
        Ok(nodes)
    }

    async fn az_bucket_albums(
        &self,
        bucket_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let Some(&(_, _, start_ch, end_ch)) = AZ_ALBUM_BUCKETS.iter().find(|b| b.0 == bucket_id)
        else {
            return Ok(Vec::new());
        };

        let albums = if offline_only {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT DISTINCT a.*
                FROM albums a
                INNER JOIN tracks t ON t.album_id = a.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalAlbum>("SELECT * FROM albums")
                .fetch_all(&self.pool)
                .await?
        };

        let is_last_bucket = bucket_id == "az_album:u-z";
        let mut bucketed: Vec<(String, LocalAlbum)> = albums
            .into_iter()
            .filter_map(|album| {
                let sort_key = artist_sort_key(&album.name);
                let first = sort_key
                    .chars()
                    .next()
                    .map(|c| c.to_ascii_uppercase())
                    .unwrap_or('#');
                let matches = if is_last_bucket {
                    (first >= start_ch && first <= end_ch) || !first.is_ascii_alphabetic()
                } else {
                    first >= start_ch && first <= end_ch
                };
                matches.then_some((sort_key, album))
            })
            .collect();

        bucketed.sort_by(|(ka, a), (kb, b)| {
            ka.cmp(kb)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        bucketed.truncate(AUTO_BUCKET_ALBUMS_LIMIT);

        let art_map = self
            .cover_art_map_for(
                bucketed
                    .iter()
                    .filter_map(|(_, al)| al.cover_art_id.as_deref()),
            )
            .await?;
        let offline_albums = self.offline_album_set().await?;
        let nodes = bucketed
            .into_iter()
            .map(|(_, album)| {
                let is_off = offline_only || offline_albums.contains(&album.id);
                AutoBrowseNode {
                    id: format!("album:{}", album.id),
                    title: album.name,
                    subtitle: Some(album.artist_name),
                    kind: AutoBrowseKind::Album,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: album
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: album.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: None,
                    sleeve_slug: None,
                }
            })
            .collect();
        Ok(nodes)
    }

    async fn radio_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut nodes = Vec::new();

        let track_count: i64 = if offline_only {
            sqlx::query_scalar(
                "SELECT COUNT(1) FROM tracks t INNER JOIN offline_downloads od ON od.track_id = t.id WHERE t.user_rating != 1",
            )
            .fetch_one(&self.pool)
            .await?
        } else {
            sqlx::query_scalar("SELECT COUNT(1) FROM tracks WHERE user_rating != 1")
                .fetch_one(&self.pool)
                .await?
        };
        let has_offline_tracks: bool = if offline_only {
            track_count > 0
        } else {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(1) FROM offline_downloads")
                .fetch_one(&self.pool)
                .await?
                > 0
        };

        // --- Group 1: Quick Stations (Library Shuffle + Mood Stations) ---
        if track_count > 0 {
            nodes.push(AutoBrowseNode {
                id: AUTO_RADIO_SHUFFLE.to_string(),
                title: "Library Shuffle".to_string(),
                subtitle: Some(if has_offline_tracks {
                    "Instant mix · Offline ready".to_string()
                } else {
                    "Instant mix".to_string()
                }),
                kind: AutoBrowseKind::RadioSeed,
                playable: true,
                browsable: false,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: has_offline_tracks,
                is_pending_discovery: false,
                group_title: Some(GROUP_QUICK_STATIONS.to_string()),
                sleeve_slug: Some("shuffle".to_string()),
            });

            for (id, title, sub, sleeve) in [
                (
                    AUTO_RADIO_MOOD_UPBEAT,
                    "Upbeat",
                    "Bright, upbeat station",
                    "mood:upbeat",
                ),
                (
                    AUTO_RADIO_MOOD_CHILL,
                    "Chill",
                    "Laid-back station",
                    "mood:chill",
                ),
                (
                    AUTO_RADIO_MOOD_LATE_NIGHT,
                    "Late Night",
                    "After-hours station",
                    "late_night",
                ),
            ] {
                nodes.push(AutoBrowseNode {
                    id: id.to_string(),
                    title: title.to_string(),
                    subtitle: Some(sub.to_string()),
                    kind: AutoBrowseKind::RadioSeed,
                    playable: true,
                    browsable: false,
                    cover_art_id: None,
                    cover_art_local_path: None,
                    is_offline_ready: has_offline_tracks,
                    is_pending_discovery: false,
                    group_title: Some(GROUP_QUICK_STATIONS.to_string()),
                    sleeve_slug: Some(sleeve.to_string()),
                });
            }
        }

        // --- Group 2: Top 4 User Genre Radios ---
        let genres: Vec<(String, i64)> = if offline_only {
            sqlx::query_as(
                r#"
                SELECT TRIM(t.genre) AS g, COUNT(1) AS cnt
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.genre IS NOT NULL AND TRIM(t.genre) != '' AND t.user_rating != 1
                GROUP BY LOWER(TRIM(t.genre))
                ORDER BY cnt DESC
                LIMIT 4
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as(
                r#"
                SELECT TRIM(genre) AS g, COUNT(1) AS cnt
                FROM tracks
                WHERE genre IS NOT NULL AND TRIM(genre) != '' AND user_rating != 1
                GROUP BY LOWER(TRIM(genre))
                ORDER BY cnt DESC
                LIMIT 4
                "#,
            )
            .fetch_all(&self.pool)
            .await?
        };
        let offline_genres: HashSet<String> = if offline_only {
            HashSet::new()
        } else {
            sqlx::query_scalar::<_, String>(
                r#"
                SELECT DISTINCT LOWER(TRIM(t.genre))
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.genre IS NOT NULL AND TRIM(t.genre) != '' AND t.user_rating != 1
                "#,
            )
            .fetch_all(&self.pool)
            .await?
            .into_iter()
            .collect()
        };
        for (genre, cnt) in genres {
            if nodes.len() >= AUTO_RADIO_LIMIT {
                break;
            }
            let genre_offline = offline_only || offline_genres.contains(&genre.to_ascii_lowercase());
            nodes.push(AutoBrowseNode {
                id: format!("radio:genre:{genre}"),
                title: format!("{genre} Radio"),
                subtitle: Some(format!("{cnt} tracks")),
                kind: AutoBrowseKind::RadioSeed,
                playable: true,
                browsable: false,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: genre_offline,
                is_pending_discovery: false,
                group_title: Some(GROUP_GENRES.to_string()),
                sleeve_slug: Some(format!("genre:{genre}")),
            });
        }

        // --- Group 3: Artist Radio (top starred / largest artists) ---
        let artist_limit = AUTO_RADIO_LIMIT.saturating_sub(nodes.len()).min(8);
        if artist_limit > 0 {
            let artists = if offline_only {
                sqlx::query_as::<_, LocalArtist>(
                    r#"
                    SELECT DISTINCT ar.*
                    FROM artists ar
                    INNER JOIN tracks t ON t.artist_id = ar.id
                    INNER JOIN offline_downloads od ON od.track_id = t.id
                    ORDER BY ar.starred DESC, ar.album_count DESC, ar.name COLLATE NOCASE ASC
                    LIMIT ?
                    "#,
                )
                .bind(artist_limit as i64)
                .fetch_all(&self.pool)
                .await?
            } else {
                sqlx::query_as::<_, LocalArtist>(
                    r#"
                    SELECT * FROM artists
                    ORDER BY starred DESC, album_count DESC, name COLLATE NOCASE ASC
                    LIMIT ?
                    "#,
                )
                .bind(artist_limit as i64)
                .fetch_all(&self.pool)
                .await?
            };

            let art_map = self
                .cover_art_map_for(artists.iter().filter_map(|ar| ar.cover_art_id.as_deref()))
                .await?;
            let offline_artists = self.offline_artist_set().await?;
            for ar in artists {
                let is_off = offline_only || offline_artists.contains(&ar.id);
                nodes.push(AutoBrowseNode {
                    id: format!("radio:artist:{}", ar.id),
                    title: format!("{} Radio", ar.name),
                    subtitle: Some("Artist station".to_string()),
                    kind: AutoBrowseKind::RadioSeed,
                    playable: true,
                    browsable: false,
                    cover_art_local_path: ar
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: ar.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: Some(GROUP_ARTIST_RADIO.to_string()),
                    sleeve_slug: None,
                });
            }
        }

        Ok(nodes)
    }

    async fn pending_triage_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            let sql = format!(
                r#"
                SELECT t.*
                FROM discovery_tracks dt
                INNER JOIN tracks t ON t.id = dt.song_id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}
                ORDER BY dt.updated_at DESC
                LIMIT 25
                "#
            );
            sqlx::query_as::<_, LocalTrack>(&sql)
                .fetch_all(&self.pool)
                .await?
        } else {
            let sql = format!(
                r#"
                SELECT t.*
                FROM discovery_tracks dt
                INNER JOIN tracks t ON t.id = dt.song_id
                WHERE LOWER(dt.status) = 'pending' AND {NON_SEASONAL_DISCOVERY_DT_SQL}
                ORDER BY dt.updated_at DESC
                LIMIT 25
                "#
            );
            sqlx::query_as::<_, LocalTrack>(&sql)
                .fetch_all(&self.pool)
                .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;

        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn playlist_track_nodes(
        &self,
        playlist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM playlist_tracks pt
                INNER JOIN tracks t ON t.id = pt.track_id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE pt.playlist_id = ?
                ORDER BY pt.position ASC
                LIMIT 100
                "#,
            )
            .bind(playlist_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM playlist_tracks pt
                INNER JOIN tracks t ON t.id = pt.track_id
                WHERE pt.playlist_id = ?
                ORDER BY pt.position ASC
                LIMIT 100
                "#,
            )
            .bind(playlist_id)
            .fetch_all(&self.pool)
            .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn artist_album_nodes(
        &self,
        artist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let albums = if offline_only {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT DISTINCT a.*
                FROM albums a
                INNER JOIN tracks t ON t.album_id = a.id
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE a.artist_id = ?
                ORDER BY COALESCE(a.year, 0) DESC, a.name COLLATE NOCASE ASC
                LIMIT 50
                "#,
            )
            .bind(artist_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalAlbum>(
                r#"
                SELECT * FROM albums
                WHERE artist_id = ?
                ORDER BY COALESCE(year, 0) DESC, name COLLATE NOCASE ASC
                LIMIT 50
                "#,
            )
            .bind(artist_id)
            .fetch_all(&self.pool)
            .await?
        };
        let art_map = self
            .cover_art_map_for(albums.iter().filter_map(|a| a.cover_art_id.as_deref()))
            .await?;
        let offline_albums = self.offline_album_set().await?;
        Ok(albums
            .into_iter()
            .map(|a| {
                let is_off = offline_only || offline_albums.contains(&a.id);
                AutoBrowseNode {
                    id: format!("album:{}", a.id),
                    title: a.name,
                    subtitle: a.year.map(|y| y.to_string()).or(Some(a.artist_name)),
                    kind: AutoBrowseKind::Album,
                    playable: true,
                    browsable: true,
                    cover_art_local_path: a
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: a.cover_art_id,
                    is_offline_ready: is_off,
                    is_pending_discovery: false,
                    group_title: None,
                    sleeve_slug: None,
                }
            })
            .collect())
    }

    async fn album_track_nodes(
        &self,
        album_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.album_id = ?
                ORDER BY COALESCE(t.disc_number, 1) ASC, COALESCE(t.track_number, 0) ASC
                LIMIT 100
                "#,
            )
            .bind(album_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT * FROM tracks
                WHERE album_id = ?
                ORDER BY COALESCE(disc_number, 1) ASC, COALESCE(track_number, 0) ASC
                LIMIT 100
                "#,
            )
            .bind(album_id)
            .fetch_all(&self.pool)
            .await?
        };
        hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        let art_map = self
            .cover_art_map_for(tracks.iter().filter_map(|t| t.cover_art_id.as_deref()))
            .await?;
        let offline_set = self
            .offline_track_set_for(tracks.iter().map(|t| t.id.as_str()))
            .await?;
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    /// Sub-10ms pure local SQLite voice command resolver for Android Auto Assistant intents
    /// (e.g., `"Play Drive Mix"`, `"Play Noël mix"`, `"Play Daft Punk"`, `"Play Get Lucky"`).
    pub async fn voice_search(
        &self,
        raw_query: &str,
        offline_only: bool,
    ) -> CoreResult<Option<VoiceMatchResult>> {
        let start = Instant::now();
        let (prefix_stripped, suffix_stripped) = strip_voice_affixes(raw_query);
        let q_raw = normalize_match_text(&prefix_stripped);
        let q_stripped = normalize_match_text(&suffix_stripped);
        if q_raw.is_empty() && q_stripped.is_empty() {
            return Ok(None);
        }

        let mut query_variants = Vec::with_capacity(2);
        if !q_raw.is_empty() {
            query_variants.push(q_raw.as_str());
        }
        if !q_stripped.is_empty() && q_stripped != q_raw {
            query_variants.push(q_stripped.as_str());
        }

        // Rank candidate matches across Playlists, Artists, and Albums using exact & word-boundary
        // scoring so short playlist names (e.g. "Punk") never hijack longer queries ("Play Daft Punk").
        // Score tuple: (match_tier, kind_priority, sub_priority, coverage_bps)
        struct RankedCandidate {
            score: (u8, u8, u8, u32),
            kind: VoiceMatchKind,
            target_id: String,
            label: String,
            track_ids: Vec<String>,
        }

        let mut best: Option<RankedCandidate> = None;
        let consider = |best: &mut Option<RankedCandidate>, cand: RankedCandidate| {
            let replace = match best {
                Some(prev) => cand.score > prev.score,
                None => true,
            };
            if replace {
                *best = Some(cand);
            }
        };

        // 1. Playlists / Seasonal Packs / Moment Mixes
        let playlists = sqlx::query_as::<_, LocalPlaylist>("SELECT * FROM playlists")
            .fetch_all(&self.pool)
            .await?;
        for pl in playlists {
            let name_norm = normalize_match_text(&pl.name);
            let slug_norm = pl
                .slug
                .as_deref()
                .map(normalize_match_text)
                .unwrap_or_default();

            let mut best_match: Option<(u8, u32)> = None;
            for q in &query_variants {
                for target in [name_norm.as_str(), slug_norm.as_str()] {
                    if let Some(m) = score_voice_match(target, q) {
                        if best_match.is_none_or(|prev| m > prev) {
                            best_match = Some(m);
                        }
                    }
                }
            }

            if let Some((tier, coverage)) = best_match {
                let pl_sub_prio = match pl.kind.as_str() {
                    "seasonal" => 3,
                    "moment" => 2,
                    "discovery" => 1,
                    _ => 0,
                };
                // Playlists take slight priority on equal tier (e.g. seasonal mixes).
                let score = (tier, 3, pl_sub_prio, coverage);
                if best.as_ref().is_none_or(|b| score > b.score) {
                    let track_ids = self.playlist_track_ids(&pl.id, offline_only).await?;
                    if !track_ids.is_empty() {
                        consider(
                            &mut best,
                            RankedCandidate {
                                score,
                                kind: VoiceMatchKind::Playlist,
                                target_id: pl.id,
                                label: pl.name,
                                track_ids,
                            },
                        );
                    }
                }
            }
        }

        // 1b. Built-in virtual mixes ("Drive Mix", "Starred Favorites", "Library Shuffle", "Discovery Triage")
        let is_exact_playlist = best
            .as_ref()
            .is_some_and(|b| b.kind == VoiceMatchKind::Playlist && b.score.0 == 4);
        if !is_exact_playlist {
            if query_variants.iter().any(|q| *q == "drive" || *q == "drive mix") {
                let tracks = self.drive_mix_tracks(offline_only).await?;
                if !tracks.is_empty() {
                    consider(
                        &mut best,
                        RankedCandidate {
                            score: (4, 3, 2, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_FOR_YOU_DRIVE_MIX.to_string(),
                            label: "Drive Mix".to_string(),
                            track_ids: tracks.into_iter().map(|t| t.id).collect(),
                        },
                    );
                }
            } else if query_variants
                .iter()
                .any(|q| *q == "starred" || *q == "starred favorites" || *q == "favorites" || *q == "liked")
            {
                let nodes = self.starred_track_nodes(offline_only).await?;
                if !nodes.is_empty() {
                    consider(
                        &mut best,
                        RankedCandidate {
                            score: (4, 3, 2, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_PLAYLIST_STARRED.to_string(),
                            label: "Starred Favorites".to_string(),
                            track_ids: nodes
                                .into_iter()
                                .map(|n| n.id.trim_start_matches("track:").to_string())
                                .collect(),
                        },
                    );
                }
            } else if query_variants
                .iter()
                .any(|q| *q == "shuffle" || *q == "library shuffle")
            {
                let nodes = self.shuffle_track_nodes(offline_only).await?;
                if !nodes.is_empty() {
                    consider(
                        &mut best,
                        RankedCandidate {
                            score: (4, 3, 1, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_RADIO_SHUFFLE.to_string(),
                            label: "Library Shuffle".to_string(),
                            track_ids: nodes
                                .into_iter()
                                .map(|n| n.id.trim_start_matches("track:").to_string())
                                .collect(),
                        },
                    );
                }
            }
        }

        // Only scan Artists & Albums if we don't already have an unbeatable Tier-4 exact Playlist match.
        let have_exact_playlist = best
            .as_ref()
            .is_some_and(|b| b.kind == VoiceMatchKind::Playlist && b.score.0 == 4);

        if !have_exact_playlist {
            // 2. Artists
            let artists = sqlx::query_as::<_, LocalArtist>("SELECT * FROM artists")
                .fetch_all(&self.pool)
                .await?;
            for artist in artists {
                let artist_norm = normalize_match_text(&artist.name);
                let mut best_match: Option<(u8, u32)> = None;
                for q in &query_variants {
                    if let Some(m) = score_voice_match(&artist_norm, q) {
                        if best_match.is_none_or(|prev| m > prev) {
                            best_match = Some(m);
                        }
                    }
                }
                if let Some((tier, coverage)) = best_match {
                    let score = (tier, 2, 0, coverage);
                    if best.as_ref().is_none_or(|b| score > b.score) {
                        let track_ids = self.artist_track_ids(&artist.id, offline_only).await?;
                        if !track_ids.is_empty() {
                            consider(
                                &mut best,
                                RankedCandidate {
                                    score,
                                    kind: VoiceMatchKind::Artist,
                                    target_id: artist.id,
                                    label: artist.name,
                                    track_ids,
                                },
                            );
                        }
                    }
                }
            }

            // 3. Albums
            let have_exact_artist = best.as_ref().is_some_and(|b| b.score.0 == 4);
            if !have_exact_artist {
                let albums = sqlx::query_as::<_, LocalAlbum>("SELECT * FROM albums")
                    .fetch_all(&self.pool)
                    .await?;
                for album in albums {
                    let album_norm = normalize_match_text(&album.name);
                    let mut best_match: Option<(u8, u32)> = None;
                    for q in &query_variants {
                        if let Some(m) = score_voice_match(&album_norm, q) {
                            if best_match.is_none_or(|prev| m > prev) {
                                best_match = Some(m);
                            }
                        }
                    }
                    if let Some((tier, coverage)) = best_match {
                        let score = (tier, 1, 0, coverage);
                        if best.as_ref().is_none_or(|b| score > b.score) {
                            let track_ids = self.album_track_ids(&album.id, offline_only).await?;
                            if !track_ids.is_empty() {
                                consider(
                                    &mut best,
                                    RankedCandidate {
                                        score,
                                        kind: VoiceMatchKind::Album,
                                        target_id: album.id,
                                        label: album.name,
                                        track_ids,
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }

        if let Some(winner) = best {
            return Ok(Some(VoiceMatchResult {
                kind: winner.kind,
                target_id: winner.target_id,
                label: winner.label,
                track_ids: winner.track_ids,
                elapsed_ms: start.elapsed().as_millis() as u64,
            }));
        }

        // 4. FTS5 Track lookup
        let fts_source = if !suffix_stripped.is_empty() {
            suffix_stripped.as_str()
        } else {
            prefix_stripped.as_str()
        };
        if let Some(fts) = build_fts5_query(fts_source) {
            let tracks = if offline_only {
                sqlx::query_as::<_, LocalTrack>(
                    r#"
                    SELECT t.*
                    FROM tracks_fts
                    INNER JOIN tracks t ON t.rowid = tracks_fts.rowid
                    INNER JOIN offline_downloads od ON od.track_id = t.id
                    WHERE tracks_fts MATCH ?
                    ORDER BY bm25(tracks_fts, 10.0, 6.0, 3.0, 1.0) ASC
                    LIMIT 25
                    "#,
                )
                .bind(&fts)
                .fetch_all(&self.pool)
                .await?
            } else {
                sqlx::query_as::<_, LocalTrack>(
                    r#"
                    SELECT t.*
                    FROM tracks_fts
                    INNER JOIN tracks t ON t.rowid = tracks_fts.rowid
                    WHERE tracks_fts MATCH ?
                    ORDER BY bm25(tracks_fts, 10.0, 6.0, 3.0, 1.0) ASC
                    LIMIT 25
                    "#,
                )
                .bind(&fts)
                .fetch_all(&self.pool)
                .await?
            };

            if let Some(first) = tracks.first() {
                return Ok(Some(VoiceMatchResult {
                    kind: VoiceMatchKind::Track,
                    target_id: first.id.clone(),
                    label: format!("{} - {}", first.artist_name, first.title),
                    track_ids: tracks.into_iter().map(|t| t.id).collect(),
                    elapsed_ms: start.elapsed().as_millis() as u64,
                }));
            }
        }

        Ok(None)
    }

    pub async fn save_resumption_session(
        &self,
        session: &PersistedPlaybackSession,
    ) -> CoreResult<()> {
        save_playback_session(&self.pool, session).await
    }

    pub async fn load_resumption_session(&self) -> CoreResult<Option<PersistedPlaybackSession>> {
        load_playback_session(&self.pool).await
    }

    async fn playlist_track_ids(
        &self,
        playlist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let ids = if offline_only {
            sqlx::query_scalar(
                r#"
                SELECT pt.track_id
                FROM playlist_tracks pt
                INNER JOIN offline_downloads od ON od.track_id = pt.track_id
                WHERE pt.playlist_id = ?
                ORDER BY pt.position ASC
                "#,
            )
            .bind(playlist_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT track_id FROM playlist_tracks WHERE playlist_id = ? ORDER BY position ASC",
            )
            .bind(playlist_id)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(ids)
    }

    async fn artist_track_ids(
        &self,
        artist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let ids = if offline_only {
            sqlx::query_scalar(
                r#"
                SELECT t.id FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.artist_id = ?
                ORDER BY t.starred DESC, t.play_count DESC
                LIMIT 50
                "#,
            )
            .bind(artist_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                r#"
                SELECT id FROM tracks
                WHERE artist_id = ?
                ORDER BY starred DESC, play_count DESC
                LIMIT 50
                "#,
            )
            .bind(artist_id)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(ids)
    }

    async fn album_track_ids(
        &self,
        album_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let ids = if offline_only {
            sqlx::query_scalar(
                r#"
                SELECT t.id FROM tracks t
                INNER JOIN offline_downloads od ON od.track_id = t.id
                WHERE t.album_id = ?
                ORDER BY COALESCE(t.disc_number, 1), COALESCE(t.track_number, 0)
                LIMIT 100
                "#,
            )
            .bind(album_id)
            .fetch_all(&self.pool)
            .await?
        } else {
            sqlx::query_scalar(
                r#"
                SELECT id FROM tracks
                WHERE album_id = ?
                ORDER BY COALESCE(disc_number, 1), COALESCE(track_number, 0)
                LIMIT 100
                "#,
            )
            .bind(album_id)
            .fetch_all(&self.pool)
            .await?
        };
        Ok(ids)
    }

    async fn cover_art_map_for<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> CoreResult<HashMap<String, String>> {
        let mut unique: Vec<&'a str> = Vec::new();
        let mut seen: HashSet<&'a str> = HashSet::new();
        for id in ids {
            if !id.is_empty() && seen.insert(id) {
                unique.push(id);
            }
        }
        if unique.is_empty() {
            return Ok(HashMap::new());
        }

        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT cover_art_id, local_path FROM cover_art_cache WHERE cover_art_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in &unique {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        let rows: Vec<(String, String)> = qb.build_query_as().fetch_all(&self.pool).await?;

        let mut map = HashMap::with_capacity(rows.len());
        for (id, path) in rows {
            let is_file = tokio::fs::metadata(&path)
                .await
                .map(|m| m.is_file())
                .unwrap_or(false);
            if is_file {
                map.insert(id, path);
            }
        }
        Ok(map)
    }

    async fn offline_track_set_for<'a>(
        &self,
        track_ids: impl IntoIterator<Item = &'a str>,
    ) -> CoreResult<HashSet<String>> {
        let mut unique: Vec<&'a str> = Vec::new();
        let mut seen: HashSet<&'a str> = HashSet::new();
        for id in track_ids {
            if seen.insert(id) {
                unique.push(id);
            }
        }
        if unique.is_empty() {
            return Ok(HashSet::new());
        }
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT track_id FROM offline_downloads WHERE track_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in &unique {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        let ids: Vec<String> = qb.build_query_scalar().fetch_all(&self.pool).await?;
        Ok(ids.into_iter().collect())
    }

    async fn offline_playlist_set(&self) -> CoreResult<HashSet<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT DISTINCT pt.playlist_id
            FROM playlist_tracks pt
            INNER JOIN offline_downloads od ON od.track_id = pt.track_id
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(ids.into_iter().collect())
    }

    async fn offline_album_set(&self) -> CoreResult<HashSet<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT DISTINCT t.album_id
            FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            WHERE t.album_id IS NOT NULL
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(ids.into_iter().collect())
    }

    async fn offline_artist_set(&self) -> CoreResult<HashSet<String>> {
        let ids: Vec<String> = sqlx::query_scalar(
            r#"
            SELECT DISTINCT t.artist_id
            FROM tracks t
            INNER JOIN offline_downloads od ON od.track_id = t.id
            WHERE t.artist_id IS NOT NULL
            "#,
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(ids.into_iter().collect())
    }
}

#[derive(sqlx::FromRow)]
struct ScoredTrackRow {
    #[sqlx(flatten)]
    track: LocalTrack,
    is_offline: i64,
    is_pinned: i64,
    sonic_energy: Option<f64>,
    sonic_bpm: Option<f64>,
}

fn allocate_for_you_slots(
    want_right_now: usize,
    want_daily: usize,
    want_discover: usize,
    want_continue: usize,
    total_limit: usize,
) -> (usize, usize, usize, usize) {
    if want_right_now + want_daily + want_discover + want_continue <= total_limit {
        return (want_right_now, want_daily, want_discover, want_continue);
    }

    let mut rem = total_limit;
    let mut rn = want_right_now.min(5).min(rem);
    rem -= rn;
    let mut dm = want_daily.min(4).min(rem);
    rem -= dm;
    let mut disc = want_discover.min(4).min(rem);
    rem -= disc;
    let mut cont = want_continue.min(3).min(rem);
    rem -= cont;

    if rem > 0 {
        let extra_dm = want_daily.min(6).saturating_sub(dm).min(rem);
        dm += extra_dm;
        rem -= extra_dm;
    }
    if rem > 0 {
        let extra_rn = want_right_now.saturating_sub(rn).min(rem);
        rn += extra_rn;
        rem -= extra_rn;
    }
    if rem > 0 {
        let extra_disc = want_discover.saturating_sub(disc).min(rem);
        disc += extra_disc;
        rem -= extra_disc;
    }
    if rem > 0 {
        let extra_cont = want_continue.saturating_sub(cont).min(rem);
        cont += extra_cont;
        rem -= extra_cont;
    }
    if rem > 0 {
        let extra_dm = want_daily.saturating_sub(dm).min(rem);
        dm += extra_dm;
    }

    (rn, dm, disc, cont)
}

fn is_daily_mix_playlist(pl: &LocalPlaylist, sleeve: Option<&str>) -> bool {
    pl.slug
        .as_deref()
        .is_some_and(shared::recommendation::is_taste_island_slug)
        || sleeve.is_some_and(|s| s.starts_with("taste_island_"))
}

fn daily_mix_sort_key(pl: &LocalPlaylist, sleeve: Option<&str>) -> (u8, u8) {
    let raw = sleeve.or(pl.slug.as_deref()).unwrap_or("");
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(ord) = lower
        .strip_prefix("taste_island_core_")
        .and_then(|s| s.parse::<u8>().ok())
    {
        return (0, ord);
    }
    if lower.starts_with("taste_island_specialty_") {
        let sub = match lower.as_str() {
            "taste_island_specialty_musical" => 1,
            "taste_island_specialty_holiday" => 2,
            "taste_island_specialty_kids" => 3,
            _ => 9,
        };
        return (1, sub);
    }
    (2, 0)
}

fn score_drive_candidate(row: &ScoredTrackRow, day_seed: u64, prefer_offline: bool) -> f64 {
    let valid_energy = row.sonic_energy.filter(|e| e.is_finite());
    let valid_bpm = row
        .sonic_bpm
        .and_then(|b| shared::bpm::sanitize_bpm(b as f32).map(f64::from));
    let valid_rg = row
        .track
        .rg_track_gain
        .map(f64::from)
        .filter(|g| g.is_finite());
    let has_sonic = valid_energy.is_some() || valid_bpm.is_some();

    let fit_score = if has_sonic {
        let mut s = 0.0;
        if let Some(energy) = valid_energy {
            if (0.45..=0.95).contains(&energy) {
                let peak = 1.0 - ((energy - 0.72).abs() / 0.27).min(1.0);
                s += 1.6 + 0.4 * peak;
            } else if energy > 0.95 {
                s += 1.1;
            } else if energy >= 0.30 {
                s += 0.2;
            } else {
                s -= 2.2;
            }
        }
        if let Some(bpm) = valid_bpm {
            if (95.0..=145.0).contains(&bpm) {
                let peak = 1.0 - ((bpm - 118.0).abs() / 27.0).min(1.0);
                s += 0.9 + 0.3 * peak;
            } else if (80.0..95.0).contains(&bpm) || (145.0..=165.0).contains(&bpm) {
                s += 0.35;
            } else if bpm < 80.0 {
                s -= 1.0;
            } else {
                s -= 0.1;
            }
        }
        s
    } else if let Some(rg) = valid_rg {
        if rg > -2.5 {
            -1.5
        } else if rg <= -5.5 {
            1.2
        } else {
            0.4
        }
    } else {
        0.0
    };

    let offline_boost = if prefer_offline && row.is_offline != 0 {
        0.85 + if row.is_pinned != 0 { 0.15 } else { 0.0 }
    } else {
        0.0
    };

    let star_boost = if row.track.starred { 0.75 } else { 0.0 };
    let rating_boost = match row.track.user_rating {
        5 => 0.55,
        4 => 0.35,
        3 => 0.10,
        _ => 0.0,
    };
    let play_boost = if row.track.play_count > 0 {
        ((row.track.play_count as f64).ln_1p() * 0.22).min(0.85)
    } else {
        0.0
    };
    let daily_jitter = deterministic_unit_hash(day_seed, &row.track.id) * 0.40;

    let total = fit_score + offline_boost + star_boost + rating_boost + play_boost + daily_jitter;
    if total.is_finite() { total } else { 0.0 }
}

fn score_mood_candidate(row: &ScoredTrackRow, mood: &str, mood_seed: u64) -> (f64, f64) {
    let genre_matches = mood_genre_matches(row.track.genre.as_deref(), mood);
    let valid_energy = row.sonic_energy.filter(|e| e.is_finite());
    let valid_bpm = row
        .sonic_bpm
        .and_then(|b| shared::bpm::sanitize_bpm(b as f32).map(f64::from));
    let valid_rg = row
        .track
        .rg_track_gain
        .map(f64::from)
        .filter(|g| g.is_finite());
    let has_sonic = valid_energy.is_some() || valid_bpm.is_some();

    let mut fit = if has_sonic {
        let mut s = 0.0;
        match mood {
            "upbeat" => {
                if let Some(e) = valid_energy {
                    if e >= 0.62 {
                        s += 2.2 + (e - 0.62).min(1.0) * 2.0;
                    } else {
                        s -= 2.2 + (0.62 - e).min(1.0) * 2.5;
                    }
                }
                if let Some(bpm) = valid_bpm {
                    if bpm >= 110.0 {
                        s += 1.4 + ((bpm - 110.0).min(45.0) / 45.0) * 0.6;
                    } else {
                        s -= 1.4;
                    }
                }
            }
            "chill" => {
                if let Some(e) = valid_energy {
                    if e <= 0.50 {
                        s += 2.2 + (0.50 - e).min(1.0) * 2.0;
                    } else {
                        s -= 2.2 + (e - 0.50).min(1.0) * 2.5;
                    }
                }
                if let Some(bpm) = valid_bpm {
                    if bpm <= 112.0 {
                        s += 1.4 + ((112.0 - bpm).clamp(0.0, 45.0) / 45.0) * 0.6;
                    } else {
                        s -= 1.4;
                    }
                }
            }
            "late_night" => {
                if let Some(e) = valid_energy {
                    if (0.22..=0.62).contains(&e) {
                        let peak = 1.0 - ((e - 0.42).abs() / 0.20).min(1.0);
                        s += 2.3 + 0.6 * peak;
                    } else if e < 0.22 {
                        s -= 1.8;
                    } else {
                        s -= 2.4 + (e - 0.62).min(1.0) * 2.5;
                    }
                }
                if let Some(bpm) = valid_bpm {
                    if (75.0..=118.0).contains(&bpm) {
                        let peak = 1.0 - ((bpm - 96.5).abs() / 21.5).min(1.0);
                        s += 1.5 + 0.5 * peak;
                    } else {
                        s -= 1.5;
                    }
                }
            }
            _ => {}
        }
        s
    } else if let Some(rg) = valid_rg {
        match mood {
            "upbeat" => {
                if rg <= -6.0 {
                    2.4 + ((-6.0 - rg).min(6.0) / 6.0) * 0.8
                } else {
                    -2.2
                }
            }
            "chill" => {
                if rg >= -5.0 {
                    2.4 + ((rg + 5.0).min(6.0) / 6.0) * 0.8
                } else {
                    -2.2
                }
            }
            "late_night" => {
                if (-7.5..=-2.5).contains(&rg) {
                    let peak = 1.0 - ((rg + 5.0).abs() / 2.5).min(1.0);
                    2.5 + 0.7 * peak
                } else {
                    -2.2
                }
            }
            _ => 0.0,
        }
    } else if genre_matches {
        2.0
    } else {
        0.0
    };

    if genre_matches && (has_sonic || valid_rg.is_some()) {
        fit += 0.55;
    }

    let star_boost = if row.track.starred { 0.45 } else { 0.0 };
    let rating_boost = match row.track.user_rating {
        5 => 0.35,
        4 => 0.20,
        3 => 0.05,
        _ => 0.0,
    };
    let jitter = deterministic_unit_hash(mood_seed, &row.track.id) * 0.40;
    let safe_fit = if fit.is_finite() { fit } else { 0.0 };
    let total = safe_fit + star_boost + rating_boost + jitter;
    let safe_total = if total.is_finite() { total } else { 0.0 };
    (safe_fit, safe_total)
}

fn mood_genre_matches(genre: Option<&str>, mood: &str) -> bool {
    let Some(raw) = genre else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    let keywords: &[&str] = match mood {
        "upbeat" => &[
            "pop", "dance", "electro", "funk", "disco", "house", "hip", "rock", "punk",
        ],
        "chill" => &[
            "ambient", "chill", "lo-fi", "lofi", "jazz", "soul", "acoustic", "folk", "downtempo",
        ],
        "late_night" => &[
            "synth", "electro", "ambient", "trip", "jazz", "r&b", "soul", "indie", "dream",
        ],
        _ => &[],
    };
    keywords.iter().any(|kw| lower.contains(kw))
}

fn apply_artist_diversity_cap(
    ranked: Vec<LocalTrack>,
    limit: usize,
    max_per_artist: usize,
) -> Vec<LocalTrack> {
    if limit == 0 || ranked.is_empty() {
        return Vec::new();
    }
    let mut selected = Vec::with_capacity(limit.min(ranked.len()));
    let mut overflow = Vec::new();
    let mut counts: HashMap<String, usize> = HashMap::new();

    for track in ranked {
        let mut artist_key = normalize_match_text(&track.artist_name);
        if artist_key.is_empty() {
            artist_key = track
                .artist_id
                .clone()
                .unwrap_or_else(|| format!("track:{}", track.id));
        }
        let count = counts.entry(artist_key).or_insert(0);
        if *count < max_per_artist && selected.len() < limit {
            *count += 1;
            selected.push(track);
        } else {
            overflow.push(track);
        }
    }

    if selected.len() < limit {
        for track in overflow {
            if selected.len() >= limit {
                break;
            }
            selected.push(track);
        }
    }
    selected
}

fn hash_str_u64(seed: u64, value: &str) -> u64 {
    let mut h = seed ^ 0xcbf2_9ce4_8422_2325u64;
    for byte in value.as_bytes() {
        h ^= u64::from(*byte);
        h = h.wrapping_mul(0x0000_0100_0000_01b3u64);
    }
    // SplitMix64 finalizer for uniform bit distribution.
    h ^= h >> 30;
    h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9u64);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94d0_49bb_1331_11ebu64);
    h ^ (h >> 31)
}

fn deterministic_unit_hash(seed: u64, value: &str) -> f64 {
    let bits = hash_str_u64(seed, value) >> 11;
    (bits as f64) * (1.0 / ((1u64 << 53) as f64))
}

fn resolve_playlist_sleeve_slug(pl: &LocalPlaylist) -> Option<String> {
    if let Some(raw) = pl.slug.as_deref() {
        let norm = normalize_sleeve_slug(raw);
        if !norm.is_empty() {
            return Some(norm);
        }
    }
    let lower = fold_diacritics_ascii(&pl.name);
    let lower_trimmed = lower.trim();
    match lower_trimmed {
        "daily mix 1" => return Some("taste_island_core_1".to_string()),
        "daily mix 2" => return Some("taste_island_core_2".to_string()),
        "daily mix 3" => return Some("taste_island_core_3".to_string()),
        "daily mix 4" => return Some("taste_island_core_4".to_string()),
        "daily mix 5" => return Some("taste_island_core_5".to_string()),
        "daily mix 6" => return Some("taste_island_core_6".to_string()),
        "musicals & showtunes" => return Some("taste_island_specialty_musical".to_string()),
        "holiday & christmas" => return Some("taste_island_specialty_holiday".to_string()),
        "kids & family" => return Some("taste_island_specialty_kids".to_string()),
        _ => {}
    }
    if lower.contains("drive") {
        Some("drive".to_string())
    } else if lower.contains("weekly radar")
        || lower.contains("fresh picks")
        || lower.contains("balanced")
    {
        Some("weekly_radar".to_string())
    } else if lower.contains("comfort") || lower.contains("conservative") {
        Some("comfort".to_string())
    } else if lower.contains("deep cuts") || lower.contains("adventurous") {
        Some("deep_cuts".to_string())
    } else if lower.contains("noel") || lower.contains("christmas") || lower.contains("winter holiday") {
        Some("winter_holiday".to_string())
    } else if lower.contains("new year") || lower.contains("nye") {
        Some("new_years_eve".to_string())
    } else if lower.contains("cozy winter") {
        Some("cozy_winter".to_string())
    } else if lower.contains("lunar") {
        Some("lunar_new_year".to_string())
    } else if lower.contains("valentine") {
        Some("valentines".to_string())
    } else if lower.contains("carnival") {
        Some("carnival".to_string())
    } else if lower.contains("celtic") {
        Some("celtic_spring".to_string())
    } else if lower.contains("solstice") {
        Some("summer_solstice".to_string())
    } else if lower.contains("late summer") {
        Some("late_summer_reset".to_string())
    } else if lower.contains("halloween") {
        Some("halloween".to_string())
    } else if lower.contains("spring") {
        Some("spring".to_string())
    } else if lower.contains("summer") {
        Some("summer".to_string())
    } else if lower.contains("autumn") || lower.contains("fall") {
        Some("autumn".to_string())
    } else if lower.contains("rainy") {
        Some("rainy_day".to_string())
    } else if lower.contains("snow") {
        Some("snow_day".to_string())
    } else if lower.contains("storm") {
        Some("storm_night".to_string())
    } else if lower.contains("sunny") {
        Some("sunny_day".to_string())
    } else if lower.contains("evening") || lower.contains("unwind") {
        Some("evening_unwind".to_string())
    } else if lower.contains("friday") || lower.contains("weekend warmup") {
        Some("friday_night".to_string())
    } else if lower.contains("sunday") {
        Some("sunday_morning".to_string())
    } else if lower.contains("morning") {
        Some("morning".to_string())
    } else if lower.contains("focus") {
        Some("focus".to_string())
    } else if lower.contains("dinner") {
        Some("dinner_groove".to_string())
    } else if lower.contains("late night") {
        Some("late_night".to_string())
    } else if lower.contains("forgotten") {
        Some("forgotten_gems".to_string())
    } else if lower.contains("fresh") {
        Some("fresh_arrivals".to_string())
    } else if lower.contains("80s") {
        Some("decade_80s".to_string())
    } else if lower.contains("90s") {
        Some("decade_90s".to_string())
    } else if lower.contains("2000s") || lower.contains("00s") {
        Some("decade_2000s".to_string())
    } else if pl.kind == "discovery" || pl.kind == "rolling" {
        Some("weekly_radar".to_string())
    } else if pl.kind == "seasonal" || pl.kind == "moment" {
        Some("fallback".to_string())
    } else {
        None
    }
}

fn normalize_sleeve_slug(raw: &str) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if let Some(rest) = trimmed.strip_prefix("mix.taste_island.") {
        return format!("taste_island_{}", rest.replace(['.', '-'], "_"));
    }
    let stripped = trimmed
        .strip_prefix("mix.seasonal.")
        .or_else(|| trimmed.strip_prefix("mix.moment."))
        .or_else(|| trimmed.strip_prefix("mix.rolling."))
        .or_else(|| trimmed.strip_prefix("mix.custom."))
        .unwrap_or(&trimmed);
    let normalized = stripped.replace('-', "_");
    match normalized.as_str() {
        "drive_mix" => "drive".to_string(),
        "balanced" => "weekly_radar".to_string(),
        "conservative" => "comfort".to_string(),
        "adventurous" => "deep_cuts".to_string(),
        "noel" | "christmas" => "winter_holiday".to_string(),
        _ => normalized,
    }
}

fn format_for_you_subtitle(
    pl: &LocalPlaylist,
    sleeve: Option<&str>,
    offline_ready: bool,
) -> String {
    let count = pl.song_count;
    let track_word = if count == 1 { "track" } else { "tracks" };
    if sleeve == Some("drive") {
        return if offline_ready {
            format!("Offline-first · {count} {track_word}")
        } else {
            format!("Car mix · {count} {track_word}")
        };
    }
    match pl.kind.as_str() {
        "seasonal" => {
            if offline_ready {
                format!("Seasonal · Offline · {count} {track_word}")
            } else {
                format!("Seasonal · {count} {track_word}")
            }
        }
        "discovery" | "rolling" => {
            if offline_ready {
                format!("Offline · {count} Discovery picks")
            } else {
                format!("{count} Discovery picks")
            }
        }
        _ => {
            if offline_ready {
                format!("Offline · {count} {track_word}")
            } else {
                format!("{count} {track_word}")
            }
        }
    }
}

fn folder_node(
    id: &str,
    title: &str,
    subtitle: Option<String>,
    kind: AutoBrowseKind,
) -> AutoBrowseNode {
    AutoBrowseNode {
        id: id.to_string(),
        title: title.to_string(),
        subtitle,
        kind,
        playable: false,
        browsable: true,
        cover_art_id: None,
        cover_art_local_path: None,
        is_offline_ready: false,
        is_pending_discovery: false,
        group_title: None,
        sleeve_slug: None,
    }
}

fn track_to_node(
    track: LocalTrack,
    art_map: &HashMap<String, String>,
    is_offline_ready: bool,
) -> AutoBrowseNode {
    AutoBrowseNode {
        id: format!("track:{}", track.id),
        title: track.title,
        subtitle: Some(track.artist_name),
        kind: AutoBrowseKind::Track,
        playable: true,
        browsable: false,
        cover_art_local_path: track
            .cover_art_id
            .as_deref()
            .and_then(|cid| art_map.get(cid))
            .cloned(),
        cover_art_id: track.cover_art_id,
        is_offline_ready,
        is_pending_discovery: track.is_discovery,
        group_title: None,
        sleeve_slug: None,
    }
}

fn artist_sort_key(name: &str) -> String {
    let trimmed = name.trim();
    let stripped = if trimmed
        .get(..4)
        .is_some_and(|p| p.eq_ignore_ascii_case("the "))
    {
        trimmed[4..].trim_start()
    } else {
        trimmed
    };
    fold_diacritics_ascii(stripped)
}

/// Returns `(prefix_stripped, prefix_and_suffix_stripped)` so both exact names like `"Drive Mix"`
/// and spoken intents like `"Play Noël mix"` rank accurately.
fn strip_voice_affixes(raw: &str) -> (String, String) {
    let mut s = raw.trim().to_string();
    let lower = s.to_ascii_lowercase();
    for prefix in [
        "play some ",
        "play the ",
        "play my ",
        "play ",
        "listen to ",
        "put on ",
        "joue ",
        "lance ",
        "mets ",
    ] {
        if lower.starts_with(prefix) {
            s = s[prefix.len()..].trim().to_string();
            break;
        }
    }

    let mut stripped = s.clone();
    let lower2 = stripped.to_ascii_lowercase();
    for suffix in [" playlist", " radio", " mix"] {
        if lower2.ends_with(suffix) {
            stripped = stripped[..stripped.len() - suffix.len()].trim().to_string();
            break;
        }
    }

    (s, stripped)
}

/// Scores how well `candidate` matches `query` (both already normalized via `normalize_match_text`).
/// Returns `Some((tier, coverage_bps))` where higher tiers represent stronger matches:
/// - Tier 4: exact normalized match
/// - Tier 3: candidate starts with query on a word boundary
/// - Tier 2: candidate contains query as a contiguous word-bounded phrase, or contains every query word
/// - Tier 1: every query token is a word-prefix of some word in candidate (query length >= 3)
fn score_voice_match(candidate: &str, query: &str) -> Option<(u8, u32)> {
    if candidate.is_empty() || query.is_empty() {
        return None;
    }

    let coverage = ((query.len() as u64 * 10_000) / candidate.len().max(1) as u64).min(10_000) as u32;

    if candidate == query {
        return Some((4, 10_000));
    }

    if let Some(rest) = candidate.strip_prefix(query) {
        if rest.is_empty() || rest.starts_with(' ') {
            return Some((3, coverage));
        }
    }

    let cand_words: Vec<&str> = candidate.split_whitespace().collect();
    let query_words: Vec<&str> = query.split_whitespace().collect();
    if query_words.is_empty() {
        return None;
    }

    // Contiguous whole-word sequence match inside candidate
    if cand_words.len() >= query_words.len()
        && cand_words
            .windows(query_words.len())
            .any(|w| w == query_words.as_slice())
    {
        return Some((2, coverage));
    }

    // All query words appear as whole words in candidate (in any order)
    if query_words
        .iter()
        .all(|qw| cand_words.iter().any(|cw| cw == qw))
    {
        return Some((2, coverage.saturating_sub(1)));
    }

    // Prefix match on words (require at least 3 chars in query to avoid noisy 1-2 char matches)
    if query.len() >= 3
        && query_words
            .iter()
            .all(|qw| cand_words.iter().any(|cw| cw.starts_with(qw)))
    {
        return Some((1, coverage));
    }

    None
}

/// Normalizes text for voice & slug matching: folds diacritics/ligatures, converts `_`, `-`, and
/// punctuation into spaces, and collapses consecutive whitespace.
fn normalize_match_text(input: &str) -> String {
    let folded = fold_diacritics_ascii(input);
    let mut out = String::with_capacity(folded.len());
    let mut prev_space = true;
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            out.push(ch);
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim_end().to_string()
}

/// Unicode-aware Latin diacritic & ligature folder (handles precomposed characters, `œ/æ/ß`,
/// and strips NFD combining diacritical marks so `"Noël"`, `"Noe\u{0308}l"`, and `"Édith"` all fold cleanly).
fn fold_diacritics_ascii(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        // Skip Unicode combining diacritical marks (NFD decomposition).
        if matches!(
            ch,
            '\u{0300}'..='\u{036F}'
                | '\u{1AB0}'..='\u{1AFF}'
                | '\u{1DC0}'..='\u{1DFF}'
                | '\u{20D0}'..='\u{20FF}'
                | '\u{FE20}'..='\u{FE2F}'
        ) {
            continue;
        }
        match ch {
            'œ' | 'Œ' => out.push_str("oe"),
            'æ' | 'Æ' => out.push_str("ae"),
            'ß' | 'ẞ' => out.push_str("ss"),
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą'
            | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' | 'Ā' | 'Ă' | 'Ą' => out.push('a'),
            'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' | 'Ç' | 'Ć' | 'Ĉ' | 'Ċ' | 'Č' => out.push('c'),
            'ď' | 'đ' | 'Ď' | 'Đ' => out.push('d'),
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě'
            | 'È' | 'É' | 'Ê' | 'Ë' | 'Ē' | 'Ĕ' | 'Ė' | 'Ę' | 'Ě' => out.push('e'),
            'ğ' | 'ĝ' | 'ġ' | 'ģ' | 'Ğ' | 'Ĝ' | 'Ġ' | 'Ģ' => out.push('g'),
            'ì' | 'í' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı'
            | 'Ì' | 'Í' | 'Î' | 'Ï' | 'Ĩ' | 'Ī' | 'Ĭ' | 'Į' | 'İ' => out.push('i'),
            'ł' | 'ĺ' | 'ļ' | 'ľ' | 'Ł' | 'Ĺ' | 'Ļ' | 'Ľ' => out.push('l'),
            'ñ' | 'ń' | 'ņ' | 'ň' | 'Ñ' | 'Ń' | 'Ņ' | 'Ň' => out.push('n'),
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő'
            | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' | 'Ō' | 'Ŏ' | 'Ő' => out.push('o'),
            'ŕ' | 'ŗ' | 'ř' | 'Ŕ' | 'Ŗ' | 'Ř' => out.push('r'),
            'ś' | 'ŝ' | 'ş' | 'š' | 'Ś' | 'Ŝ' | 'Ş' | 'Š' => out.push('s'),
            'ţ' | 'ť' | 'ŧ' | 'Ţ' | 'Ť' | 'Ŧ' => out.push('t'),
            'ù' | 'ú' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ű' | 'ų'
            | 'Ù' | 'Ú' | 'Û' | 'Ü' | 'Ũ' | 'Ū' | 'Ŭ' | 'Ů' | 'Ű' | 'Ų' => out.push('u'),
            'ý' | 'ÿ' | 'ŷ' | 'Ý' | 'Ÿ' | 'Ŷ' => out.push('y'),
            'ź' | 'ż' | 'ž' | 'Ź' | 'Ż' | 'Ž' => out.push('z'),
            other => {
                for lc in other.to_lowercase() {
                    out.push(lc);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{open_pool, upsert_track};
    use tempfile::TempDir;

    fn sample_track(id: &str, artist: &str, rg: Option<f32>, genre: Option<&str>) -> LocalTrack {
        LocalTrack {
            id: id.into(),
            title: format!("Title {id}"),
            artist_id: Some(format!("ar-{artist}")),
            artist_name: artist.into(),
            album_id: Some("al-1".into()),
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 210,
            year: Some(2024),
            genre: genre.map(ToString::to_string),
            bit_rate: Some(320),
            suffix: Some("flac".into()),
            content_type: Some("audio/flac".into()),
            size_bytes: Some(5_000_000),
            cover_art_id: None,
            path: None,
            starred: false,
            user_rating: 4,
            play_count: 5,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            created_at: None,
            rg_track_gain: rg,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 1_700_000_000,
        }
    }

    #[test]
    fn zero_bpm_falls_back_to_rg_and_genre_and_non_finite_never_ranks_first() {
        // 1. sonic_bpm = Some(0.0) with sonic_energy = None must fall back to rg_track_gain
        let punchy_zero_bpm = ScoredTrackRow {
            track: sample_track("t-punchy", "Artist A", Some(-8.0), Some("Electronic")),
            is_offline: 0,
            is_pinned: 0,
            sonic_energy: None,
            sonic_bpm: Some(0.0),
        };
        let quiet_zero_bpm = ScoredTrackRow {
            track: sample_track("t-quiet", "Artist B", Some(-0.5), Some("Classical")),
            is_offline: 0,
            is_pinned: 0,
            sonic_energy: None,
            sonic_bpm: Some(0.0),
        };
        let drive_punchy = score_drive_candidate(&punchy_zero_bpm, 740_000, false);
        let drive_quiet = score_drive_candidate(&quiet_zero_bpm, 740_000, false);
        assert!(
            drive_punchy > drive_quiet + 2.0,
            "sonic_bpm = Some(0.0) must fall back to rg_track_gain in drive scoring ({drive_punchy} vs {drive_quiet})"
        );

        let (upbeat_fit_punchy, _) = score_mood_candidate(&punchy_zero_bpm, "upbeat", 42);
        let (upbeat_fit_quiet, _) = score_mood_candidate(&quiet_zero_bpm, "upbeat", 42);
        assert!(
            upbeat_fit_punchy > 2.0 && upbeat_fit_quiet < 0.0,
            "sonic_bpm = Some(0.0) must fall back to rg_track_gain in mood scoring ({upbeat_fit_punchy} vs {upbeat_fit_quiet})"
        );

        // Genre fallback when rg_track_gain is also None and sonic_bpm = Some(0.0)
        let genre_only_zero_bpm = ScoredTrackRow {
            track: sample_track("t-genre", "Artist C", None, Some("Ambient")),
            is_offline: 0,
            is_pinned: 0,
            sonic_energy: None,
            sonic_bpm: Some(0.0),
        };
        let (chill_fit, _) = score_mood_candidate(&genre_only_zero_bpm, "chill", 42);
        assert!(
            (chill_fit - 2.0).abs() < 1e-9,
            "sonic_bpm = Some(0.0) with no rg_track_gain must fall back to genre matching, got {chill_fit}"
        );

        // 2. NaN / Inf / -Inf must produce finite scores and never outrank a valid hero track
        let valid_hero = ScoredTrackRow {
            track: sample_track("t-hero", "Hero", None, Some("Dance")),
            is_offline: 0,
            is_pinned: 0,
            sonic_energy: Some(0.76),
            sonic_bpm: Some(122.0),
        };
        let corrupted_cases = [
            (Some(f64::NAN), Some(f64::NAN), Some(f32::NAN)),
            (Some(f64::INFINITY), Some(120.0), None),
            (Some(f64::NEG_INFINITY), Some(f64::INFINITY), Some(f32::INFINITY)),
            (None, Some(f64::NAN), Some(f32::NEG_INFINITY)),
        ];
        let hero_drive = score_drive_candidate(&valid_hero, 740_000, false);
        let (_, hero_mood) = score_mood_candidate(&valid_hero, "upbeat", 42);

        for (idx, (energy, bpm, rg)) in corrupted_cases.into_iter().enumerate() {
            let corrupt = ScoredTrackRow {
                track: sample_track(&format!("t-corrupt-{idx}"), "Corrupt", rg, None),
                is_offline: 0,
                is_pinned: 0,
                sonic_energy: energy,
                sonic_bpm: bpm,
            };
            let corrupt_drive = score_drive_candidate(&corrupt, 740_000, false);
            assert!(corrupt_drive.is_finite(), "drive score must be finite");
            assert!(
                hero_drive.total_cmp(&corrupt_drive).is_gt(),
                "corrupted track must never outrank valid hero in drive mix ({corrupt_drive} vs {hero_drive})"
            );

            let (corrupt_fit, corrupt_mood) = score_mood_candidate(&corrupt, "upbeat", 42);
            assert!(
                corrupt_fit.is_finite() && corrupt_mood.is_finite(),
                "mood score must be finite"
            );
            assert!(
                hero_mood.total_cmp(&corrupt_mood).is_gt(),
                "corrupted track must never outrank valid hero in mood radio ({corrupt_mood} vs {hero_mood})"
            );
        }
    }

    #[test]
    fn allocate_for_you_slots_never_exceeds_total_limit_and_daily_mix_prefers_sleeve() {
        for total_limit in 0..=24 {
            let (rn, dm, disc, cont) = allocate_for_you_slots(10, 10, 10, 10, total_limit);
            assert!(
                rn + dm + disc + cont <= total_limit,
                "allocated sum {} exceeded total_limit {total_limit}",
                rn + dm + disc + cont
            );
            assert_eq!(rn + dm + disc + cont, total_limit);
        }

        let pl = LocalPlaylist {
            id: "pl-1".into(),
            name: "Daily Mix 2".into(),
            comment: None,
            owner: None,
            song_count: 20,
            duration_secs: 4000,
            cover_art_id: None,
            is_smart: true,
            kind: "moment".into(),
            slug: Some("custom_unnormalized_slug".into()),
            changed_at: None,
            offline_priority: false,
            updated_at: 1_700_000_000,
        };
        assert_eq!(
            daily_mix_sort_key(&pl, Some("taste_island_core_2")),
            (0, 2)
        );
    }

    #[tokio::test]
    async fn drive_mix_pin_selection_ignores_offline_incumbency_and_rotates_across_days() {
        let dir = TempDir::new().unwrap();
        let pool = open_pool(&dir.path().join("test.db")).await.unwrap();

        // Seed 45 identical-tier tracks by distinct artists so daily_jitter governs selection.
        for i in 0..45 {
            let trk = sample_track(
                &format!("trk-{i:02}"),
                &format!("Artist {i:02}"),
                Some(-7.0),
                None,
            );
            upsert_track(&pool, &trk, false).await.unwrap();
        }

        let engine = AutoBrowseEngine::new(pool.clone());
        let day_1 = 740_001u64;
        let day_2 = 740_002u64;

        let pin_day1_before: Vec<String> = engine
            .drive_mix_tracks_for_day(false, false, day_1)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        let pin_day2_before: Vec<String> = engine
            .drive_mix_tracks_for_day(false, false, day_2)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(pin_day1_before.len(), AUTO_DRIVE_MIX_LIMIT);
        assert_eq!(pin_day2_before.len(), AUTO_DRIVE_MIX_LIMIT);
        assert_ne!(
            pin_day1_before, pin_day2_before,
            "Drive Mix pin selection must rotate across UTC days"
        );

        // Pick an unrelated track #31 (not in Day 1's 30 tracks) and cache it in offline_downloads.
        let outside_track = (0..45)
            .map(|i| format!("trk-{i:02}"))
            .find(|id| !pin_day1_before.contains(id))
            .expect("must have a track outside top 30");
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, pinned, pin_source, last_accessed_at, downloaded_at) VALUES (?, '/tmp/x.flac', 'flac', 1000, 1, 'manual', 1, 1)",
        )
        .bind(&outside_track)
        .execute(&pool)
        .await
        .unwrap();

        let pin_day1_after_unrelated: Vec<String> = engine
            .drive_mix_tracks_for_day(false, false, day_1)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(
            pin_day1_before, pin_day1_after_unrelated,
            "caching an unrelated track #31 must not evict track #30 from pin selection"
        );

        // Now cache ALL 30 Day 1 tracks as pinned Drive Mix downloads: Day 2 rotation must stay 100% unchanged!
        for tid in &pin_day1_before {
            sqlx::query(
                "INSERT OR REPLACE INTO offline_downloads (track_id, local_path, format, size_bytes, pinned, pin_source, last_accessed_at, downloaded_at) VALUES (?, '/tmp/d.flac', 'flac', 1000, 1, 'drive_mix', 1, 1)",
            )
            .bind(tid)
            .execute(&pool)
            .await
            .unwrap();
        }

        let pin_day2_after_day1_cached: Vec<String> = engine
            .drive_mix_tracks_for_day(false, false, day_2)
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect();
        assert_eq!(
            pin_day2_before, pin_day2_after_day1_cached,
            "Day 1 cached tracks must not freeze Day 2 Drive Mix pin rotation"
        );
    }
}
