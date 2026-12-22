use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use chrono::{Datelike, Utc};
use sqlx::SqlitePool;

use crate::audio_storage::AudioStorage;
use crate::locale::LocaleState;
use crate::db::{
    hydrate_tracks_discovery_flags, load_playback_session, save_playback_session,
    NON_SEASONAL_DISCOVERY_DT_SQL,
};
use crate::error::CoreResult;
use crate::models::{
    AutoBrowseGroupKind, AutoBrowseKind, AutoBrowseNode, LocalAlbum, LocalArtist, LocalPlaylist,
    LocalTrack, PersistedPlaybackSession, VoiceMatchKind, VoiceMatchResult,
};
use crate::search::build_fts5_query;

mod catalog;
mod downloads;
mod playlists;

pub(crate) use catalog::compare_catalog_names;
use catalog::Catalog;
use downloads::download_subtitle;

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
pub const AUTO_RADIO_MOOD_PREFIX: &str = "radio:mood:";

pub const AUTO_FOR_YOU_LIMIT: usize = 16;
pub const AUTO_PLAYLISTS_LIMIT: usize = 24;
pub const AUTO_RECENT_LIMIT: usize = 25;
pub const AUTO_RADIO_LIMIT: usize = 16;
pub const AUTO_BUCKET_ARTISTS_LIMIT: usize = 24;
pub const AUTO_BUCKET_ALBUMS_LIMIT: usize = 24;
pub const AUTO_DRIVE_MIX_LIMIT: usize = 30;

const AUTO_FOR_YOU_SQL_LIMIT: i64 = 48;
const AUTO_DRIVE_MIX_POOL_LIMIT: i64 = 300;
const AUTO_MOOD_POOL_LIMIT: i64 = 500;
const AUTO_MOOD_TRACK_LIMIT: usize = 50;
const NOT_PLAYED_LATELY_SECS: i64 = 90 * 86_400;
const SOFT_HYPHEN: char = '\u{ad}';

/// Genres the server also takes for music without words.
const WORDLESS_GENRE_SQL: &str = "(t.genre LIKE '%instrumental%' OR t.genre LIKE '%ambient%'
    OR t.genre LIKE '%classical%' OR t.genre LIKE '%post-rock%' OR t.genre LIKE '%soundtrack%'
    OR t.genre LIKE '%lo-fi%' OR t.genre LIKE '%lofi%' OR t.genre LIKE '%jazz%'
    OR t.genre LIKE '%drone%' OR t.genre LIKE '%piano%')";
const AUTO_MAX_PER_ARTIST: usize = 2;

pub const GROUP_RIGHT_NOW: &str = "Right Now";
pub const GROUP_DAILY_MIXES: &str = "Daily Mixes";
pub const GROUP_DISCOVER: &str = "Discover";
pub const GROUP_CONTINUE_LISTENING: &str = "Continue Listening";
pub const GROUP_QUICK_STATIONS: &str = "Quick moods";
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

/// Local SQLite engine for Android Auto browse, voice search and playback resumption.
#[derive(Clone)]
pub struct AutoBrowseEngine {
    pool: SqlitePool,
    audio_storage: AudioStorage,
    locale: Arc<LocaleState>,
}

