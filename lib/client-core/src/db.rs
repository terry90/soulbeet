use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use chrono::Utc;
use shared::client::ActiveDiscoveryPlay;
use shared::endless::SonicNeighborsEntry;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{Executor, QueryBuilder, Sqlite, SqlitePool, Transaction};

use crate::error::CoreResult;
use crate::models::{
    LibraryStats, LocalAlbum, LocalArtist, LocalDiscoveryTrack, LocalPlaylist, LocalTrack,
    PersistedPlaybackSession, TrackListQuery, TrackPage, TrackSort,
};

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

/// SQL predicate matching non-seasonal `discovery_tracks` rows (unaliased table).
pub const NON_SEASONAL_DISCOVERY_SQL: &str =
    "(COALESCE(TRIM(mix_slug), '') = '' AND LOWER(COALESCE(profile_slug, '')) NOT LIKE 'seasonal:%')";

/// SQL predicate matching non-seasonal `discovery_tracks` rows aliased as `dt`.
pub const NON_SEASONAL_DISCOVERY_DT_SQL: &str =
    "(COALESCE(TRIM(dt.mix_slug), '') = '' AND LOWER(COALESCE(dt.profile_slug, '')) NOT LIKE 'seasonal:%')";

/// Opens (and migrates) the local client SQLite database in WAL mode.
pub async fn open_pool(db_path: &Path) -> CoreResult<SqlitePool> {
    let is_memory = db_path == Path::new(":memory:");
    if !is_memory {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }
    }

    let opts = if is_memory {
        SqliteConnectOptions::new().in_memory(true)
    } else {
        SqliteConnectOptions::new().filename(db_path)
    }
    .collation("auto_name", crate::auto_browse::compare_catalog_names)
    .create_if_missing(true)
    .journal_mode(SqliteJournalMode::Wal)
    .synchronous(SqliteSynchronous::Normal)
    .busy_timeout(Duration::from_secs(5));

    let max_conns = if is_memory { 1 } else { 8 };
    let pool = SqlitePoolOptions::new()
        .max_connections(max_conns)
        .connect_with(opts)
        .await?;

    match MIGRATOR.run(&pool).await {
        Err(sqlx::migrate::MigrateError::VersionMismatch(20261225000000)) => {
            upgrade_early_manual_pins(&pool).await?;
        }
        result => result?,
    }
    Ok(pool)
}

// Two builds shipped the same column with different defaults for existing dynamic pins.
// Only the original checksum may be upgraded to the exact replacement.
async fn upgrade_early_manual_pins(pool: &SqlitePool) -> CoreResult<()> {
    let mut tx = pool.begin().await?;
    let changed = sqlx::query(
        "UPDATE _sqlx_migrations
         SET checksum = X'77c02df7d6e558b5b59df5c81c54254f9a2c57ee2ab488add9f660b2a1760894de5056d30adf18b730a42ffb32be16e7'
         WHERE version = 20261225000000 AND success = 1
           AND checksum = X'e2f03620eaae62105b51047c02e1198e9380f0cbf3c1ebc1a4f710612106bbde74c4c4781e0b46a980adfeff5dac03df'",
    )
    .execute(&mut *tx)
    .await?;
    if changed.rows_affected() == 1 {
        sqlx::query(
            "UPDATE offline_pins SET is_manual = -1
             WHERE is_manual = 0 AND target_kind IN ('starred', 'weekly_radar', 'seasonal_pack', 'drive_mix')",
        )
        .execute(&mut *tx)
        .await?;
    }
    MIGRATOR.run_direct(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

pub fn now_unix() -> i64 {
    Utc::now().timestamp()
}

pub fn now_unix_millis() -> i64 {
    Utc::now().timestamp_millis()
}

/// Parses a Subsonic/Navidrome timestamp (RFC 3339 or UTC SQLite format) into UTC epoch ms.
pub(crate) fn parse_subsonic_timestamp_ms(raw: Option<&str>) -> Option<i64> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(raw) {
        return Some(dt.timestamp_millis());
    }
    for fmt in [
        "%Y-%m-%d %H:%M:%S%.f%#z",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S%.f",
    ] {
        if let Ok(dt) = chrono::DateTime::parse_from_str(raw, fmt) {
            return Some(dt.timestamp_millis());
        }
        if let Ok(naive) = chrono::NaiveDateTime::parse_from_str(raw, fmt) {
            return Some(naive.and_utc().timestamp_millis());
        }
    }
    None
}

/// Canonical newest-starred-first ordering shared by Desktop, Android, and Android Auto.
pub const STARRED_TRACKS_ORDER_BY: &str = "t.starred_at DESC, t.id ASC";

pub async fn get_cursor(pool: &SqlitePool, key: &str) -> CoreResult<Option<String>> {
    let value = sqlx::query_scalar::<_, String>("SELECT value FROM sync_cursor WHERE key = ?")
        .bind(key)
        .fetch_optional(pool)
        .await?;
    Ok(value)
}

pub async fn set_cursor(pool: &SqlitePool, key: &str, value: &str) -> CoreResult<()> {
    sqlx::query(
        r#"
        INSERT INTO sync_cursor (key, value, updated_at)
        VALUES (?, ?, ?)
        ON CONFLICT(key) DO UPDATE SET
            value = excluded.value,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(key)
    .bind(value)
    .bind(now_unix())
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn delete_cursor(pool: &SqlitePool, key: &str) -> CoreResult<()> {
    sqlx::query("DELETE FROM sync_cursor WHERE key = ?")
        .bind(key)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn upsert_artist_exec<'e, E>(executor: E, artist: &LocalArtist) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        r#"
        INSERT INTO artists (id, name, album_count, cover_art_id, starred, musicbrainz_id, updated_at)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            album_count = excluded.album_count,
            cover_art_id = excluded.cover_art_id,
            starred = excluded.starred,
            musicbrainz_id = COALESCE(excluded.musicbrainz_id, artists.musicbrainz_id),
            updated_at = excluded.updated_at
        "#,
    )
    .bind(&artist.id)
    .bind(&artist.name)
    .bind(artist.album_count)
    .bind(&artist.cover_art_id)
    .bind(artist.starred)
    .bind(&artist.musicbrainz_id)
    .bind(artist.updated_at)
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn upsert_artist(pool: &SqlitePool, artist: &LocalArtist) -> CoreResult<()> {
    upsert_artist_exec(pool, artist).await
}

pub async fn upsert_album_exec<'e, E>(executor: E, album: &LocalAlbum) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        r#"
        INSERT INTO albums (
            id, name, artist_id, artist_name, year, genre,
            song_count, duration_secs, cover_art_id, starred, created_at, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            artist_id = COALESCE(excluded.artist_id, albums.artist_id),
            artist_name = excluded.artist_name,
            year = COALESCE(excluded.year, albums.year),
            genre = COALESCE(excluded.genre, albums.genre),
            song_count = excluded.song_count,
            duration_secs = excluded.duration_secs,
            cover_art_id = COALESCE(excluded.cover_art_id, albums.cover_art_id),
            starred = excluded.starred,
            created_at = COALESCE(excluded.created_at, albums.created_at),
            updated_at = excluded.updated_at
        "#,
    )
    .bind(&album.id)
    .bind(&album.name)
    .bind(&album.artist_id)
    .bind(&album.artist_name)
    .bind(album.year)
    .bind(&album.genre)
    .bind(album.song_count)
    .bind(album.duration_secs)
    .bind(&album.cover_art_id)
    .bind(album.starred)
    .bind(&album.created_at)
    .bind(album.updated_at)
    .execute(executor)
    .await?;
    Ok(())
}

pub async fn upsert_album(pool: &SqlitePool, album: &LocalAlbum) -> CoreResult<()> {
    upsert_album_exec(pool, album).await
}

/// Inserts or updates a track in the local mirror using any SQLite executor/transaction.
/// Preserves existing local `starred`, `user_rating`, and `is_discovery` values whenever
/// `preserve_pending_curation` is true OR a live (non-dead-letter) outbox mutation exists
/// for `tracks.id`, eliminating TOCTOU clobber races during long syncs. A `heart:` mark keeps the
/// heart alone, see [`crate::hearts::delivered`].
/// Skips inserting/updating tracks that have a live pending `drop` outbox mutation, a
/// `removed`/`removing`/`expired` tombstone in `discovery_tracks`, or a row in
/// `dropped_song_tombstones` so concurrent or delta syncs can never resurrect a dropped or
/// expired track.
pub async fn upsert_track_exec<'e, E>(
    executor: E,
    track: &LocalTrack,
    preserve_pending_curation: bool,
) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    sqlx::query(
        r#"
        INSERT INTO tracks (
            id, title, artist_id, artist_name, album_id, album_name,
            track_number, disc_number, duration_secs, year, genre,
            bit_rate, suffix, content_type, size_bytes, cover_art_id, path,
            starred, starred_at, user_rating, play_count, last_played_at, musicbrainz_id,
            is_discovery, created_at, rg_track_gain, rg_album_gain, rg_track_peak, rg_album_peak,
            updated_at
        )
        SELECT
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
            CASE
                WHEN ? OR EXISTS (
                    SELECT 1 FROM discovery_tracks
                    WHERE song_id = ? AND LOWER(status) = 'pending'
                )
                THEN 1
                ELSE 0
            END,
            ?, ?, ?, ?, ?, ?
        WHERE NOT EXISTS (
            SELECT 1 FROM mutation_outbox
            WHERE song_id = ? AND dead_letter = 0 AND kind = 'drop'
        )
          AND NOT EXISTS (
            SELECT 1 FROM discovery_tracks
            WHERE song_id = ? AND LOWER(status) IN ('removed', 'removing', 'expired')
        )
          AND NOT EXISTS (
            SELECT 1 FROM dropped_song_tombstones dst
            WHERE dst.song_id = ?
        )
        ON CONFLICT(id) DO UPDATE SET
            title = excluded.title,
            artist_id = COALESCE(excluded.artist_id, tracks.artist_id),
            artist_name = excluded.artist_name,
            album_id = COALESCE(excluded.album_id, tracks.album_id),
            album_name = excluded.album_name,
            track_number = COALESCE(excluded.track_number, tracks.track_number),
            disc_number = COALESCE(excluded.disc_number, tracks.disc_number),
            duration_secs = excluded.duration_secs,
            year = COALESCE(excluded.year, tracks.year),
            genre = COALESCE(excluded.genre, tracks.genre),
            bit_rate = COALESCE(excluded.bit_rate, tracks.bit_rate),
            suffix = COALESCE(excluded.suffix, tracks.suffix),
            content_type = COALESCE(excluded.content_type, tracks.content_type),
            size_bytes = COALESCE(excluded.size_bytes, tracks.size_bytes),
            cover_art_id = COALESCE(excluded.cover_art_id, tracks.cover_art_id),
            path = COALESCE(excluded.path, tracks.path),
            starred = CASE
                WHEN ? OR EXISTS (
                    SELECT 1 FROM mutation_outbox
                    WHERE song_id = tracks.id AND dead_letter = 0
                ) OR EXISTS (SELECT 1 FROM sync_cursor WHERE key = 'heart:' || tracks.id)
                THEN tracks.starred
                ELSE excluded.starred
            END,
            starred_at = CASE
                WHEN ? OR EXISTS (
                    SELECT 1 FROM mutation_outbox
                    WHERE song_id = tracks.id AND dead_letter = 0
                ) OR EXISTS (SELECT 1 FROM sync_cursor WHERE key = 'heart:' || tracks.id)
                THEN tracks.starred_at
                WHEN excluded.starred = 1
                THEN COALESCE(excluded.starred_at, tracks.starred_at)
                ELSE NULL
            END,
            user_rating = CASE
                WHEN ? OR EXISTS (
                    SELECT 1 FROM mutation_outbox
                    WHERE song_id = tracks.id AND dead_letter = 0
                )
                THEN tracks.user_rating
                ELSE excluded.user_rating
            END,
            play_count = MAX(tracks.play_count, excluded.play_count),
            last_played_at = CASE WHEN excluded.last_played_at > COALESCE(tracks.last_played_at, 0)
                THEN excluded.last_played_at ELSE tracks.last_played_at END,
            musicbrainz_id = COALESCE(excluded.musicbrainz_id, tracks.musicbrainz_id),
            is_discovery = CASE
                WHEN ? OR EXISTS (
                    SELECT 1 FROM mutation_outbox
                    WHERE song_id = tracks.id AND dead_letter = 0
                )
                THEN tracks.is_discovery
                WHEN excluded.is_discovery = 1 OR EXISTS (
                    SELECT 1 FROM discovery_tracks
                    WHERE song_id = tracks.id AND LOWER(status) = 'pending'
                )
                THEN 1
                ELSE 0
            END,
            created_at = COALESCE(excluded.created_at, tracks.created_at),
            rg_track_gain = COALESCE(excluded.rg_track_gain, tracks.rg_track_gain),
            rg_album_gain = COALESCE(excluded.rg_album_gain, tracks.rg_album_gain),
            rg_track_peak = COALESCE(excluded.rg_track_peak, tracks.rg_track_peak),
            rg_album_peak = COALESCE(excluded.rg_album_peak, tracks.rg_album_peak),
            updated_at = excluded.updated_at
        "#,
    )
    .bind(&track.id)
    .bind(&track.title)
    .bind(&track.artist_id)
    .bind(&track.artist_name)
    .bind(&track.album_id)
    .bind(&track.album_name)
    .bind(track.track_number)
    .bind(track.disc_number)
    .bind(track.duration_secs)
    .bind(track.year)
    .bind(&track.genre)
    .bind(track.bit_rate)
    .bind(&track.suffix)
    .bind(&track.content_type)
    .bind(track.size_bytes)
    .bind(&track.cover_art_id)
    .bind(&track.path)
    .bind(track.starred)
    .bind(track.starred_at)
    .bind(track.user_rating)
    .bind(track.play_count)
    .bind(track.last_played_at)
    .bind(&track.musicbrainz_id)
    .bind(track.is_discovery)
    .bind(&track.id)
    .bind(&track.created_at)
    .bind(track.rg_track_gain)
    .bind(track.rg_album_gain)
    .bind(track.rg_track_peak)
    .bind(track.rg_album_peak)
    .bind(track.updated_at)
    .bind(&track.id)
    .bind(&track.id)
    .bind(&track.id)
    .bind(preserve_pending_curation)
    .bind(preserve_pending_curation)
    .bind(preserve_pending_curation)
    .bind(preserve_pending_curation)
    .execute(executor)
    .await?;
    Ok(())
}

