//! Keep pending transfers across a slow scan, an unavailable scanning account,
//! or a restart. A user can edit the destination in Navidrome while we wait.

use super::{list_all_navidrome_songs, PendingAnnotationRestore};
use crate::auth::UserId;
use crate::core::delete_guard::paths::local_file_learning;
use crate::core::delete_guard::unlink::FileId;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::playlists::{lock, playlist_key};
use crate::core::tracks::{trigger_and_wait_scan_after, ScanWaitOutcome};
use crate::models::library_import::{update_item_result_with_remaining_tx, ManifestFile};
use sha2::{Digest, Sha256};
use shared::download::MatchChoices;
use shared::failure::{Failure, Stage};
use shared::library_import::{LibraryImportBatch, LibraryImportItem, LibraryImportItemStatus};
use soulbeet::navidrome::models::{NativePlaylist, NativeSong};
use soulbeet::navidrome::{NavidromeClient, StarTarget};
use sqlx::{types::Json, SqlitePool};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use tracing::warn;

/// Consecutive missing-file observations before pruning a dead row (when the library folder
/// itself is mounted) or advancing the baseline (when the mount may be unavailable).
const MAX_MISSING_ATTEMPTS: u32 = 2;

/// Consecutive incomplete or transient-error retries on the same scan before advancing
/// `saved.baseline` to the current scan checkpoint so stuck rows do not spin every 60s.
const MAX_INCOMPLETE_ATTEMPTS: u32 = 3;

#[derive(Default)]
struct RetryTracker {
    missing: u32,
    incomplete: u32,
}

static RETRY_STATE: LazyLock<Mutex<HashMap<(String, PathBuf), RetryTracker>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn record_missing_attempt(user: &UserId, path: &Path) -> u32 {
    let mut state = RETRY_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let entry = state
        .entry((user.as_str().to_owned(), path.to_path_buf()))
        .or_default();
    entry.missing = entry.missing.saturating_add(1);
    entry.missing
}

fn clear_missing_attempt(user: &UserId, path: &Path) {
    let mut state = RETRY_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let key = (user.as_str().to_owned(), path.to_path_buf());
    if let Some(entry) = state.get_mut(&key) {
        entry.missing = 0;
        if entry.incomplete == 0 {
            state.remove(&key);
        }
    }
}

fn record_incomplete_attempt(user: &UserId, path: &Path) -> u32 {
    let mut state = RETRY_STATE.lock().unwrap_or_else(|e| e.into_inner());
    let entry = state
        .entry((user.as_str().to_owned(), path.to_path_buf()))
        .or_default();
    entry.incomplete = entry.incomplete.saturating_add(1);
    entry.incomplete
}

fn clear_retry_state(user: &UserId, path: &Path) {
    let mut state = RETRY_STATE.lock().unwrap_or_else(|e| e.into_inner());
    state.remove(&(user.as_str().to_owned(), path.to_path_buf()));
}

pub(super) fn account(navi: &NavidromeClient) -> [u8; 32] {
    Sha256::new()
        .chain_update(navi.base_url().as_str())
        .chain_update([0])
        .chain_update(navi.username())
        .finalize()
        .into()
}

pub(super) fn owned_static(navi: &NavidromeClient, playlist: &NativePlaylist) -> bool {
    !playlist.sync
        && !playlist.is_smart()
        && playlist.owner_name.eq_ignore_ascii_case(navi.username())
}

/// Once an item leaves the pending list, restart recovery cannot snapshot
/// its old source again. Commit the destination and annotations with its result.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn record_import_result_in(
    db: &SqlitePool,
    batch: &LibraryImportBatch,
    item: &LibraryImportItem,
    status: LibraryImportItemStatus,
    skip_kind: Option<&str>,
    failure: Option<&Failure>,
    choices: Option<&MatchChoices>,
    remaining: Option<&[ManifestFile]>,
    entries: &[PendingAnnotationRestore],
) -> Result<(LibraryImportBatch, LibraryImportItem), String> {
    let _guard = if entries.is_empty() {
        None
    } else {
        Some(lock(&format!("import-annotations:{}", batch.user_id)).await)
    };
    let mut tx = db.begin().await.map_err(|e| e.to_string())?;
    let updated = update_item_result_with_remaining_tx(
        &mut tx, &batch.id, &item.id, status, skip_kind, failure, choices, remaining,
    )
    .await?;
    save_tx(&mut tx, &UserId::new(&updated.0.user_id), entries)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| e.to_string())?;
    Ok(updated)
}

