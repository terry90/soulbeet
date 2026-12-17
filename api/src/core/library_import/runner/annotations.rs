//! Keep pending transfers across a slow scan, an unavailable scanning account,
//! or a restart. A user can edit the destination in Navidrome while we wait.

use super::{list_all_navidrome_songs, PendingAnnotationRestore};
use crate::auth::UserId;
use crate::core::delete_guard::paths::local_file_learning;
use crate::core::delete_guard::unlink::FileId;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::playlists::{lock, playlist_key};
use crate::core::tracks::{trigger_and_wait_scan_after, ScanWaitOutcome};
use sha2::{Digest, Sha256};
use shared::failure::Stage;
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

async fn save(
    db: &SqlitePool,
    user: &UserId,
    entries: &[PendingAnnotationRestore],
) -> sqlx::Result<()> {
    let mut tx = db.begin().await?;
    for entry in entries {
        sqlx::query(
            "INSERT INTO library_import_annotation_restores (user_id, destination, restore_json)
             VALUES (?, ?, ?) ON CONFLICT(user_id, destination)
             DO UPDATE SET restore_json = excluded.restore_json",
        )
        .bind(user.as_str())
        .bind(entry.new_path.to_string_lossy())
        .bind(Json(entry))
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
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
    let mut entries = pending.to_vec();
    for entry in &mut entries {
        entry.saved.baseline = baseline.or(entry.saved.baseline);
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
        let rows = sqlx::query_scalar::<_, Json<PendingAnnotationRestore>>(
            "SELECT restore_json FROM library_import_annotation_restores WHERE user_id = ?",
        )
        .bind(&id)
        .fetch_all(db)
        .await?;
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
    let playlists = if ready.iter().any(|e| !e.saved.static_playlists.is_empty()) {
        navi.get_native_playlists().await.ok().map(|all| {
            all.into_iter()
                .filter(|p| owned_static(navi, p))
                .map(|p| p.id)
                .collect::<HashSet<_>>()
        })
    } else {
        None
    };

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
            if playlists
                .as_ref()
                .is_some_and(|owned| !owned.contains(&playlist))
            {
                continue;
            }
            if playlists.is_none()
                || !transfer_membership(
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

/// A successful append can precede a failed read-back. Remember the append,
/// and use fresh positions for removal only once every new row is visible.
async fn transfer_membership(
    navi: &NavidromeClient,
    playlist: &str,
    old_id: &str,
    new_id: &str,
    expected: usize,
    appended: &mut HashSet<String>,
) -> bool {
    let _guard = lock(&playlist_key(playlist)).await;
    let mut tracks = match navi.playlist_tracks(playlist).await {
        Ok(Some(rows)) => rows,
        Ok(None) => return true,
        Err(_) => return false,
    };
    let current = tracks.iter().filter(|t| t.song.id == new_id).count();
    let old_count = tracks.iter().filter(|t| t.song.id == old_id).count();
    if old_count != expected {
        // The native route includes missing rows. A different count means
        // membership changed while we waited; don't undo an owner's edit.
        return true;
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
        let Ok(Some(refreshed)) = navi.playlist_tracks(playlist).await else {
            return false;
        };
        if refreshed.iter().filter(|t| t.song.id == new_id).count() < expected {
            return false;
        }
        tracks = refreshed;
    }
    let indexes: Vec<_> = tracks
        .iter()
        .filter(|t| t.song.id == old_id)
        .map(|t| (t.position.get() - 1) as usize)
        .collect();
    indexes.len() != expected
        || matches!(
            navi.remove_playlist_tracks(playlist, &indexes).await,
            Ok(true)
        )
}