/// Inserts or updates a track in the local mirror.
/// When `preserve_pending_curation` is true (or a pending outbox row exists for `track.id`),
/// existing local `starred`, `user_rating`, and `is_discovery` values are preserved.
pub async fn upsert_track(
    pool: &SqlitePool,
    track: &LocalTrack,
    preserve_pending_curation: bool,
) -> CoreResult<()> {
    upsert_track_exec(pool, track, preserve_pending_curation).await
}

pub async fn upsert_playlist_exec<'e, E>(executor: E, playlist: &LocalPlaylist) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    upsert_playlist_exec_inner(executor, playlist, true).await
}

/// Upserts a playlist row writing `offline_priority` authoritatively (allowing `true` -> `false`
/// transitions when Soulbeet disables offline priority for a contextual mix).
pub async fn upsert_playlist_authoritative_exec<'e, E>(
    executor: E,
    playlist: &LocalPlaylist,
) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    upsert_playlist_exec_inner(executor, playlist, false).await
}

async fn upsert_playlist_exec_inner<'e, E>(
    executor: E,
    playlist: &LocalPlaylist,
    preserve_offline_priority: bool,
) -> CoreResult<()>
where
    E: Executor<'e, Database = Sqlite>,
{
    let sql = if preserve_offline_priority {
        r#"
        INSERT INTO playlists (
            id, name, comment, owner, song_count, duration_secs,
            cover_art_id, is_smart, kind, slug, changed_at, offline_priority, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            comment = excluded.comment,
            owner = excluded.owner,
            song_count = excluded.song_count,
            duration_secs = excluded.duration_secs,
            cover_art_id = COALESCE(excluded.cover_art_id, playlists.cover_art_id),
            is_smart = excluded.is_smart,
            kind = excluded.kind,
            slug = excluded.slug,
            changed_at = excluded.changed_at,
            offline_priority = CASE
                WHEN excluded.offline_priority != 0 THEN 1
                ELSE playlists.offline_priority
            END,
            updated_at = excluded.updated_at
        "#
    } else {
        r#"
        INSERT INTO playlists (
            id, name, comment, owner, song_count, duration_secs,
            cover_art_id, is_smart, kind, slug, changed_at, offline_priority, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            comment = excluded.comment,
            owner = excluded.owner,
            song_count = excluded.song_count,
            duration_secs = excluded.duration_secs,
            cover_art_id = COALESCE(excluded.cover_art_id, playlists.cover_art_id),
            is_smart = excluded.is_smart,
            kind = excluded.kind,
            slug = excluded.slug,
            changed_at = excluded.changed_at,
            offline_priority = excluded.offline_priority,
            updated_at = excluded.updated_at
        "#
    };
    sqlx::query(sql)
        .bind(&playlist.id)
        .bind(&playlist.name)
        .bind(&playlist.comment)
        .bind(&playlist.owner)
        .bind(playlist.song_count)
        .bind(playlist.duration_secs)
        .bind(&playlist.cover_art_id)
        .bind(playlist.is_smart)
        .bind(&playlist.kind)
        .bind(&playlist.slug)
        .bind(&playlist.changed_at)
        .bind(playlist.offline_priority)
        .bind(playlist.updated_at)
        .execute(executor)
        .await?;
    Ok(())
}

pub async fn upsert_playlist(pool: &SqlitePool, playlist: &LocalPlaylist) -> CoreResult<()> {
    upsert_playlist_exec(pool, playlist).await
}

pub async fn replace_playlist_tracks_tx(
    tx: &mut Transaction<'_, Sqlite>,
    playlist_id: &str,
    track_ids: &[String],
) -> CoreResult<()> {
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut **tx)
        .await?;

    for (idx, track_id) in track_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, position, track_id) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(idx as i64)
        .bind(track_id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

pub async fn replace_playlist_tracks(
    pool: &SqlitePool,
    playlist_id: &str,
    track_ids: &[String],
) -> CoreResult<()> {
    let mut tx = pool.begin().await?;
    replace_playlist_tracks_tx(&mut tx, playlist_id, track_ids).await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes a playlist, its track memberships, and its playlist offline pin inside a single
/// SQLite transaction. Returns `(playlist_deleted, pin_removed)`.
pub async fn delete_playlist_local(
    pool: &SqlitePool,
    playlist_id: &str,
) -> CoreResult<(bool, bool)> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;
    let pin_res =
        sqlx::query("DELETE FROM offline_pins WHERE target_kind = 'playlist' AND target_id = ?")
            .bind(playlist_id)
            .execute(&mut *tx)
            .await?;
    let pl_res = sqlx::query("DELETE FROM playlists WHERE id = ?")
        .bind(playlist_id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((pl_res.rows_affected() > 0, pin_res.rows_affected() > 0))
}

/// Deletes an album, its tracks, any playlist/discovery/offline-download references to those
/// tracks, and its album/track offline pins inside a single SQLite transaction, updating affected
/// playlist and artist counts. Returns `(album_deleted, pin_removed, removed_offline_paths)`.
pub async fn delete_album_local(
    pool: &SqlitePool,
    album_id: &str,
) -> CoreResult<(bool, bool, Vec<String>)> {
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let artist_id: Option<String> =
        sqlx::query_scalar("SELECT artist_id FROM albums WHERE id = ?")
            .bind(album_id)
            .fetch_optional(&mut *tx)
            .await?
            .flatten();
    let track_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM tracks WHERE album_id = ?")
            .bind(album_id)
            .fetch_all(&mut *tx)
            .await?;
    let affected_playlists: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT playlist_id FROM playlist_tracks WHERE track_id IN (SELECT id FROM tracks WHERE album_id = ?)",
    )
    .bind(album_id)
    .fetch_all(&mut *tx)
    .await?;

    let now = now_unix();
    let mut offline_paths = Vec::new();
    let mut track_pin_removed = false;
    for tid in &track_ids {
        if let Some(local_path) = sqlx::query_scalar::<_, String>(
            "SELECT local_path FROM offline_downloads WHERE track_id = ?",
        )
        .bind(tid)
        .fetch_optional(&mut *tx)
        .await?
        {
            offline_paths.push(local_path);
        }
        sqlx::query("DELETE FROM offline_downloads WHERE track_id = ?")
            .bind(tid)
            .execute(&mut *tx)
            .await?;
        let tp =
            sqlx::query("DELETE FROM offline_pins WHERE target_kind = 'track' AND target_id = ?")
                .bind(tid)
                .execute(&mut *tx)
                .await?;
        if tp.rows_affected() > 0 {
            track_pin_removed = true;
        }
        sqlx::query("DELETE FROM track_sonic_neighbors WHERE song_id = ? OR neighbor_song_id = ?")
            .bind(tid)
            .bind(tid)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM track_sonic_meta WHERE song_id = ?")
            .bind(tid)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT OR REPLACE INTO dropped_song_tombstones (song_id, dropped_at) VALUES (?, ?)",
        )
        .bind(tid)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }

    sqlx::query(
        "DELETE FROM playlist_tracks WHERE track_id IN (SELECT id FROM tracks WHERE album_id = ?)",
    )
    .bind(album_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM discovery_tracks WHERE song_id IN (SELECT id FROM tracks WHERE album_id = ?)",
    )
    .bind(album_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM tracks WHERE album_id = ?")
        .bind(album_id)
        .execute(&mut *tx)
        .await?;
    let pin_res =
        sqlx::query("DELETE FROM offline_pins WHERE target_kind = 'album' AND target_id = ?")
            .bind(album_id)
            .execute(&mut *tx)
            .await?;
    let album_res = sqlx::query("DELETE FROM albums WHERE id = ?")
        .bind(album_id)
        .execute(&mut *tx)
        .await?;

    for pid in affected_playlists {
        sqlx::query(
            r#"
            UPDATE playlists
            SET song_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = playlists.id),
                duration_secs = COALESCE(
                    (SELECT SUM(t.duration_secs)
                     FROM playlist_tracks pt
                     JOIN tracks t ON t.id = pt.track_id
                     WHERE pt.playlist_id = playlists.id),
                    0
                )
            WHERE id = ?
            "#,
        )
        .bind(&pid)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(aid) = artist_id {
        sqlx::query(
            "UPDATE artists SET album_count = (SELECT COUNT(*) FROM albums WHERE artist_id = ?) WHERE id = ?",
        )
        .bind(&aid)
        .bind(&aid)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok((
        album_res.rows_affected() > 0,
        pin_res.rows_affected() > 0 || track_pin_removed,
        offline_paths,
    ))
}

/// Deletes specific tracks from the local SQLite mirror along with their playlist/discovery
/// memberships, sonic neighbor/meta entries, track pins, and offline download rows inside a
/// single SQLite transaction, updating affected album/playlist counts and pruning any album
/// that becomes empty.
/// Returns `(tracks_removed, pin_removed, removed_offline_paths)`.
pub async fn delete_tracks_local(
    pool: &SqlitePool,
    song_ids: &[String],
) -> CoreResult<(u64, bool, Vec<String>)> {
    let ids: Vec<&str> = song_ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if ids.is_empty() {
        return Ok((0, false, Vec::new()));
    }
    let mut tx = pool.begin().await?;
    let res = delete_tracks_local_tx(&mut tx, &ids, true).await?;
    tx.commit().await?;
    Ok(res)
}

/// Transactional helper shared by [`delete_tracks_local`] and `OutboxMutation::Drop`.
/// When `delete_discovery_rows` is `false`, `discovery_tracks` tombstones (e.g. `status = 'removed'`)
/// are preserved so concurrent syncs and Endless keep treating the dropped track as excluded.
pub(crate) async fn delete_tracks_local_tx(
    tx: &mut Transaction<'_, Sqlite>,
    ids: &[&str],
    delete_discovery_rows: bool,
) -> CoreResult<(u64, bool, Vec<String>)> {
    let now = now_unix();
    let mut removed: u64 = 0;
    let mut pin_removed = false;
    let mut offline_paths = Vec::new();
    let mut affected_albums: HashSet<String> = HashSet::new();
    let mut affected_playlists: HashSet<String> = HashSet::new();

    for &raw_id in ids {
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        sqlx::query(
            "INSERT OR REPLACE INTO dropped_song_tombstones (song_id, dropped_at) VALUES (?, ?)",
        )
        .bind(id)
        .bind(now)
        .execute(&mut **tx)
        .await?;
        if let Some(album_id) =
            sqlx::query_scalar::<_, Option<String>>("SELECT album_id FROM tracks WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?
                .flatten()
        {
            affected_albums.insert(album_id);
        }
        let pls: Vec<String> =
            sqlx::query_scalar("SELECT DISTINCT playlist_id FROM playlist_tracks WHERE track_id = ?")
                .bind(id)
                .fetch_all(&mut **tx)
                .await?;
        affected_playlists.extend(pls);

        if let Some(local_path) = sqlx::query_scalar::<_, String>(
            "SELECT local_path FROM offline_downloads WHERE track_id = ?",
        )
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        {
            offline_paths.push(local_path);
        }
        sqlx::query("DELETE FROM offline_downloads WHERE track_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        let tp =
            sqlx::query("DELETE FROM offline_pins WHERE target_kind = 'track' AND target_id = ?")
                .bind(id)
                .execute(&mut **tx)
                .await?;
        if tp.rows_affected() > 0 {
            pin_removed = true;
        }
        sqlx::query("DELETE FROM playlist_tracks WHERE track_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        if delete_discovery_rows {
            sqlx::query("DELETE FROM discovery_tracks WHERE song_id = ?")
                .bind(id)
                .execute(&mut **tx)
                .await?;
        }
        sqlx::query("DELETE FROM track_sonic_neighbors WHERE song_id = ? OR neighbor_song_id = ?")
            .bind(id)
            .bind(id)
            .execute(&mut **tx)
            .await?;
        sqlx::query("DELETE FROM track_sonic_meta WHERE song_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        let res = sqlx::query("DELETE FROM tracks WHERE id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        removed += res.rows_affected();
    }

    for aid in affected_albums {
        let remaining: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE album_id = ?")
            .bind(&aid)
            .fetch_one(&mut **tx)
            .await?;
        if remaining == 0 {
            let artist_id: Option<String> =
                sqlx::query_scalar("SELECT artist_id FROM albums WHERE id = ?")
                    .bind(&aid)
                    .fetch_optional(&mut **tx)
                    .await?
                    .flatten();
            let ap = sqlx::query(
                "DELETE FROM offline_pins WHERE target_kind = 'album' AND target_id = ?",
            )
            .bind(&aid)
            .execute(&mut **tx)
            .await?;
            if ap.rows_affected() > 0 {
                pin_removed = true;
            }
            sqlx::query("DELETE FROM albums WHERE id = ?")
                .bind(&aid)
                .execute(&mut **tx)
                .await?;
            if let Some(art_id) = artist_id {
                sqlx::query(
                    "UPDATE artists SET album_count = (SELECT COUNT(*) FROM albums WHERE artist_id = ?) WHERE id = ?",
                )
                .bind(&art_id)
                .bind(&art_id)
                .execute(&mut **tx)
                .await?;
            }
        } else {
            sqlx::query(
                r#"
                UPDATE albums
                SET song_count = ?,
                    duration_secs = COALESCE((SELECT SUM(duration_secs) FROM tracks WHERE album_id = ?), 0)
                WHERE id = ?
                "#,
            )
            .bind(remaining)
            .bind(&aid)
            .bind(&aid)
            .execute(&mut **tx)
            .await?;
        }
    }

    for pid in affected_playlists {
        sqlx::query(
            r#"
            UPDATE playlists
            SET song_count = (SELECT COUNT(*) FROM playlist_tracks WHERE playlist_id = playlists.id),
                duration_secs = COALESCE(
                    (SELECT SUM(t.duration_secs)
                     FROM playlist_tracks pt
                     JOIN tracks t ON t.id = pt.track_id
                     WHERE pt.playlist_id = playlists.id),
                    0
                )
            WHERE id = ?
            "#,
        )
        .bind(&pid)
        .execute(&mut **tx)
        .await?;
    }

    Ok((removed, pin_removed, offline_paths))
}

pub async fn upsert_discovery_track_tx(
    tx: &mut Transaction<'_, Sqlite>,
    track: &LocalDiscoveryTrack,
    preserve_pending_curation: bool,
) -> CoreResult<()> {
    let normalized_status = track.status.trim().to_ascii_lowercase();
    sqlx::query(
        r#"
        INSERT INTO discovery_tracks (
            id, song_id, artist, title, album, folder_path,
            profile_slug, mix_slug, status, created_at, expires_at, reason_json,
            exclude_from_core_taste, updated_at
        )
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            song_id = COALESCE(excluded.song_id, discovery_tracks.song_id),
            artist = excluded.artist,
            title = excluded.title,
            album = excluded.album,
            folder_path = excluded.folder_path,
            profile_slug = excluded.profile_slug,
            mix_slug = excluded.mix_slug,
            status = CASE
                WHEN ? OR (
                    COALESCE(excluded.song_id, discovery_tracks.song_id) IS NOT NULL
                    AND EXISTS (
                        SELECT 1 FROM mutation_outbox
                        WHERE song_id = COALESCE(excluded.song_id, discovery_tracks.song_id)
                          AND dead_letter = 0
                    )
                )
                THEN discovery_tracks.status
                ELSE excluded.status
            END,
            created_at = COALESCE(excluded.created_at, discovery_tracks.created_at),
            expires_at = excluded.expires_at,
            reason_json = COALESCE(excluded.reason_json, discovery_tracks.reason_json),
            exclude_from_core_taste = excluded.exclude_from_core_taste,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(&track.id)
    .bind(&track.song_id)
    .bind(&track.artist)
    .bind(&track.title)
    .bind(&track.album)
    .bind(&track.folder_path)
    .bind(&track.profile_slug)
    .bind(&track.mix_slug)
    .bind(&normalized_status)
    .bind(&track.created_at)
    .bind(&track.expires_at)
    .bind(&track.reason_json)
    .bind(track.exclude_from_core_taste)
    .bind(track.updated_at)
    .bind(preserve_pending_curation)
    .execute(&mut **tx)
    .await?;

    if !preserve_pending_curation {
        if let Some(song_id) = &track.song_id {
            let is_pending = normalized_status == "pending";
            sqlx::query(
                r#"
                UPDATE tracks
                SET is_discovery = ?
                WHERE id = ?
                  AND NOT EXISTS (
                      SELECT 1 FROM mutation_outbox
                      WHERE song_id = tracks.id AND dead_letter = 0
                  )
                "#,
            )
            .bind(is_pending)
            .bind(song_id)
            .execute(&mut **tx)
            .await?;
        }
    }
    Ok(())
}

pub async fn upsert_discovery_track(
    pool: &SqlitePool,
    track: &LocalDiscoveryTrack,
    preserve_pending_curation: bool,
) -> CoreResult<()> {
    let mut tx = pool.begin().await?;
    upsert_discovery_track_tx(&mut tx, track, preserve_pending_curation).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn pending_outbox_song_ids(pool: &SqlitePool) -> CoreResult<HashSet<String>> {
    let ids = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT song_id FROM mutation_outbox WHERE dead_letter = 0",
    )
    .fetch_all(pool)
    .await?;
    Ok(ids.into_iter().collect())
}

/// Removes `dropped_song_tombstones` rows for the specified `song_ids` inside an existing
/// SQLite transaction.
pub async fn clear_dropped_song_tombstones_tx(
    tx: &mut Transaction<'_, Sqlite>,
    song_ids: &[String],
) -> CoreResult<()> {
    for raw_id in song_ids {
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        sqlx::query("DELETE FROM dropped_song_tombstones WHERE song_id = ?")
            .bind(id)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}

/// Removes `dropped_song_tombstones` rows for the specified `song_ids`.
pub async fn clear_dropped_song_tombstones(
    pool: &SqlitePool,
    song_ids: &[String],
) -> CoreResult<()> {
    if song_ids.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    clear_dropped_song_tombstones_tx(&mut tx, song_ids).await?;
    tx.commit().await?;
    Ok(())
}

/// Returns true when `song_id` has a live pending `drop` outbox mutation, a
/// `removed`/`removing`/`expired` tombstone in `discovery_tracks`, or a row in
/// `dropped_song_tombstones`.
pub(crate) async fn is_song_locally_dropped_exec<'e, E>(
    executor: E,
    song_id: &str,
) -> CoreResult<bool>
where
    E: Executor<'e, Database = Sqlite>,
{
    let trimmed = song_id.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }
    let dropped: i64 = sqlx::query_scalar(
        r#"
        SELECT EXISTS(
            SELECT 1 FROM mutation_outbox
            WHERE song_id = ?1 AND dead_letter = 0 AND kind = 'drop'
        ) OR EXISTS(
            SELECT 1 FROM discovery_tracks
            WHERE song_id = ?1 AND LOWER(status) IN ('removed', 'removing', 'expired')
        ) OR EXISTS(
            SELECT 1 FROM dropped_song_tombstones
            WHERE song_id = ?1
        )
        "#,
    )
    .bind(trimmed)
    .fetch_one(executor)
    .await?;
    Ok(dropped != 0)
}

/// Returns all `song_id`s currently excluded locally because of a pending `drop` outbox
/// mutation, a `removed`/`removing`/`expired` discovery tombstone, or a row in
/// `dropped_song_tombstones`.
pub(crate) async fn locally_dropped_song_ids(pool: &SqlitePool) -> CoreResult<HashSet<String>> {
    let rows: Vec<String> = sqlx::query_scalar(
        r#"
        SELECT song_id FROM mutation_outbox
        WHERE dead_letter = 0 AND kind = 'drop'
        UNION
        SELECT song_id FROM discovery_tracks
        WHERE song_id IS NOT NULL AND LOWER(status) IN ('removed', 'removing', 'expired')
        UNION
        SELECT song_id FROM dropped_song_tombstones
        "#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Returns all `song_id`s currently disliked locally (`tracks.user_rating = 1` or whose latest
/// live `mutation_outbox` `rate` mutation sets `rating == 1`).
pub(crate) async fn locally_disliked_song_ids(pool: &SqlitePool) -> CoreResult<HashSet<String>> {
    let track_ids: Vec<String> =
        sqlx::query_scalar("SELECT id FROM tracks WHERE user_rating = 1")
            .fetch_all(pool)
            .await?;
    let mut disliked: HashSet<String> = track_ids.into_iter().collect();

    let outbox_rates: Vec<(String, String)> = sqlx::query_as(
        "SELECT song_id, payload_json FROM mutation_outbox WHERE dead_letter = 0 AND kind = 'rate' ORDER BY seq ASC",
    )
    .fetch_all(pool)
    .await?;
    for (song_id, payload_json) in outbox_rates {
        if let Ok(crate::models::OutboxMutation::Rate { rating, .. }) =
            serde_json::from_str::<crate::models::OutboxMutation>(&payload_json)
        {
            if rating == 1 {
                disliked.insert(song_id);
            } else {
                disliked.remove(&song_id);
            }
        }
    }
    Ok(disliked)
}

/// Returns true when `song_id` is currently a pending discovery track according to local SQLite
/// (`tracks.is_discovery`, `discovery_tracks.status = 'pending'`, or a staged `Discovery/` path
/// that has not been optimistically promoted, starred, or removed).
pub async fn is_song_pending_discovery_exec<'e, E>(
    executor: E,
    song_id: &str,
) -> CoreResult<bool>
where
    E: Executor<'e, Database = Sqlite>,
{
    let trimmed = song_id.trim();
    if trimmed.is_empty() {
        return Ok(false);
    }

    let row: (Option<bool>, Option<String>, Option<bool>, i64, i64, i64) = sqlx::query_as(
        r#"
        SELECT
            (SELECT is_discovery FROM tracks WHERE id = ?1 LIMIT 1),
            (SELECT path FROM tracks WHERE id = ?1 LIMIT 1),
            (SELECT starred FROM tracks WHERE id = ?1 LIMIT 1),
            (SELECT COUNT(1) FROM discovery_tracks WHERE song_id = ?1 AND LOWER(status) = 'pending'),
            (SELECT COUNT(1) FROM discovery_tracks WHERE song_id = ?1 AND LOWER(status) != 'pending'),
            (SELECT COUNT(1) FROM mutation_outbox WHERE song_id = ?1 AND dead_letter = 0 AND kind IN ('keep', 'drop'))
        "#,
    )
    .bind(trimmed)
    .fetch_one(executor)
    .await?;

    let (track_is_discovery, track_path, track_starred, pending_dt, resolved_dt, live_keep_drop) =
        row;
    if track_is_discovery.unwrap_or(false) || pending_dt > 0 {
        return Ok(true);
    }
    if !track_starred.unwrap_or(false)
        && resolved_dt == 0
        && live_keep_drop == 0
        && track_path
            .as_deref()
            .is_some_and(crate::sync::is_discovery_path)
    {
        return Ok(true);
    }
    Ok(false)
}

/// Pool convenience wrapper around [`is_song_pending_discovery_exec`].
pub async fn is_song_pending_discovery(pool: &SqlitePool, song_id: &str) -> CoreResult<bool> {
    is_song_pending_discovery_exec(pool, song_id).await
}

/// Hydrates `LocalTrack.is_discovery` across all read paths so pending discovery tracks are
/// consistently flagged even when `tracks.is_discovery` was not yet set (for example when
/// Navidrome reports fake metadata paths or a cached row predates nested `Discovery/` path
/// detection), while preserving optimistic local Keep / Star / Drop state.
pub async fn hydrate_tracks_discovery_flags(
    pool: &SqlitePool,
    tracks: &mut [LocalTrack],
) -> CoreResult<()> {
    find_discovery_songs(pool, tracks).await?;
    let staged: Vec<String> = tracks.iter().filter(|t| t.is_discovery).map(|t| t.id.clone()).collect();
    let mut seasonal: HashSet<String> = HashSet::new();
    for chunk in staged.chunks(TRACK_ID_BATCH_SIZE) {
        let mut qb = QueryBuilder::<Sqlite>::new(format!(
            "SELECT song_id FROM discovery_tracks WHERE LOWER(status) = 'pending' AND NOT {NON_SEASONAL_DISCOVERY_SQL} AND song_id IN (",
        ));
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        seasonal.extend(qb.build_query_scalar::<String>().fetch_all(pool).await?);
    }
    for track in tracks.iter_mut().filter(|t| t.is_discovery) {
        track.is_seasonal = seasonal.contains(&track.id)
            || track.path.as_deref().is_some_and(shared::recommendation::is_seasonal_discovery_path);
    }
    Ok(())
}

async fn find_discovery_songs(pool: &SqlitePool, tracks: &mut [LocalTrack]) -> CoreResult<()> {
    let mut unchecked_ids: Vec<String> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for track in tracks.iter() {
        if !track.is_discovery && seen.insert(track.id.as_str()) {
            unchecked_ids.push(track.id.clone());
        }
    }
    if unchecked_ids.is_empty() {
        return Ok(());
    }

    let mut pending_dt_ids: HashSet<String> = HashSet::new();
    let mut resolved_dt_ids: HashSet<String> = HashSet::new();
    for chunk in unchecked_ids.chunks(TRACK_ID_BATCH_SIZE) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT song_id, LOWER(status) FROM discovery_tracks WHERE song_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(id);
        }
        sep.push_unseparated(")");
        let rows: Vec<(Option<String>, String)> = qb.build_query_as().fetch_all(pool).await?;
        for (song_id_opt, status) in rows {
            if let Some(sid) = song_id_opt {
                if status == "pending" {
                    pending_dt_ids.insert(sid);
                } else {
                    resolved_dt_ids.insert(sid);
                }
            }
        }
    }

    let mut path_candidates: Vec<String> = Vec::new();
    let mut seen_path: HashSet<&str> = HashSet::new();
    for track in tracks.iter() {
        if !track.is_discovery
            && !track.starred
            && !pending_dt_ids.contains(&track.id)
            && !resolved_dt_ids.contains(&track.id)
            && track
                .path
                .as_deref()
                .is_some_and(crate::sync::is_discovery_path)
            && seen_path.insert(track.id.as_str())
        {
            path_candidates.push(track.id.clone());
        }
    }

    let mut live_keep_drop_ids: HashSet<String> = HashSet::new();
    if !path_candidates.is_empty() {
        for chunk in path_candidates.chunks(TRACK_ID_BATCH_SIZE) {
            let mut qb = QueryBuilder::<Sqlite>::new(
                "SELECT DISTINCT song_id FROM mutation_outbox WHERE dead_letter = 0 AND kind IN ('keep', 'drop') AND song_id IN (",
            );
            let mut sep = qb.separated(", ");
            for id in chunk {
                sep.push_bind(id);
            }
            sep.push_unseparated(")");
            let rows: Vec<String> = qb.build_query_scalar().fetch_all(pool).await?;
            live_keep_drop_ids.extend(rows);
        }
    }

    for track in tracks.iter_mut() {
        if track.is_discovery {
            continue;
        }
        if pending_dt_ids.contains(&track.id)
            || (!track.starred
                && !resolved_dt_ids.contains(&track.id)
                && !live_keep_drop_ids.contains(&track.id)
                && track
                    .path
                    .as_deref()
                    .is_some_and(crate::sync::is_discovery_path))
        {
            track.is_discovery = true;
        }
    }
    Ok(())
}

pub async fn get_track(pool: &SqlitePool, track_id: &str) -> CoreResult<Option<LocalTrack>> {
    let mut row = sqlx::query_as::<_, LocalTrack>("SELECT * FROM tracks WHERE id = ?")
        .bind(track_id)
        .fetch_optional(pool)
        .await?;
    if let Some(ref mut track) = row {
        hydrate_tracks_discovery_flags(pool, std::slice::from_mut(track)).await?;
    }
    Ok(row)
}

const TRACK_ID_BATCH_SIZE: usize = 500;

/// Fetches tracks for the given IDs, chunking queries to stay well below SQLite's variable limit.
/// Preserves the exact input ordering and duplicates while skipping IDs not present in the mirror.
pub async fn get_tracks_by_ids(pool: &SqlitePool, ids: &[String]) -> CoreResult<Vec<LocalTrack>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }

    let mut unique_ids = Vec::with_capacity(ids.len());
    let mut seen = HashSet::with_capacity(ids.len());
    for id in ids {
        if seen.insert(id.as_str()) {
            unique_ids.push(id.as_str());
        }
    }

    let mut by_id: HashMap<String, LocalTrack> = HashMap::with_capacity(unique_ids.len());
    for chunk in unique_ids.chunks(TRACK_ID_BATCH_SIZE) {
        let mut qb = QueryBuilder::<Sqlite>::new("SELECT * FROM tracks WHERE id IN (");
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        let mut rows = qb.build_query_as::<LocalTrack>().fetch_all(pool).await?;
        hydrate_tracks_discovery_flags(pool, &mut rows).await?;
        for row in rows {
            by_id.insert(row.id.clone(), row);
        }
    }

    let mut ordered = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(track) = by_id.get(id) {
            ordered.push(track.clone());
        }
    }
    Ok(ordered)
}

pub async fn list_tracks_for_playlist(
    pool: &SqlitePool,
    playlist_id: &str,
) -> CoreResult<Vec<LocalTrack>> {
    let mut rows = sqlx::query_as::<_, LocalTrack>(
        r#"
        SELECT t.*
        FROM playlist_tracks pt
        INNER JOIN tracks t ON t.id = pt.track_id
        WHERE pt.playlist_id = ?
        ORDER BY pt.position ASC
        "#,
    )
    .bind(playlist_id)
    .fetch_all(pool)
    .await?;
    hydrate_tracks_discovery_flags(pool, &mut rows).await?;
    Ok(rows)
}

pub async fn get_album(pool: &SqlitePool, album_id: &str) -> CoreResult<Option<LocalAlbum>> {
    let row = sqlx::query_as::<_, LocalAlbum>("SELECT * FROM albums WHERE id = ?")
        .bind(album_id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn get_artist(pool: &SqlitePool, artist_id: &str) -> CoreResult<Option<LocalArtist>> {
    let row = sqlx::query_as::<_, LocalArtist>("SELECT * FROM artists WHERE id = ?")
        .bind(artist_id)
        .fetch_optional(pool)
        .await?;
    Ok(row)
}

pub async fn list_artists(pool: &SqlitePool) -> CoreResult<Vec<LocalArtist>> {
    let rows =
        sqlx::query_as::<_, LocalArtist>("SELECT * FROM artists ORDER BY name COLLATE NOCASE ASC")
            .fetch_all(pool)
            .await?;
    Ok(rows)
}

pub async fn list_albums(
    pool: &SqlitePool,
    artist_id: Option<&str>,
) -> CoreResult<Vec<LocalAlbum>> {
    let rows = if let Some(aid) = artist_id {
        sqlx::query_as::<_, LocalAlbum>(
            "SELECT * FROM albums WHERE artist_id = ? ORDER BY COALESCE(year, 0) DESC, name COLLATE NOCASE ASC",
        )
        .bind(aid)
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, LocalAlbum>("SELECT * FROM albums ORDER BY name COLLATE NOCASE ASC")
            .fetch_all(pool)
            .await?
    };
    Ok(rows)
}

pub async fn list_tracks_by_album(
    pool: &SqlitePool,
    album_id: &str,
) -> CoreResult<Vec<LocalTrack>> {
    let mut rows = sqlx::query_as::<_, LocalTrack>(
        r#"
        SELECT * FROM tracks
        WHERE album_id = ?
        ORDER BY COALESCE(disc_number, 1) ASC, COALESCE(track_number, 0) ASC, title COLLATE NOCASE ASC
        "#,
    )
    .bind(album_id)
    .fetch_all(pool)
    .await?;
    hydrate_tracks_discovery_flags(pool, &mut rows).await?;
    Ok(rows)
}

fn push_track_list_from_where<'a>(
    qb: &mut QueryBuilder<'a, Sqlite>,
    fts_query: Option<&'a str>,
    offline_exclusions: Option<&'a str>,
    starred_only: bool,
    join_albums: bool,
) {
    if fts_query.is_some() {
        qb.push(" FROM tracks_fts INNER JOIN tracks t ON t.rowid = tracks_fts.rowid");
    } else {
        qb.push(" FROM tracks t");
    }
    if let Some(excluded) = offline_exclusions {
        qb.push(" INNER JOIN offline_downloads od ON od.track_id = t.id");
        qb.push(" AND od.track_id NOT IN (SELECT value FROM json_each(")
            .push_bind(excluded)
            .push("))");
    }
    if join_albums {
        qb.push(" LEFT JOIN albums a ON a.id = t.album_id");
    }
    let mut has_where = false;
    if let Some(fts) = fts_query {
        qb.push(" WHERE tracks_fts MATCH ");
        qb.push_bind(fts);
        has_where = true;
    }
    if starred_only {
        qb.push(if has_where { " AND " } else { " WHERE " });
        qb.push("t.starred = 1");
    }
}

fn track_sort_order_by(sort: TrackSort, ascending: bool) -> &'static str {
    match (sort, ascending) {
        (TrackSort::Title, true) => {
            "t.title COLLATE NOCASE ASC, t.artist_name COLLATE NOCASE ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.id ASC"
        }
        (TrackSort::Title, false) => {
            "t.title COLLATE NOCASE DESC, t.artist_name COLLATE NOCASE ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.id ASC"
        }
        (TrackSort::Artist, true) => {
            "t.artist_name COLLATE NOCASE ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Artist, false) => {
            "t.artist_name COLLATE NOCASE DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Album, true) => {
            "t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Album, false) => {
            "t.album_name COLLATE NOCASE DESC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::RecentlyAdded, true) => {
            "CASE WHEN COALESCE(NULLIF(t.created_at, ''), NULLIF(a.created_at, ''), '') = '' THEN 1 ELSE 0 END ASC, COALESCE(NULLIF(t.created_at, ''), NULLIF(a.created_at, ''), '') ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::RecentlyAdded, false) => {
            "COALESCE(NULLIF(t.created_at, ''), NULLIF(a.created_at, ''), '') DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::PlayCount, true) => {
            "t.play_count ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::PlayCount, false) => {
            "t.play_count DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Rating, true) => {
            "t.user_rating ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Rating, false) => {
            "t.user_rating DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Year, true) => {
            "t.year IS NULL ASC, t.year ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Year, false) => {
            "t.year IS NULL ASC, t.year DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Duration, true) => {
            "t.duration_secs ASC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
        (TrackSort::Duration, false) => {
            "t.duration_secs DESC, t.album_name COLLATE NOCASE ASC, COALESCE(t.disc_number, 0) ASC, COALESCE(t.track_number, 0) ASC, t.title COLLATE NOCASE ASC, t.id ASC"
        }
    }
}

pub async fn list_tracks(pool: &SqlitePool, q: &TrackListQuery) -> CoreResult<TrackPage> {
    list_tracks_with_storage(pool, q, &crate::audio_storage::AudioStorage::default()).await
}

pub(crate) async fn list_tracks_with_storage(
    pool: &SqlitePool,
    q: &TrackListQuery,
    storage: &crate::audio_storage::AudioStorage,
) -> CoreResult<TrackPage> {
    let limit = i64::from(if q.limit == 0 { 100 } else { q.limit }.clamp(1, 500));
    let offset = i64::from(q.offset);
    let join_albums = q.sort == TrackSort::RecentlyAdded;

    let fts_query = match q.query.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(trimmed) => match crate::search::build_fts5_query(trimmed) {
            Some(fts) => Some(fts),
            None => {
                return Ok(TrackPage {
                    tracks: Vec::new(),
                    total_count: 0,
                });
            }
        },
        None => None,
    };

    let offline_exclusions = storage.offline_exclusions(pool, q.offline_only).await?;
    // Execute COUNT and SELECT inside one read transaction for snapshot consistency.
    let mut tx = pool.begin().await?;

    let mut count_qb = QueryBuilder::<Sqlite>::new("SELECT COUNT(1)");
    push_track_list_from_where(
        &mut count_qb,
        fts_query.as_deref(),
        offline_exclusions.as_deref(),
        q.starred_only,
        false,
    );
    let total_count: i64 = count_qb.build_query_scalar().fetch_one(&mut *tx).await?;
    let total_u64 = total_count.max(0) as u64;

    if total_count <= 0 || offset >= total_count {
        tx.commit().await?;
        return Ok(TrackPage {
            tracks: Vec::new(),
            total_count: total_u64,
        });
    }

    let mut data_qb = QueryBuilder::<Sqlite>::new("SELECT t.*");
    push_track_list_from_where(
        &mut data_qb,
        fts_query.as_deref(),
        offline_exclusions.as_deref(),
        q.starred_only,
        join_albums,
    );
    data_qb.push(" ORDER BY ");
    data_qb.push(track_sort_order_by(q.sort, q.ascending));
    data_qb.push(" LIMIT ");
    data_qb.push_bind(limit);
    data_qb.push(" OFFSET ");
    data_qb.push_bind(offset);

    let mut tracks = data_qb
        .build_query_as::<LocalTrack>()
        .fetch_all(&mut *tx)
        .await?;

    tx.commit().await?;

    hydrate_tracks_discovery_flags(pool, &mut tracks).await?;

    Ok(TrackPage {
        tracks,
        total_count: total_u64,
    })
}

pub async fn list_playlists(pool: &SqlitePool) -> CoreResult<Vec<LocalPlaylist>> {
    let rows = sqlx::query_as::<_, LocalPlaylist>(
        r#"
        SELECT
            p.id,
            p.name,
            p.comment,
            p.owner,
            CASE
                WHEN EXISTS (SELECT 1 FROM playlist_tracks pt WHERE pt.playlist_id = p.id)
                    THEN (SELECT COUNT(1) FROM playlist_tracks pt WHERE pt.playlist_id = p.id)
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
        WHERE p.kind != 'seasonal'
           OR EXISTS (SELECT 1 FROM playlist_tracks pt WHERE pt.playlist_id = p.id)
           OR p.song_count > 0
        ORDER BY p.updated_at DESC, p.name COLLATE NOCASE ASC
        "#,
    )
    .fetch_all(pool)
    .await?;
    Ok(rows)
}

pub async fn list_starred_tracks(pool: &SqlitePool) -> CoreResult<Vec<LocalTrack>> {
    list_starred_tracks_filtered(pool, false, None).await
}

pub async fn list_starred_tracks_filtered(
    pool: &SqlitePool,
    offline_only: bool,
    limit: Option<i64>,
) -> CoreResult<Vec<LocalTrack>> {
    let mut query = QueryBuilder::<Sqlite>::new("SELECT t.* FROM tracks t ");
    if offline_only {
        query.push("JOIN offline_downloads od ON od.track_id = t.id ");
    }
    query.push("WHERE t.starred = 1 ORDER BY ").push(STARRED_TRACKS_ORDER_BY);
    if let Some(limit) = limit {
        query.push(" LIMIT ").push_bind(limit);
    }
    let mut rows = query.build_query_as::<LocalTrack>().fetch_all(pool).await?;
    hydrate_tracks_discovery_flags(pool, &mut rows).await?;
    Ok(rows)
}

pub async fn list_discovery_triage(
    pool: &SqlitePool,
    pending_only: bool,
) -> CoreResult<Vec<LocalDiscoveryTrack>> {
    let rows = if pending_only {
        sqlx::query_as::<_, LocalDiscoveryTrack>(
            "SELECT * FROM discovery_tracks WHERE LOWER(status) = 'pending' ORDER BY updated_at DESC",
        )
        .fetch_all(pool)
        .await?
    } else {
        sqlx::query_as::<_, LocalDiscoveryTrack>(
            "SELECT * FROM discovery_tracks ORDER BY updated_at DESC",
        )
        .fetch_all(pool)
        .await?
    };
    Ok(rows)
}

/// Lists `discovery_tracks` belonging to the core Discovery Triage queue (excluding seasonal
/// pack tracks, which are managed via their seasonal playlist and calendar auto-expiry).
pub async fn list_triage_queue_only(
    pool: &SqlitePool,
    pending_only: bool,
) -> CoreResult<Vec<LocalDiscoveryTrack>> {
    let sql = if pending_only {
        format!(
            "SELECT * FROM discovery_tracks WHERE LOWER(status) = 'pending' AND {NON_SEASONAL_DISCOVERY_SQL} ORDER BY updated_at DESC"
        )
    } else {
        format!(
            "SELECT * FROM discovery_tracks WHERE {NON_SEASONAL_DISCOVERY_SQL} ORDER BY updated_at DESC"
        )
    };
    let rows = sqlx::query_as::<_, LocalDiscoveryTrack>(&sql)
        .fetch_all(pool)
        .await?;
    Ok(rows)
}

pub async fn library_stats(pool: &SqlitePool) -> CoreResult<LibraryStats> {
    let artist_count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM artists")
        .fetch_one(pool)
        .await?;
    let album_count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM albums")
        .fetch_one(pool)
        .await?;
    let (track_count, starred_track_count): (i64, i64) = sqlx::query_as(
        "SELECT COUNT(1), COALESCE(SUM(CASE WHEN starred = 1 THEN 1 ELSE 0 END), 0) FROM tracks",
    )
    .fetch_one(pool)
    .await?;
    let playlist_count: i64 = sqlx::query_scalar("SELECT COUNT(1) FROM playlists")
        .fetch_one(pool)
        .await?;
    let pending_discovery_sql = format!(
        "SELECT COUNT(1) FROM discovery_tracks WHERE LOWER(status) = 'pending' AND {NON_SEASONAL_DISCOVERY_SQL}"
    );
    let pending_discovery_count: i64 = sqlx::query_scalar(&pending_discovery_sql)
        .fetch_one(pool)
        .await?;

    Ok(LibraryStats {
        artist_count: artist_count.max(0) as u64,
        album_count: album_count.max(0) as u64,
        track_count: track_count.max(0) as u64,
        playlist_count: playlist_count.max(0) as u64,
        starred_track_count: starred_track_count.max(0) as u64,
        pending_discovery_count: pending_discovery_count.max(0) as u64,
        read_whole: get_cursor(pool, crate::sync::CURSOR_LAST_FULL_SYNC).await?.is_some(),
        navidrome: get_cursor(pool, crate::sync::CURSOR_NAVIDROME_LINK)
            .await?
            .and_then(|link| serde_json::from_str(&link).ok()),
    })
}

/// The New picks of the saved queue, with the time of the session they belong to.
const SESSION_PICKS: &str = "playback_session_picks";

pub async fn save_playback_session(
    pool: &SqlitePool,
    session: &PersistedPlaybackSession,
) -> CoreResult<()> {
    let queue_json = serde_json::to_string(&session.queue_track_ids)?;
    let active_play_json = session
        .active_play
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    let mut tx = pool.begin().await?;
    sqlx::query(
        r#"
        INSERT INTO playback_session (id, queue_json, current_index, position_ms, is_playing, source_label,
                                      updated_at, shuffle_order_json, endless_indices_json, active_play_json)
        VALUES (1, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT(id) DO UPDATE SET
            queue_json = excluded.queue_json,
            current_index = excluded.current_index,
            position_ms = excluded.position_ms,
            is_playing = excluded.is_playing,
            source_label = excluded.source_label,
            shuffle_order_json = excluded.shuffle_order_json,
            endless_indices_json = excluded.endless_indices_json,
            active_play_json = excluded.active_play_json,
            updated_at = excluded.updated_at
        "#,
    )
    .bind(queue_json)
    .bind(i64::try_from(session.current_index).unwrap_or(i64::MAX))
    .bind(i64::try_from(session.position_ms).unwrap_or(i64::MAX))
    .bind(session.is_playing)
    .bind(&session.source_label)
    .bind(session.updated_at)
    .bind(serde_json::to_string(&session.shuffle_order)?)
    .bind(serde_json::to_string(&session.endless_indices)?)
    .bind(active_play_json)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT OR REPLACE INTO sync_cursor (key, value, updated_at) VALUES (?, ?, ?)")
        .bind(SESSION_PICKS)
        .bind(serde_json::to_string(&(session.updated_at, &session.pick_indices))?)
        .bind(session.updated_at)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

pub async fn load_playback_session(
    pool: &SqlitePool,
) -> CoreResult<Option<PersistedPlaybackSession>> {
    #[derive(sqlx::FromRow)]
    struct Row {
        queue_json: String,
        shuffle_order_json: String,
        endless_indices_json: String,
        picks_json: Option<String>,
        active_play_json: Option<Vec<u8>>,
        current_index: i64,
        position_ms: i64,
        is_playing: bool,
        source_label: Option<String>,
        updated_at: i64,
    }

    let Some(row) = sqlx::query_as::<_, Row>(
        "SELECT queue_json, shuffle_order_json, endless_indices_json, current_index, position_ms,
                is_playing, source_label, updated_at, active_play_json,
                (SELECT value FROM sync_cursor WHERE key = ?) AS picks_json
         FROM playback_session WHERE id = 1",
    )
    .bind(SESSION_PICKS)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };

    let queue_track_ids: Vec<String> = match serde_json::from_str(&row.queue_json) {
        Ok(ids) => ids,
        Err(err) => {
            tracing::warn!("corrupt playback_session queue_json; resetting row: {err}");
            let _ = sqlx::query("DELETE FROM playback_session WHERE id = 1")
                .execute(pool)
                .await;
            return Ok(None);
        }
    };
    let current_index = row.current_index.max(0) as usize;
    let active_play = row
        .active_play_json
        .as_deref()
        .and_then(|json| serde_json::from_slice::<ActiveDiscoveryPlay>(json).ok())
        .filter(|play| play.matches_song(queue_track_ids.get(current_index).map(String::as_str)));
    // An older version saves a queue without them, so they can belong to the one before.
    let pick_indices = row
        .picks_json
        .and_then(|json| serde_json::from_str::<(i64, Vec<u32>)>(&json).ok())
        .filter(|(saved_at, _)| *saved_at == row.updated_at)
        .map(|(_, picks)| picks)
        .unwrap_or_default();
    Ok(Some(PersistedPlaybackSession {
        active_play,
        pick_indices,
        queue_track_ids,
        shuffle_order: serde_json::from_str(&row.shuffle_order_json).unwrap_or_default(),
        endless_indices: serde_json::from_str(&row.endless_indices_json).unwrap_or_default(),
        current_index,
        position_ms: row.position_ms.max(0) as u64,
        is_playing: row.is_playing,
        source_label: row.source_label,
        updated_at: row.updated_at,
    }))
}

// --- Offline Sonic Neighbors & Audio Metadata ---

/// Atomically replaces all cached sonic metadata and top-K nearest neighbor edges
/// inside a single SQLite transaction.
pub async fn replace_sonic_neighbors_tx(
    pool: &SqlitePool,
    entries: &[SonicNeighborsEntry],
) -> CoreResult<()> {
    let mut tx = pool.begin().await?;
    sqlx::query("DELETE FROM track_sonic_neighbors")
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM track_sonic_meta")
        .execute(&mut *tx)
        .await?;

    const META_CHUNK: usize = 200;
    let valid_entries: Vec<&SonicNeighborsEntry> = entries
        .iter()
        .filter(|e| !e.song_id.trim().is_empty())
        .collect();

    for chunk in valid_entries.chunks(META_CHUNK) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "INSERT OR REPLACE INTO track_sonic_meta (song_id, bpm, camelot_key, energy) ",
        );
        qb.push_values(chunk, |mut b, entry| {
            let bpm = entry.bpm.and_then(shared::bpm::sanitize_bpm);
            let energy = entry.energy.filter(|v| v.is_finite());
            let key = entry
                .camelot_key
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            b.push_bind(entry.song_id.trim())
                .push_bind(bpm)
                .push_bind(key)
                .push_bind(energy);
        });
        qb.build().execute(&mut *tx).await?;
    }

    let mut edges: Vec<(&str, &str, f32)> = Vec::new();
    for entry in &valid_entries {
        let song_id = entry.song_id.trim();
        for edge in &entry.neighbors {
            let neighbor_id = edge.neighbor_song_id.trim();
            if !neighbor_id.is_empty() && edge.similarity.is_finite() {
                edges.push((song_id, neighbor_id, edge.similarity));
            }
        }
    }

    const EDGE_CHUNK: usize = 250;
    for chunk in edges.chunks(EDGE_CHUNK) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "INSERT OR REPLACE INTO track_sonic_neighbors (song_id, neighbor_song_id, similarity) ",
        );
        qb.push_values(chunk, |mut b, &(song_id, neighbor_id, similarity)| {
            b.push_bind(song_id)
                .push_bind(neighbor_id)
                .push_bind(similarity);
        });
        qb.build().execute(&mut *tx).await?;
    }

    // Never re-introduce sonic edges or metadata for locally dropped/expired tracks
    // whose server-side cleanup or scan has not yet caught up.
    sqlx::query(
        r#"
        DELETE FROM track_sonic_neighbors
        WHERE song_id IN (
            SELECT song_id FROM mutation_outbox WHERE dead_letter = 0 AND kind = 'drop'
            UNION
            SELECT song_id FROM discovery_tracks
            WHERE song_id IS NOT NULL AND LOWER(status) IN ('removed', 'removing', 'expired')
            UNION
            SELECT song_id FROM dropped_song_tombstones
        )
           OR neighbor_song_id IN (
            SELECT song_id FROM mutation_outbox WHERE dead_letter = 0 AND kind = 'drop'
            UNION
            SELECT song_id FROM discovery_tracks
            WHERE song_id IS NOT NULL AND LOWER(status) IN ('removed', 'removing', 'expired')
            UNION
            SELECT song_id FROM dropped_song_tombstones
        )
        "#,
    )
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        r#"
        DELETE FROM track_sonic_meta
        WHERE song_id IN (
            SELECT song_id FROM mutation_outbox WHERE dead_letter = 0 AND kind = 'drop'
            UNION
            SELECT song_id FROM discovery_tracks
            WHERE song_id IS NOT NULL AND LOWER(status) IN ('removed', 'removing', 'expired')
            UNION
            SELECT song_id FROM dropped_song_tombstones
        )
        "#,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(())
}