pub(super) async fn save(
    db: &SqlitePool,
    user: &UserId,
    entries: &[PendingAnnotationRestore],
) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    save_tx(&mut tx, user, entries).await?;
    tx.commit().await
}

async fn save_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    user: &UserId,
    entries: &[PendingAnnotationRestore],
) -> sqlx::Result<()> {
    for entry in entries {
        sqlx::query(
            "INSERT INTO library_import_annotation_restores (user_id, destination, restore_json)
             VALUES (?, ?, ?) ON CONFLICT(user_id, destination)
             DO UPDATE SET restore_json = excluded.restore_json",
        )
        .bind(user.as_str())
        .bind(entry.new_path.to_string_lossy())
        .bind(Json(entry))
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

async fn load(db: &SqlitePool, user: &UserId) -> sqlx::Result<Vec<Json<PendingAnnotationRestore>>> {
    sqlx::query_scalar(
        "SELECT restore_json FROM library_import_annotation_restores WHERE user_id = ?",
    )
    .bind(user.as_str())
    .fetch_all(db)
    .await
}

async fn remove(db: &SqlitePool, user: &UserId, path: &Path) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM library_import_annotation_restores WHERE user_id = ? AND destination = ?",
    )
    .bind(user.as_str())
    .bind(path.to_string_lossy())
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn restore_navidrome_annotations(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    user: &UserId,
    target: &Path,
    music_path: Option<&Path>,
    pending: &[PendingAnnotationRestore],
    scan_wait: Duration,
) -> usize {
    if pending.is_empty() {
        return 0;
    }
    let _guard = lock(&format!("import-annotations:{user}")).await;
    let navi = navidrome.navidrome_of(user).await.ok();
    let baseline = match &navi {
        Some(client) => client.get_scan_status().await.ok().map(|s| s.last_scan),
        None => None,
    };
    // A scheduled scan may have already restored some of this batch during
    // a later import. Never resurrect completed work or lose partial progress.
    let paths: HashMap<_, _> = pending
        .iter()
        .map(|entry| (&entry.new_path, entry.identity))
        .collect();
    let mut entries = match load(db, user).await {
        Ok(rows) => rows
            .into_iter()
            .map(|Json(entry)| entry)
            .filter(|entry| paths.get(&entry.new_path) == Some(&entry.identity))
            .collect::<Vec<_>>(),
        Err(e) => {
            warn!("Could not read pending import annotations for {user}: {e}");
            Vec::new()
        }
    };
    for entry in &mut entries {
        if entry.new_id.is_none() {
            entry.saved.baseline = baseline.or(entry.saved.baseline);
        }
    }
    // Commit before starting the scan. The background worker and the immediate
    // path share this user's lock, including the final progress update.
    if let Err(e) = save(db, user, &entries).await {
        warn!("Could not save pending import annotations for {user}: {e}");
    }
    let (Some(navi), Some(baseline)) = (navi, baseline) else {
        return 0;
    };
    let scan = trigger_and_wait_scan_after(
        db,
        navidrome,
        user,
        &navi,
        Stage::Import,
        scan_wait,
        baseline,
    )
    .await;
    if !matches!(scan, ScanWaitOutcome::Completed) {
        warn!("Deferring import annotations for {user} until Navidrome completes a scan");
        return 0;
    }
    apply(db, &navi, user, target, music_path, entries, None)
        .await
        .unwrap_or_else(|e| {
            warn!("Could not record import annotation progress for {user}: {e}");
            0
        })
}

pub(super) fn start() {
    tokio::spawn(async {
        loop {
            let music_path = crate::config::CONFIG
                .navidrome_music_path()
                .map(std::path::PathBuf::from);
            if let Err(e) = retry(&crate::db::DB, &ServerNavidrome, music_path.as_deref()).await {
                warn!("Could not check pending import annotations: {e}");
            }
            tokio::time::sleep(Duration::from_secs(60)).await;
        }
    });
}

/// Observe completed scans without repeatedly asking Navidrome to rescan.
pub(super) async fn retry(
    db: &SqlitePool,
    navidrome: &dyn NavidromeOf,
    music_path: Option<&Path>,
) -> sqlx::Result<()> {
    let users = sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT user_id FROM library_import_annotation_restores",
    )
    .fetch_all(db)
    .await?;
    for id in users {
        let user = UserId::new(&id);
        let _guard = lock(&format!("import-annotations:{user}")).await;
        let Ok(folder) = crate::core::folders::for_user_in(db, &id).await else {
            continue;
        };
        let Ok(target) = tokio::fs::canonicalize(folder.path).await else {
            continue;
        };
        let Ok(navi) = navidrome.navidrome_of(&user).await else {
            continue;
        };
        let Ok(status) = navi.get_scan_status().await else {
            continue;
        };
        if status.scanning || !status.error.is_empty() {
            continue;
        }
        let rows = load(db, &user).await?;
        let mut ready = Vec::new();
        for Json(entry) in rows {
            match entry.saved.baseline {
                Some(before) if status.ended_after(before) => ready.push(entry),
                // A row saved without a baseline may already be indexed by `status.last_scan`.
                // Probe once immediately; `apply` stamps `checkpoint` if it is not yet found.
                None => ready.push(entry),
                _ => {}
            }
        }
        if !ready.is_empty() {
            apply(
                db,
                &navi,
                &user,
                &target,
                music_path,
                ready,
                Some(status.last_scan),
            )
            .await?;
        }
    }
    Ok(())
}

