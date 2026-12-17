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
use std::path::Path;
use std::time::Duration;
use tracing::warn;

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
        for Json(mut entry) in rows {
            match entry.saved.baseline {
                Some(before) if status.ended_after(before) => ready.push(entry),
                None => {
                    entry.saved.baseline = Some(status.last_scan);
                    save(db, &user, &[entry]).await?;
                }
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
    let account = account(navi);
    for entry in entries {
        let path = &entry.new_path;
        if entry.saved.account != account || !path.starts_with(target) {
            continue;
        }
        let Ok(meta) = tokio::fs::symlink_metadata(path).await else {
            continue; // An unavailable mount does not prove replacement.
        };
        if !meta.is_file() || FileId::of(&meta) != entry.identity {
            warn!("Discarding stale import annotations for {}", path.display());
            remove(db, user, path).await?;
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
    let mut deferred = Vec::new();
    for mut entry in ready {
        let path = &entry.new_path;
        let id = match entry.new_id.as_ref() {
            Some(id) => id.clone(),
            None => {
                let Some((song, _)) = listed.remove(path).flatten().filter(|(song, identity)| {
                    *identity == entry.identity && entry.matches_song(song)
                }) else {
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
            remove(db, user, path).await?;
            restored += 1;
            continue;
        }

        // Re-read under the same lock as explicit ratings. A rating of zero
        // or a removed star can also be a newer edit, identified by its date.
        let rating = crate::core::curation::lock_song_annotations(user, &id).await;
        let Ok(Some(song)) = navi.get_native_song(&id).await else {
            entry.new_id = Some(id);
            deferred.push(entry);
            continue;
        };
        if !entry.matches_song(&song)
            || !local_file_learning(db, &song, music_path, user)
                .await
                .is_ok_and(|(local, id)| local == *path && id == entry.identity)
        {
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
            remove(db, user, path).await?;
            restored += 1;
        } else {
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
        navi.answer_when(path, "id=2&id=5", 200, OK);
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
                .filter(|url| url.ends_with("/tracks?id=2&id=5"))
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
}