/// Fetches precomputed sonic neighbor lists (`(neighbor_song_id, similarity)` sorted descending)
/// for the given `song_ids`.
pub async fn get_sonic_neighbors_for_songs(
    pool: &SqlitePool,
    song_ids: &[String],
) -> CoreResult<HashMap<String, Vec<(String, f32)>>> {
    let mut unique: Vec<&str> = Vec::with_capacity(song_ids.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(song_ids.len());
    for id in song_ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && seen.insert(trimmed) {
            unique.push(trimmed);
        }
    }
    if unique.is_empty() {
        return Ok(HashMap::new());
    }

    let mut out: HashMap<String, Vec<(String, f32)>> = HashMap::new();
    for chunk in unique.chunks(TRACK_ID_BATCH_SIZE) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT song_id, neighbor_song_id, similarity FROM track_sonic_neighbors WHERE song_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(") ORDER BY song_id ASC, similarity DESC");
        let rows: Vec<(String, String, f32)> = qb.build_query_as().fetch_all(pool).await?;
        for (song_id, neighbor_id, sim) in rows {
            if sim.is_finite() {
                out.entry(song_id).or_default().push((neighbor_id, sim));
            }
        }
    }
    Ok(out)
}

/// Cached sonic audio metadata tuple: `(bpm, camelot_key, energy)`.
pub type SonicMetaTuple = (Option<f32>, Option<String>, Option<f32>);