impl PendingAnnotationRestore {
    fn matches_song(&self, song: &NativeSong) -> bool {
        if self.new_id.as_ref().is_some_and(|id| *id != song.id) {
            return false;
        }
        if let Some(id) = self
            .item
            .recording_mbid
            .as_deref()
            .filter(|s| !s.is_empty())
        {
            return song
                .mbz_recording_id
                .as_deref()
                .is_some_and(|found| found.eq_ignore_ascii_case(id));
        }
        let same =
            |a: &str, b: &str| !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim());
        same(&self.item.artist, &song.artist)
            && same(&self.item.title, &song.title)
            && (self.item.album.is_empty() || same(&self.item.album, &song.album))
    }
}

async fn apply(
    db: &SqlitePool,
    navi: &NavidromeClient,
    user: &UserId,
    target: &Path,
    music_path: Option<&Path>,
    entries: Vec<PendingAnnotationRestore>,
    checkpoint: Option<chrono::DateTime<chrono::Utc>>,
) -> sqlx::Result<usize> {
    let mut ready = Vec::new();
    let mut deferred = Vec::new();
    let account = account(navi);
    for mut entry in entries {
        let path = entry.new_path.clone();
        if entry.saved.account != account || !path.starts_with(target) {
            clear_retry_state(user, &path);
            if checkpoint.is_some() {
                entry.saved.baseline = checkpoint;
                deferred.push(entry);
            }
            continue;
        }
        let meta = match tokio::fs::symlink_metadata(&path).await {
            Ok(meta) => {
                clear_missing_attempt(user, &path);
                meta
            }
            Err(err) => {
                let misses = record_missing_attempt(user, &path);
                if misses >= MAX_MISSING_ATTEMPTS {
                    if err.kind() == std::io::ErrorKind::NotFound
                        && tokio::fs::metadata(target).await.is_ok_and(|m| m.is_dir())
                    {
                        warn!(
                            "Discarding import annotations for missing file {}",
                            path.display()
                        );
                        clear_retry_state(user, &path);
                        remove(db, user, &path).await?;
                        continue;
                    }
                    if checkpoint.is_some() {
                        entry.saved.baseline = checkpoint;
                        clear_retry_state(user, &path);
                        deferred.push(entry);
                    }
                }
                continue;
            }
        };
        if !meta.is_file() || FileId::of(&meta) != entry.identity {
            warn!("Discarding stale import annotations for {}", path.display());
            clear_retry_state(user, &path);
            remove(db, user, &path).await?;
            continue;
        }
        ready.push(entry);
    }

    // A partial transfer has already pinned its song ID. Only fresh moves
    // need a catalog lookup, at most once per successful scan on retry.
    let wanted: HashSet<_> = ready
        .iter()
        .filter(|e| e.new_id.is_none())
        .map(|e| &e.new_path)
        .collect();
    let names: HashSet<_> = wanted.iter().filter_map(|path| path.file_name()).collect();
    let mut listed = HashMap::new();
    if !wanted.is_empty() {
        let Ok(songs) = list_all_navidrome_songs(navi).await else {
            if !deferred.is_empty() {
                save(db, user, &deferred).await?;
            }
            return Ok(0);
        };
        for song in songs {
            if !Path::new(&song.path)
                .file_name()
                .is_some_and(|name| names.contains(name))
            {
                continue;
            }
            let Ok((path, identity)) = local_file_learning(db, &song, music_path, user).await
            else {
                continue;
            };
            if wanted.contains(&path) {
                listed
                    .entry(path)
                    .and_modify(|found| *found = None)
                    .or_insert(Some((song, identity)));
            }
        }
    }
    let mut restored = 0;
    for mut entry in ready {
        let path = entry.new_path.clone();
        let id = match entry.new_id.as_ref() {
            Some(id) => id.clone(),
            None => {
                let Some((song, _)) = listed.remove(&path).flatten().filter(|(song, identity)| {
                    *identity == entry.identity && entry.matches_song(song)
                }) else {
                    clear_retry_state(user, &path);
                    if checkpoint.is_some() {
                        entry.saved.baseline = checkpoint;
                        deferred.push(entry);
                    }
                    continue;
                };
                song.id
            }
        };
        if id == entry.saved.old_song_id {
            // The original ID survived the scan. Its current annotations win.
            clear_retry_state(user, &path);
            remove(db, user, &path).await?;
            restored += 1;
            continue;
        }

        // Re-read under the same lock as explicit ratings. A rating of zero
        // or a removed star can also be a newer edit, identified by its date.
        let rating = crate::core::curation::lock_song_annotations(user, &id).await;
        let song = match navi.get_native_song(&id).await {
            Ok(Some(song)) => song,
            Ok(None) => {
                // Definitive 404: unpin the dead ID and advance baseline so a
                // later scan can re-match by path and inode instead of looping.
                entry.new_id = None;
                clear_retry_state(user, &path);
                if checkpoint.is_some() {
                    entry.saved.baseline = checkpoint;
                }
                deferred.push(entry);
                continue;
            }
            Err(_) => {
                entry.new_id = Some(id);
                let attempts = record_incomplete_attempt(user, &path);
                if checkpoint.is_some() && attempts >= MAX_INCOMPLETE_ATTEMPTS {
                    entry.saved.baseline = checkpoint;
                    clear_retry_state(user, &path);
                }
                deferred.push(entry);
                continue;
            }
        };
        if !entry.matches_song(&song)
            || !local_file_learning(db, &song, music_path, user)
                .await
                .is_ok_and(|(local, id)| local == path && id == entry.identity)
        {
            entry.new_id = None;
            clear_retry_state(user, &path);
            if checkpoint.is_some() {
                entry.saved.baseline = checkpoint;
                deferred.push(entry);
            }
            continue;
        }
        entry.new_id = Some(song.id.clone());
        let saved = &mut entry.saved;
        if saved.rating > 0
            && (song.rating > 0
                || song.rated_at.is_some()
                || navi.set_rating(&song.id, saved.rating).await.is_ok())
        {
            saved.rating = 0;
        }
        if saved.starred
            && (song.starred
                || song.starred_at.is_some()
                || navi
                    .set_star(StarTarget::Song(&song.id), true)
                    .await
                    .is_ok())
        {
            saved.starred = false;
        }
        drop(rating);
        for (playlist, count) in std::mem::take(&mut saved.static_playlists) {
            if !transfer_membership(
                navi,
                &playlist,
                &saved.old_song_id,
                &song.id,
                count,
                &mut entry.appended,
            )
            .await
            {
                saved.static_playlists.push((playlist, count));
            }
        }
        if saved.rating == 0 && !saved.starred && saved.static_playlists.is_empty() {
            clear_retry_state(user, &path);
            remove(db, user, &path).await?;
            restored += 1;
        } else {
            let attempts = record_incomplete_attempt(user, &path);
            if checkpoint.is_some() && attempts >= MAX_INCOMPLETE_ATTEMPTS {
                entry.saved.baseline = checkpoint;
                clear_retry_state(user, &path);
            }
            save(db, user, &[entry]).await?;
        }
    }
    if !deferred.is_empty() {
        save(db, user, &deferred).await?;
    }
    Ok(restored)
}