impl AutoBrowseEngine {
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            audio_storage: AudioStorage::default(),
            locale: Arc::new(LocaleState::default()),
        }
    }

    pub(crate) fn with_audio_storage(mut self, audio_storage: AudioStorage) -> Self {
        self.audio_storage = audio_storage;
        self
    }

    pub(crate) fn with_locale_state(mut self, locale: Arc<LocaleState>) -> Self {
        self.locale = locale;
        self
    }

    pub fn active_locale(&self) -> soulbeet_i18n::Locale {
        self.locale.active()
    }

    fn translator(&self) -> soulbeet_i18n::Translator {
        soulbeet_i18n::Translator(self.active_locale())
    }

    /// Returns the 4 fixed Android Auto root tabs (`For You`, `Playlists`, `Library`, `Radio`).
    pub fn root_tabs(&self) -> Vec<AutoBrowseNode> {
        let t = self.translator();
        vec![
            folder_node(AUTO_TAB_FOR_YOU, t.auto_tab_for_you(), None, AutoBrowseKind::Tab),
            folder_node(
                AUTO_TAB_PLAYLISTS,
                t.auto_tab_playlists(),
                None,
                AutoBrowseKind::Tab,
            ),
            folder_node(AUTO_TAB_LIBRARY, t.auto_tab_library(), None, AutoBrowseKind::Tab),
            folder_node(AUTO_TAB_RADIO, t.auto_tab_radio(), None, AutoBrowseKind::Tab),
        ]
    }

    /// Resolve browse items from the local mirror. Media3 pages complete track lists.
    pub async fn children(
        &self,
        parent_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut nodes = match parent_id {
            AUTO_ROOT_ID => Ok(self.root_tabs()),
            AUTO_TAB_FOR_YOU => self.for_you_nodes(offline_only).await,
            AUTO_TAB_PLAYLISTS => self.playlist_nodes(offline_only).await,
            AUTO_TAB_LIBRARY => self.library_root_nodes(offline_only).await,
            AUTO_TAB_RADIO => self.radio_nodes(offline_only).await,
            AUTO_LIB_OFFLINE => self.offline_track_nodes().await,
            AUTO_LIB_RECENT => self.recent_nodes(Catalog::Albums, offline_only).await,
            AUTO_LIB_RECENT_ARTISTS => self.recent_nodes(Catalog::Artists, offline_only).await,
            AUTO_FOR_YOU_DRIVE_MIX => self.drive_mix_track_nodes(offline_only).await,
            AUTO_FOR_YOU_TRIAGE => self.pending_triage_nodes(offline_only).await,
            AUTO_PLAYLIST_STARRED => self.starred_track_nodes(offline_only).await,
            AUTO_RADIO_SHUFFLE => self.shuffle_track_nodes(offline_only).await,
            id if id.starts_with(AUTO_RADIO_MOOD_PREFIX) => {
                match QuickMood::from_id(&id[AUTO_RADIO_MOOD_PREFIX.len()..]) {
                    Some(mood) => self.mood_radio_track_nodes(mood, offline_only).await,
                    None => self.shuffle_track_nodes(offline_only).await,
                }
            }
            id if id.starts_with("radio:genre:") => {
                let genre = &id["radio:genre:".len()..];
                self.genre_radio_track_nodes(genre, offline_only).await
            }
            id if id.starts_with("az_album:") || id.starts_with("az:") => {
                self.az_bucket(id, offline_only).await
            }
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
        }?;
        if offline_only {
            nodes.retain(|node| node.kind != AutoBrowseKind::Track || node.is_offline_ready);
        }
        Ok(nodes)
    }

    async fn library_root_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let t = self.translator();
        let saved = self.available_ids("1", None).await?;
        let offline_count = saved.len();

        let mut nodes = Vec::with_capacity(3 + AZ_BUCKETS.len() + AZ_ALBUM_BUCKETS.len());
        nodes.push(AutoBrowseNode {
            id: AUTO_LIB_OFFLINE.to_string(),
            title: t.auto_browse_downloads().to_string(),
            subtitle: Some(if offline_count == 0 {
                t.auto_browse_no_downloads().to_string()
            } else {
                t.auto_browse_songs_ready(offline_count as u64)
            }),
            kind: AutoBrowseKind::Folder,
            playable: offline_count > 0,
            browsable: true,
            cover_art_id: None,
            cover_art_local_path: None,
            is_offline_ready: offline_count > 0,
            is_pending_discovery: false,
            group_title: None,
            group_kind: None,
            sleeve_slug: Some("offline".to_string()),
        });
        nodes.push(folder_node(
            AUTO_LIB_RECENT,
            t.auto_browse_recently_added(),
            Some(t.auto_browse_albums().to_string()),
            AutoBrowseKind::Folder,
        ));
        nodes.push(folder_node(
            AUTO_LIB_RECENT_ARTISTS,
            t.auto_browse_recent_artists(),
            None,
            AutoBrowseKind::Folder,
        ));
        for (bucket_id, label, _, _) in AZ_BUCKETS {
            let mut n = folder_node(
                bucket_id,
                label,
                Some(t.auto_browse_artists().to_string()),
                AutoBrowseKind::Folder,
            );
            n.group_title = Some(localized_group_title(t, AutoBrowseGroupKind::Artists).to_string());
            n.group_kind = Some(AutoBrowseGroupKind::Artists);
            nodes.push(n);
        }
        for (bucket_id, label, _, _) in AZ_ALBUM_BUCKETS {
            let mut n = folder_node(
                bucket_id,
                label,
                Some(t.auto_browse_albums().to_string()),
                AutoBrowseKind::Folder,
            );
            n.group_title = Some(localized_group_title(t, AutoBrowseGroupKind::Albums).to_string());
            n.group_kind = Some(AutoBrowseGroupKind::Albums);
            nodes.push(n);
        }
        if offline_only {
            // Keep Downloads visible so an empty device still has a route to the
            // phone instructions. Hide any other group with no playable songs.
            let mut buckets = HashSet::new();
            if !saved.is_empty() {
                let names: Vec<(Option<String>, Option<String>)> = sqlx::query_as(
                    "SELECT DISTINCT ar.name, al.name FROM tracks t
                     LEFT JOIN albums al ON al.id = t.album_id
                     LEFT JOIN artists ar ON ar.id = al.artist_id
                     WHERE t.id IN (SELECT value FROM json_each(?))",
                )
                .bind(serde_json::to_string(&saved)?)
                .fetch_all(&self.pool)
                .await?;
                for (artist, album) in names {
                    for (name, recent, ranges) in [
                        (artist, AUTO_LIB_RECENT_ARTISTS, AZ_BUCKETS),
                        (album, AUTO_LIB_RECENT, AZ_ALBUM_BUCKETS),
                    ] {
                        let Some(name) = name else { continue };
                        buckets.insert(recent);
                        let first = artist_sort_key(&name).chars().next()
                            .map(|c| c.to_ascii_uppercase()).unwrap_or('#');
                        if let Some((id, _, _, _)) = ranges.into_iter()
                            .find(|(_, _, start, end)| (*start..=*end).contains(&first) || *end == 'Z')
                        {
                            buckets.insert(id);
                        }
                    }
                }
            }
            nodes.retain(|node| node.id == AUTO_LIB_OFFLINE || buckets.contains(node.id.as_str()));
        }
        Ok(nodes)
    }

    async fn offline_track_nodes(&self) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = sqlx::query_as::<_, LocalTrack>(
            r#"
            SELECT t.*
            FROM offline_downloads od
            INNER JOIN tracks t ON t.id = od.track_id
            WHERE t.id IN (SELECT value FROM json_each(?))
            ORDER BY od.pinned DESC, od.last_accessed_at DESC, od.track_id
            "#,
        )
        .bind(self.downloaded_json("1", None).await?)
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
        let saved = tracks.iter().filter(|t| offline_set.contains(&t.id)).count();
        Ok((if offline_only { saved } else { tracks.len() }, saved))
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
                  AND t.id IN (SELECT value FROM json_each(?))
                ORDER BY
                    t.starred DESC,
                    CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                    t.play_count DESC,
                    od.pinned DESC,
                    t.updated_at DESC
                LIMIT ?
                "#,
            )
            .bind(self.downloaded_json("t.user_rating NOT IN (1, 2)", None).await?)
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
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn starred_track_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            let sql = format!(
                "SELECT t.* FROM tracks t \
                 WHERE t.id IN (SELECT value FROM json_each(?)) \
                 ORDER BY {}",
                crate::db::STARRED_TRACKS_ORDER_BY,
            );
            sqlx::query_as::<_, LocalTrack>(&sql)
                .bind(self.downloaded_json("t.starred = 1", None).await?)
                .fetch_all(&self.pool)
                .await?
        } else {
            crate::db::list_starred_tracks(&self.pool).await?
        };
        if offline_only {
            hydrate_tracks_discovery_flags(&self.pool, &mut tracks).await?;
        }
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

    async fn shuffle_track_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let mut tracks = if offline_only {
            sqlx::query_as::<_, LocalTrack>(
                r#"
                SELECT t.*
                FROM tracks t
                WHERE t.id IN (SELECT value FROM json_each(?))
                ORDER BY RANDOM()
                LIMIT 50
                "#,
            )
            .bind(self.downloaded_json("t.user_rating != 1", None).await?)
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
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn mood_radio_track_nodes(
        &self,
        mood: QuickMood,
        offline_only: bool,
    ) -> CoreResult<Vec<AutoBrowseNode>> {
        let now = Utc::now().timestamp();
        let candidates = sqlx::query_as::<_, ScoredTrackRow>(&format!(
            r#"
            SELECT
                t.*,
                od.track_id IS NOT NULL AS is_offline,
                COALESCE(od.pinned, 0) AS is_pinned,
                m.energy AS sonic_energy,
                m.bpm AS sonic_bpm
            FROM tracks t
            LEFT JOIN offline_downloads od ON od.track_id = t.id
            LEFT JOIN track_sonic_meta m ON m.song_id = t.id
            WHERE t.user_rating NOT IN (1, 2)
              AND (?1 IS NULL OR t.id IN (SELECT value FROM json_each(?1)))
              AND {}
            ORDER BY
                {} DESC,
                t.starred DESC,
                CASE WHEN t.user_rating >= 4 THEN 1 ELSE 0 END DESC,
                t.play_count DESC,
                t.updated_at DESC
            LIMIT ?2
            "#,
            mood.wanted_sql(),
            mood.first_sql(),
        ))
        .bind(self.offline_filter(offline_only).await?)
        .bind(AUTO_MOOD_POOL_LIMIT)
        .bind(now - NOT_PLAYED_LATELY_SECS)
        .fetch_all(&self.pool)
        .await?;

        if candidates.is_empty() {
            return Ok(Vec::new());
        }

        let session_seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let mood_seed = hash_str_u64(session_seed, mood.id());

        let mut matching: Vec<(f64, LocalTrack)> = Vec::new();
        let mut all_scored: Vec<(f64, LocalTrack)> = Vec::with_capacity(candidates.len());

        for row in candidates {
            let (fit, total) = score_mood_candidate(&row, mood, mood_seed, now);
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
                let is_off = offline_set.contains(&t.id);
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
                WHERE t.id IN (SELECT value FROM json_each(?))
                ORDER BY t.starred DESC, RANDOM()
                LIMIT 50
                "#,
            )
            .bind(self.downloaded_json(
                "LOWER(TRIM(t.genre)) = LOWER(TRIM(?)) AND t.user_rating != 1",
                Some(genre),
            ).await?)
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
                let is_off = offline_set.contains(&t.id);
                track_to_node(t, &art_map, is_off)
            })
            .collect())
    }

    async fn radio_nodes(&self, offline_only: bool) -> CoreResult<Vec<AutoBrowseNode>> {
        let t = self.translator();
        let mut nodes = Vec::new();

        let downloads = self.downloaded_json("t.user_rating != 1", None).await?;
        let (total, saved, mood_total, mood_saved, wordless, wordless_saved): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = sqlx::query_as(&format!(
            "WITH songs AS (
                 SELECT t.id IN (SELECT value FROM json_each(?)) AS cached, t.user_rating,
                        {WORDLESS_GENRE_SQL} AS wordless
                 FROM tracks t WHERE t.user_rating != 1
             )
             SELECT COUNT(*), COALESCE(SUM(cached), 0),
                    COUNT(*) FILTER (WHERE user_rating != 2),
                    COALESCE(SUM(cached) FILTER (WHERE user_rating != 2), 0),
                    COUNT(*) FILTER (WHERE user_rating != 2 AND wordless),
                    COALESCE(SUM(cached) FILTER (WHERE user_rating != 2 AND wordless), 0)
             FROM songs"
        ))
        .bind(&downloads)
        .fetch_one(&self.pool)
        .await?;

        // --- Group 1: Quick moods (Library Shuffle + the moods of Play a mood) ---
        if total > 0 && (!offline_only || saved > 0) {
            nodes.push(AutoBrowseNode {
                id: AUTO_RADIO_SHUFFLE.to_string(),
                title: t.auto_browse_library_shuffle().to_string(),
                subtitle: Some(download_subtitle(t, total, saved, offline_only)),
                kind: AutoBrowseKind::RadioSeed,
                playable: true,
                browsable: false,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == total,
                is_pending_discovery: false,
                group_title: Some(
                    localized_group_title(t, AutoBrowseGroupKind::QuickStations).to_string(),
                ),
                group_kind: Some(AutoBrowseGroupKind::QuickStations),
                sleeve_slug: Some("shuffle".to_string()),
            });
        }

        for mood in QuickMood::ALL {
            let (songs, saved) = match mood {
                QuickMood::FocusInstrumental => (wordless, wordless_saved),
                _ => (mood_total, mood_saved),
            };
            if songs == 0 || (offline_only && saved == 0) {
                continue;
            }
            nodes.push(AutoBrowseNode {
                id: format!("{AUTO_RADIO_MOOD_PREFIX}{}", mood.id()),
                title: mood.title(t).replace(SOFT_HYPHEN, ""),
                subtitle: Some(mood.subtitle(t).to_string()),
                kind: AutoBrowseKind::RadioSeed,
                playable: true,
                browsable: false,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == songs,
                is_pending_discovery: false,
                group_title: Some(
                    localized_group_title(t, AutoBrowseGroupKind::QuickStations).to_string(),
                ),
                group_kind: Some(AutoBrowseGroupKind::QuickStations),
                sleeve_slug: Some(mood.sleeve().to_string()),
            });
        }

        // --- Group 2: Top 4 User Genre Radios ---
        let genres: Vec<(String, i64, i64)> = sqlx::query_as(
            "SELECT TRIM(genre) AS g, COUNT(*) AS total,
                    SUM(id IN (SELECT value FROM json_each(?1))) AS saved
             FROM tracks
             WHERE TRIM(genre) != '' AND user_rating != 1
             GROUP BY LOWER(TRIM(genre))
             HAVING ?2 = 0 OR saved > 0
             ORDER BY CASE WHEN ?2 THEN saved ELSE total END DESC, g
             LIMIT 4",
        )
        .bind(&downloads)
        .bind(offline_only)
        .fetch_all(&self.pool)
        .await?;
        for (genre, total, saved) in genres {
            nodes.push(AutoBrowseNode {
                id: format!("radio:genre:{genre}"),
                title: t.auto_browse_genre_radio(&genre),
                subtitle: Some(download_subtitle(t, total, saved, offline_only)),
                kind: AutoBrowseKind::RadioSeed,
                playable: true,
                browsable: false,
                cover_art_id: None,
                cover_art_local_path: None,
                is_offline_ready: saved == total,
                is_pending_discovery: false,
                group_title: Some(localized_group_title(t, AutoBrowseGroupKind::Genres).to_string()),
                group_kind: Some(AutoBrowseGroupKind::Genres),
                sleeve_slug: Some(format!("genre:{genre}")),
            });
        }

        // --- Group 3: Artist Radio (top starred / largest artists) ---
        let artist_limit = AUTO_RADIO_LIMIT.saturating_sub(nodes.len()).min(8);
        // Artist stations need a network request, even if the seed itself is cached.
        if !offline_only && artist_limit > 0 {
            let artists = sqlx::query_as::<_, LocalArtist>(
                "SELECT * FROM artists
                 ORDER BY starred DESC, album_count DESC, name COLLATE NOCASE ASC
                 LIMIT ?",
            )
            .bind(artist_limit as i64)
            .fetch_all(&self.pool)
            .await?;

            let art_map = self
                .cover_art_map_for(artists.iter().filter_map(|ar| ar.cover_art_id.as_deref()))
                .await?;
            for ar in artists {
                nodes.push(AutoBrowseNode {
                    id: format!("radio:artist:{}", ar.id),
                    title: t.auto_browse_artist_radio(&ar.name),
                    subtitle: Some(t.auto_browse_artist_station().to_string()),
                    kind: AutoBrowseKind::RadioSeed,
                    playable: true,
                    browsable: false,
                    cover_art_local_path: ar
                        .cover_art_id
                        .as_deref()
                        .and_then(|cid| art_map.get(cid))
                        .cloned(),
                    cover_art_id: ar.cover_art_id,
                    is_offline_ready: false,
                    is_pending_discovery: false,
                    group_title: Some(
                        localized_group_title(t, AutoBrowseGroupKind::ArtistRadio).to_string(),
                    ),
                    group_kind: Some(AutoBrowseGroupKind::ArtistRadio),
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
        let album_artist: Option<String> =
            sqlx::query_scalar("SELECT artist_name FROM albums WHERE id = ?")
                .bind(album_id)
                .fetch_optional(&self.pool)
                .await?;
        let album_artist = album_artist.map(|name| name.trim().to_lowercase());
        Ok(tracks
            .into_iter()
            .map(|t| {
                let is_off = offline_set.contains(&t.id);
                let mut node = track_to_node(t, &art_map, is_off);
                // The album above the songs names its artist already. The player reads it from the song.
                node.subtitle = node
                    .subtitle
                    .filter(|artist| Some(artist.trim().to_lowercase()) != album_artist);
                node
            })
            .collect())
    }

    /// Resolve spoken requests locally. An explicit media type limits the search, while
    /// unqualified requests compare the strength of the match before the type of media.
    pub async fn voice_search(
        &self,
        raw_query: &str,
        offline_only: bool,
    ) -> CoreResult<Option<VoiceMatchResult>> {
        let start = Instant::now();
        let (scope, subject) = parse_voice_request(raw_query);
        let query = normalize_match_text(&subject);
        if query.is_empty() || (scope == VoiceScope::Radio && offline_only) {
            return Ok(None);
        }

        // Try the literal name as well as spoken variants like "my Noël mix".
        let short = strip_voice_article(&query);
        let mut query_variants = vec![query.as_str()];
        if short != query && !short.is_empty() {
            query_variants.push(short);
        }
        if let Some(name) = short.strip_suffix(" mix") {
            query_variants.push(name);
        }
        let name_score = |name: &str| {
            let name = normalize_match_text(name);
            query_variants
                .iter()
                .filter_map(|&q| {
                    let (tier, coverage) = score_voice_match(&name, q)?;
                    Some((tier, q == query, coverage))
                })
                .max()
        };
        let alias_match = |aliases: &[&str]| {
            query_variants
                .iter()
                .copied()
                .find(|q| aliases.contains(q))
                .map(|q| q == query)
        };

        let mut best: Option<VoiceCandidate> = None;
        let consider = |best: &mut Option<VoiceCandidate>, candidate: VoiceCandidate| {
            if best.as_ref().is_none_or(|prev| candidate.score > prev.score) {
                *best = Some(candidate);
            }
        };

        if scope.allows(VoiceScope::Playlist) {
            let playlists = sqlx::query_as::<_, LocalPlaylist>("SELECT * FROM playlists")
                .fetch_all(&self.pool)
                .await?;
            for pl in playlists {
                let name = name_score(&pl.name);
                let slug = pl.slug.as_deref().and_then(name_score);
                let Some((tier, literal, coverage)) = name.max(slug) else {
                    continue;
                };
                let priority = match pl.kind.as_str() {
                    "seasonal" => 3,
                    "moment" => 2,
                    "discovery" => 1,
                    _ => 0,
                };
                let score = (tier, literal, 3, priority, coverage);
                if best.as_ref().is_none_or(|b| score > b.score) {
                    let track_ids = self.playlist_track_ids(&pl.id, offline_only).await?;
                    if !track_ids.is_empty() {
                        best = Some(VoiceCandidate {
                            score,
                            kind: VoiceMatchKind::Playlist,
                            target_id: pl.id,
                            label: pl.name,
                            track_ids,
                        });
                    }
                }
            }
        }

        let t = self.translator();
        // Built-in mixes yield to a playlist with the same name.
        if scope.allows(VoiceScope::Playlist) && best.as_ref().is_none_or(|b| b.score.0 != 4) {
            if let Some(literal) = alias_match(&["drive", "drive mix"]) {
                let tracks = self.drive_mix_tracks(offline_only).await?;
                if !tracks.is_empty() {
                    consider(
                        &mut best,
                        VoiceCandidate {
                            score: (4, literal, 3, 2, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_FOR_YOU_DRIVE_MIX.to_string(),
                            label: t.auto_browse_drive_mix().to_string(),
                            track_ids: tracks.into_iter().map(|t| t.id).collect(),
                        },
                    );
                }
            } else if let Some(literal) = alias_match(&[
                "starred",
                "starred songs",
                "starred tracks",
                "starred favorites",
                "favorites",
                "favorite songs",
                "favorite tracks",
                "favourites",
                "favourite songs",
                "favourite tracks",
                "liked",
                "liked songs",
                "liked tracks",
                "favoris",
                "mes favoris",
                "favoriten",
                "favoritos",
                "favoritas",
                "избранное",
            ]) {
                let nodes = self.starred_track_nodes(offline_only).await?;
                if !nodes.is_empty() {
                    consider(
                        &mut best,
                        VoiceCandidate {
                            score: (4, literal, 3, 2, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_PLAYLIST_STARRED.to_string(),
                            label: t.auto_browse_starred_favorites().to_string(),
                            track_ids: nodes
                                .into_iter()
                                .map(|n| n.id.trim_start_matches("track:").to_string())
                                .collect(),
                        },
                    );
                }
            } else if let Some(literal) = alias_match(&["shuffle", "library shuffle"]) {
                let nodes = self.shuffle_track_nodes(offline_only).await?;
                if !nodes.is_empty() {
                    consider(
                        &mut best,
                        VoiceCandidate {
                            score: (4, literal, 3, 1, 10_000),
                            kind: VoiceMatchKind::Playlist,
                            target_id: AUTO_RADIO_SHUFFLE.to_string(),
                            label: t.auto_browse_library_shuffle().to_string(),
                            track_ids: nodes
                                .into_iter()
                                .map(|n| n.id.trim_start_matches("track:").to_string())
                                .collect(),
                        },
                    );
                }
            }
        }

        // A tie still favors a named playlist, then artist, then album. Only an
        // exact match can short-circuit the remaining lower-priority categories.
        if scope.allows(VoiceScope::Artist) && !has_exact_voice_match(&best) {
            let artists = sqlx::query_as::<_, LocalArtist>("SELECT * FROM artists")
                .fetch_all(&self.pool)
                .await?;
            for artist in artists {
                let Some((tier, literal, coverage)) = name_score(&artist.name) else {
                    continue;
                };
                let score = (tier, literal, 2, 0, coverage);
                if best.as_ref().is_none_or(|b| score > b.score) {
                    // Stations resolve from their browse ID on the service, even
                    // before this artist's individual tracks have synced.
                    let (target_id, label, track_ids) = if scope == VoiceScope::Radio {
                        (
                            format!("radio:artist:{}", artist.id),
                            t.auto_browse_artist_radio(&artist.name),
                            Vec::new(),
                        )
                    } else {
                        let ids = self.artist_track_ids(&artist.id, offline_only).await?;
                        if ids.is_empty() {
                            continue;
                        }
                        (artist.id, artist.name, ids)
                    };
                    best = Some(VoiceCandidate {
                        score,
                        kind: VoiceMatchKind::Artist,
                        target_id,
                        label,
                        track_ids,
                    });
                }
            }
        }

        if scope.allows(VoiceScope::Album) && !has_exact_voice_match(&best) {
            let albums = sqlx::query_as::<_, LocalAlbum>("SELECT * FROM albums")
                .fetch_all(&self.pool)
                .await?;
            for album in albums {
                let Some((tier, literal, coverage)) = name_score(&album.name) else {
                    continue;
                };
                let score = (tier, literal, 1, 0, coverage);
                if best.as_ref().is_none_or(|b| score > b.score) {
                    let track_ids = self.album_track_ids(&album.id, offline_only).await?;
                    if !track_ids.is_empty() {
                        best = Some(VoiceCandidate {
                            score,
                            kind: VoiceMatchKind::Album,
                            target_id: album.id,
                            label: album.name,
                            track_ids,
                        });
                    }
                }
            }
        }

        if scope.allows(VoiceScope::Track) && !has_exact_voice_match(&best) {
            // Preserve titles such as "My Way" before treating "my" as a request word.
            let bare = strip_voice_article(&subject);
            let variants =
                std::iter::once(subject.as_str()).chain((bare != subject).then_some(bare));
            for variant in variants {
                if let Some(track) = self
                    .voice_track_match(
                        variant,
                        variant == subject,
                        scope == VoiceScope::Track,
                        offline_only,
                    )
                    .await?
                {
                    consider(&mut best, track);
                    if has_exact_voice_match(&best) {
                        break;
                    }
                }
            }
        }

        Ok(best.map(|winner| VoiceMatchResult {
            kind: winner.kind,
            target_id: winner.target_id,
            label: winner.label,
            track_ids: winner.track_ids,
            elapsed_ms: start.elapsed().as_millis() as u64,
        }))
    }

    async fn voice_track_match(
        &self,
        subject: &str,
        literal: bool,
        title_only: bool,
        offline_only: bool,
    ) -> CoreResult<Option<VoiceCandidate>> {
        let Some(full) = build_fts5_query(subject) else {
            return Ok(None);
        };
        // "By" can belong to the song, the artist, or both. Search the literal
        // title and each possible split together, bounded like the FTS tokenizer.
        let mut titles = Vec::new();
        let mut artists = Vec::new();
        let mut clauses = Vec::new();
        let splits = subject.match_indices(" by").filter_map(|(index, _)| {
            Some((&subject[..index], subject[index..].strip_prefix(" by ")?))
        });
        for (title, artist) in splits.take(16) {
            if let (Some(song), Some(performer)) =
                (build_fts5_query(title), build_fts5_query(artist))
            {
                clauses.push(format!("(title : ({song}) AND artist_name : ({performer}))"));
                titles.push(title);
                artists.push(artist);
            }
        }
        let fts = if !clauses.is_empty() {
            clauses.push(format!("title : ({full})"));
            clauses.join(" OR ")
        } else if title_only {
            format!("title : ({full})")
        } else {
            full
        };

        // Verify files only for matching tracks. Stale rows must not displace
        // playable recordings before ranking or applying the result bound.
        let downloads = self
            .voice_downloads(
                offline_only,
                "t.rowid IN (SELECT rowid FROM tracks_fts WHERE tracks_fts MATCH ?)",
                &fts,
            )
            .await?;
        let mut tracks = sqlx::query_as::<_, (String, String, String)>(
            r#"
            SELECT t.id, t.title, t.artist_name
            FROM tracks_fts
            INNER JOIN tracks t ON t.rowid = tracks_fts.rowid
            WHERE tracks_fts MATCH ?1
              AND (?2 IS NULL OR t.id IN (SELECT value FROM json_each(?2)))
            ORDER BY (t.title = ?3 COLLATE NOCASE) DESC,
                     (t.title COLLATE NOCASE IN (SELECT value FROM json_each(?4))) DESC,
                     (t.artist_name COLLATE NOCASE IN (SELECT value FROM json_each(?5))) DESC,
                     bm25(tracks_fts, 10.0, 6.0, 3.0, 1.0), t.id
            LIMIT 25
            "#,
        )
        .bind(fts)
        .bind(downloads)
        .bind(subject)
        .bind(serde_json::to_string(&titles)?)
        .bind(serde_json::to_string(&artists)?)
        .fetch_all(&self.pool)
        .await?;

        let full = normalize_match_text(subject);
        let splits: Vec<_> = titles
            .into_iter()
            .zip(artists)
            .map(|(title, artist)| (normalize_match_text(title), normalize_match_text(artist)))
            .collect();
        let score = |(_, name, performer): &(String, String, String)| {
            let name = normalize_match_text(name);
            let performer = normalize_match_text(performer);
            splits
                .iter()
                .filter_map(|(title, artist)| {
                    let song = score_voice_match(&name, title)?;
                    Some(song.min(score_voice_match(&performer, artist)?))
                })
                .chain(score_voice_match(&name, &full))
                .max()
                .unwrap_or_default()
        };
        tracks.sort_by_cached_key(|track| std::cmp::Reverse(score(track)));
        let Some(first) = tracks.first() else {
            return Ok(None);
        };
        let (tier, coverage) = score(first);
        let target_id = first.0.clone();
        let label = format!("{} - {}", first.2, first.1);
        // An exact song request should not queue unrelated versions afterwards.
        if tier == 4 {
            tracks.truncate(1);
        }
        Ok(Some(VoiceCandidate {
            score: (tier, literal, 0, 0, coverage),
            kind: VoiceMatchKind::Track,
            target_id,
            label,
            track_ids: tracks.into_iter().map(|(id, _, _)| id).collect(),
        }))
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

    async fn voice_downloads(
        &self,
        offline_only: bool,
        condition: &str,
        filter: &str,
    ) -> CoreResult<Option<String>> {
        if offline_only {
            return Ok(Some(self.downloaded_json(condition, Some(filter)).await?));
        }
        Ok(None)
    }

    async fn playlist_track_ids(
        &self,
        playlist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let downloads = self
            .voice_downloads(
                offline_only,
                "t.id IN (SELECT track_id FROM playlist_tracks WHERE playlist_id = ?)",
                playlist_id,
            )
            .await?;
        Ok(sqlx::query_scalar(
            r#"
            SELECT track_id FROM playlist_tracks
            WHERE playlist_id = ?1
              AND (?2 IS NULL OR track_id IN (SELECT value FROM json_each(?2)))
            ORDER BY position ASC
            "#,
        )
        .bind(playlist_id)
        .bind(downloads)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn artist_track_ids(
        &self,
        artist_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let downloads = self
            .voice_downloads(offline_only, "t.artist_id = ?", artist_id)
            .await?;
        Ok(sqlx::query_scalar(
            r#"
            SELECT id FROM tracks
            WHERE artist_id = ?1
              AND (?2 IS NULL OR id IN (SELECT value FROM json_each(?2)))
            ORDER BY starred DESC, play_count DESC
            LIMIT 50
            "#,
        )
        .bind(artist_id)
        .bind(downloads)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn album_track_ids(
        &self,
        album_id: &str,
        offline_only: bool,
    ) -> CoreResult<Vec<String>> {
        let downloads = self
            .voice_downloads(offline_only, "t.album_id = ?", album_id)
            .await?;
        Ok(sqlx::query_scalar(
            r#"
            SELECT id FROM tracks
            WHERE album_id = ?1
              AND (?2 IS NULL OR id IN (SELECT value FROM json_each(?2)))
            ORDER BY COALESCE(disc_number, 1), COALESCE(track_number, 0)
            "#,
        )
        .bind(album_id)
        .bind(downloads)
        .fetch_all(&self.pool)
        .await?)
    }

    async fn cover_art_map_for<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a str>,
    ) -> CoreResult<HashMap<String, String>> {
        let unique: HashSet<_> = ids.into_iter().filter(|id| !id.is_empty()).collect();
        if unique.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT cover_art_id, local_path FROM cover_art_cache
             WHERE cover_art_id IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::to_string(&unique)?)
        .fetch_all(&self.pool)
        .await?;
        if rows.is_empty() {
            return Ok(HashMap::new());
        }
        Ok(tokio::task::spawn_blocking(move || {
            rows.into_iter()
                .filter(|(_, path)| std::path::Path::new(path).is_file())
                .collect()
        })
        .await
        .map_err(std::io::Error::other)?)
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
    total_limit: usize,
) -> (usize, usize, usize) {
    if want_right_now + want_daily + want_discover <= total_limit {
        return (want_right_now, want_daily, want_discover);
    }

    let mut rem = total_limit;
    let mut rn = want_right_now.min(5).min(rem);
    rem -= rn;
    let mut dm = want_daily.min(4).min(rem);
    rem -= dm;
    let mut disc = want_discover.min(4).min(rem);
    rem -= disc;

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
        let extra_dm = want_daily.saturating_sub(dm).min(rem);
        dm += extra_dm;
    }

    (rn, dm, disc)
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

/// The moods of Play a mood, under the same ids, so the car and the app never offer
/// different ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuickMood {
    LateNightCalm,
    UpbeatSunny,
    FocusInstrumental,
    DeepCuts,
}

impl QuickMood {
    const ALL: [Self; 4] = [
        Self::LateNightCalm,
        Self::UpbeatSunny,
        Self::FocusInstrumental,
        Self::DeepCuts,
    ];

    /// A car can keep a station it showed before an update, so the earlier ids still play.
    fn from_id(id: &str) -> Option<Self> {
        match id {
            "chill" | "late_night" => Some(Self::LateNightCalm),
            "upbeat" => Some(Self::UpbeatSunny),
            _ => Self::ALL.into_iter().find(|mood| mood.id() == id),
        }
    }

    const fn id(self) -> &'static str {
        match self {
            Self::LateNightCalm => "late_night_calm",
            Self::UpbeatSunny => "upbeat_sunny",
            Self::FocusInstrumental => "focus_instrumental",
            Self::DeepCuts => "deep_cuts",
        }
    }

    const fn sleeve(self) -> &'static str {
        match self {
            Self::LateNightCalm => "late_night",
            Self::UpbeatSunny => "sunny_day",
            Self::FocusInstrumental => "focus",
            Self::DeepCuts => "deep_cuts",
        }
    }

    fn title(self, t: soulbeet_i18n::Translator) -> &'static str {
        match self {
            Self::LateNightCalm => t.vibe_preset_late_night_calm_title(),
            Self::UpbeatSunny => t.vibe_preset_upbeat_sunny_title(),
            Self::FocusInstrumental => t.vibe_preset_focus_instrumental_title(),
            Self::DeepCuts => t.vibe_preset_deep_cuts_title(),
        }
    }

    fn subtitle(self, t: soulbeet_i18n::Translator) -> &'static str {
        match self {
            Self::LateNightCalm => t.auto_browse_mood_late_night_calm_sub(),
            Self::UpbeatSunny => t.auto_browse_mood_upbeat_sunny_sub(),
            Self::FocusInstrumental => t.auto_browse_mood_focus_instrumental_sub(),
            Self::DeepCuts => t.auto_browse_mood_deep_cuts_sub(),
        }
    }

    /// Songs outside this condition never play, even when nothing fits the mood.
    const fn wanted_sql(self) -> &'static str {
        match self {
            Self::FocusInstrumental => WORDLESS_GENRE_SQL,
            _ => "1",
        }
    }

    /// Brings fitting songs into the pool before the listener's favourites fill it.
    /// `?3` is the latest play that still counts as not lately.
    const fn first_sql(self) -> &'static str {
        match self {
            Self::LateNightCalm => "(m.energy <= 0.45 AND COALESCE(m.bpm, 0) <= 105)",
            Self::UpbeatSunny => "(m.energy >= 0.60 AND COALESCE(m.bpm, 100) >= 100)",
            Self::FocusInstrumental => "(COALESCE(m.energy, 0.4) BETWEEN 0.15 AND 0.65)",
            Self::DeepCuts => {
                "CASE WHEN COALESCE(t.last_played_at, 0) > ?3 THEN 0
                      WHEN t.play_count >= 2 THEN 2 ELSE 1 END"
            }
        }
    }
}

/// How well a song fits the mood, and its place among the songs. Above 0 it fits.
fn score_mood_candidate(
    row: &ScoredTrackRow,
    mood: QuickMood,
    mood_seed: u64,
    now: i64,
) -> (f64, f64) {
    let genre_matches = mood_genre_matches(row.track.genre.as_deref(), mood);
    let energy = row.sonic_energy.filter(|e| e.is_finite());
    let bpm = row
        .sonic_bpm
        .and_then(|b| shared::bpm::sanitize_bpm(b as f32).map(f64::from));
    let gain = row
        .track
        .rg_track_gain
        .map(f64::from)
        .filter(|g| g.is_finite());
    let genre_boost = if genre_matches { 0.55 } else { 0.0 };

    let fit = match mood {
        QuickMood::DeepCuts => {
            let days = row
                .track
                .last_played_at
                .filter(|played| *played > 0)
                .map(|played| (now - played) as f64 / 86_400.0);
            match days {
                // Low enough that no star or rating lifts it above a song not played lately.
                Some(days) if days < 90.0 => days / 90.0 - 2.5,
                _ if row.track.play_count >= 2 => 1.0,
                _ => 0.0,
            }
        }
        QuickMood::FocusInstrumental => match energy {
            Some(e) if (0.15..=0.65).contains(&e) => 2.0 + 0.6 * (1.0 - (e - 0.40).abs() / 0.25),
            Some(e) => -2.0 - (e - 0.40).abs().min(1.0),
            None => 2.0,
        },
        QuickMood::LateNightCalm if energy.is_some() || bpm.is_some() => {
            let slow = bpm.is_none_or(|b| b <= 105.0);
            match energy {
                Some(e) if e <= 0.45 && slow => 2.2 + (0.45 - e) * 2.0 + genre_boost,
                None if slow => 1.4 + genre_boost,
                _ => -2.2 - (energy.unwrap_or(0.5) - 0.45).clamp(0.0, 1.0) * 2.5,
            }
        }
        QuickMood::UpbeatSunny if energy.is_some() || bpm.is_some() => {
            let quick = bpm.is_none_or(|b| b >= 100.0);
            match energy {
                Some(e) if e >= 0.60 && quick => 2.2 + (e - 0.60).min(1.0) * 2.0 + genre_boost,
                None if quick => 1.4 + genre_boost,
                _ => -2.2 - (0.60 - energy.unwrap_or(0.5)).clamp(0.0, 1.0) * 2.5,
            }
        }
        QuickMood::LateNightCalm => match gain {
            Some(rg) if rg >= -5.0 => 2.4 + ((rg + 5.0).min(6.0) / 6.0) * 0.8 + genre_boost,
            Some(_) => -2.2 + genre_boost,
            None if genre_matches => 2.0,
            None => 0.0,
        },
        QuickMood::UpbeatSunny => match gain {
            Some(rg) if rg <= -6.0 => 2.4 + ((-6.0 - rg).min(6.0) / 6.0) * 0.8 + genre_boost,
            Some(_) => -2.2 + genre_boost,
            None if genre_matches => 2.0,
            None => 0.0,
        },
    };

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

fn mood_genre_matches(genre: Option<&str>, mood: QuickMood) -> bool {
    let Some(raw) = genre else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();
    let keywords: &[&str] = match mood {
        QuickMood::UpbeatSunny => &[
            "pop", "dance", "electro", "funk", "disco", "house", "hip", "rock", "punk",
        ],
        QuickMood::LateNightCalm => &[
            "ambient", "chill", "lo-fi", "lofi", "jazz", "soul", "acoustic", "folk", "downtempo",
        ],
        QuickMood::FocusInstrumental | QuickMood::DeepCuts => &[],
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
    // Personal and smart playlists always own their artwork, even when a name or
    // custom slug happens to match a built-in mix.
    if !matches!(pl.kind.as_str(), "seasonal" | "moment" | "discovery" | "rolling") {
        return None;
    }
    let raw = pl.slug.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let slug = if let Some(slug) = raw {
        normalize_sleeve_slug(slug)
    } else {
        // Older curated rows have no slug. Only match the full mix name.
        normalize_sleeve_slug(&fold_diacritics_ascii(&pl.name).trim().replace(' ', "_"))
    };
    let known = match slug.as_str() {
        "daily_mix_1" => "taste_island_core_1",
        "daily_mix_2" => "taste_island_core_2",
        "daily_mix_3" => "taste_island_core_3",
        "daily_mix_4" => "taste_island_core_4",
        "daily_mix_5" => "taste_island_core_5",
        "daily_mix_6" => "taste_island_core_6",
        "musicals_&_showtunes" => "taste_island_specialty_musical",
        "holiday_&_christmas" => "taste_island_specialty_holiday",
        "kids_&_family" => "taste_island_specialty_kids",
        "fresh_picks" => "weekly_radar",
        "comfort_zone" | "comfort_mix" => "comfort",
        "holiday_mix" | "christmas_mix" => "winter_holiday",
        "nye" | "new_year's_eve" => "new_years_eve",
        "focus_flow" | "deep_focus" => "focus",
        "morning_boost" | "morning_lift" => "morning",
        "weekend_warmup" | "friday_night_warmup" => "friday_night",
        "decade_1980s" => "decade_80s",
        "decade_1990s" => "decade_90s",
        "rainy_day" | "snow_day" | "storm_night" | "sunny_day"
        | "drive" | "morning" | "focus" | "evening_unwind" | "dinner_groove"
        | "friday_night" | "late_night" | "sunday_morning" | "forgotten_gems"
        | "fresh_arrivals" | "decade_80s" | "decade_90s" | "decade_2000s"
        | "comfort" | "weekly_radar" | "deep_cuts" | "curated_mix"
        | "winter_holiday" | "new_years_eve" | "cozy_winter" | "lunar_new_year"
        | "valentines" | "carnival" | "celtic_spring" | "spring" | "summer"
        | "summer_solstice" | "late_summer_reset" | "autumn" | "halloween"
        | "taste_island_core_1" | "taste_island_core_2" | "taste_island_core_3"
        | "taste_island_core_4" | "taste_island_core_5" | "taste_island_core_6"
        | "taste_island_specialty_musical" | "taste_island_specialty_holiday"
        | "taste_island_specialty_kids" => return Some(slug),
        _ => return None,
    };
    Some(known.to_string())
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

pub(super) fn localized_group_title(
    t: soulbeet_i18n::Translator,
    kind: AutoBrowseGroupKind,
) -> &'static str {
    match kind {
        AutoBrowseGroupKind::RightNow => t.auto_group_right_now(),
        AutoBrowseGroupKind::DailyMixes => t.auto_group_daily_mixes(),
        AutoBrowseGroupKind::Discover => t.auto_group_discover(),
        AutoBrowseGroupKind::ContinueListening => t.auto_group_continue_listening(),
        AutoBrowseGroupKind::QuickStations => t.vibe_mood_quick_moods(),
        AutoBrowseGroupKind::Genres => t.auto_group_genres(),
        AutoBrowseGroupKind::ArtistRadio => t.auto_group_artist_radio(),
        AutoBrowseGroupKind::Artists => t.auto_group_artists(),
        AutoBrowseGroupKind::Albums => t.auto_group_albums(),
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
        group_kind: None,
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
        group_kind: None,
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum VoiceScope {
    Any,
    Playlist,
    Artist,
    Album,
    Track,
    Radio,
}

impl VoiceScope {
    fn allows(self, kind: Self) -> bool {
        self == Self::Any || self == kind || (self == Self::Radio && kind == Self::Artist)
    }
}

struct VoiceCandidate {
    // At equal strength, prefer the literal request over a shortened variant,
    // then compare media type, playlist subtype and word coverage.
    score: (u8, bool, u8, u8, u32),
    kind: VoiceMatchKind,
    target_id: String,
    label: String,
    track_ids: Vec<String>,
}

fn has_exact_voice_match(best: &Option<VoiceCandidate>) -> bool {
    best.as_ref().is_some_and(|b| b.score.0 == 4 && b.score.1)
}

fn strip_voice_article(query: &str) -> &str {
    ["the ", "my ", "some "]
        .into_iter()
        .find_map(|prefix| query.strip_prefix(prefix))
        .unwrap_or(query)
}

/// Keep the original alphabet for SQLite's Unicode tokenizer. Only the spoken
/// command words need ASCII case folding.
fn parse_voice_request(raw: &str) -> (VoiceScope, String) {
    let words = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let words = words.trim_matches(|c: char| !c.is_alphanumeric());
    let subject = ["play ", "listen to ", "put on ", "joue ", "lance ", "mets "]
        .into_iter()
        .find_map(|prefix| words.strip_prefix(prefix))
        .unwrap_or(words);
    let intent = strip_voice_article(subject);
    for (prefix, scope) in [
        ("playlist ", VoiceScope::Playlist),
        ("album ", VoiceScope::Album),
        ("artist ", VoiceScope::Artist),
        ("music by ", VoiceScope::Artist),
        ("songs by ", VoiceScope::Artist),
        ("song ", VoiceScope::Track),
        ("track ", VoiceScope::Track),
        ("radio for ", VoiceScope::Radio),
        ("radio by ", VoiceScope::Radio),
    ] {
        if let Some(name) = intent.strip_prefix(prefix) {
            return (scope, name.to_string());
        }
    }
    for (suffix, scope) in [
        (" playlist", VoiceScope::Playlist),
        (" album", VoiceScope::Album),
        (" radio", VoiceScope::Radio),
    ] {
        if let Some(name) = subject.strip_suffix(suffix) {
            return (scope, name.to_string());
        }
    }
    (VoiceScope::Any, subject.to_string())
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
            starred_at: None,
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

    async fn voice_library() -> AutoBrowseEngine {
        let pool = open_pool(std::path::Path::new(":memory:")).await.unwrap();
        sqlx::raw_sql(
            r#"
            INSERT INTO artists (id, name, updated_at)
                VALUES ('dp', 'Daft Punk', 1), ('unsynced', 'Massive Attack', 1);
            INSERT INTO albums (id, name, artist_name, updated_at)
                VALUES ('sessions', 'Get Lucky Sessions', 'The Covers', 1);
            INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, updated_at)
            VALUES
                ('original', 'Get Lucky', 'dp', 'Daft Punk', NULL, 'Random Access Memories', 1),
                ('version', 'Get Lucky', NULL, 'The Covers', 'sessions', 'Get Lucky Sessions', 1),
                ('other', 'Blitzkrieg Bop', NULL, 'Ramones', NULL, 'Ramones', 1),
                ('stand', 'Stand By Me', NULL, 'Ben E. King', NULL, 'Stand By Me', 1);
            INSERT INTO playlists (id, name, updated_at)
                VALUES ('remixes', 'Get Lucky Remixes', 1), ('collision', 'Daft Punk', 1);
            INSERT INTO playlist_tracks (playlist_id, position, track_id)
                VALUES ('remixes', 0, 'other'), ('collision', 0, 'other');
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        AutoBrowseEngine::new(pool)
    }

    #[tokio::test]
    async fn voice_search_matches_title_and_artist_without_losing_literal_by() {
        let engine = voice_library().await;
        for (request, expected) in [
            ("Play Get Lucky by Daft Punk", "original"),
            ("song Get Lucky BY The Covers", "version"),
            ("Play Stand By Me", "stand"),
            ("Play Stand By Me by Ben E. King", "stand"),
        ] {
            let found = engine.voice_search(request, false).await.unwrap().unwrap();
            assert_eq!(found.kind, VoiceMatchKind::Track, "{request}");
            assert_eq!(found.track_ids, [expected], "{request}");
        }
        assert!(engine
            .voice_search("Play Get Lucky by Ramones", false)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn voice_search_keeps_literal_names_ahead_of_spoken_shortcuts() {
        let engine = voice_library().await;
        sqlx::raw_sql(
            r#"
            INSERT INTO artists (id, name, updated_at)
                VALUES ('voices', 'Guided By Voices', 1), ('the_way', 'The Way', 1);
            INSERT INTO tracks (id, title, artist_id, artist_name, album_name, updated_at)
            VALUES
                ('haze', 'Purple Haze', NULL, 'Jimi Hendrix', 'Are You Experienced', 1),
                ('my_way', 'My Way', NULL, 'Frank Sinatra', 'My Way', 1),
                ('game', 'Game of Pricks', 'voices', 'Guided By Voices', 'Alien Lanes', 1),
                ('both', 'Side By Side', 'voices', 'Guided By Voices', 'Live', 1),
                ('way', 'High Road', 'the_way', 'The Way', 'Live', 1);
            INSERT INTO playlists (id, name, updated_at) VALUES ('short', 'Way', 1);
            INSERT INTO playlist_tracks (playlist_id, position, track_id)
                VALUES ('short', 0, 'other');
            "#,
        )
        .execute(&engine.pool)
        .await
        .unwrap();
        for (request, expected) in [
            ("Play some Purple Haze", "haze"),
            ("Play the Purple Haze", "haze"),
            ("Play my Purple Haze by Jimi Hendrix", "haze"),
            ("Play My Way", "my_way"),
            ("song Game of Pricks by Guided By Voices", "game"),
            ("Play Side By Side by Guided By Voices", "both"),
        ] {
            let found = engine.voice_search(request, false).await.unwrap().unwrap();
            assert_eq!(found.kind, VoiceMatchKind::Track, "{request}");
            assert_eq!(found.track_ids, [expected], "{request}");
        }
        for (request, expected) in [
            ("Play The Way", "the_way"),
            ("Play Guided By Voices", "voices"),
        ] {
            let found = engine.voice_search(request, false).await.unwrap().unwrap();
            assert_eq!(found.kind, VoiceMatchKind::Artist, "{request}");
            assert_eq!(found.target_id, expected, "{request}");
        }
    }

    #[tokio::test]
    async fn voice_search_ranks_exact_songs_and_honors_explicit_media_types() {
        let engine = voice_library().await;
        let song = engine
            .voice_search("Play Get Lucky", false)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(song.kind, VoiceMatchKind::Track);
        assert!(matches!(song.target_id.as_str(), "original" | "version"));
        assert_eq!(song.track_ids, [song.target_id]);
        for (request, kind, expected) in [
            ("Play Get Lucky playlist", VoiceMatchKind::Playlist, "remixes"),
            ("Play the album Get Lucky", VoiceMatchKind::Album, "sessions"),
            ("Play artist Daft Punk", VoiceMatchKind::Artist, "dp"),
        ] {
            let found = engine.voice_search(request, false).await.unwrap().unwrap();
            assert_eq!(found.kind, kind, "{request}");
            assert_eq!(found.target_id, expected, "{request}");
        }
        assert!(engine
            .voice_search("Play Stand By Me playlist", false)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn voice_search_returns_the_station_id_even_before_artist_tracks_sync() {
        let engine = voice_library().await;
        for (request, expected) in [
            ("Play Daft Punk Radio", "radio:artist:dp"),
            ("Play Massive Attack Radio", "radio:artist:unsynced"),
        ] {
            let station = engine.voice_search(request, false).await.unwrap().unwrap();
            assert_eq!(station.kind, VoiceMatchKind::Artist);
            assert_eq!(station.target_id, expected);
            assert!(station.track_ids.is_empty());
        }
    }

    #[tokio::test]
    async fn voice_search_keeps_offline_requests_within_downloads() {
        let engine = voice_library().await;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("cover.flac");
        let missing = dir.path().join("missing.flac");
        std::fs::write(&path, [0; 1024]).unwrap();
        sqlx::raw_sql(
            r#"
            INSERT INTO artists (id, name, updated_at) VALUES ('covers', 'The Covers', 1);
            UPDATE tracks SET artist_id = 'covers' WHERE id = 'version';
            INSERT INTO playlist_tracks (playlist_id, position, track_id)
                VALUES ('remixes', 1, 'original'), ('remixes', 2, 'version');
            "#,
        )
        .execute(&engine.pool)
        .await
        .unwrap();
        sqlx::query(
            r#"
            INSERT INTO offline_downloads
                (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at)
            VALUES ('version', ?, 'flac', 1024, 1, 1), ('original', ?, 'flac', 1024, 1, 1)
            "#,
        )
        .bind(path.to_str().unwrap())
        .bind(missing.to_str().unwrap())
        .execute(&engine.pool)
        .await
        .unwrap();

        let requests = [
            "Play Get Lucky",
            "Play some Get Lucky",
            "Play my Get Lucky by The Covers",
            "Play Get Lucky playlist",
            "Play artist The Covers",
            "Play album Get Lucky Sessions",
        ];
        for request in requests {
            let found = engine.voice_search(request, true).await.unwrap().unwrap();
            assert_eq!(found.track_ids, ["version"], "{request}");
        }
        for request in ["Get Lucky by Daft Punk", "Daft Punk Radio"] {
            assert!(engine.voice_search(request, true).await.unwrap().is_none());
        }
        std::fs::remove_file(path).unwrap();
        for request in requests {
            assert!(engine.voice_search(request, true).await.unwrap().is_none());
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

        let (upbeat_fit_punchy, _) = score_mood_candidate(&punchy_zero_bpm, QuickMood::UpbeatSunny, 42, 0);
        let (upbeat_fit_quiet, _) = score_mood_candidate(&quiet_zero_bpm, QuickMood::UpbeatSunny, 42, 0);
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
        let (chill_fit, _) = score_mood_candidate(&genre_only_zero_bpm, QuickMood::LateNightCalm, 42, 0);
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
        let (_, hero_mood) = score_mood_candidate(&valid_hero, QuickMood::UpbeatSunny, 42, 0);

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

            let (corrupt_fit, corrupt_mood) = score_mood_candidate(&corrupt, QuickMood::UpbeatSunny, 42, 0);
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
            let (rn, dm, disc) = allocate_for_you_slots(10, 10, 10, total_limit);
            assert!(
                rn + dm + disc <= total_limit,
                "allocated sum {} exceeded total_limit {total_limit}",
                rn + dm + disc
            );
            assert_eq!(rn + dm + disc, total_limit);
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

    #[tokio::test]
    async fn a_song_of_an_album_names_its_artist_only_when_it_is_a_guest() {
        let pool = open_pool(std::path::Path::new(":memory:")).await.unwrap();
        sqlx::raw_sql(
            r#"
            INSERT INTO albums (id, name, artist_name, updated_at)
                VALUES ('al', 'Night Garden', 'Hollow Pines', 1), ('va', 'Late Radio', 'Various Artists', 1);
            INSERT INTO tracks (id, title, artist_name, album_id, album_name, track_number, updated_at)
            VALUES
                ('t1', 'Moth Lantern', 'Hollow Pines', 'al', 'Night Garden', 1, 1),
                ('t2', 'Wisteria', 'Ada Wren', 'al', 'Night Garden', 2, 1),
                ('t3', 'Cold Frame', 'Hollow Pines', 'va', 'Late Radio', 1, 1);
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let engine = AutoBrowseEngine::new(pool);

        let lines = |nodes: Vec<AutoBrowseNode>| -> Vec<Option<String>> {
            nodes.into_iter().map(|node| node.subtitle).collect()
        };
        let album = lines(engine.children("album:al", false).await.unwrap());
        assert_eq!(album, [None, Some("Ada Wren".to_string())]);
        let mixed = lines(engine.children("album:va", false).await.unwrap());
        assert_eq!(mixed, [Some("Hollow Pines".to_string())]);
    }

    #[tokio::test]
    async fn auto_browse_localizes_tabs_groups_and_plurals_across_locales() {
        let dir = TempDir::new().unwrap();
        let cfg = crate::ClientConfig {
            db_path: dir.path().join("auto_locale.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: None,
            soulbeet_auth: None,
            navidrome: None,
            device_id: "dev-auto-locale".into(),
            device_name: "Auto Locale Test".into(),
            platform: crate::models::DevicePlatform::AndroidAuto,
            offline_only: true,
            cache_policy: crate::models::CachePolicy::default(),
        };
        let core = crate::SoulbeetCore::init(cfg).await.unwrap();
        let pool = core.pool().clone();

        sqlx::raw_sql(
            r#"
            INSERT INTO artists (id, name, album_count, starred, updated_at)
                VALUES ('ar1', 'Daft Punk', 2, 1, 1);
            INSERT INTO albums (id, name, artist_id, artist_name, song_count, year, updated_at)
                VALUES ('al1', 'Discovery', 'ar1', 'Daft Punk', 2, 2001, 1);
            INSERT INTO tracks (id, title, artist_id, artist_name, album_id, album_name, duration_secs, genre, starred, user_rating, updated_at)
            VALUES
                ('t1', 'One More Time', 'ar1', 'Daft Punk', 'al1', 'Discovery', 320, 'Electronic', 1, 5, 1),
                ('t2', 'Aerodynamic', 'ar1', 'Daft Punk', 'al1', 'Discovery', 212, 'Electronic', 0, 4, 1);
            INSERT INTO playlists (id, name, kind, song_count, updated_at)
            VALUES
                ('pl-empty', 'Empty Mix', 'user', 0, 1),
                ('pl-one', 'Single Hit', 'user', 1, 1),
                ('pl-two', 'Duo Mix', 'user', 2, 1);
            INSERT INTO playlist_tracks (playlist_id, position, track_id)
            VALUES
                ('pl-one', 0, 't1'),
                ('pl-two', 0, 't1'),
                ('pl-two', 1, 't2');
            "#,
        )
        .execute(&pool)
        .await
        .unwrap();

        let auto = core.auto_browse();
        auto.save_resumption_session(&PersistedPlaybackSession {
            active_play: None,
            queue_track_ids: vec!["t1".into(), "t2".into()],
            current_index: 0,
            position_ms: 95_000,
            is_playing: false,
            source_label: None,
            shuffle_order: vec![0, 1],
            endless_indices: Vec::new(),
            updated_at: 1_700_000_000,
        })
        .await
        .unwrap();

        // French
        core.set_active_locale("fr".to_string());
        let fr_tabs = auto.children(AUTO_ROOT_ID, false).await.unwrap();
        let fr_tab_titles: Vec<&str> = fr_tabs.iter().map(|n| n.title.as_str()).collect();
        assert_eq!(fr_tab_titles, vec!["Pour vous", "Playlists", "Bibliothèque", "Radio"]);

        let fr_lib = auto.children(AUTO_TAB_LIBRARY, false).await.unwrap();
        assert_eq!(fr_lib[0].title, "Téléchargements");
        assert_eq!(fr_lib[0].subtitle.as_deref(), Some("Aucun téléchargement"));
        assert_eq!(fr_lib[1].title, "Ajouts récents");
        assert_eq!(fr_lib[2].title, "Artistes récents");
        let fr_az_artist = fr_lib.iter().find(|n| n.id == "az:a-d").unwrap();
        assert_eq!(fr_az_artist.group_title.as_deref(), Some("Artistes (A-Z)"));
        assert_eq!(fr_az_artist.group_kind, Some(AutoBrowseGroupKind::Artists));

        // Verify French pluralization (0 and 1 -> singular "titre", 2+ -> plural "titres")
        let fr_playlists = auto.children(AUTO_TAB_PLAYLISTS, false).await.unwrap();
        let starred = fr_playlists.iter().find(|n| n.id == AUTO_PLAYLIST_STARRED).unwrap();
        assert_eq!(starred.title, "Favoris");
        assert_eq!(starred.subtitle.as_deref(), Some("1 titre"));
        let pl_empty = fr_playlists.iter().find(|n| n.id == "playlist:pl-empty").unwrap();
        assert_eq!(pl_empty.subtitle.as_deref(), Some("0 titre"));
        let pl_one = fr_playlists.iter().find(|n| n.id == "playlist:pl-one").unwrap();
        assert_eq!(pl_one.subtitle.as_deref(), Some("1 titre"));
        let pl_two = fr_playlists.iter().find(|n| n.id == "playlist:pl-two").unwrap();
        assert_eq!(pl_two.subtitle.as_deref(), Some("2 titres"));

        let fr_for_you = auto.children(AUTO_TAB_FOR_YOU, false).await.unwrap();
        assert_eq!(fr_for_you[0].group_kind, Some(AutoBrowseGroupKind::ContinueListening));
        assert_eq!(fr_for_you[0].group_title.as_deref(), Some("Reprendre"));
        assert_eq!(fr_for_you[0].subtitle.as_deref(), Some("Daft Punk · 1:35 écoulé"));
        let drive_mix = fr_for_you.iter().find(|n| n.id == AUTO_FOR_YOU_DRIVE_MIX).unwrap();
        assert_eq!(drive_mix.title, "Mix route");
        assert_eq!(drive_mix.group_title.as_deref(), Some("En ce moment"));
        assert_eq!(drive_mix.group_kind, Some(AutoBrowseGroupKind::RightNow));

        let fr_radio = auto.children(AUTO_TAB_RADIO, false).await.unwrap();
        let genre_node = fr_radio.iter().find(|n| n.id == "radio:genre:Electronic").unwrap();
        assert_eq!(genre_node.title, "Radio Electronic");
        assert_eq!(genre_node.group_kind, Some(AutoBrowseGroupKind::Genres));
        let artist_radio = fr_radio.iter().find(|n| n.id == "radio:artist:ar1").unwrap();
        assert_eq!(artist_radio.title, "Radio Daft Punk");
        assert_eq!(artist_radio.subtitle.as_deref(), Some("Station d'artiste"));
        assert_eq!(artist_radio.group_title.as_deref(), Some("Radio d'artistes"));
        assert_eq!(artist_radio.group_kind, Some(AutoBrowseGroupKind::ArtistRadio));

        // German
        core.set_active_locale("de".to_string());
        let de_tabs: Vec<String> = auto
            .root_tabs()
            .into_iter()
            .map(|n| n.title)
            .collect();
        assert_eq!(de_tabs, vec!["Für dich", "Playlists", "Mediathek", "Radio"]);
        let de_for_you = auto.children(AUTO_TAB_FOR_YOU, false).await.unwrap();
        assert_eq!(de_for_you[0].group_title.as_deref(), Some("Weiterhören"));
        assert_eq!(de_for_you[0].group_kind, Some(AutoBrowseGroupKind::ContinueListening));
        let de_radio = auto.children(AUTO_TAB_RADIO, false).await.unwrap();
        let de_genre = de_radio.iter().find(|n| n.id == "radio:genre:Electronic").unwrap();
        assert_eq!(de_genre.title, "Electronic-Radio");

        // Spanish
        core.set_active_locale("es".to_string());
        let es_tabs: Vec<String> = auto
            .root_tabs()
            .into_iter()
            .map(|n| n.title)
            .collect();
        assert_eq!(es_tabs, vec!["Para ti", "Playlists", "Biblioteca", "Radio"]);
        let es_lib = auto.children(AUTO_TAB_LIBRARY, false).await.unwrap();
        assert_eq!(es_lib[0].title, "Descargas");
        assert_eq!(es_lib[0].subtitle.as_deref(), Some("Sin descargas aún"));
        let es_for_you = auto.children(AUTO_TAB_FOR_YOU, false).await.unwrap();
        assert_eq!(es_for_you[0].group_title.as_deref(), Some("Seguir escuchando"));
        assert_eq!(es_for_you[0].subtitle.as_deref(), Some("Daft Punk · 1:35 transcurrido"));
    }

    #[tokio::test]
    async fn auto_starred_playlist_and_voice_search_order_newest_starred_first_and_honor_offline() {
        let pool = open_pool(std::path::Path::new(":memory:")).await.unwrap();
        let dir = TempDir::new().unwrap();
        let make = |id: &str, title: &str, starred_at: i64, play_count: i64| {
            let mut t = sample_track(id, "Artist", None, Some("Electronic"));
            t.title = title.into();
            t.starred = true;
            t.starred_at = Some(starred_at);
            t.play_count = play_count;
            t.updated_at = 1_700_000_000;
            t
        };

        // Highest play_count is oldest starred; newest starred has lowest play_count.
        for t in [
            make("old-hit", "Alpha Hit", 1_700_000_100_000, 120),
            make("mid-offline", "Beta Offline", 1_700_000_200_000, 30),
            make("new-stream", "Gamma Stream", 1_700_000_300_000, 2),
            make("newest-offline", "Delta Offline", 1_700_000_400_000, 1),
        ] {
            upsert_track(&pool, &t, false).await.unwrap();
        }

        for id in ["old-hit", "mid-offline", "newest-offline"] {
            let file_path = dir.path().join(format!("{id}.flac"));
            tokio::fs::write(&file_path, b"audio-bytes").await.unwrap();
            sqlx::query(
                "INSERT INTO offline_downloads \
                    (track_id, local_path, format, size_bytes, downloaded_at, last_accessed_at) \
                 VALUES (?, ?, 'flac', 11, 100, 100)",
            )
            .bind(id)
            .bind(file_path.to_string_lossy().to_string())
            .execute(&pool)
            .await
            .unwrap();
        }

        let engine = AutoBrowseEngine::new(pool);

        let online_nodes = engine.children(AUTO_PLAYLIST_STARRED, false).await.unwrap();
        assert_eq!(
            online_nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            vec![
                "track:newest-offline",
                "track:new-stream",
                "track:mid-offline",
                "track:old-hit",
            ]
        );

        let offline_nodes = engine.children(AUTO_PLAYLIST_STARRED, true).await.unwrap();
        assert_eq!(
            offline_nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
            vec![
                "track:newest-offline",
                "track:mid-offline",
                "track:old-hit",
            ]
        );

        let voice = engine
            .voice_search("play my liked songs", false)
            .await
            .unwrap()
            .expect("liked songs phrase should resolve to Starred");
        assert_eq!(voice.target_id, AUTO_PLAYLIST_STARRED);
        assert_eq!(voice.label, "Starred");
        assert_eq!(
            voice.track_ids,
            vec!["newest-offline", "new-stream", "mid-offline", "old-hit"]
        );

        let voice_offline = engine
            .voice_search("play my liked songs", true)
            .await
            .unwrap()
            .expect("offline liked songs phrase should resolve to downloaded Starred");
        assert_eq!(
            voice_offline.track_ids,
            vec!["newest-offline", "mid-offline", "old-hit"]
        );

        let voice_fr = engine
            .voice_search("joue mes favoris", false)
            .await
            .unwrap()
            .expect("French favorites phrase should resolve to Starred");
        assert_eq!(voice_fr.target_id, AUTO_PLAYLIST_STARRED);
    }
}