type SonicMetaRow = (String, Option<f32>, Option<String>, Option<f32>);

/// Fetches cached sonic audio metadata `(bpm, camelot_key, energy)` for the given `song_ids`.
pub async fn get_sonic_meta_for_songs(
    pool: &SqlitePool,
    song_ids: &[String],
) -> CoreResult<HashMap<String, SonicMetaTuple>> {
    let mut unique: Vec<&str> = Vec::with_capacity(song_ids.len());
    let mut seen: HashSet<&str> = HashSet::with_capacity(song_ids.len());
    for id in song_ids {
        let trimmed = id.trim();
        if !trimmed.is_empty() && seen.insert(trimmed) {
            unique.push(trimmed);
        }
    }
    if unique.is_empty() {
        return Ok(HashMap::new());
    }

    let mut out: HashMap<String, SonicMetaTuple> = HashMap::new();
    for chunk in unique.chunks(TRACK_ID_BATCH_SIZE) {
        let mut qb = QueryBuilder::<Sqlite>::new(
            "SELECT song_id, bpm, camelot_key, energy FROM track_sonic_meta WHERE song_id IN (",
        );
        let mut sep = qb.separated(", ");
        for id in chunk {
            sep.push_bind(*id);
        }
        sep.push_unseparated(")");
        let rows: Vec<SonicMetaRow> = qb.build_query_as().fetch_all(pool).await?;
        for (song_id, bpm, key, energy) in rows {
            out.insert(song_id, (bpm, key, energy));
        }
    }
    Ok(out)
}