/// A native row may be missing on disk and still hold its place. A gap in
/// the row numbers, however, means the account cannot see the whole order.
fn visible_order<'a>(
    rows: &'a [soulbeet::navidrome::models::PlaylistTrack],
    new_id: &str,
) -> Option<Vec<&'a str>> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            (row.position.get() as usize == i + 1 && !(row.song.id == new_id && row.song.missing))
                .then_some(row.song.id.as_str())
        })
        .collect()
}

async fn order_matches(
    navi: &NavidromeClient,
    playlist: &str,
    new_id: &str,
    expected: &[&str],
) -> bool {
    let Ok(Some(rows)) = navi.playlist_tracks(playlist).await else {
        return false;
    };
    visible_order(&rows, new_id).as_deref() == Some(expected)
}

/// Keep every old occurrence in place until its replacement is immediately
/// after it. A retry can recognize completed pairs even if a move timed out.
async fn transfer_membership(
    navi: &NavidromeClient,
    playlist: &str,
    old_id: &str,
    new_id: &str,
    expected: usize,
    appended: &mut HashSet<String>,
) -> bool {
    let _guard = lock(&playlist_key(playlist)).await;
    let native = match navi.get_native_playlist(playlist).await {
        Ok(Some(native)) if owned_static(navi, &native) => native,
        Ok(_) => return true,
        Err(_) => return false,
    };
    let tracks = match navi.playlist_tracks(playlist).await {
        Ok(Some(rows)) => rows,
        Ok(None) => return true,
        Err(_) => return false,
    };
    if native.song_count as usize != tracks.len() {
        return false; // A hidden tail is not detectable from row numbers alone.
    }
    let Some(mut order) = visible_order(&tracks, new_id) else {
        return false;
    };
    let current = order.iter().filter(|&&id| id == new_id).count();
    let old_count = order.iter().filter(|&&id| id == old_id).count();
    if old_count != expected {
        // The native route includes missing rows. A different count means
        // membership changed while we waited; don't undo an owner's edit.
        return true;
    }
    // Only the unplaced suffix and pairs are ours. Never reposition another
    // occurrence the listener has put elsewhere in the meantime.
    let prefix = order.len() - order.iter().rev().take_while(|&&id| id == new_id).count();
    if current > expected
        || order[..prefix]
            .iter()
            .enumerate()
            .any(|(i, &id)| id == new_id && (i == 0 || order[i - 1] != old_id))
    {
        return !appended.contains(playlist);
    }
    if current < expected {
        if appended.contains(playlist) {
            return false;
        }
        let to_add = vec![new_id.to_owned(); expected - current];
        if !matches!(
            navi.append_playlist_tracks(playlist, &to_add).await,
            Ok(true)
        ) {
            return false;
        }
        appended.insert(playlist.to_owned());
        order.resize(order.len() + to_add.len(), new_id);
        if !order_matches(navi, playlist, new_id, &order).await {
            return false;
        }
    }
    let mut indexes = Vec::with_capacity(expected);
    for i in 0..order.len() {
        if order[i] != old_id {
            continue;
        }
        indexes.push(i);
        if order.get(i + 1) == Some(&new_id) {
            continue;
        }
        let last = order.len() - 1;
        if order[last] != new_id
            || navi
                .move_playlist_entry(playlist, last, i + 1)
                .await
                .is_err()
        {
            return false;
        }
        order[i + 1..].rotate_right(1);
        if !order_matches(navi, playlist, new_id, &order).await {
            return false;
        }
    }
    if !matches!(
        navi.remove_playlist_tracks(playlist, &indexes).await,
        Ok(true)
    ) {
        return false;
    }
    order.retain(|&id| id != old_id);
    order_matches(navi, playlist, new_id, &order).await
}

#[cfg(test)]
mod playlist_tests {
    use super::*;
    use crate::test_navidrome::{NavidromeStub, OK};

    fn rows(ids: &[&str]) -> String {
        let tracks: Vec<_> = ids.iter().enumerate().map(|(i, &id)| serde_json::json!({
            "id": (i + 1).to_string(), "mediaFileId": id, "title": id, "artist": "Artist",
            "album": "Album", "albumArtist": "Artist", "path": format!("{id}.flac"),
            "size": 3, "libraryId": 2, "libraryPath": "", "missing": matches!(id, "old" | "B"),
            "updatedAt": "2026-11-14T21:05:00Z"
        })).collect();
        serde_json::to_string(&tracks).unwrap()
    }

    #[tokio::test]
    async fn interrupted_moves_preserve_both_slots_and_the_unrelated_missing_track() {
        let navi = NavidromeStub::start();
        let client = navi.client();
        let mut appended = HashSet::new();
        let five = r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":5}"#;
        let seven = r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":7}"#;
        navi.answer("/api/playlist/pl", &[five, seven, five]);
        let path = "/api/playlist/pl/tracks";
        navi.answer_with_status(
            path,
            &[
                (200, &rows(&["A", "old", "B", "old", "C"])),
                (200, &rows(&["A", "old", "B", "old", "C", "new", "new"])),
                (500, "read-back failed after the first move"),
                (200, &rows(&["A", "old", "new", "B", "old", "C", "new"])),
                (200, &rows(&["A", "old", "new", "B", "old", "new", "C"])),
                (200, &rows(&["A", "new", "B", "new", "C"])),
            ],
        );
        navi.answer_when(path, "id=5&id=2", 200, OK);
        assert!(!transfer_membership(&client, "pl", "old", "new", 2, &mut appended).await);
        assert!(!navi
            .asked_with_queries()
            .iter()
            .any(|url| url.contains("/tracks?id=")));
        // A restart before the append marker was persisted loses the marker.
        // The native order alone still identifies the completed first move.
        appended.clear();
        for _ in 0..2 {
            assert!(transfer_membership(&client, "pl", "old", "new", 2, &mut appended).await);
        }
        assert_eq!(navi.posted("/rest/updatePlaylist").len(), 1);
        assert_eq!(
            navi.posted("/api/playlist/pl/tracks/7"),
            [r#"{"insert_before":"3"}"#, r#"{"insert_before":"6"}"#,]
        );
        assert_eq!(
            navi.asked_with_queries()
                .iter()
                .filter(|url| url.ends_with("/tracks?id=5&id=2"))
                .count(),
            1
        );
    }

    #[tokio::test]
    async fn hidden_rows_and_an_unverified_move_never_authorize_removal() {
        let navi = NavidromeStub::start();
        let client = navi.client();
        let mut appended = HashSet::new();
        navi.answer(
            "/api/playlist/pl",
            &[r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":3}"#],
        );
        navi.answer(
            "/api/playlist/pl/tracks",
            &[
                &rows(&["old", "B"]), // a hidden tail
                &rows(&["old", "B", "new"]),
                &rows(&["B", "old", "new"]), // unexpected order after the move
            ],
        );
        for _ in 0..2 {
            assert!(!transfer_membership(&client, "pl", "old", "new", 1, &mut appended).await);
        }
        assert!(navi.posted("/rest/updatePlaylist").is_empty());
        assert_eq!(navi.posted("/api/playlist/pl/tracks/3").len(), 1);
        assert!(!navi
            .asked_with_queries()
            .iter()
            .any(|url| url.contains("/tracks?id=")));
    }

    async fn setup_user_and_lib(root: &Path) -> (SqlitePool, PathBuf, UserId) {
        let db = crate::db::test_db::migrated().await;
        let root = std::fs::canonicalize(root).unwrap();
        let lib = root.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'hash', 'user')",
        )
        .execute(&db)
        .await
        .unwrap();
        sqlx::query("INSERT INTO folder_roots (path) VALUES (?)")
            .bind(root.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Alice', ?)")
            .bind(lib.to_string_lossy().as_ref())
            .execute(&db)
            .await
            .unwrap();
        (db, lib, UserId::new("alice"))
    }

    fn make_entry(
        path: &Path,
        identity: FileId,
        acc: [u8; 32],
        baseline: Option<chrono::DateTime<chrono::Utc>>,
    ) -> PendingAnnotationRestore {
        PendingAnnotationRestore {
            identity,
            item: soulbeet::ImportedItem {
                path: path.to_path_buf(),
                recording_mbid: None,
                artist: "Artist".into(),
                title: "Track".into(),
                album: "Album".into(),
                beets_id: None,
                release_mbid: None,
                match_per_mille: None,
            },
            new_id: None,
            appended: HashSet::new(),
            new_path: path.to_path_buf(),
            saved: super::super::SavedAnnotation {
                account: acc,
                baseline,
                old_song_id: "old".into(),
                rating: 5,
                starred: true,
                static_playlists: Vec::new(),
            },
        }
    }

    fn scan_status_body(last_scan: &str) -> String {
        format!(
            r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","scanStatus":{{"scanning":false,"count":1,"lastScan":"{last_scan}"}}}}}}"#
        )
    }

    #[tokio::test]
    async fn baseline_none_restores_immediately_when_already_indexed_and_stamps_when_missing() {
        use crate::test_navidrome::NavidromeFor;

        let dir = tempfile::tempdir().unwrap();
        let (db, lib, user) = setup_user_and_lib(dir.path()).await;
        let indexed_path = lib.join("indexed.flac");
        std::fs::write(&indexed_path, b"one").unwrap();
        let indexed_id = FileId::of(&std::fs::symlink_metadata(&indexed_path).unwrap());

        let unindexed_path = lib.join("unindexed.flac");
        std::fs::write(&unindexed_path, b"two").unwrap();
        let unindexed_id = FileId::of(&std::fs::symlink_metadata(&unindexed_path).unwrap());

        let navi = NavidromeStub::start();
        let client = NavidromeFor(Ok(navi.client()));
        let acc = account(&navi.client());
        let scan_t1 = "2026-11-14T21:05:00Z";
        navi.answer("/rest/getScanStatus", &[&scan_status_body(scan_t1)]);
        let song = serde_json::json!({
            "id": "new-1", "title": "Track", "artist": "Artist",
            "album": "Album", "albumArtist": "Artist", "path": "indexed.flac",
            "size": 3, "libraryId": 2, "libraryPath": lib, "missing": false,
            "updatedAt": scan_t1
        });
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&serde_json::json!([song]).to_string()]);
        navi.answer_when(
            "/api/song",
            "id=new-1",
            200,
            &serde_json::json!([song]).to_string(),
        );