/// Returns true if the local SQLite database has at least one cached sonic neighbor edge.
pub async fn has_any_sonic_neighbors(pool: &SqlitePool) -> CoreResult<bool> {
    let exists: i64 =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM track_sonic_neighbors LIMIT 1)")
            .fetch_one(pool)
            .await?;
    Ok(exists != 0)
}

/// Returns true if the local SQLite database has at least one cached sonic metadata row.
pub async fn has_any_sonic_meta(pool: &SqlitePool) -> CoreResult<bool> {
    let exists: i64 =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM track_sonic_meta LIMIT 1)")
            .fetch_one(pool)
            .await?;
    Ok(exists != 0)
}

#[cfg(test)]
mod upgrade_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resume_reclassified_playlist_loses_stale_mix_identity() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        sqlx::query("INSERT INTO playlists(id, name, kind, slug, updated_at) VALUES ('p', 'Late Night Drive', 'moment', 'drive', 1)")
            .execute(&pool).await.unwrap();
        let mut row = list_playlists(&pool).await.unwrap().remove(0);
        row.kind = "user".into();
        row.slug = None;
        upsert_playlist(&pool, &row).await.unwrap();
        assert_eq!(list_playlists(&pool).await.unwrap()[0].slug, None);
    }

    #[tokio::test]
    async fn legacy_playback_session_keeps_repeated_tracks_and_position() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        sqlx::query(
            r#"INSERT INTO playback_session (id, queue_json, current_index, position_ms, updated_at)
               VALUES (1, '["a", "b", "a"]', 2, 42000, 123)"#,
        )
        .execute(&pool)
        .await
        .unwrap();
        let session = load_playback_session(&pool).await.unwrap().unwrap();
        assert_eq!(session.queue_track_ids, ["a", "b", "a"]);
        assert_eq!(session.current_index, 2);
        assert_eq!(session.position_ms, 42_000);
        assert!(session.shuffle_order.is_empty());
        assert!(session.endless_indices.is_empty() && session.pick_indices.is_empty());
        assert!(session.active_play.is_none());

        for invalid in ["{", r#"{"play_id":"missing fields"}"#] {
            sqlx::query("UPDATE playback_session SET active_play_json = ?")
                .bind(invalid)
                .execute(&pool)
                .await
                .unwrap();
            assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);
        }
        pool.execute("UPDATE playback_session SET active_play_json = X'FF'")
            .await
            .unwrap();
        assert_eq!(load_playback_session(&pool).await.unwrap().unwrap(), session);
    }

    #[tokio::test]
    async fn delete_album_local_removes_album_tracks_pins_and_offline_rows() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        let now = now_unix();
        sqlx::query(
            "INSERT INTO albums (id, name, artist_name, song_count, duration_secs, starred, updated_at) \
             VALUES ('al1', 'Album One', 'Artist', 2, 300, 0, ?)",
        )
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_id, album_name, duration_secs, starred, updated_at) \
             VALUES ('t1', 'Track 1', 'Artist', 'al1', 'Album One', 150, 0, ?), ('t2', 'Track 2', 'Artist', 'al1', 'Album One', 150, 0, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO offline_pins (target_kind, target_id, pinned_at) \
             VALUES ('album', 'al1', ?)",
        )
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO offline_downloads (track_id, local_path, format, size_bytes, pinned, downloaded_at, last_accessed_at) \
             VALUES ('t1', '/tmp/t1.flac', 'flac', 1234, 1, ?, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();

        let (deleted, pin_removed, offline_paths) =
            delete_album_local(&pool, "al1").await.unwrap();
        assert!(deleted);
        assert!(pin_removed);
        assert_eq!(offline_paths, vec!["/tmp/t1.flac".to_string()]);

        let remaining_albums: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM albums")
            .fetch_one(&pool)
            .await
            .unwrap();
        let remaining_tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&pool)
            .await
            .unwrap();
        let remaining_downloads: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM offline_downloads")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!((remaining_albums, remaining_tracks, remaining_downloads), (0, 0, 0));
    }

    #[tokio::test]
    async fn delete_tracks_local_removes_only_matching_tracks() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        let now = now_unix();
        sqlx::query(
            "INSERT INTO tracks (id, title, artist_name, album_id, album_name, duration_secs, starred, updated_at) \
             VALUES ('t1', 'Track 1', 'Artist', 'al1', 'Album One', 150, 0, ?), ('t2', 'Track 2', 'Artist', 'al1', 'Album One', 150, 0, ?)",
        )
        .bind(now)
        .bind(now)
        .execute(&pool)
        .await
        .unwrap();

        let (removed, pin_removed, paths) =
            delete_tracks_local(&pool, &["t1".to_string()]).await.unwrap();
        assert_eq!(removed, 1);
        assert!(!pin_removed);
        assert!(paths.is_empty());

        let remaining: Vec<String> = sqlx::query_scalar("SELECT id FROM tracks")
            .fetch_all(&pool)
            .await
            .unwrap();
        assert_eq!(remaining, vec!["t2".to_string()]);
    }

    #[tokio::test]
    async fn upsert_track_persists_and_preserves_replaygain_metadata() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        let now = now_unix();
        let track = LocalTrack {
            id: "rg-1".to_string(),
            title: "Loud Track".to_string(),
            artist_id: None,
            artist_name: "Artist".to_string(),
            album_id: Some("al-1".to_string()),
            album_name: "Album".to_string(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2025),
            genre: Some("Electronic".to_string()),
            bit_rate: Some(900),
            suffix: Some("flac".to_string()),
            content_type: Some("audio/flac".to_string()),
            size_bytes: Some(20_000_000),
            cover_art_id: Some("rg-1".to_string()),
            path: Some("Artist/Album/01.flac".to_string()),
            starred: false,
            starred_at: None,
            user_rating: 0,
            play_count: 0,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: Some(-7.5),
            rg_album_gain: Some(-6.25),
            rg_track_peak: Some(0.98),
            rg_album_peak: Some(0.995),
            updated_at: now,
        };
        upsert_track(&pool, &track, false).await.unwrap();

        let fetched = get_track(&pool, "rg-1").await.unwrap().unwrap();
        assert_eq!(fetched.rg_track_gain, Some(-7.5));
        assert_eq!(fetched.rg_album_gain, Some(-6.25));
        assert_eq!(fetched.rg_track_peak, Some(0.98));
        assert_eq!(fetched.rg_album_peak, Some(0.995));

        // Subsequent partial upsert with None ReplayGain preserves existing values via COALESCE.
        let mut partial = track.clone();
        partial.rg_track_gain = None;
        partial.rg_album_gain = None;
        partial.rg_track_peak = None;
        partial.rg_album_peak = None;
        partial.updated_at = now + 10;
        upsert_track(&pool, &partial, false).await.unwrap();

        let fetched_after = get_track(&pool, "rg-1").await.unwrap().unwrap();
        assert_eq!(fetched_after.rg_track_gain, Some(-7.5));
        assert_eq!(fetched_after.rg_album_gain, Some(-6.25));
        assert_eq!(fetched_after.rg_track_peak, Some(0.98));
        assert_eq!(fetched_after.rg_album_peak, Some(0.995));
    }

    #[test]
    fn parse_subsonic_timestamp_ms_handles_rfc3339_offsets_and_invalid_values() {
        let base = parse_subsonic_timestamp_ms(Some("2026-12-20T12:00:00Z")).unwrap();
        let frac = parse_subsonic_timestamp_ms(Some("2026-12-20T12:00:00.250Z")).unwrap();
        let offset = parse_subsonic_timestamp_ms(Some("2026-12-20T14:00:00+02:00")).unwrap();
        assert_eq!(frac - base, 250);
        assert_eq!(offset, base);
        assert_eq!(parse_subsonic_timestamp_ms(Some("")), None);
        assert_eq!(parse_subsonic_timestamp_ms(Some("not-a-date")), None);
        assert_eq!(parse_subsonic_timestamp_ms(None), None);
    }

    #[tokio::test]
    async fn list_starred_tracks_orders_newest_starred_first_across_sync_rewrites() {
        let pool = open_pool(Path::new(":memory:")).await.unwrap();
        let make = |id: &str, title: &str, starred_at: Option<i64>, play_count: i64, updated_at: i64| LocalTrack {
            id: id.into(),
            title: title.into(),
            artist_id: None,
            artist_name: "Artist".into(),
            album_id: None,
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            year: Some(2025),
            genre: None,
            bit_rate: None,
            suffix: Some("flac".into()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            path: None,
            starred: true,
            starred_at,
            user_rating: 0,
            play_count,
            last_played_at: None,
            musicbrainz_id: None,
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at,
        };

        // Titles and play_counts oppose starred_at order; all share one sync updated_at.
        let t_oldest = make("old", "Alpha", Some(1_700_000_000_000), 99, 5_000);
        let t_middle = make("mid", "Middle", Some(1_700_000_100_000), 50, 5_000);
        let t_newest = make("new", "Zebra", Some(1_700_000_200_000), 1, 5_000);
        for t in [&t_oldest, &t_middle, &t_newest] {
            upsert_track(&pool, t, false).await.unwrap();
        }

        let ordered = list_starred_tracks(&pool).await.unwrap();
        assert_eq!(
            ordered.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["new", "mid", "old"]
        );

        // Rating or playing one track cannot break a tie from a batch star.
        let mut tied = make("mid-2", "A", t_middle.starred_at, 0, 9_000);
        upsert_track(&pool, &tied, false).await.unwrap();
        for updated in [0, 10_000] {
            tied.updated_at = updated;
            upsert_track(&pool, &tied, false).await.unwrap();
            let top = list_starred_tracks_filtered(&pool, false, Some(3)).await.unwrap();
            assert_eq!(top.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["new", "mid", "mid-2"]);
        }

        // Partial upsert (missing starred_at) preserves existing starred_at via COALESCE.
        let mut partial = t_newest.clone();
        partial.starred_at = None;
        partial.updated_at = 6_000;
        upsert_track(&pool, &partial, false).await.unwrap();
        assert_eq!(
            get_track(&pool, "new").await.unwrap().unwrap().starred_at,
            Some(1_700_000_200_000)
        );

        // Pending outbox protects starred and starred_at from being cleared by sync.
        sqlx::query(
            "INSERT INTO mutation_outbox (idempotency_key, kind, song_id, payload_json, created_at) \
             VALUES ('k1', 'star', 'new', '{}', 6000)",
        )
        .execute(&pool)
        .await
        .unwrap();
        let mut unstarred = t_newest.clone();
        unstarred.starred = false;
        unstarred.starred_at = None;
        upsert_track(&pool, &unstarred, false).await.unwrap();
        let protected = get_track(&pool, "new").await.unwrap().unwrap();
        assert!(protected.starred);
        assert_eq!(protected.starred_at, Some(1_700_000_200_000));

        // Once outbox drains, server unstar clears starred and starred_at to NULL.
        sqlx::query("DELETE FROM mutation_outbox WHERE song_id = 'new'")
            .execute(&pool)
            .await
            .unwrap();
        upsert_track(&pool, &unstarred, false).await.unwrap();
        let cleared = get_track(&pool, "new").await.unwrap().unwrap();
        assert!(!cleared.starred);
        assert_eq!(cleared.starred_at, None);
    }
}