        save(
            &db,
            &user,
            &[
                make_entry(&indexed_path, indexed_id, acc, None),
                make_entry(&unindexed_path, unindexed_id, acc, None),
            ],
        )
        .await
        .unwrap();

        // First retry probes both immediately: indexed restores, unindexed stamps baseline.
        retry(&db, &client, None).await.unwrap();
        assert_eq!(navi.posted("/rest/setRating").len(), 1);
        assert_eq!(navi.posted("/rest/star").len(), 1);

        let remaining = load(&db, &user).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].0.new_path, unindexed_path);
        assert_eq!(
            remaining[0].0.saved.baseline,
            Some(chrono::DateTime::parse_from_rfc3339(scan_t1).unwrap().into())
        );

        // Second retry with the same scan must not poll /api/song again.
        let song_calls_before = navi
            .asked()
            .iter()
            .filter(|url| url.as_str() == "/api/song")
            .count();
        retry(&db, &client, None).await.unwrap();
        let song_calls_after = navi
            .asked()
            .iter()
            .filter(|url| url.as_str() == "/api/song")
            .count();
        assert_eq!(song_calls_after, song_calls_before);
    }

    #[tokio::test]
    async fn pinned_404_new_id_unpins_and_rematches_on_next_scan() {
        use crate::test_navidrome::NavidromeFor;

        let dir = tempfile::tempdir().unwrap();
        let (db, lib, user) = setup_user_and_lib(dir.path()).await;
        let path = lib.join("track.flac");
        std::fs::write(&path, b"one").unwrap();
        let id = FileId::of(&std::fs::symlink_metadata(&path).unwrap());

        let navi = NavidromeStub::start();
        let client = NavidromeFor(Ok(navi.client()));
        let acc = account(&navi.client());
        let t0: chrono::DateTime<chrono::Utc> =
            chrono::DateTime::parse_from_rfc3339("2026-11-14T21:00:00Z")
                .unwrap()
                .into();
        let t1 = "2026-11-14T21:05:00Z";
        let t2 = "2026-11-14T21:10:00Z";

        let mut entry = make_entry(&path, id, acc, Some(t0));
        entry.new_id = Some("gone-id".into());
        save(&db, &user, &[entry]).await.unwrap();

        navi.answer("/rest/getScanStatus", &[&scan_status_body(t1)]);
        // Definitive 404 / empty result for the pinned ID.
        navi.answer_when("/api/song", "id=gone-id", 200, "[]");

        retry(&db, &client, None).await.unwrap();
        retry(&db, &client, None).await.unwrap();

        let gone_calls = navi
            .asked_with_queries()
            .iter()
            .filter(|url| url.contains("id=gone-id"))
            .count();
        assert_eq!(gone_calls, 1, "404 must advance baseline and stop spinning");

        let rows = load(&db, &user).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0.new_id, None, "404 must clear pinned new_id");
        assert_eq!(
            rows[0].0.saved.baseline,
            Some(chrono::DateTime::parse_from_rfc3339(t1).unwrap().into())
        );

        // Next scan re-indexes the file under a new ID and restores annotations cleanly.
        navi.answer("/rest/getScanStatus", &[&scan_status_body(t2)]);
        let song = serde_json::json!({
            "id": "reindexed", "title": "Track", "artist": "Artist",
            "album": "Album", "albumArtist": "Artist", "path": "track.flac",
            "size": 3, "libraryId": 2, "libraryPath": lib, "missing": false,
            "updatedAt": t2
        });
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&serde_json::json!([song]).to_string()]);
        navi.answer_when(
            "/api/song",
            "id=reindexed",
            200,
            &serde_json::json!([song]).to_string(),
        );

        retry(&db, &client, None).await.unwrap();
        assert_eq!(navi.posted("/rest/setRating").len(), 1);
        assert_eq!(navi.posted("/rest/star").len(), 1);
        assert!(load(&db, &user).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn deleted_file_is_pruned_and_skipped_entries_advance_baseline() {
        use crate::test_navidrome::NavidromeFor;

        let dir = tempfile::tempdir().unwrap();
        let (db, lib, user) = setup_user_and_lib(dir.path()).await;
        let existing = lib.join("present.flac");
        std::fs::write(&existing, b"one").unwrap();
        let existing_id = FileId::of(&std::fs::symlink_metadata(&existing).unwrap());

        let missing = lib.join("deleted.flac");
        let outside = dir.path().canonicalize().unwrap().join("outside.flac");
        std::fs::write(&outside, b"two").unwrap();
        let outside_id = FileId::of(&std::fs::symlink_metadata(&outside).unwrap());

        let navi = NavidromeStub::start();
        let client = NavidromeFor(Ok(navi.client()));
        let acc = account(&navi.client());
        let t0: chrono::DateTime<chrono::Utc> =
            chrono::DateTime::parse_from_rfc3339("2026-11-14T21:00:00Z")
                .unwrap()
                .into();
        let t1 = "2026-11-14T21:05:00Z";
        navi.answer("/rest/getScanStatus", &[&scan_status_body(t1)]);

        let wrong_account = make_entry(&existing, existing_id, [9u8; 32], Some(t0));
        let outside_entry = make_entry(&outside, outside_id, acc, Some(t0));
        let missing_entry = make_entry(&missing, existing_id, acc, Some(t0));
        save(&db, &user, &[wrong_account, outside_entry, missing_entry])
            .await
            .unwrap();

        for _ in 0..MAX_MISSING_ATTEMPTS {
            retry(&db, &client, None).await.unwrap();
        }

        let remaining = load(&db, &user).await.unwrap();
        let expected_t1: chrono::DateTime<chrono::Utc> =
            chrono::DateTime::parse_from_rfc3339(t1).unwrap().into();
        assert_eq!(
            remaining.len(),
            2,
            "missing file row should be pruned while target dir exists"
        );
        assert!(remaining.iter().all(|Json(e)| e.new_path != missing));
        assert!(
            remaining
                .iter()
                .all(|Json(e)| e.saved.baseline == Some(expected_t1)),
            "account-mismatch and outside-target rows must advance baseline"
        );
        assert!(
            !navi.asked().iter().any(|url| url == "/api/song"),
            "skipped entries must not query /api/song"
        );
    }

    #[tokio::test]
    async fn stuck_appended_playlist_stops_spinning_after_retry_cap() {
        use crate::test_navidrome::NavidromeFor;

        let dir = tempfile::tempdir().unwrap();
        let (db, lib, user) = setup_user_and_lib(dir.path()).await;
        let path = lib.join("track.flac");
        std::fs::write(&path, b"one").unwrap();
        let id = FileId::of(&std::fs::symlink_metadata(&path).unwrap());

        let navi = NavidromeStub::start();
        let client = NavidromeFor(Ok(navi.client()));
        let acc = account(&navi.client());
        let t0: chrono::DateTime<chrono::Utc> =
            chrono::DateTime::parse_from_rfc3339("2026-11-14T21:00:00Z")
                .unwrap()
                .into();
        let t1 = "2026-11-14T21:05:00Z";
        navi.answer("/rest/getScanStatus", &[&scan_status_body(t1)]);

        let song = serde_json::json!({
            "id": "new", "title": "Track", "artist": "Artist",
            "album": "Album", "albumArtist": "Artist", "path": "track.flac",
            "size": 3, "libraryId": 2, "libraryPath": lib, "missing": false,
            "updatedAt": t1
        });
        navi.answer_when(
            "/api/song",
            "id=new",
            200,
            &serde_json::json!([song]).to_string(),
        );
        navi.answer(
            "/api/playlist/pl",
            &[r#"{"id":"pl","name":"Favorites","ownerName":"alice","songCount":1}"#],
        );
        // Listener removed the appended `new` track, leaving only `old`.
        navi.answer("/api/playlist/pl/tracks", &[&rows(&["old"])]);

        let mut entry = make_entry(&path, id, acc, Some(t0));
        entry.new_id = Some("new".into());
        entry.saved.rating = 0;
        entry.saved.starred = false;
        entry.saved.static_playlists = vec![("pl".into(), 1)];
        entry.appended.insert("pl".into());
        save(&db, &user, &[entry]).await.unwrap();

        for _ in 0..(MAX_INCOMPLETE_ATTEMPTS + 2) {
            retry(&db, &client, None).await.unwrap();
        }

        let track_calls = navi
            .asked()
            .iter()
            .filter(|url| url.as_str() == "/api/playlist/pl/tracks")
            .count();
        assert_eq!(track_calls, MAX_INCOMPLETE_ATTEMPTS as usize);

        let remaining = load(&db, &user).await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(
            remaining[0].0.saved.baseline,
            Some(chrono::DateTime::parse_from_rfc3339(t1).unwrap().into())
        );
    }
}
