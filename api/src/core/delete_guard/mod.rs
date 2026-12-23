//! The one check every deletion of a music file goes through (design section 13).

use crate::auth::UserId;
use crate::core::database_failure;
use crate::folder_policy::PolicyRows;
use crate::import_queue::ImportQueue;
use crate::models::deletion_review::{DeletionRecord, DeletionReviewRow};
use crate::models::discovery_playlist::DiscoveryTrackRow;
use crate::models::user::User;
use crate::models::user_settings::UserSettings;
use shared::failure::{Failure, FailureCode, RetryAdvice, Service, Stage};
use shared::navidrome::{DeletionReason, DiscoveryTrack};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::navidrome::NativePlaylist;
use soulbeet::{ForgetOutcome, ImportedItem, MusicImporter};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use tracing::{info, warn};
use unlink::UnlinkError;

mod listeners;
pub mod paths;
pub(crate) mod quota;
pub(crate) mod rules;
pub(crate) mod staging;
#[cfg(test)]
pub(crate) mod test_support;
pub(crate) mod unlink;

pub use listeners::{Listeners, LiveListeners, NavidromeUserAccess, SERVICE_ADMIN_LISTENER_ID};

/// The guard over Soulful's database, Navidrome as each user sees it, and the local path of
/// Navidrome's default library when it is set (D8). One guard serves one run (a rating sync, or
/// the removals of one import): Navidrome's user list, once rule 4 needs it, is read once per
/// guard.
pub struct Guard<'a> {
    pub db: &'a SqlitePool,
    pub listeners: &'a dyn Listeners,
    pub music_path: Option<&'a Path>,
    /// Navidrome's users (with library visibility) as the first linked admin lists them,
    /// or why they cannot be listed.
    navidrome_users: tokio::sync::OnceCell<Result<Vec<NavidromeUserAccess>, Failure>>,
}

impl<'a> Guard<'a> {
    pub fn new(
        db: &'a SqlitePool,
        listeners: &'a dyn Listeners,
        music_path: Option<&'a Path>,
    ) -> Guard<'a> {
        Guard {
            db,
            listeners,
            music_path,
            navidrome_users: tokio::sync::OnceCell::new(),
        }
    }
}

impl Guard<'static> {
    /// The guard on Soulful's database, each user's stored credentials and CONFIG's music path.
    pub fn live() -> Guard<'static> {
        Guard::new(
            &crate::db::DB,
            &LiveListeners,
            crate::config::CONFIG.navidrome_music_path(),
        )
    }
}

/// What may be removed for a song.
#[derive(Debug)]
pub enum Verdict {
    /// Every rule allows removing this library file.
    Library(Checked),
    /// The file is a pending discovery track of the caller, whose own rating of the song is
    /// `rating`; discovery's staging rules apply (section 13).
    Discovery { track: DiscoveryTrack, rating: u8 },
}

/// A library file every rule allows removing.
#[derive(Debug)]
pub struct Checked {
    /// The caller's native record of the song, as read after the rating was re-sent. Boxed so
    /// that a Verdict holding it stays near the size of its discovery variant.
    pub song: Box<NativeSong>,
    /// The canonical file.
    pub path: PathBuf,
    /// The canonical deepest registered folder holding it, the prune root.
    pub folder: PathBuf,
    /// The file's identity when it was checked, compared when it is removed (rule 6).
    id: unlink::FileId,
    /// The caller's own playlists holding the song (D3), as Navidrome listed them.
    pub playlists: Vec<NativePlaylist>,
}

impl Checked {
    /// The file as a confirmation token stores it (D7).
    pub(crate) fn previewed(&self) -> PreviewedFile {
        PreviewedFile {
            song_id: self.song.id.clone(),
            path: self.path.clone(),
            file: self.id,
        }
    }

    /// Rule 6 against a preview (D8): Ok when `set` holds a file with this path and this
    /// identity; not_previewed when no file of `set` has the path, changed_since_check when its
    /// identity differs.
    pub(crate) fn is_in(&self, set: &[PreviewedFile]) -> Result<(), Failure> {
        held_by(set, &self.path, self.id)
    }
}

/// Rule 6 against a preview (D8) for the canonical file `path` whose identity is `id`.
fn held_by(set: &[PreviewedFile], path: &Path, id: unlink::FileId) -> Result<(), Failure> {
    match set.iter().find(|f| f.path == path) {
        None => Err(not_previewed()),
        Some(f) if f.file != id => Err(changed_since_check()),
        Some(_) => Ok(()),
    }
}

/// Rule 6 against a preview (D8) for the file at `path` as it is now, before any check reads
/// Navidrome: held_by of its canonical path and identity. A file that cannot be read is
/// path_unresolved, as check_file says it.
pub(crate) async fn previewed_at(path: &Path, set: &[PreviewedFile]) -> Result<(), Failure> {
    let no_file = |e: std::io::Error| {
        path_unresolved("No file at the path beets reported").with_cause(
            Service::Filesystem,
            None,
            e.to_string(),
        )
    };
    let canonical = tokio::fs::canonicalize(path).await.map_err(no_file)?;
    let meta = tokio::fs::symlink_metadata(&canonical)
        .await
        .map_err(no_file)?;
    held_by(set, &canonical, unlink::FileId::of(&meta))
}

/// A file a preview allowed, as a confirmation token stores it (D7): the song, its canonical
/// path and its identity when the preview checked it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreviewedFile {
    pub song_id: String,
    pub path: PathBuf,
    pub file: unlink::FileId,
}

/// The previewed copies a replacing job may delete, the app that confirmed them, and until when
/// (D9).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReplaceSet {
    pub grant_id: String,
    pub files: Vec<PreviewedFile>,
    pub expires_at: i64,
}

/// What started a removal, as the audit records it (D13).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// Someone in the web UI.
    Ui,
    /// Soulful on its own, from a rating sync.
    Auto,
    /// A connected app, through OAuth grant `grant_id`: it removes only while that grant is the
    /// actor's with deletion on, within the day's room (quota).
    Mcp { grant_id: String },
}

impl Origin {
    pub fn as_str(&self) -> &'static str {
        match self {
            Origin::Ui => "ui",
            Origin::Auto => "auto",
            Origin::Mcp { .. } => "mcp",
        }
    }
}

/// What a song's native record is on this machine.
enum FileOf<'p> {
    /// A pending discovery track's staged file.
    Staged(&'p DiscoveryTrack),
    /// A library file: the canonical path local_file_learning gave, and its identity.
    Library(PathBuf, unlink::FileId),
}

/// A stored ID can refer to a different library after a rescan. Resolve the native file
/// before classifying it as staged or allowing a library deletion.
async fn file_of<'p>(
    db: &SqlitePool,
    music_path: Option<&Path>,
    actor: &UserId,
    song: &NativeSong,
    pending: &'p [DiscoveryTrack],
) -> Result<FileOf<'p>, Failure> {
    let claimed = pending
        .iter()
        .any(|t| t.song_id.as_deref() == Some(song.id.as_str()));
    // A copy in another library can have the same relative path, size and timestamp.
    // Never use that staged copy as evidence to learn an unknown library's root.
    let same_tail = pending
        .iter()
        .any(|t| Path::new(&t.path).ends_with(&song.path));
    let (path, id) = if claimed || same_tail {
        paths::local_file_in(db, song, music_path).await?
    } else {
        paths::local_file_learning(db, song, music_path, actor).await?
    };
    let mut matched = None;
    for track in pending {
        let staged = tokio::fs::canonicalize(&track.path).await;
        if !staged.is_ok_and(|staged| staged == path) {
            continue;
        }
        if matched.replace(track).is_some() {
            return Err(path_unresolved(
                "More than one discovery track names this file",
            ));
        }
    }
    if let Some(track) = matched {
        let stored = track.song_id.as_deref().filter(|id| !id.is_empty());
        if stored == Some(song.id.as_str()) || (!claimed && stored.is_none()) {
            return Ok(FileOf::Staged(track));
        }
        return Err(path_unresolved(
            "This discovery file is linked to a different song",
        ));
    }
    if claimed {
        return Err(path_unresolved(
            "This song no longer matches its discovery file",
        ));
    }
    Ok(FileOf::Library(path, id))
}

/// The pending track whose staged file matches this native song, or None for a library file.
pub(crate) async fn pending_track_of<'p>(
    db: &SqlitePool,
    music_path: Option<&Path>,
    actor: &UserId,
    song: &NativeSong,
    pending: &'p [DiscoveryTrack],
) -> Result<Option<&'p DiscoveryTrack>, Failure> {
    Ok(match file_of(db, music_path, actor, song, pending).await? {
        FileOf::Staged(track) => Some(track),
        FileOf::Library(..) => None,
    })
}

/// How a removed file leaves the library of its folder.
pub enum ForgetVia<'a> {
    /// Queue the forget on the folder's worker in a spawned task that owns this handle, and do
    /// not wait (auto-delete: the audit row never waits on beets, step 3 final ruling; a dropped
    /// request cannot cancel the forget). The task prunes the parents after the forget.
    Queue(ImportQueue),
    /// Forget now, from inside the worker that owns `library`.
    Worker {
        importer: &'a dyn MusicImporter,
        library: &'a Path,
    },
}

impl Guard<'_> {
    /// Reads `actor`'s native record of `song_id` (read_song), song_not_found when Navidrome has
    /// none for them, and checks it (check_record).
    pub async fn check_song(&self, actor: &UserId, song_id: &str) -> Result<Verdict, Failure> {
        let song = self
            .read_song(actor, song_id)
            .await?
            .ok_or_else(song_not_found)?;
        self.check_record(actor, song).await
    }

    /// `actor`'s native record of `song_id`; Ok(None) when Navidrome has none for them. Their
    /// own Navidrome's errors are the failure, with the error as its message.
    pub async fn read_song(
        &self,
        actor: &UserId,
        song_id: &str,
    ) -> Result<Option<NativeSong>, Failure> {
        self.listeners
            .native_song(actor, song_id)
            .await
            .map_err(|e| e.failure(Stage::Delete, e.to_string()))
    }

    /// Hands back the pending discovery track of `actor` whose staged file matches `song`,
    /// and checks a library file with check_resolved (D5).
    pub async fn check_record(&self, actor: &UserId, song: NativeSong) -> Result<Verdict, Failure> {
        let pending = DiscoveryTrackRow::pending_for_user_in(self.db, &actor.to_string())
            .await
            .map_err(|e| database_failure(Stage::Delete, e))?;
        match file_of(self.db, self.music_path, actor, &song, &pending).await? {
            FileOf::Staged(track) => Ok(Verdict::Discovery {
                track: track.clone(),
                rating: song.rating,
            }),
            FileOf::Library(path, id) => self
                .check_resolved(actor, song, path, id, &[])
                .await
                .map(Verdict::Library),
        }
    }

    /// Checks the library item beets reported at `library.join(&item.path)`: its song is the
    /// first song of `actor`'s search for the item's tags whose path on this machine names the
    /// canonical file (paths::names_file), and that song's own refusal from local_file_in
    /// stands. When no song names it, the songs is_imported_file takes for the item teach where
    /// their libraries are from the item's file, as an import's index lookup does, when their
    /// library has no root on this machine (paths::learn_in_check), and when one is learned the
    /// songs are asked again. When still none
    /// names it, the refusal of a song is_imported_file takes for the item but whose file cannot
    /// be found here says why, else Navidrome has no song for it. Then check_resolved with
    /// `exempt_jobs`. A pending discovery track never holds a library item, so this is Checked.
    pub async fn check_file(
        &self,
        actor: &UserId,
        item: &ImportedItem,
        library: &Path,
        exempt_jobs: &[String],
    ) -> Result<Checked, Failure> {
        self.check_file_with_upgrade(actor, item, library, exempt_jobs, false)
            .await
    }

    /// Like `check_file`, with `incoming_is_lossless` indicating whether the incoming replacement
    /// file is verified lossless audio. Only a verified lossy-to-lossless replacement
    /// (`incoming_is_lossless && is_lossy_format(&song.suffix)`) may bypass unreadable listener
    /// sessions while still honoring every explicit readable listener star, rating, or playlist
    /// veto.
    pub async fn check_file_with_upgrade(
        &self,
        actor: &UserId,
        item: &ImportedItem,
        library: &Path,
        exempt_jobs: &[String],
        incoming_is_lossless: bool,
    ) -> Result<Checked, Failure> {
        let reported = library.join(&item.path);
        let no_file = |e: std::io::Error| {
            path_unresolved("No file at the path beets reported").with_cause(
                Service::Filesystem,
                None,
                e.to_string(),
            )
        };
        let path = tokio::fs::canonicalize(&reported).await.map_err(no_file)?;
        let size = tokio::fs::metadata(&path).await.map_err(no_file)?.len();
        let candidates = self
            .listeners
            .songs_for_item(actor, item)
            .await
            .map_err(|e| e.failure(Stage::Delete, e.to_string()))?
            .ok_or_else(|| path_unresolved(UNSEARCHABLE))?;
        let taken: Vec<NativeSong> = candidates
            .iter()
            .filter(|song| crate::core::index::is_imported_file(song, &item.path, size))
            .cloned()
            .collect();
        let mut named = self.song_naming(&candidates, &path).await?;
        if named.is_none() && !taken.is_empty() {
            match paths::learn_in_check(self.db, &taken, &reported, self.music_path).await {
                Ok(learned) if !learned.is_empty() => {
                    named = self.song_naming(&candidates, &path).await?;
                }
                Ok(_) => {}
                Err(e) => warn!(
                    "Could not learn where Navidrome's libraries are on this machine from {}: {e}",
                    reported.display()
                ),
            }
        }
        if let Some(song) = named {
            let (file, id) = paths::local_file_in(self.db, song, self.music_path).await?;
            if file != path {
                return Err(changed_since_check());
            }
            let is_lossless_upgrade =
                incoming_is_lossless && shared::download::is_lossy_format(&song.suffix);
            return self
                .check_resolved_with_options(
                    actor,
                    song.clone(),
                    path,
                    id,
                    exempt_jobs,
                    is_lossless_upgrade,
                )
                .await;
        }
        // The first song taken for the item that has no file here says why.
        for song in &taken {
            paths::local_file_in(self.db, song, self.music_path).await?;
        }
        Err(path_unresolved("Navidrome has no song for this file"))
    }

    /// The first of `candidates` whose path on this machine names the canonical file `path`
    /// (paths::names_file).
    async fn song_naming<'s>(
        &self,
        candidates: &'s [NativeSong],
        path: &Path,
    ) -> Result<Option<&'s NativeSong>, Failure> {
        for song in candidates {
            if paths::names_file(self.db, song, self.music_path, path).await? {
                return Ok(Some(song));
            }
        }
        Ok(None)
    }

    /// Rules 1, 2, 5, the one-song check, 3 over the other listeners, 3 in the actor's own
    /// read (which also lists the actor's own playlists holding the song, kept in the Checked)
    /// and 4, in that order (D1: everything that reads before rule 4's one write), for
    /// `path`, the canonical file local_file_in gave for `song`, whose identity it read as `id`.
    /// Jobs in `exempt_jobs` do not count for rule 5. The actor's user name, which rule 3 tells
    /// their own playlists by, is read from their account; an account that is gone is
    /// song_not_found.
    async fn check_resolved(
        &self,
        actor: &UserId,
        song: NativeSong,
        path: PathBuf,
        id: unlink::FileId,
        exempt_jobs: &[String],
    ) -> Result<Checked, Failure> {
        self.check_resolved_with_options(actor, song, path, id, exempt_jobs, false)
            .await
    }

    async fn check_resolved_with_options(
        &self,
        actor: &UserId,
        song: NativeSong,
        path: PathBuf,
        id: unlink::FileId,
        exempt_jobs: &[String],
        is_lossless_upgrade: bool,
    ) -> Result<Checked, Failure> {
        let rows = PolicyRows::load_in(self.db)
            .await
            .map_err(|e| database_failure(Stage::Delete, e))?;
        let (folders, _) = rows.inputs();
        let folder = rules::owning_folders(&path, &folders, actor)?.to_path_buf();
        rules::audio_file(&path)?;
        rules::not_in_use_in(
            self.db,
            &rules::holding_folders(&path, &folders),
            &song,
            exempt_jobs,
        )
        .await?;
        self.one_song(actor, &song, &path).await?;
        let user = User::find_by_id_in(self.db, &actor.to_string())
            .await
            .map_err(|e| database_failure(Stage::Delete, e))?
            .ok_or_else(song_not_found)?;
        let others = self
            .others_permit_with_options(
                actor,
                &user.username,
                &song,
                &path,
                is_lossless_upgrade,
            )
            .await?;
        let playlists = self.own_playlists(actor, &user.username, &song.id).await?;
        let song = self.no_unknown_rater(actor, &song, &others).await?;
        Ok(Checked {
            song: Box::new(song),
            path,
            folder,
            id,
            playlists,
        })
    }

    /// Rule 6 and the removal: the audit row (actor, song, title, artist, album, path, the
    /// caller's rating, origin, reason, the app's host for an app) in a transaction begun with
    /// BEGIN IMMEDIATE (D6); for Origin::Mcp, inside it and before the row, the grant must be the
    /// actor's with deletion on (quota::deleting_app_in, D5) and the day must have room for one
    /// more (quota::room_in, D4), else the file is Kept with that refusal; then
    /// unlink_if_same(checked.path, checked.id); commit; one info line
    /// "Deleted {path} ({reason}, {origin})"; then the forget and pruning the empty parents up to
    /// checked.folder. Ok holds the deletion's warnings: a commit that failed (logged where it
    /// happens), and with `ForgetVia::Worker` a forget that did not remove one item (with
    /// `ForgetVia::Queue` that one is logged). Nothing may use `self.db` while the transaction is
    /// open, so the row is built before it begins. The unlink, the commit, its warning, the info
    /// line and the spawn of a queued forget run in one spawned task, which a dropped caller does
    /// not cancel. A removal that stops without saying whether it unlinked is settled by
    /// lost_removal: when nothing is at the path the removal is done and goes on to its forget
    /// and pruning; when another file is there it is done without them (Left::AnotherFile); when
    /// the file is still there it is Kept; when it cannot be looked at it is Unconfirmed.
    pub async fn carry_out(
        &self,
        actor: &UserId,
        checked: Checked,
        reason: DeletionReason,
        origin: &Origin,
        forget: ForgetVia<'_>,
    ) -> Result<Vec<String>, NotRemoved> {
        let tx = self.write().await.map_err(NotRemoved::Kept)?;
        self.carry_out_in(tx, actor, checked, reason, origin, forget)
            .await
    }

    /// carry_out for `actor`'s one star alone, which nobody confirmed. Inside the transaction and
    /// before the row, their setting must still be on and the song still at one star. A setting is
    /// saved under the same write lock, so nothing is deleted after "off" was answered. Navidrome
    /// is read within RATING_WAIT, as every other writer waits meanwhile.
    pub(crate) async fn carry_out_one_star(
        &self,
        actor: &UserId,
        checked: Checked,
        origin: &Origin,
        forget: ForgetVia<'_>,
    ) -> Result<Vec<String>, OneStarKept> {
        let mut tx = self.write().await.map_err(OneStarKept::Unread)?;
        let settings = UserSettings::read(&mut *tx, actor.as_str())
            .await
            .map_err(|e| OneStarKept::Unread(database_failure(Stage::Delete, e)))?;
        if !settings.auto_delete_enabled {
            return Err(OneStarKept::SwitchedOff);
        }
        let kept = |f| OneStarKept::NotRemoved(NotRemoved::Kept(f));
        let now = tokio::time::timeout(RATING_WAIT, self.read_song(actor, &checked.song.id))
            .await
            .map_err(|_| kept(rating_unread()))?
            .map_err(kept)?
            .ok_or_else(|| kept(song_not_found()))?;
        if now.rating != 1 {
            return Err(OneStarKept::RatedOtherwise);
        }
        self.carry_out_in(tx, actor, checked, DeletionReason::Disliked, origin, forget)
            .await
            .map_err(OneStarKept::NotRemoved)
    }

    async fn write(&self) -> Result<sqlx::Transaction<'static, sqlx::Sqlite>, Failure> {
        self.db
            .begin_with("BEGIN IMMEDIATE")
            .await
            .map_err(|e| database_failure(Stage::Delete, e))
    }

    async fn carry_out_in(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Sqlite>,
        actor: &UserId,
        checked: Checked,
        reason: DeletionReason,
        origin: &Origin,
        forget: ForgetVia<'_>,
    ) -> Result<Vec<String>, NotRemoved> {
        let Checked {
            song,
            path,
            folder,
            id,
            ..
        } = checked;

        let mut record = record_of(actor, *song, &path, reason, origin);
        let unavailable = |e| NotRemoved::Kept(database_failure(Stage::Delete, e));
        if let Origin::Mcp { grant_id } = origin {
            let host = quota::deleting_app_in(&mut tx, actor, grant_id)
                .await
                .map_err(NotRemoved::Kept)?;
            quota::room_in(&mut tx, actor, 1, crate::oauth::now_unix())
                .await
                .map_err(NotRemoved::Kept)?;
            record.client = Some(host);
        }
        DeletionReviewRow::insert_in(&mut tx, &record)
            .await
            .map_err(unavailable)?;
        let (queued, in_worker) = match forget {
            ForgetVia::Queue(queue) => (Some(queue), None),
            ForgetVia::Worker { importer, library } => (None, Some((importer, library))),
        };
        // For a task that stops: the caller then queues the forget itself.
        let requeue = queued.clone();
        let (db, target, root, kept) = (
            self.db.clone(),
            path.clone(),
            folder.clone(),
            record.clone(),
        );

        // One task unlinks, commits and, for a queued forget, spawns it, so a dropped caller can
        // neither delete the file and roll its row back nor leave the file in beets' library.
        // A refusal drops the transaction, which rolls the row back.
        let removal = tokio::spawn(async move {
            let unlinking = target.clone();
            let (unrecorded, left) =
                match tokio::task::spawn_blocking(move || unlink::unlink_if_same(&unlinking, id))
                    .await
                {
                    Ok(Ok(())) => (
                        tx.commit().await.err().map(|e| {
                            let warning = not_recorded(&target, &e.to_string());
                            warn!("{warning}");
                            warning
                        }),
                        Left::Nothing,
                    ),
                    Ok(Err(UnlinkError::Changed)) => {
                        return Err(NotRemoved::Kept(changed_since_check()))
                    }
                    Ok(Err(UnlinkError::Io(e))) => {
                        warn!("Could not delete {}: {e}", target.display());
                        return Err(NotRemoved::Kept(delete_failed(&e)));
                    }
                    Err(e) => {
                        drop(tx);
                        lost_removal(&db, &kept, &target, id, &e.to_string()).await?
                    }
                };
            info!(
                "Deleted {} ({}, {})",
                target.display(),
                reason.as_str(),
                kept.origin
            );
            if let Some(queue) = queued {
                tokio::spawn(forget_queued(queue, target, root, left));
            }
            Ok((unrecorded, left))
        });
        let mut warnings = Vec::new();
        let left = match removal.await {
            Ok(Ok((unrecorded, left))) => {
                warnings.extend(unrecorded);
                left
            }
            Ok(Err(f)) => return Err(f),
            Err(e) => {
                let (unrecorded, left) =
                    lost_removal(self.db, &record, &path, id, &e.to_string()).await?;
                warnings.extend(unrecorded);
                if let Some(queue) = requeue {
                    tokio::spawn(forget_queued(queue, path.clone(), folder.clone(), left));
                }
                left
            }
        };
        if let Some((importer, library)) = in_worker {
            warnings.extend(forget_in_worker(importer, library, &path, &folder, left).await);
        }
        if left == Left::Nothing {
            if let Err(e) = sqlx::query(
                "DELETE FROM library_import_annotation_restores WHERE destination = ?",
            )
            .bind(path.to_string_lossy().as_ref())
            .execute(self.db)
            .await
            {
                warn!(
                    "Could not prune pending import annotations for deleted file {}: {e}",
                    path.display()
                );
            }
        }
        crate::core::sonic::SONIC
            .remove_song_ids_in(self.db, std::slice::from_ref(&record.song_id))
            .await;
        crate::navidrome_proxy::invalidate_transcode_song(&record.song_id);
        if reason != DeletionReason::Replaced {
            crate::core::catalog::record_recently_deleted_songs(
                &record.user_id,
                std::slice::from_ref(&record.song_id),
            );
        }
        Ok(warnings)
    }

    /// Navidrome lists the canonical file `path` as `song` only, in `actor`'s view: their
    /// search for its tags finds `song`, and no other song it finds is or may be the same file
    /// (another_record_for).
    pub(crate) async fn one_song(
        &self,
        actor: &UserId,
        song: &NativeSong,
        path: &Path,
    ) -> Result<(), Failure> {
        let unsearchable = || path_unresolved(UNSEARCHABLE);
        let candidates = self
            .listeners
            .songs_for_item(actor, &listeners::item_of(song))
            .await
            .map_err(|e| e.failure(Stage::Delete, e.to_string()))?
            .ok_or_else(unsearchable)?;
        if !candidates.iter().any(|c| c.id == song.id) {
            return Err(unsearchable());
        }
        match self
            .another_record_for(actor, None, song, path, &candidates)
            .await?
        {
            paths::Other::Different => Ok(()),
            paths::Other::Same => Err(path_unresolved(
                "Navidrome lists this file as more than one song",
            )),
            paths::Other::Unknown => Err(path_unresolved(
                "Navidrome may list this file as more than one song",
            )),
        }
    }

    /// What the songs of `candidates` other than `song` are to its canonical file `path`
    /// (`paths::other_learning_in`): the first that is or may be that file, else Different.
    ///
    /// When a candidate's library is `rootless`, learns strictly from `listener`'s folders first
    /// (for non-service-admin listeners other than `actor`), and if still `Unknown` (e.g. when
    /// called from an admin, service admin, or `one_song`), learns strictly from the folders of
    /// non-admin Soulbeet users (excluding `actor`) granted access to `candidate.library_id`.
    /// Excluding `actor` prevents an unmounted duplicate library from falsely learning `actor`'s
    /// own folder by matching `path` itself.
    async fn another_record_for(
        &self,
        actor: &UserId,
        listener: Option<&UserId>,
        song: &NativeSong,
        path: &Path,
        candidates: &[NativeSong],
    ) -> Result<paths::Other, Failure> {
        for candidate in candidates.iter().filter(|c| c.id != song.id) {
            let mut owner_hints = Vec::new();
            if let Some(uid) = listener {
                if uid != actor && uid.as_str() != SERVICE_ADMIN_LISTENER_ID {
                    owner_hints.push(uid.clone());
                }
            }
            let mut other = paths::other_learning_in(
                self.db,
                self.music_path,
                song,
                path,
                candidate,
                &owner_hints,
            )
            .await?;
            if other == paths::Other::Unknown && candidate.library_id > 0 {
                let extra: Vec<UserId> = self
                    .non_admin_owners_of_library(listener, candidate.library_id)
                    .await
                    .into_iter()
                    .filter(|uid| uid != actor && !owner_hints.contains(uid))
                    .collect();
                if !extra.is_empty() {
                    other = paths::other_learning_in(
                        self.db,
                        self.music_path,
                        song,
                        path,
                        candidate,
                        &extra,
                    )
                    .await?;
                }
            }
            if other != paths::Other::Different {
                return Ok(other);
            }
        }
        Ok(paths::Other::Different)
    }

    /// Non-admin Soulbeet users granted `library_id` in Navidrome, used strictly to scope
    /// rootless library learning when an admin or service admin sees a candidate in another
    /// user's unlearned library.
    async fn non_admin_owners_of_library(
        &self,
        prefer: Option<&UserId>,
        library_id: i64,
    ) -> Vec<UserId> {
        let pref = prefer.filter(|u| u.as_str() != SERVICE_ADMIN_LISTENER_ID);
        let Ok(listed) = self
            .navidrome_users
            .get_or_init(|| self.list_navidrome_users_preferring(pref))
            .await
            .as_ref()
        else {
            return Vec::new();
        };
        let matching_names: Vec<&str> = listed
            .iter()
            .filter(|u| !u.is_admin && u.library_ids.contains(&library_id))
            .map(|u| u.user_name.as_str())
            .collect();
        if matching_names.is_empty() {
            return Vec::new();
        }
        let Ok(rows) = sqlx::query_as::<_, (String, String)>("SELECT id, username FROM users")
            .fetch_all(self.db)
            .await
        else {
            return Vec::new();
        };
        rows.into_iter()
            .filter(|(_, uname)| {
                matching_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(uname))
            })
            .map(|(id, _)| UserId::new(&id))
            .collect()
    }
}

/// The audit row of `actor`'s removal of `song`'s file `path`, with a new id and no app host.
fn record_of(
    actor: &UserId,
    song: NativeSong,
    path: &Path,
    reason: DeletionReason,
    origin: &Origin,
) -> DeletionRecord {
    DeletionRecord {
        id: uuid::Uuid::new_v4().to_string(),
        user_id: actor.to_string(),
        rating: (song.rating > 0).then_some(song.rating),
        song_id: song.id,
        title: song.title,
        artist: song.artist,
        album: song.album,
        path: path.to_string_lossy().into_owned(),
        origin: origin.as_str(),
        reason,
        client: None,
    }
}

/// The warning for a deletion whose audit row could not be stored.
fn not_recorded(path: &Path, error: &str) -> String {
    format!(
        "The deletion of {} was not recorded: {error}",
        path.display()
    )
}

/// Why carry_out did not remove a file.
#[derive(Debug)]
pub enum NotRemoved {
    /// The file stays where it was checked: refused, failed, or a stopped removal that left it.
    Kept(Failure),
    /// A removal that stopped before it reported, and its file could not be looked at: it may be
    /// gone.
    Unconfirmed(Failure),
}

impl NotRemoved {
    pub fn into_failure(self) -> Failure {
        match self {
            NotRemoved::Kept(f) | NotRemoved::Unconfirmed(f) => f,
        }
    }
}

/// How long one star may take to be read again while the write lock is held.
const RATING_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Why carry_out_one_star did not remove a file.
#[derive(Debug)]
pub(crate) enum OneStarKept {
    /// The listener turned the deletion off meanwhile.
    SwitchedOff,
    /// Nobody can say whether it is still on.
    Unread(Failure),
    /// The song has another rating by now.
    RatedOtherwise,
    NotRemoved(NotRemoved),
}

/// What a removal left at the path of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// Nothing: the file's beets item is forgotten and the folders left empty are pruned.
    Nothing,
    /// Another file, which a removal that stopped finds there: beets' item at the path may be
    /// that file's, so it is not forgotten, and nothing is pruned.
    AnotherFile,
}

/// Settles a removal of the checked file `path` (identity `id`) that stopped (`error`) without
/// saying whether its unlink ran, and makes the audit match the file (unlink::look): when the
/// file is still there nothing was removed, no row stays, and it is Kept with delete_failed;
/// when it is gone, with nothing or another file at its path, the removal is done and its row
/// is recorded once (`record` keeps its id), and Ok holds the warning when that row could not
/// be stored (logged here) and what is at the path; when the path cannot be read nothing is
/// recorded and it is Unconfirmed: the file may have been deleted. The row keeps its app's host.
/// An app's room was checked in the transaction that was dropped, so another app deletion
/// committed meanwhile can bring the day's count one over the limit. Accepted: the file is gone,
/// and its row must be written.
async fn lost_removal(
    db: &SqlitePool,
    record: &DeletionRecord,
    path: &Path,
    id: unlink::FileId,
    error: &str,
) -> Result<(Option<String>, Left), NotRemoved> {
    warn!(
        "The removal of {} stopped before it reported: {error}",
        path.display()
    );
    let left = match unlink::look(path, id) {
        unlink::Look::There => {
            return Err(NotRemoved::Kept(delete_failed(&std::io::Error::other(
                error,
            ))))
        }
        unlink::Look::Gone => Left::Nothing,
        unlink::Look::Replaced => {
            warn!(
                "Another file is at {} now, so its item stays in beets' library",
                path.display()
            );
            Left::AnotherFile
        }
        unlink::Look::Unreadable(e) => {
            warn!("Could not look at {} after that: {e}", path.display());
            return Err(NotRemoved::Unconfirmed(removal_unconfirmed(error)));
        }
    };
    let recorded = match db.acquire().await {
        Ok(mut conn) => DeletionReviewRow::insert_in(&mut conn, record).await,
        Err(e) => Err(e.to_string()),
    };
    let unrecorded = recorded.err().map(|e| {
        let warning = not_recorded(path, &e);
        warn!("{warning}");
        warning
    });
    Ok((unrecorded, left))
}

/// When the removal of `path` left nothing there (`left`): queues its forget on the worker of
/// `folder`'s library, logs a forget that did not remove one item, and prunes the empty parents
/// up to `folder`.
async fn forget_queued(queue: ImportQueue, path: PathBuf, folder: PathBuf, left: Left) {
    if left == Left::AnotherFile {
        return;
    }
    forget_logged(&queue, &path, &folder).await;
    prune(&path, &folder).await;
}

/// Queues the forget of `path`, a file that is gone, on the worker of `library`'s library in a
/// spawned task, without waiting for it, and logs a forget that did not remove one item.
pub(crate) fn forget_detached(queue: &ImportQueue, path: PathBuf, library: PathBuf) {
    let queue = queue.clone();
    tokio::spawn(async move { forget_logged(&queue, &path, &library).await });
}

/// Forgets `path` on the worker of `library`'s library and logs a forget that did not remove
/// one item.
async fn forget_logged(queue: &ImportQueue, path: &Path, library: &Path) {
    let outcome = queue.forget(library, path).await;
    if let Some(note) = forget_note(&outcome, path, library) {
        warn!("{note}");
    }
}

/// When the removal of `path` left nothing there (`left`): forgets it through `importer` in
/// `library`, from inside its worker, and prunes the empty parents up to `folder`; the warning
/// of a forget that did not remove one item.
async fn forget_in_worker(
    importer: &dyn MusicImporter,
    library: &Path,
    path: &Path,
    folder: &Path,
    left: Left,
) -> Option<String> {
    if left == Left::AnotherFile {
        return None;
    }
    let outcome = importer.forget(library, path).await;
    let warning = forget_note(&outcome, path, library);
    prune(path, folder).await;
    warning
}

/// Removes the directories the removal of `path` left empty, up to (not including) `folder`.
/// A directory that cannot be removed is left, as an empty one is harmless, and logged.
async fn prune(path: &Path, folder: &Path) {
    if let Err(e) = pruned(path, folder).await {
        warn!("{e}");
    }
}

/// Removes orphaned track sidecars (`.lrc`, `.txt` matching `path`'s stem when no other audio
/// file in `parent` shares that stem) and album artwork (`cover.jpg`, `folder.png`, etc.) when
/// `parent` is a subdirectory of `folder` that no longer holds any audio files or subdirectories.
fn cleanup_orphaned_sidecars(path: &Path, folder: &Path) {
    let Some(parent) = path.parent() else {
        return;
    };
    if !parent.is_dir() {
        return;
    }
    let deleted_stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase());
    let mut has_same_stem_audio = false;
    let mut has_subdirs = false;
    if let Ok(entries) = std::fs::read_dir(parent) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                has_subdirs = true;
            } else if p.is_file() && soulbeet::audio::is_audio_path(&p) {
                if let (Some(want), Some(stem)) = (&deleted_stem, p.file_stem()) {
                    if stem.to_string_lossy().to_ascii_lowercase() == *want {
                        has_same_stem_audio = true;
                    }
                }
            }
        }
    }

    let sidecars = crate::core::tracks::find_sidecars(path);
    if !has_same_stem_audio {
        for track_sidecar in &sidecars.track_files {
            if let Err(e) = std::fs::remove_file(track_sidecar) {
                warn!(
                    "Could not remove orphaned track sidecar {}: {e}",
                    track_sidecar.display()
                );
            }
        }
    }

    if parent != folder && !has_subdirs && !crate::core::tracks::dir_has_audio(parent) {
        for art in &sidecars.album_art {
            if let Err(e) = std::fs::remove_file(art) {
                warn!(
                    "Could not remove orphaned album art {}: {e}",
                    art.display()
                );
            }
        }
    }
}

/// prune, with why a directory could not be removed.
async fn pruned(path: &Path, folder: &Path) -> Result<(), String> {
    let Some(parent) = path.parent() else {
        return Ok(());
    };
    let path_owned = path.to_path_buf();
    let folder_owned = folder.to_path_buf();
    let _ = tokio::task::spawn_blocking(move || cleanup_orphaned_sidecars(&path_owned, &folder_owned))
        .await;
    crate::server_fns::cleanup_empty_ancestors(parent, folder)
        .await
        .map_err(|e| {
            format!(
                "Could not remove the empty folders above {} up to {}: {e}",
                path.display(),
                folder.display()
            )
        })
}

/// The warning for a forget that did not remove exactly one item, None for Removed.
pub(crate) fn forget_note(outcome: &ForgetOutcome, path: &Path, library: &Path) -> Option<String> {
    let (path, library) = (path.display(), library.display());
    match outcome {
        ForgetOutcome::Removed => None,
        ForgetOutcome::NotInLibrary => Some(format!("{path} was not in the library of {library}")),
        ForgetOutcome::Several(n) => Some(format!(
            "Left {path} in the library of {library}: {n} items have that path"
        )),
        ForgetOutcome::Failed(e) => Some(format!(
            "Could not remove {path} from the library of {library}: {e}"
        )),
    }
}

/// Why the songs Navidrome lists for a file cannot be told.
const UNSEARCHABLE: &str = "Navidrome cannot be searched for this file's tags";

/// What is at the path is a directory or another thing that is not a regular file.
const NOT_A_FILE: &str = "The file is not a regular file";

/// The song's file on this machine cannot be told: `message` says why. No guard message names
/// a path: callers name the file in a field of their own, and the logs name it.
pub(crate) fn path_unresolved(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::DeletePathUnresolved,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        message,
    )
}

/// The caller's Navidrome has no song by that id.
pub(crate) fn song_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Song not found",
    )
}

/// The file is not in a library folder of the caller: `message` says why.
pub(crate) fn outside_library(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::DeleteOutsideLibrary,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        message,
    )
}

/// The file is not a track: `message` says why.
pub(crate) fn not_a_track(message: impl Into<String>) -> Failure {
    Failure::new(
        FailureCode::DeleteNotATrack,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        message,
    )
}

/// Another listener's mark or static playlist keeps the file; it never says who or which
/// (section 13 rule 3, D3).
pub(crate) fn blocked_by_other_user() -> Failure {
    Failure::new(
        FailureCode::DeleteBlockedByOtherUser,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        "Another listener rated this track or has it in their favorites or a playlist",
    )
}

/// Another listener's marks cannot be read, so the file is kept.
pub(crate) fn veto_unknown() -> Failure {
    Failure::new(
        FailureCode::DeleteVetoUnknown,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "Soulbeet could not read another listener's ratings for this track",
    )
}

/// An unfinished job wants the file (rule 5).
pub(crate) fn in_use() -> Failure {
    Failure::new(
        FailureCode::DeleteInUse,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "A download or import that is not finished wants this track",
    )
}

/// The file is not the one that was checked any more (rule 6).
pub(crate) fn changed_since_check() -> Failure {
    Failure::new(
        FailureCode::DeleteChangedSincePreview,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "The file changed after it was checked",
    )
}

/// Navidrome took too long to say whether the song still has one star.
fn rating_unread() -> Failure {
    Failure::new(
        FailureCode::NavidromeUnreachable,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "Navidrome did not answer in time",
    )
}

/// The checked file is not one the confirmed preview allowed (rule 6, D8).
pub(crate) fn not_previewed() -> Failure {
    Failure::new(
        FailureCode::DeleteChangedSincePreview,
        Stage::Delete,
        RetryAdvice::NotRetryable,
        "This file was not in the preview this deletion was confirmed with",
    )
}

/// A removal stopped (`error`, Soulful's own words) and the file is not where it was checked.
fn removal_unconfirmed(error: &str) -> Failure {
    Failure::new(
        FailureCode::DeleteFailed,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "The file may have been deleted: the removal stopped before it reported",
    )
    .with_cause(Service::Soulful, None, error)
}

/// The OS refused to remove the file, with error `e`.
pub(crate) fn delete_failed(e: &std::io::Error) -> Failure {
    Failure::new(
        FailureCode::DeleteFailed,
        Stage::Delete,
        RetryAdvice::SameSourceLater,
        "Could not delete the file",
    )
    .with_cause(Service::Filesystem, None, e.to_string())
}

#[cfg(test)]
mod tests {
    use super::quota::{permission_not_granted, room_in, DAY_SECS};
    use super::test_support::{library_verdict, wanted, FakeNavidrome, Library};
    use super::*;
    use crate::import_queue::test_support::{RecordingDeps, StubImporter};
    use crate::models::navidrome_read_failure::NavidromeReadFailureRow;
    use crate::services::NavidromeLookupError;
    use shared::download::DownloadQuery;
    use shared::failure::{Cause, UserAction, UserActionCode};
    use shared::metadata::Album;
    use soulbeet::NavidromeError;
    use std::sync::Arc;
    use std::time::Duration;

    async fn checked(lib: &Library) -> Checked {
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await)
    }

    fn refusal(v: Result<Verdict, Failure>) -> (FailureCode, String) {
        match v {
            Err(f) => (f.code, f.message),
            Ok(_) => panic!("allowed"),
        }
    }

    fn canonical(lib: &Library, rel: &str) -> PathBuf {
        std::fs::canonicalize(lib.root.join(rel)).unwrap()
    }

    const VETO: &str = "Soulbeet could not read another listener's ratings for this track";

    #[tokio::test]
    async fn a_file_only_its_owner_rated_one_star_is_allowed_after_the_average_is_refreshed() {
        let lib = Library::new().await;
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
        assert_eq!(checked.folder, canonical(&lib, "music/alice"));
        assert_eq!(
            checked.id,
            unlink::FileId::of(&std::fs::symlink_metadata(&checked.path).unwrap())
        );
        assert_eq!(
            (checked.song.rating, checked.song.average_rating),
            (1, Some(1.0))
        );
        assert_eq!(
            lib.fake.ratings_set(),
            vec![("alice".to_string(), "s1".to_string(), 1)]
        );
        // Ratings of 1 and an average of 1.00 hide no rating above 1: no user list is read.
        assert_eq!(lib.fake.user_lists(), 0);
    }

    const UNKNOWN: &str =
        "Another Navidrome listener Soulbeet cannot read may have rated this track";

    #[tokio::test]
    async fn an_average_a_rater_soulful_cannot_read_may_hide_in_needs_every_navidrome_user_read() {
        // Alice rated 4, and Carol, a Navidrome user with no Soulful account, rated 4 too: the
        // average is 4.00, the mean of what Soulful reads.
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 4);
        lib.fake.hidden_rater("s1", 4);
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.retry, f.message.as_str()),
            (
                FailureCode::DeleteVetoUnknown,
                RetryAdvice::NeedsUser,
                UNKNOWN
            )
        );
        assert_eq!(
            f.user_action,
            Some(UserAction::new(
                UserActionCode::RelinkNavidrome,
                "Sign in to Soulbeet once as a Navidrome admin, so Soulbeet can list Navidrome's users",
                "Soulbeet sign-in",
            ))
        );
        // Asked of alice and bob, neither an admin.
        assert_eq!(lib.fake.user_lists(), 2);

        // Bob is an admin, and Navidrome lists Carol, whom Soulful has no account for.
        lib.fake.admin("bob");
        lib.fake.users_are(&["alice", "bob", "carol-nd"]);
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.message.as_str(), f.user_action.map(|a| a.what)),
            (
                FailureCode::DeleteVetoUnknown,
                UNKNOWN,
                Some(
                    "Have every Navidrome user sign in to Soulbeet once, so Soulbeet can read their ratings"
                        .to_string()
                )
            )
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn an_equal_average_passes_when_every_navidrome_user_is_a_linked_account_read_in_the_check(
    ) {
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 4);
        lib.fake.admin("bob");
        // Navidrome compares names without regard to case, as Soulful does.
        lib.fake.users_are(&["Alice", "bob"]);
        let guard = lib.guard();
        let checked = library_verdict(guard.check_song(&lib.alice(), "s1").await);
        assert_eq!(checked.song.average_rating, Some(4.0));
        // One guard lists Navidrome's users once: asked of alice, then listed by bob.
        library_verdict(guard.check_song(&lib.alice(), "s1").await);
        assert_eq!(lib.fake.user_lists(), 2);
    }

    #[tokio::test]
    async fn a_linked_listener_who_cannot_see_the_track_keeps_it_without_being_asked_to_sign_in() {
        // Bob signed in to Soulful, but his Navidrome account cannot see the song (per-user
        // libraries): a rating he gave it before stays in the average unread.
        let cannot_see = (
            FailureCode::DeleteVetoUnknown,
            RetryAdvice::NeedsUser,
            "A linked listener's Navidrome account cannot see this track, so Soulbeet cannot rule out a rating they gave it earlier, and the copy is kept"
                .to_string(),
            Some(UserAction::new(
                UserActionCode::ConfigureNavidrome,
                "Give every Navidrome account linked to Soulbeet access to this track's library, so Soulbeet can read their ratings of it",
                "Navidrome's user settings",
            )),
        );
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 4);
        lib.fake.admin("bob");
        lib.fake.unsee("bob", "s1");
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!((f.code, f.retry, f.message, f.user_action), cannot_see);

        // With a Navidrome user who never signed in as well, signing in cannot make the check
        // pass, so the account that cannot see the track is what the refusal names.
        lib.fake.users_are(&["alice", "bob", "carol-nd"]);
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!((f.code, f.retry, f.message, f.user_action), cannot_see);
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn a_user_list_that_cannot_be_read_keeps_the_file() {
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 4);
        lib.fake.admin("bob");
        lib.fake
            .users_unlistable(|| NavidromeLookupError::Client(NavidromeError::CircuitOpen));
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.retry, f.message.as_str(), f.user_action),
            (
                FailureCode::DeleteVetoUnknown,
                RetryAdvice::SameSourceLater,
                UNKNOWN,
                None
            )
        );
        assert_eq!(
            f.cause.map(|c| c.raw),
            Some(NavidromeError::CircuitOpen.to_string())
        );
    }

    #[tokio::test]
    async fn a_stale_average_is_refreshed_before_it_is_compared() {
        // A deleted user's rating stays in the average until someone calls setRating.
        let lib = Library::new().await;
        lib.fake.stale_average("s1", 3.0);
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
    }

    #[tokio::test]
    async fn an_average_with_a_rater_soulful_cannot_read_blocks() {
        let lib = Library::new().await;
        lib.fake.hidden_rater("s1", 4);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (
                FailureCode::DeleteBlockedByOtherUser,
                "Another listener rated this track or has it in their favorites or a playlist".into()
            )
        );
    }

    #[tokio::test]
    async fn another_users_rating_or_star_of_the_track_or_its_album_blocks() {
        type Mark = fn(&FakeNavidrome);
        let marks: [(Mark, bool); 6] = [
            (|f| f.rates("bob", "s1", 2), true),
            (|f| f.rates("bob", "s1", 1), false),
            (|f| f.stars("bob", "s1"), true),
            (|f| f.rates_album("bob", "al1", 3), true),
            (|f| f.rates_album("bob", "al1", 1), false),
            (|f| f.stars_album("bob", "al1"), true),
        ];
        for (i, (mark, blocks)) in marks.into_iter().enumerate() {
            let lib = Library::new().await;
            mark(&lib.fake);
            let verdict = lib.guard().check_song(&lib.alice(), "s1").await;
            match blocks {
                true => assert_eq!(
                    refusal(verdict).0,
                    FailureCode::DeleteBlockedByOtherUser,
                    "case {i}"
                ),
                false => {
                    library_verdict(verdict);
                }
            }
        }
    }

    #[tokio::test]
    async fn a_song_another_user_cannot_see_does_not_block() {
        let lib = Library::new().await;
        lib.fake.rates("bob", "s1", 5);
        // getSong answers code 70 for bob. bob's rating still counts in Navidrome's average, so
        // rule 4 blocks: a user who rated and lost access is a rater Soulful cannot read.
        lib.fake.unsee("bob", "s1");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteBlockedByOtherUser
        );
        let lib = Library::new().await;
        lib.fake.unsee("bob", "s1");
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
    }

    const KEPT: &str = "Another listener rated this track or has it in their favorites or a playlist";

    #[tokio::test]
    async fn another_users_private_playlist_keeps_the_track_without_naming_it() {
        let lib = Library::new().await;
        lib.fake.playlist("bob", "p-bob", &["s1"], false, false);
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.message.as_str(), f.cause),
            (FailureCode::DeleteBlockedByOtherUser, KEPT, None)
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
        assert_eq!(
            lib.fake.ratings_set(),
            vec![],
            "rule 4's write runs only for an allowed file"
        );
    }

    #[tokio::test]
    async fn a_playlist_of_a_listener_who_cannot_see_the_track_any_more_keeps_it() {
        // Navidrome lists a playlist's entries by the playlist's visibility, not the library's.
        let lib = Library::new().await;
        lib.fake.playlist("bob", "p-bob", &["s1"], false, false);
        lib.fake.unsee("bob", "s1");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteBlockedByOtherUser, KEPT.into())
        );
    }

    #[tokio::test]
    async fn a_public_playlist_of_someone_without_soulful_keeps_the_track() {
        let lib = Library::new().await;
        // dave has a Navidrome account and no Soulful one; bob's read shows his public playlist.
        lib.fake.playlist("dave", "p-dave", &["s1"], true, false);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteBlockedByOtherUser, KEPT.into())
        );
    }

    #[tokio::test]
    async fn the_callers_own_read_keeps_a_track_no_other_linked_listener_can_check() {
        // alice is the only linked listener, so only her own read shows dave's public playlist.
        let lib = Library::new().await;
        sqlx::query("UPDATE users SET navidrome_token = NULL WHERE id = 'bob'")
            .execute(&lib.db)
            .await
            .unwrap();
        lib.fake.playlist("dave", "p-dave", &["s1"], true, false);
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.message.as_str(), f.cause),
            (FailureCode::DeleteBlockedByOtherUser, KEPT, None)
        );
        assert_eq!(lib.fake.reads_by("bob"), 0);
        assert_eq!(
            lib.fake.ratings_set(),
            vec![],
            "the own read runs before rule 4's write"
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn a_private_playlist_of_someone_without_soulful_is_seen_only_through_an_admin() {
        let lib = Library::new().await;
        lib.fake.playlist("dave", "p-dave", &["s1"], false, false);
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        lib.fake.admin("bob");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteBlockedByOtherUser, KEPT.into())
        );
    }

    #[tokio::test]
    async fn a_smart_playlist_of_another_user_does_not_keep_the_track() {
        let lib = Library::new().await;
        lib.fake.playlist("bob", "p-smart", &["s1"], true, true);
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
    }

    #[tokio::test]
    async fn the_callers_own_playlists_do_not_block_and_are_listed() {
        let lib = Library::new().await;
        lib.fake.playlist("alice", "Advent", &["s1"], false, false);
        lib.fake
            .playlist("Alice", "Recently added", &["s1"], false, true);
        // A static one whose owner Navidrome lists as "ALICE" is hers: Navidrome's names do not
        // differ only in case.
        lib.fake.playlist("ALICE", "Carols", &["s1"], false, false);
        // Another user's public smart playlist shows in alice's read, but is not hers.
        lib.fake.playlist("bob", "Everything", &["s1"], true, true);
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(
            checked
                .playlists
                .iter()
                .map(|p| p.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Advent", "Carols", "Recently added"]
        );
    }

    #[tokio::test]
    async fn a_checked_file_is_in_the_set_that_holds_its_path_and_identity() {
        let lib = Library::new().await;
        let checked = checked(&lib).await;
        let same = checked.previewed();
        assert_eq!(
            (same.song_id.as_str(), &same.path),
            ("s1", &canonical(&lib, "music/alice/A/x.flac"))
        );
        assert_eq!(checked.is_in(std::slice::from_ref(&same)), Ok(()));
        let elsewhere = PreviewedFile {
            path: lib.root.join("music/alice/B/x.flac"),
            ..same.clone()
        };
        assert_eq!(checked.is_in(&[elsewhere]).unwrap_err(), not_previewed());
        // The same path holding another file: written again after the check.
        std::fs::remove_file(&checked.path).unwrap();
        std::fs::write(&checked.path, b"audio").unwrap();
        let rewritten = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(rewritten.is_in(&[same]).unwrap_err(), changed_since_check());
        assert_eq!(
            not_previewed().message,
            "This file was not in the preview this deletion was confirmed with"
        );
    }

    #[test]
    fn a_stored_file_identity_reads_back_equal() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.flac");
        std::fs::write(&path, b"audio").unwrap();
        let id = unlink::FileId::of(&std::fs::symlink_metadata(&path).unwrap());
        let stored = serde_json::to_string(&id).unwrap();
        assert_eq!(serde_json::from_str::<unlink::FileId>(&stored).unwrap(), id);
    }

    #[tokio::test]
    async fn a_playlist_read_that_fails_keeps_the_track() {
        // Only bob's playlist read fails; his song and album reads answer.
        let lib = Library::new().await;
        lib.fake.playlists_unreadable("bob", || {
            NavidromeLookupError::Client(NavidromeError::CircuitOpen)
        });
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteVetoUnknown, VETO.into())
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
        assert!(lib.root.join("music/alice/A/x.flac").exists());
        // Only alice's own playlist read fails, and it fails before rule 4's write.
        let lib = Library::new().await;
        lib.fake.playlists_unreadable("alice", || {
            NavidromeLookupError::Client(NavidromeError::CircuitOpen)
        });
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.stage),
            (FailureCode::NavidromeCircuitOpen, Stage::Delete)
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
        assert!(lib.root.join("music/alice/A/x.flac").exists());
    }

    #[tokio::test]
    async fn an_unreadable_linked_user_blocks_and_is_named_for_admins() {
        let lib = Library::new().await;
        lib.fake
            .unreadable("bob", || NavidromeLookupError::PasswordUnreadable);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteVetoUnknown, VETO.into())
        );
        let listed = NavidromeReadFailureRow::all_in(&lib.db).await.unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.username.as_str(), l.error.as_str()))
                .collect::<Vec<_>>(),
            vec![("bob", crate::services::STORED_PASSWORD_UNREADABLE)]
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
        lib.fake.readable("bob");
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert!(NavidromeReadFailureRow::all_in(&lib.db)
            .await
            .unwrap()
            .is_empty());

        let lib = Library::new().await;
        lib.fake.unreadable("bob", || {
            NavidromeLookupError::Client(NavidromeError::CircuitOpen)
        });
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteVetoUnknown
        );
    }

    #[tokio::test]
    async fn every_listener_is_read_so_the_admin_list_is_current_whoever_blocks_first() {
        let lib = Library::new().await;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash, navidrome_token) \
             VALUES ('dave', 'dave', 'x', 'cipher')",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        lib.fake.stars("bob", "s1");
        lib.fake
            .unreadable("dave", || NavidromeLookupError::PasswordUnreadable);
        let unreadable = |lib: &Library| {
            let db = lib.db.clone();
            async move {
                NavidromeReadFailureRow::all_in(&db)
                    .await
                    .unwrap()
                    .into_iter()
                    .map(|l| l.username)
                    .collect::<Vec<_>>()
            }
        };
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteBlockedByOtherUser
        );
        assert_eq!(unreadable(&lib).await, vec!["dave".to_string()]);
        lib.fake.readable("dave");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteBlockedByOtherUser
        );
        assert!(unreadable(&lib).await.is_empty());
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn an_answer_without_the_rating_fields_is_unreadable() {
        for client in [
            FakeNavidrome::minimal_client as fn(&FakeNavidrome, &str),
            FakeNavidrome::legacy_client,
        ] {
            let lib = Library::new().await;
            client(&lib.fake, "bob");
            assert_eq!(
                refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
                FailureCode::DeleteVetoUnknown
            );
            let listed = NavidromeReadFailureRow::all_in(&lib.db).await.unwrap();
            assert_eq!(
                listed
                    .iter()
                    .map(|l| l.username.as_str())
                    .collect::<Vec<_>>(),
                vec!["bob"]
            );
        }
    }

    #[tokio::test]
    async fn a_visible_song_without_its_album_is_unreadable() {
        let lib = Library::new().await;
        lib.fake.lose_album("al1");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteVetoUnknown, VETO.into())
        );
        let listed = NavidromeReadFailureRow::all_in(&lib.db).await.unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|l| (l.username.as_str(), l.error.as_str()))
                .collect::<Vec<_>>(),
            vec![(
                "bob",
                "Navidrome does not show this account the album of a song it shows"
            )]
        );
    }

    #[tokio::test]
    async fn a_user_never_linked_to_navidrome_is_not_read() {
        let lib = Library::new().await;
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(
            (lib.fake.reads_by("bob") > 0, lib.fake.reads_by("carol")),
            (true, 0)
        );
    }

    #[tokio::test]
    async fn a_symlink_out_of_the_folder_is_refused_before_the_rules() {
        let lib = Library::new().await;
        std::fs::create_dir_all(lib.root.join("outside")).unwrap();
        std::fs::write(lib.root.join("outside/z.flac"), b"audio").unwrap();
        std::os::unix::fs::symlink(
            lib.root.join("outside/z.flac"),
            lib.root.join("music/alice/link.flac"),
        )
        .unwrap();
        lib.fake.file(
            NativeSong {
                id: "s2".into(),
                path: "alice/link.flac".into(),
                size: 5,
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("alice", "s2");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s2").await),
            (
                FailureCode::DeletePathUnresolved,
                "Navidrome's path for this song passes through a symbolic link".into()
            )
        );
        assert!(lib.root.join("outside/z.flac").exists());
    }

    #[tokio::test]
    async fn a_file_outside_every_folder_is_outside_the_library() {
        let lib = Library::new().await;
        lib.song("s2", "carol/z.flac", b"audio");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s2").await),
            (
                FailureCode::DeleteOutsideLibrary,
                "The file is not inside one of your library folders".to_string()
            )
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn a_file_in_another_users_nested_folder_is_theirs_and_a_tie_is_each_ones() {
        // alice's folder `music` encloses bob's `music/bob`.
        let lib = Library::new().await;
        sqlx::query("UPDATE folders SET path = ? WHERE id = 'alice-music'")
            .bind(lib.root.join("music").to_string_lossy().as_ref())
            .execute(&lib.db)
            .await
            .unwrap();
        lib.song("s3", "bob/B/y.flac", b"audio");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s3").await).0,
            FailureCode::DeleteOutsideLibrary
        );
    }

    #[tokio::test]
    async fn a_directory_or_a_file_that_is_not_audio_is_not_a_track() {
        let lib = Library::new().await;
        lib.song("s4", "alice/A/cover.jpg", b"jpeg!");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s4").await),
            (
                FailureCode::DeleteNotATrack,
                "The file is not an audio file".to_string()
            )
        );
        // A directory whose size Navidrome's record happens to give.
        std::fs::create_dir_all(lib.root.join("music/alice/B/dir.flac")).unwrap();
        let size = std::fs::metadata(lib.root.join("music/alice/B/dir.flac"))
            .unwrap()
            .len();
        lib.fake.file(
            NativeSong {
                id: "s5".into(),
                path: "alice/B/dir.flac".into(),
                size,
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("alice", "s5");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s5").await),
            (
                FailureCode::DeleteNotATrack,
                "The file is not a regular file".to_string()
            )
        );
    }

    #[tokio::test]
    async fn a_job_that_still_wants_the_recording_keeps_the_file() {
        let lib = Library::new().await;
        // Step 5's jobs row: same folder, same recording by artist and title as normalize_for_matching
        // reads them, still downloading.
        lib.job(
            "j1",
            "alice-music",
            "downloading",
            wanted("marrow  choir", "O Holy Night!", None),
        )
        .await;
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (
                FailureCode::DeleteInUse,
                "A download or import that is not finished wants this track".into()
            )
        );
        lib.set_job_state("j1", "done").await;
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
    }

    #[tokio::test]
    async fn a_running_replacing_job_keeps_the_file_it_will_replace() {
        // D12: no separate rule 5 clause; a replacing job wants the recording of the copy it
        // replaces, so rule 5 keeps that copy from any other deletion until the job ends.
        let lib = Library::new().await;
        let set = ReplaceSet {
            grant_id: "g1".into(),
            files: vec![checked(&lib).await.previewed()],
            expires_at: 1_800_000_000,
        };
        lib.job(
            "j1",
            "alice-music",
            "downloading",
            wanted("Marrow Choir", "O Holy Night", None),
        )
        .await;
        let options = serde_json::to_string(&crate::ledger::JobOptions {
            pick: crate::ledger::Pick::Auto,
            min_score: 0.7,
            filters: crate::ledger::SourceFilters::default(),
            max_sources: 4,
            replace: Some(set),
        })
        .unwrap();
        sqlx::query("UPDATE jobs SET options = ? WHERE id = 'j1'")
            .bind(options)
            .execute(&lib.db)
            .await
            .unwrap();
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteInUse
        );
        // Only the job's own import may delete it, through the set it stored.
        let stored: Option<String> = sqlx::query_scalar("SELECT options FROM jobs WHERE id = 'j1'")
            .fetch_one(&lib.db)
            .await
            .unwrap();
        let stored: crate::ledger::JobOptions = serde_json::from_str(&stored.unwrap()).unwrap();
        let own = lib
            .guard()
            .check_file(
                &lib.alice(),
                &item_x(),
                &lib.root.join("music/alice"),
                &["j1".into()],
            )
            .await
            .unwrap();
        assert_eq!(
            own.is_in(&stored.replace.expect("a replacing job").files),
            Ok(())
        );
    }

    #[tokio::test]
    async fn a_job_the_check_is_made_for_does_not_keep_the_file() {
        let lib = Library::new().await;
        lib.job(
            "j1",
            "alice-music",
            "importing",
            wanted("Marrow Choir", "O Holy Night", None),
        )
        .await;
        let song = lib
            .fake
            .native_song(&lib.alice(), "s1")
            .await
            .unwrap()
            .unwrap();
        let (path, id) = paths::local_file_in(&lib.db, &song, None).await.unwrap();
        let guard = lib.guard();
        let kept = guard
            .check_resolved(&lib.alice(), song.clone(), path.clone(), id, &["j2".into()])
            .await
            .unwrap_err();
        assert_eq!(kept.code, FailureCode::DeleteInUse);
        let checked = guard
            .check_resolved(&lib.alice(), song, path, id, &["j1".into()])
            .await
            .unwrap();
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
    }

    #[tokio::test]
    async fn rule_five_reads_the_recording_an_album_query_and_fails_closed_on_what_it_cannot_read()
    {
        let mbid = "0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c";
        let album = Album {
            id: "rel-1".into(),
            title: "Winter Songs".into(),
            artist: "Marrow Choir".into(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let cases: [(&str, &str, DownloadQuery, bool); 8] = [
            (
                "alice-music",
                "queued",
                wanted("Someone Else", "Another Title", Some(mbid)),
                true,
            ),
            (
                "alice-music",
                "searching",
                DownloadQuery::new(vec![]).album(album.clone()),
                true,
            ),
            (
                "alice-music",
                "queued",
                DownloadQuery::new(vec![]).album(Album {
                    title: "Summer Songs".into(),
                    ..album.clone()
                }),
                false,
            ),
            // An album job wants every track of its album, hydrated or not.
            (
                "alice-music",
                "downloading",
                wanted("Marrow Choir", "Silent Night", None).album(album.clone()),
                true,
            ),
            (
                "alice-music",
                "needs_decision",
                wanted("Marrow Choir", "Silent Night", None),
                false,
            ),
            (
                "bob-music",
                "downloading",
                wanted("Marrow Choir", "O Holy Night", None),
                false,
            ),
            // A job in an outer folder may import into alice's.
            (
                "alice-top",
                "importing",
                wanted("Marrow Choir", "O Holy Night", None),
                true,
            ),
            // A state JobState::parse does not know.
            (
                "alice-music",
                "paused",
                wanted("Marrow Choir", "Silent Night", None),
                true,
            ),
        ];
        for (i, (folder, state, query, blocks)) in cases.into_iter().enumerate() {
            let lib = Library::new().await;
            lib.folder("carol", "alice-top", "music", true).await;
            lib.fake.file(
                NativeSong {
                    mbz_recording_id: Some(mbid.into()),
                    ..lib.record("s1")
                },
                "al1",
            );
            lib.job("j1", folder, state, query).await;
            let verdict = lib.guard().check_song(&lib.alice(), "s1").await;
            match blocks {
                true => assert_eq!(refusal(verdict).0, FailureCode::DeleteInUse, "case {i}"),
                false => {
                    library_verdict(verdict);
                }
            }
        }
        // A `wanted` that does not parse.
        let lib = Library::new().await;
        sqlx::query(
            "INSERT INTO jobs (id, user_id, folder_id, created_at, updated_at, wanted, import_mode, state) \
             VALUES ('j2', 'alice', 'alice-music', 1763200000, 1763200000, '{\"tracks\":7}', 'album', 'queued')",
        )
        .execute(&lib.db)
        .await
        .unwrap();
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteInUse
        );
    }

    #[tokio::test]
    async fn a_pending_discovery_track_requires_the_same_file_even_with_a_stored_id() {
        let lib = Library::new().await;
        lib.song(
            "s5",
            "alice/Discovery/Explore/Marrow Choir/03.flac",
            b"audio",
        );
        lib.pending_track(
            "t1",
            "alice-music",
            "Explore",
            &lib.root
                .join("music/alice/Discovery/Explore/Marrow Choir/03.flac"),
            None,
        )
        .await;
        assert!(
            matches!(lib.guard().check_song(&lib.alice(), "s5").await, Ok(Verdict::Discovery { track, rating: 0 }) if track.id == "t1")
        );
        lib.pending_track(
            "t2",
            "alice-music",
            "Explore",
            &lib.root.join("music/alice/elsewhere.flac"),
            Some("s1"),
        )
        .await;
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeletePathUnresolved,
        );
        // The stored ID must not bypass a size mismatch either.
        lib.song("s6", "alice/Discovery/Explore/06.flac", b"audio");
        lib.fake.file(
            NativeSong {
                size: 9,
                ..lib.record("s6")
            },
            "al1",
        );
        lib.pending_track(
            "t3",
            "alice-music",
            "Explore",
            &lib.root.join("music/alice/Discovery/Explore/06.flac"),
            Some("s6"),
        )
        .await;
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s6").await).0,
            FailureCode::DeletePathUnresolved,
        );
        // Handing a track back neither removes nor marks it.
        for id in ["t1", "t2", "t3"] {
            assert_eq!(
                (lib.track_status(id).await, lib.history_outcome(id).await),
                ("Pending".to_string(), "suggested".to_string())
            );
        }
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn another_library_cannot_learn_its_root_from_a_matching_staged_copy() {
        let lib = Library::new().await;
        let rel = "alice/Discovery/Explore/03.flac";
        lib.song("staged", rel, b"audio");
        let file = lib.root.join("music").join(rel);
        lib.pending_track("t1", "alice-music", "Explore", &file, Some("staged"))
            .await;
        let other = NativeSong {
            id: "foreign".into(),
            library_id: 2,
            library_path: lib.root.join("other").to_string_lossy().into_owned(),
            ..lib.record("staged")
        };
        assert_eq!(
            refusal(lib.guard().check_record(&lib.alice(), other).await).0,
            FailureCode::DeletePathUnresolved,
        );
        assert!(file.exists());
    }

    #[tokio::test]
    async fn a_native_path_that_leaves_its_library_is_refused_even_when_a_file_is_there() {
        let lib = Library::new().await;
        std::fs::create_dir_all(lib.root.join("outside")).unwrap();
        std::fs::write(lib.root.join("outside/z.flac"), b"audio").unwrap();
        let absolute = lib
            .root
            .join("outside/z.flac")
            .to_string_lossy()
            .into_owned();
        for (id, path) in [("s6", "../outside/z.flac".to_string()), ("s7", absolute)] {
            lib.fake.file(
                NativeSong {
                    id: id.into(),
                    path: path.clone(),
                    size: 5,
                    ..lib.record("s1")
                },
                "al1",
            );
            lib.fake.sees("alice", id);
            assert_eq!(
                refusal(lib.guard().check_song(&lib.alice(), id).await),
                (
                    FailureCode::DeletePathUnresolved,
                    "Navidrome's path for this song is not inside its library".to_string()
                )
            );
        }
        assert!(lib.root.join("outside/z.flac").exists());
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn a_file_an_unresolvable_folder_of_another_user_may_hold_is_kept_without_naming_that_folder(
    ) {
        let lib = Library::new().await;
        // Stored with `..`: it neither resolves nor compares.
        lib.folder("carol", "bob-odd", "music/alice/../bob", false)
            .await;
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.message, f.cause),
            (
                FailureCode::DeleteOutsideLibrary,
                "The file may be inside a folder of another user".to_string(),
                None
            )
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    /// A second record of `music/alice/A/x.flac`: library 2 at `{root}/music/alice`.
    fn second_record(lib: &Library) -> NativeSong {
        NativeSong {
            id: "s1b".into(),
            library_id: 2,
            library_path: lib.root.join("music/alice").to_string_lossy().into_owned(),
            path: "A/x.flac".into(),
            ..lib.record("s1")
        }
    }

    #[tokio::test]
    async fn a_second_song_of_the_file_keeps_it_and_says_who_sees_it_only_to_its_viewer() {
        for viewer in ["bob", "alice"] {
            let lib = Library::new().await;
            lib.fake.file(second_record(&lib), "al1");
            lib.fake.sees(viewer, "s1b");
            let expected = match viewer {
                "bob" => (FailureCode::DeleteVetoUnknown, VETO.to_string()),
                _ => (
                    FailureCode::DeletePathUnresolved,
                    "Navidrome lists this file as more than one song".to_string(),
                ),
            };
            assert_eq!(
                refusal(lib.guard().check_song(&lib.alice(), "s1").await),
                expected
            );
            assert_eq!(lib.fake.ratings_set(), vec![]);
            assert!(lib.root.join("music/alice/A/x.flac").exists());
        }
    }

    #[tokio::test]
    async fn a_second_song_in_a_library_not_on_this_machine_may_be_the_file_and_keeps_it() {
        // Library 2 is a second Navidrome mount of alice's folder that Soulful does not have.
        for viewer in ["bob", "alice"] {
            let lib = Library::new().await;
            lib.fake.file(
                NativeSong {
                    library_path: lib.root.join("music-kids").to_string_lossy().into_owned(),
                    ..second_record(&lib)
                },
                "al1",
            );
            lib.fake.sees(viewer, "s1b");
            if viewer == "bob" {
                lib.fake.unsee("bob", "s1");
            }
            let expected = match viewer {
                "bob" => (FailureCode::DeleteVetoUnknown, VETO.to_string()),
                _ => (
                    FailureCode::DeletePathUnresolved,
                    "Navidrome may list this file as more than one song".to_string(),
                ),
            };
            assert_eq!(
                refusal(lib.guard().check_song(&lib.alice(), "s1").await),
                expected,
                "{viewer}"
            );
            assert_eq!(lib.fake.ratings_set(), vec![]);
        }
        // Of another size it is another file.
        let lib = Library::new().await;
        lib.fake.file(
            NativeSong {
                library_path: lib.root.join("music-kids").to_string_lossy().into_owned(),
                size: 9,
                ..second_record(&lib)
            },
            "al1",
        );
        lib.fake.sees("bob", "s1b");
        library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
    }

    #[tokio::test]
    async fn a_root_learned_from_another_file_cannot_delete_a_song_under_anothers_id() {
        // Dave's shared folder is Navidrome's whole library 1; Soulful learned alice's folder as
        // its root from dave's song "t" of the same size (the index lookup took it for hers).
        let lib = Library::new().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('dave', 'dave', 'x')")
            .execute(&lib.db)
            .await
            .unwrap();
        lib.folder("dave", "dave-music", "music", true).await;
        lib.write("A/x.flac", b"audio");
        lib.fake.file(
            NativeSong {
                id: "t".into(),
                path: "A/x.flac".into(),
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("alice", "t");
        lib.fake.rates("alice", "t", 1);
        crate::models::navidrome_library::NavidromeLibraryRow::upsert_in(
            &lib.db,
            &crate::models::navidrome_library::NavidromeLibraryRow {
                library_id: 1,
                navidrome_path: lib.record("s1").library_path,
                local_path: lib.root.join("music/alice").to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "t").await),
            (
                FailureCode::DeletePathUnresolved,
                "Navidrome may list this file as more than one song".to_string()
            )
        );
        let item = ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        assert_eq!(
            lib.guard()
                .check_file(&lib.alice(), &item, &lib.root.join("music/alice"), &[])
                .await
                .unwrap_err()
                .code,
            FailureCode::DeletePathUnresolved
        );
        assert!(
            lib.root.join("music/alice/A/x.flac").exists()
                && lib.root.join("music/A/x.flac").exists()
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn a_copy_navidrome_lists_before_the_imported_file_never_reaches_it() {
        // Dave's shared folder is Navidrome's whole library 1 and holds his own A/x.flac, of the
        // size of the A/x.flac alice imported into music/alice, written at another time.
        // Navidrome has not listed alice's file yet: the index lookup of her import finds only
        // dave's song "t", which she rated 1.
        let lib = Library::new().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('dave', 'dave', 'x')")
            .execute(&lib.db)
            .await
            .unwrap();
        lib.folder("dave", "dave-music", "music", true).await;
        lib.write("A/x.flac", b"audio");
        let written: chrono::DateTime<chrono::Utc> =
            "2026-10-03T21:14:09.583201447Z".parse().unwrap();
        test_support::set_mtime(&lib.root.join("music/A/x.flac"), written);
        lib.fake.file(
            NativeSong {
                id: "t".into(),
                path: "A/x.flac".into(),
                updated_at: written,
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.unsee("alice", "s1");
        lib.fake.unsee("bob", "s1");
        lib.fake.sees("alice", "t");
        lib.fake.rates("alice", "t", 1);
        let imported = lib.root.join("music/alice/A/x.flac");
        assert_eq!(
            paths::learn_in(&lib.db, &[lib.record("t")], &imported)
                .await
                .unwrap(),
            Vec::<i64>::new()
        );
        // Unlearned, t's file is dave's own, outside alice's folders.
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "t").await),
            (
                FailureCode::DeleteOutsideLibrary,
                "The file is not inside one of your library folders".to_string()
            )
        );
        assert!(imported.exists() && lib.root.join("music/A/x.flac").exists());
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    /// Library 1 as Navidrome mounts it, at a path this machine does not have.
    const NAVIDROME_MOUNT: &str = "/srv/navidrome/music";

    /// Song s1 as Navidrome lists it under NAVIDROME_MOUNT, its file modified at `updated_at`
    /// by Navidrome's reading.
    fn mounted_elsewhere(lib: &Library, updated_at: chrono::DateTime<chrono::Utc>) {
        lib.fake.file(
            NativeSong {
                library_path: NAVIDROME_MOUNT.into(),
                updated_at,
                ..lib.record("s1")
            },
            "al1",
        );
    }

    /// The root stored for library 1, if any.
    async fn learned_root(lib: &Library) -> Option<String> {
        crate::models::navidrome_library::NavidromeLibraryRow::get_in(&lib.db, 1)
            .await
            .unwrap()
            .map(|row| row.local_path)
    }

    #[tokio::test]
    async fn a_root_no_import_taught_is_learned_by_the_check_that_needs_it() {
        // Navidrome mounts the music elsewhere, and no import has taught where: the check
        // finds alice's file for s1 in her folder, proves it, learns the root and goes on.
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        lib.fake.rates("alice", "s1", 1);
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
        assert_eq!(
            learned_root(&lib).await,
            Some(lib.root.join("music").to_string_lossy().into_owned())
        );

        // A replacement's earlier copy teaches it the same way, from the item's own file.
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        lib.fake.rates("alice", "s1", 1);
        let item = ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let checked = lib
            .guard()
            .check_file(&lib.alice(), &item, &lib.root.join("music/alice"), &[])
            .await
            .unwrap();
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
        assert_eq!(
            learned_root(&lib).await,
            Some(lib.root.join("music").to_string_lossy().into_owned())
        );
    }

    #[tokio::test]
    async fn a_root_the_file_cannot_prove_is_not_learned_and_the_check_refuses() {
        let no_file = (
            FailureCode::DeletePathUnresolved,
            "No folder at this song's library root".to_string(),
        );
        // Navidrome read an earlier write of the file: another modification time.
        let earlier: chrono::DateTime<chrono::Utc> =
            "2026-10-03T21:14:09.583201447Z".parse().unwrap();
        let lib = Library::new().await;
        mounted_elsewhere(&lib, earlier);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            no_file
        );
        let item = ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let f = lib
            .guard()
            .check_file(&lib.alice(), &item, &lib.root.join("music/alice"), &[])
            .await
            .unwrap_err();
        assert_eq!((f.code, f.message), no_file);
        assert_eq!(learned_root(&lib).await, None);

        // Two folders each hold a file that proves a root (a copy that kept its
        // times): either may be the song's, so neither is learned.
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        let copy = lib.root.join("backup/alice/A/x.flac");
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        std::fs::write(&copy, b"audio").unwrap();
        test_support::set_mtime(&copy, test_support::mtime());
        let music_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        let backup_alice = std::fs::canonicalize(lib.root.join("backup/alice")).unwrap();
        let outcome = paths::learn_from_folders(
            &lib.db,
            &lib.record("s1"),
            &[music_alice.as_path(), backup_alice.as_path()],
        )
        .await
        .unwrap();
        assert_eq!(outcome, paths::FromFolders::Unproven);
        assert_eq!(learned_root(&lib).await, None);
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    /// The library item of song s1's file, A/x.flac with s1's tags.
    fn item_x() -> ImportedItem {
        ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        }
    }

    /// Alice's folder alice-mirror at `{root}/mirror/alice`, a copy of music/alice that kept
    /// its times (rsync -a, cp -p) holding A/x.flac and A/y.flac; song s2 at
    /// `{root}/music/alice/A/y.flac`, rated 1 by alice; and s1's file under music gone.
    async fn mirrored_with_one_file_gone(lib: &Library) {
        lib.folder("carol", "alice-mirror", "mirror/alice", false)
            .await;
        lib.song("s2", "alice/A/y.flac", b"other!");
        lib.fake.rates("alice", "s2", 1);
        for (rel, bytes) in [("A/x.flac", &b"audio"[..]), ("A/y.flac", &b"other!"[..])] {
            let copy = lib.root.join("mirror/alice").join(rel);
            std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
            std::fs::write(&copy, bytes).unwrap();
            test_support::set_mtime(&copy, test_support::mtime());
        }
        std::fs::remove_file(lib.root.join("music/alice/A/x.flac")).unwrap();
    }

    /// Checks s1 by song and by its item in the mirror, both refused for the file gone under
    /// the library's root, then s2, which must still be its file under music.
    async fn only_the_gone_file_is_refused(lib: &Library) {
        let no_file = (
            FailureCode::DeletePathUnresolved,
            "No file at this song's path".to_string(),
        );
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            no_file
        );
        let f = lib
            .guard()
            .check_file(&lib.alice(), &item_x(), &lib.root.join("mirror/alice"), &[])
            .await
            .unwrap_err();
        assert_eq!((f.code, f.message), no_file);
        assert_eq!(lib.fake.ratings_set(), vec![]);
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s2").await);
        assert_eq!(checked.path, canonical(lib, "music/alice/A/y.flac"));
        assert!(
            lib.root.join("mirror/alice/A/x.flac").exists()
                && lib.root.join("mirror/alice/A/y.flac").exists()
        );
    }

    #[tokio::test]
    async fn a_file_gone_under_navidromes_own_root_teaches_no_root_from_a_mirror() {
        // Navidrome's library path is here, so it is the root: the mirror's copy of the gone
        // file proves another root, which must not become the library's.
        let lib = Library::new().await;
        mirrored_with_one_file_gone(&lib).await;
        only_the_gone_file_is_refused(&lib).await;
        assert_eq!(learned_root(&lib).await, None);
    }

    #[tokio::test]
    async fn a_file_gone_under_a_stored_root_keeps_that_root() {
        // Navidrome mounts the music elsewhere and an import taught the root: one file gone
        // under it neither replaces nor forgets it.
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        let music = lib.root.join("music").to_string_lossy().into_owned();
        crate::models::navidrome_library::NavidromeLibraryRow::upsert_in(
            &lib.db,
            &crate::models::navidrome_library::NavidromeLibraryRow {
                library_id: 1,
                navidrome_path: NAVIDROME_MOUNT.into(),
                local_path: music.clone(),
            },
        )
        .await
        .unwrap();
        mirrored_with_one_file_gone(&lib).await;
        only_the_gone_file_is_refused(&lib).await;
        assert_eq!(learned_root(&lib).await, Some(music));
    }

    #[tokio::test]
    async fn a_stored_root_that_is_gone_is_replaced_by_the_root_a_check_proves() {
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        crate::models::navidrome_library::NavidromeLibraryRow::upsert_in(
            &lib.db,
            &crate::models::navidrome_library::NavidromeLibraryRow {
                library_id: 1,
                navidrome_path: NAVIDROME_MOUNT.into(),
                local_path: lib.root.join("old-mount").to_string_lossy().into_owned(),
            },
        )
        .await
        .unwrap();
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
        assert_eq!(
            learned_root(&lib).await,
            Some(lib.root.join("music").to_string_lossy().into_owned())
        );
    }

    #[tokio::test]
    async fn a_folder_that_cannot_be_read_may_hold_a_second_copy_so_no_root_is_learned() {
        use std::os::unix::fs::PermissionsExt;
        // With no root here, music/alice proves one; backup/alice cannot be
        // searched, so a second copy may be there and no root is learned.
        let lib = Library::new().await;
        mounted_elsewhere(&lib, test_support::mtime());
        let locked = lib.root.join("backup/alice/A");
        std::fs::create_dir_all(&locked).unwrap();
        let music_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        let backup_alice = std::fs::canonicalize(lib.root.join("backup/alice")).unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
        let outcome = paths::learn_from_folders(
            &lib.db,
            &lib.record("s1"),
            &[music_alice.as_path(), backup_alice.as_path()],
        )
        .await
        .unwrap();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            outcome,
            paths::FromFolders::Unreadable(std::io::Error::from_raw_os_error(13).to_string())
        );
        assert_eq!(learned_root(&lib).await, None);

        // And when alice's own folder cannot be read, check_song refuses with the OS error cause.
        let alice_a = lib.root.join("music/alice/A");
        std::fs::set_permissions(&alice_a, std::fs::Permissions::from_mode(0o000)).unwrap();
        let checked = lib.guard().check_song(&lib.alice(), "s1").await;
        std::fs::set_permissions(&alice_a, std::fs::Permissions::from_mode(0o755)).unwrap();
        let f = match checked {
            Err(f) => f,
            Ok(_) => panic!("allowed"),
        };
        assert_eq!(
            (f.code, f.message.as_str()),
            (
                FailureCode::DeletePathUnresolved,
                "No folder at this song's library root"
            )
        );
        assert_eq!(
            f.cause,
            Some(Cause::new(
                Service::Filesystem,
                None,
                // EACCES, without the file's path, which the log has.
                std::io::Error::from_raw_os_error(13).to_string()
            ))
        );
        assert_eq!(learned_root(&lib).await, None);
        assert_eq!(lib.fake.ratings_set(), vec![]);

        // A folder that holds nothing at the song's path is no second copy.
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s1").await);
        assert_eq!(checked.path, canonical(&lib, "music/alice/A/x.flac"));
        assert_eq!(
            learned_root(&lib).await,
            Some(lib.root.join("music").to_string_lossy().into_owned())
        );
    }

    #[tokio::test]
    async fn another_users_song_that_links_to_the_file_is_the_same_file() {
        // Navidrome follows links and lists bob's link as a song of its own.
        let lib = Library::new().await;
        std::os::unix::fs::symlink(
            lib.root.join("music/alice/A/x.flac"),
            lib.root.join("music/bob/x.flac"),
        )
        .unwrap();
        lib.fake.file(
            NativeSong {
                id: "s8".into(),
                path: "bob/x.flac".into(),
                ..lib.record("s1")
            },
            "al1",
        );
        lib.fake.sees("bob", "s8");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteVetoUnknown, VETO.into())
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn a_song_its_own_search_does_not_find_cannot_be_checked() {
        let lib = Library::new().await;
        lib.fake.unsearchable("s1");
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (
                FailureCode::DeletePathUnresolved,
                "Navidrome cannot be searched for this file's tags".to_string()
            )
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn navidrome_before_0_60_or_of_an_unknown_version_keeps_every_file() {
        for version in [Some("0.59.0 (fa46aefa)"), Some("dev"), None] {
            let lib = Library::new().await;
            lib.fake.reports_version(version);
            assert_eq!(
                refusal(lib.guard().check_song(&lib.alice(), "s1").await),
                (
                    FailureCode::DeleteVetoUnknown,
                    format!(
                        "Navidrome 0.60 or newer is needed to see other listeners' ratings (this server reports {})",
                        version.unwrap_or("no version")
                    )
                )
            );
            assert_eq!(lib.fake.ratings_set(), vec![]);
        }
        let lib = Library::new().await;
        lib.fake
            .version_unreadable(|| NavidromeLookupError::Client(NavidromeError::CircuitOpen));
        let f = lib
            .guard()
            .check_song(&lib.alice(), "s1")
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.message.as_str(), f.cause),
            (
                FailureCode::NavidromeCircuitOpen,
                "Soulbeet could not read your Navidrome server's version, which this deletion check needs",
                Some(Cause::new(
                    Service::Navidrome,
                    None,
                    NavidromeError::CircuitOpen.to_string()
                ))
            )
        );
        assert_eq!(lib.fake.ratings_set(), vec![]);
    }

    #[tokio::test]
    async fn a_file_nobody_rated_has_no_average_and_passes_rule_four() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio");
        let checked = library_verdict(lib.guard().check_song(&lib.alice(), "s2").await);
        assert_eq!(
            (checked.song.rating, checked.song.average_rating),
            (0, None)
        );
        assert_eq!(
            lib.fake.ratings_set(),
            vec![("alice".to_string(), "s2".to_string(), 0)]
        );
    }

    #[tokio::test]
    async fn an_own_rating_with_no_average_means_navidrome_sends_none() {
        let lib = Library::new().await;
        lib.fake.without_averages();
        lib.fake.rates("alice", "s1", 3);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await),
            (FailureCode::DeleteVetoUnknown, VETO.into())
        );
        assert_eq!(
            lib.fake.ratings_set(),
            vec![("alice".to_string(), "s1".to_string(), 3)]
        );
    }

    #[tokio::test]
    async fn a_rating_changed_during_the_check_is_the_one_re_sent_and_handed_back() {
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 1);
        let stale = lib
            .fake
            .native_song(&lib.alice(), "s1")
            .await
            .unwrap()
            .unwrap();
        let (path, id) = paths::local_file_in(&lib.db, &stale, None).await.unwrap();
        lib.fake.rates("alice", "s1", 5);
        // A rating above 1 needs Navidrome's user list to rule out a rater Soulful cannot read.
        lib.fake.admin("bob");
        let checked = lib
            .guard()
            .check_resolved(&lib.alice(), stale, path, id, &[])
            .await
            .unwrap();
        assert_eq!(
            lib.fake.ratings_set(),
            vec![("alice".to_string(), "s1".to_string(), 5)]
        );
        assert_eq!(
            (checked.song.rating, checked.song.average_rating),
            (5, Some(5.0))
        );
    }

    #[tokio::test]
    async fn an_average_above_the_callers_own_share_blocks() {
        let lib = Library::new().await;
        lib.fake.rates("alice", "s1", 3);
        lib.fake.hidden_rater("s1", 5);
        assert_eq!(
            refusal(lib.guard().check_song(&lib.alice(), "s1").await).0,
            FailureCode::DeleteBlockedByOtherUser
        );
    }

    #[tokio::test]
    async fn a_checked_file_is_deleted_recorded_forgotten_and_its_empty_folders_pruned() {
        let lib = Library::new().await;
        let stub = StubImporter::new();
        let checked = checked(&lib).await;
        let (path, folder) = (checked.path.clone(), checked.folder.clone());
        let warnings = lib
            .guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Worker {
                    importer: &stub,
                    library: &folder,
                },
            )
            .await
            .unwrap();
        assert_eq!(warnings, Vec::<String>::new());
        assert!(!path.exists() && !folder.join("A").exists() && folder.is_dir());
        assert_eq!(stub.forgets(), vec![(folder.clone(), path.clone())]);
        let rows: Vec<(String, String, String, String, String)> =
            sqlx::query_as("SELECT user_id, song_id, path, origin, reason FROM deletion_reviews")
                .fetch_all(&lib.db)
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![(
                "alice".into(),
                "s1".into(),
                path.to_string_lossy().into_owned(),
                "auto".into(),
                "disliked".into()
            )]
        );
    }

    #[tokio::test]
    async fn one_star_deletes_only_what_the_listener_still_wants_deleted() {
        type Meanwhile = fn(&FakeNavidrome);
        let nothing: Meanwhile = |_| {};
        let on = "INSERT INTO user_settings (user_id, auto_delete_enabled) VALUES ('alice', 1)";
        let off = "INSERT INTO user_settings (user_id, auto_delete_enabled) \
                   VALUES ('alice', 0), ('bob', 1)";
        let unread = "DROP TABLE user_settings";
        let cases: [(&str, Meanwhile, &str); 6] = [
            (on, nothing, "deleted"),
            (off, nothing, "off"),
            (unread, nothing, "unread"),
            (on, |n| n.rates("alice", "s1", 4), "rated"),
            (on, |n| n.unsee("alice", "s1"), "kept"),
            (on, |n| n.unreadable("alice", || NavidromeLookupError::NotLinked), "kept"),
        ];
        for (settings, meanwhile, expected) in cases {
            let lib = Library::new().await;
            let stub = StubImporter::new();
            let checked = checked(&lib).await;
            let (path, folder) = (checked.path.clone(), checked.folder.clone());
            // All of it happens after the check.
            sqlx::query(settings).execute(&lib.db).await.unwrap();
            meanwhile(&lib.fake);
            let forget = ForgetVia::Worker {
                importer: &stub,
                library: &folder,
            };
            let done = lib
                .guard()
                .carry_out_one_star(&lib.alice(), checked, &Origin::Auto, forget)
                .await;
            let ended = match done {
                Ok(_) => "deleted",
                Err(OneStarKept::SwitchedOff) => "off",
                Err(OneStarKept::Unread(_)) => "unread",
                Err(OneStarKept::RatedOtherwise) => "rated",
                Err(OneStarKept::NotRemoved(_)) => "kept",
            };
            assert_eq!(ended, expected, "{settings}");
            assert_eq!(path.exists(), expected != "deleted", "{settings}");
            let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deletion_reviews")
                .fetch_one(&lib.db)
                .await
                .unwrap();
            assert_eq!(rows, i64::from(expected == "deleted"), "{settings}");
        }
    }

    #[tokio::test]
    async fn a_forget_queued_on_the_folders_worker_runs_after_the_request_and_prunes() {
        let lib = Library::new().await;
        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let checked = checked(&lib).await;
        let (path, folder) = (checked.path.clone(), checked.folder.clone());
        let warnings = lib
            .guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Queue(queue.clone()),
            )
            .await
            .unwrap();
        assert!(warnings.is_empty() && !path.exists());
        drop(queue); // the spawned task holds its own handle
        tokio::time::timeout(Duration::from_secs(10), async {
            while stub.forgets().is_empty() || folder.join("A").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the queued forget never ran");
        assert_eq!(stub.forgets(), vec![(folder.clone(), path.clone())]);
    }

    #[tokio::test]
    async fn a_request_dropped_after_the_unlink_still_forgets_and_prunes() {
        let lib = Library::new().await;
        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let checked = checked(&lib).await;
        let (path, folder) = (checked.path.clone(), checked.folder.clone());
        let guard = lib.guard();
        let alice = lib.alice();
        let mut request = Box::pin(guard.carry_out(
            &alice,
            checked,
            DeletionReason::Disliked,
            &Origin::Auto,
            ForgetVia::Queue(queue),
        ));
        // The test runtime has one thread: the removal task only runs while this task sleeps,
        // so the request is never polled again once the file is gone, and is dropped there.
        while path.exists() {
            let poll = std::future::poll_fn(|cx| {
                std::task::Poll::Ready(std::future::Future::poll(request.as_mut(), cx))
            });
            assert!(
                poll.await.is_pending(),
                "carry_out finished before the unlink"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        drop(request);
        tokio::time::timeout(Duration::from_secs(10), async {
            while stub.forgets().is_empty() || folder.join("A").exists() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the forget of a dropped request never ran");
        assert_eq!(stub.forgets(), vec![(folder.clone(), path.clone())]);
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deletion_reviews")
                .fetch_one(&lib.db)
                .await
                .unwrap(),
            1
        );
    }

    async fn delete_as(lib: &Library, origin: &Origin) -> Result<Vec<String>, Failure> {
        let stub = StubImporter::new();
        let checked = checked(lib).await;
        let folder = checked.folder.clone();
        let forget = ForgetVia::Worker {
            importer: &stub,
            library: &folder,
        };
        lib.guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Cleanup,
                origin,
                forget,
            )
            .await
            .map_err(NotRemoved::into_failure)
    }

    #[tokio::test]
    async fn an_app_deletion_records_the_app_by_name() {
        let lib = Library::new().await;
        let app = lib.app("g1", "alice", true).await;
        delete_as(&lib, &app).await.unwrap();
        let rows: Vec<(String, String, Option<String>)> =
            sqlx::query_as("SELECT origin, reason, client FROM deletion_reviews")
                .fetch_all(&lib.db)
                .await
                .unwrap();
        assert_eq!(
            rows,
            vec![("mcp".into(), "cleanup".into(), Some("claude.ai".into()))]
        );
    }

    #[tokio::test]
    async fn an_app_whose_switch_is_off_or_that_was_disconnected_deletes_nothing() {
        for state in ["off", "revoked", "bobs"] {
            let lib = Library::new().await;
            let app = match state {
                "off" => lib.app("g1", "alice", false).await,
                "bobs" => lib.app("g2", "bob", true).await,
                _ => {
                    let app = lib.app("g1", "alice", true).await;
                    sqlx::query("DELETE FROM oauth_grants WHERE id = 'g1'")
                        .execute(&lib.db)
                        .await
                        .unwrap();
                    app
                }
            };
            assert_eq!(
                delete_as(&lib, &app).await.unwrap_err(),
                permission_not_granted(),
                "{state}"
            );
            assert!(lib.root.join("music/alice/A/x.flac").exists(), "{state}");
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deletion_reviews")
                    .fetch_one(&lib.db)
                    .await
                    .unwrap(),
                0
            );
        }
    }

    #[tokio::test]
    async fn the_hundredth_app_deletion_of_a_day_is_the_last() {
        let lib = Library::new().await;
        let app = lib.app("g1", "alice", true).await;
        lib.app_deletions(100, 3_600).await;
        let f = delete_as(&lib, &app).await.unwrap_err();
        assert_eq!(
            (f.code, f.retry),
            (FailureCode::DeleteDailyLimit, RetryAdvice::SameSourceLater)
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
        // Rows older than a day do not count, and the rating sync's and the UI's deletions never do.
        let lib = Library::new().await;
        let app = lib.app("g1", "alice", true).await;
        lib.app_deletions(99, 3_600).await;
        lib.app_deletions(50, DAY_SECS + 60).await;
        delete_as(&lib, &app).await.unwrap();
        let lib = Library::new().await;
        lib.app_deletions(100, 3_600).await;
        delete_as(&lib, &Origin::Auto).await.unwrap();
        let lib = Library::new().await;
        let app = lib.app("g1", "alice", true).await;
        for origin in ["ui", "auto"] {
            for _ in 0..100 {
                sqlx::query(
                    "INSERT INTO deletion_reviews (id, user_id, song_id, title, artist, album, origin, reason) \
                     VALUES (?, 'alice', 's', 't', 'a', 'al', ?, 'disliked')",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(origin)
                .execute(&lib.db)
                .await
                .unwrap();
            }
        }
        delete_as(&lib, &app).await.unwrap();
    }

    #[tokio::test]
    async fn an_app_whose_host_cannot_be_told_deletes_nothing() {
        // A registered client's redirect URI that names no host: the audit row could not name
        // the app, so the database failure keeps the file.
        let lib = Library::new().await;
        let app = lib.app("g1", "alice", true).await;
        sqlx::query("UPDATE oauth_grants SET redirect_uri = 'urn:ietf:wg:oauth:2.0:oob'")
            .execute(&lib.db)
            .await
            .unwrap();
        let f = delete_as(&lib, &app).await.unwrap_err();
        assert_eq!(
            (f.code, f.stage),
            (FailureCode::SettingsUnreadable, Stage::Delete)
        );
        assert!(lib.root.join("music/alice/A/x.flac").exists());
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM deletion_reviews")
            .fetch_one(&lib.db)
            .await
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn the_limit_says_when_room_frees_for_the_request() {
        let lib = Library::new().await;
        let now = 1_800_000_000; // 2027-01-15T08:00:00Z
        for (n, ago) in [(40, 86_000), (60, 100)] {
            for _ in 0..n {
                sqlx::query(
                    "INSERT INTO deletion_reviews (id, user_id, song_id, title, artist, album, origin, reason, created_at) \
                     VALUES (?, 'alice', 's', 't', 'a', 'al', 'mcp', 'cleanup', datetime(?, 'unixepoch'))",
                )
                .bind(uuid::Uuid::new_v4().to_string())
                .bind(now - ago)
                .execute(&lib.db)
                .await
                .unwrap();
            }
        }
        let mut conn = lib.db.acquire().await.unwrap();
        let f = room_in(&mut conn, &lib.alice(), 5, now).await.unwrap_err();
        assert_eq!(f.retry_after_seconds, Some(400));
        assert_eq!(f.message, "At most 100 tracks a day can be deleted through connected apps, and 100 were deleted in the last 24 hours. 5 more can be deleted from 2027-01-15 08:06:40 UTC.");
        assert_eq!(
            room_in(&mut conn, &UserId::new("bob"), 25, now).await,
            Ok(0)
        );
        // More than a day's room at once never fits, whatever was deleted: no time is given.
        let f = room_in(&mut conn, &UserId::new("bob"), 101, now)
            .await
            .unwrap_err();
        assert_eq!(
            (f.code, f.retry, f.retry_after_seconds, f.message.as_str()),
            (
                FailureCode::DeleteDailyLimit,
                RetryAdvice::NotRetryable,
                None,
                "At most 100 tracks a day can be deleted through connected apps, fewer than the 101 asked at once."
            )
        );
    }

    #[tokio::test]
    async fn two_app_deletions_never_pass_the_limit_together() {
        let dir = tempfile::tempdir().unwrap();
        let lib = Library::new_on(crate::db::test_db::migrated_file(dir.path()).await).await;
        lib.song("s2", "alice/B/y.flac", b"audio");
        let app = lib.app("g1", "alice", true).await;
        lib.app_deletions(99, 3_600).await;
        let a = checked(&lib).await;
        let b = library_verdict(lib.guard().check_song(&lib.alice(), "s2").await);
        let stub = StubImporter::new();
        let (folder_a, folder_b) = (a.folder.clone(), b.folder.clone());
        let (guard, alice) = (lib.guard(), lib.alice());
        let forget = |library| ForgetVia::Worker {
            importer: &stub,
            library,
        };
        let (ra, rb) = tokio::join!(
            guard.carry_out(&alice, a, DeletionReason::Cleanup, &app, forget(&folder_a)),
            guard.carry_out(&alice, b, DeletionReason::Cleanup, &app, forget(&folder_b))
        );
        let (ra, rb) = (
            ra.map_err(NotRemoved::into_failure),
            rb.map_err(NotRemoved::into_failure),
        );
        assert_eq!([ra.is_ok(), rb.is_ok()].iter().filter(|ok| **ok).count(), 1);
        assert_eq!(
            [&ra, &rb]
                .iter()
                .filter_map(|r| r.as_ref().err())
                .map(|f| f.code)
                .collect::<Vec<_>>(),
            vec![FailureCode::DeleteDailyLimit]
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM deletion_reviews WHERE origin = 'mcp'"
            )
            .fetch_one(&lib.db)
            .await
            .unwrap(),
            100
        );
    }

    #[tokio::test]
    async fn a_path_component_swapped_for_a_symlink_is_not_followed() {
        let lib = Library::new().await;
        let checked = checked(&lib).await;
        let album = lib.root.join("music/alice/A");
        std::fs::rename(&album, lib.root.join("music/alice/A.moved")).unwrap();
        std::fs::create_dir_all(lib.root.join("elsewhere")).unwrap();
        // The same inode, so the identity matches through the link: only a no-follow open refuses.
        std::fs::hard_link(
            lib.root.join("music/alice/A.moved/x.flac"),
            lib.root.join("elsewhere/x.flac"),
        )
        .unwrap();
        std::os::unix::fs::symlink(lib.root.join("elsewhere"), &album).unwrap();
        let stub = StubImporter::new();
        let f = lib
            .guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Worker {
                    importer: &stub,
                    library: &lib.root.join("music/alice"),
                },
            )
            .await
            .unwrap_err()
            .into_failure();
        assert_eq!(
            (f.code, f.message.as_str()),
            (
                FailureCode::DeleteChangedSincePreview,
                "The file changed after it was checked"
            )
        );
        assert!(
            lib.root.join("elsewhere/x.flac").exists()
                && lib.root.join("music/alice/A.moved/x.flac").exists()
        );
        assert!(stub.forgets().is_empty());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deletion_reviews")
                .fetch_one(&lib.db)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn a_file_rewritten_since_the_check_is_left() {
        let lib = Library::new().await;
        let checked = checked(&lib).await;
        let path = checked.path.clone();
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, b"other audio").unwrap();
        let stub = StubImporter::new();
        let f = lib
            .guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Worker {
                    importer: &stub,
                    library: &lib.root.join("music/alice"),
                },
            )
            .await
            .unwrap_err()
            .into_failure();
        assert_eq!(f.code, FailureCode::DeleteChangedSincePreview);
        assert_eq!(std::fs::read(&path).unwrap(), b"other audio");
    }

    #[tokio::test]
    async fn an_unlink_the_os_refuses_is_a_failure_with_its_error() {
        use std::os::unix::fs::PermissionsExt;
        let lib = Library::new().await;
        let checked = checked(&lib).await;
        let dir = checked.path.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let stub = StubImporter::new();
        let f = lib
            .guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Worker {
                    importer: &stub,
                    library: &lib.root.join("music/alice"),
                },
            )
            .await
            .unwrap_err()
            .into_failure();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let os = std::io::Error::from_raw_os_error(13); // EACCES, "Permission denied (os error 13)"
        assert_eq!(
            (f.code, f.retry),
            (FailureCode::DeleteFailed, RetryAdvice::SameSourceLater)
        );
        assert_eq!(
            f.cause,
            Some(Cause::new(Service::Filesystem, None, os.to_string()))
        );
    }

    #[tokio::test]
    async fn a_removal_that_lost_track_of_itself_leaves_the_audit_as_the_file_is() {
        let lib = Library::new().await;
        let Checked { song, path, id, .. } = checked(&lib).await;
        let record = record_of(
            &lib.alice(),
            *song,
            &path,
            DeletionReason::Disliked,
            &Origin::Auto,
        );
        let rows = || async {
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM deletion_reviews")
                .fetch_one(&lib.db)
                .await
                .unwrap()
        };
        // Still there, rewritten in place since: it was kept, and nothing is recorded.
        std::fs::write(&path, b"other audio").unwrap();
        match lost_removal(&lib.db, &record, &path, id, "task 7 panicked").await {
            Err(NotRemoved::Kept(f)) => assert_eq!(
                (f.code, f.message.as_str(), f.cause),
                (
                    FailureCode::DeleteFailed,
                    "Could not delete the file",
                    Some(Cause::new(Service::Filesystem, None, "task 7 panicked"))
                )
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(rows().await, 0);
        assert!(path.exists());

        // Its folder now a link: it cannot be looked at without following one.
        let album = path.parent().unwrap().to_path_buf();
        let moved = album.with_file_name("A.moved");
        std::fs::rename(&album, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &album).unwrap();
        match lost_removal(&lib.db, &record, &path, id, "task 7 panicked").await {
            Err(NotRemoved::Unconfirmed(f)) => assert_eq!(
                (f.code, f.message.as_str(), f.cause),
                (
                    FailureCode::DeleteFailed,
                    "The file may have been deleted: the removal stopped before it reported",
                    Some(Cause::new(Service::Soulful, None, "task 7 panicked"))
                )
            ),
            other => panic!("{other:?}"),
        }
        assert_eq!(rows().await, 0);

        // Another file at the path: the checked one is gone, so the removal is done and
        // recorded, but beets' item at the path may be the new file's. The checked file stays
        // open so the filesystem cannot give its inode to the new one.
        let _checked = std::fs::File::open(moved.join(path.file_name().unwrap())).unwrap();
        std::fs::remove_file(&album).unwrap();
        std::fs::remove_dir_all(&moved).unwrap();
        std::fs::create_dir(&album).unwrap();
        std::fs::write(&path, b"a new file").unwrap();
        assert!(matches!(
            lost_removal(&lib.db, &record, &path, id, "task 7 panicked").await,
            Ok((None, Left::AnotherFile))
        ));
        assert_eq!(rows().await, 1);

        // Nothing at the path: the removal is done. The task and its caller may both settle
        // it: the row is recorded once.
        std::fs::remove_file(&path).unwrap();
        for _ in 0..2 {
            assert!(matches!(
                lost_removal(&lib.db, &record, &path, id, "task 7 panicked").await,
                Ok((None, Left::Nothing))
            ));
        }
        assert_eq!(rows().await, 1);
    }

    #[tokio::test]
    async fn a_removal_forgets_and_prunes_only_when_nothing_is_left_at_its_path() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("alice");
        let path = folder.join("A/x.flac");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();

        // Another file at the path: its beets item stays, and so does its folder.
        std::fs::write(&path, b"a new file").unwrap();
        let stub = StubImporter::new();
        assert_eq!(
            forget_in_worker(&stub, &folder, &path, &folder, Left::AnotherFile).await,
            None
        );
        assert!(stub.forgets().is_empty());
        assert!(path.exists());

        // Nothing there: the item is forgotten and the empty folder pruned.
        std::fs::remove_file(&path).unwrap();
        assert_eq!(
            forget_in_worker(&stub, &folder, &path, &folder, Left::Nothing).await,
            None
        );
        assert_eq!(stub.forgets(), vec![(folder.clone(), path.clone())]);
        assert!(!folder.join("A").exists());
        assert!(folder.is_dir());
    }

    #[tokio::test]
    async fn an_empty_folder_that_cannot_be_removed_is_reported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("alice");
        std::fs::create_dir_all(folder.join("A")).unwrap();
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o555)).unwrap();
        let pruning = pruned(&folder.join("A/x.flac"), &folder).await;
        std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            pruning,
            Err(format!(
                "Could not remove the empty folders above {} up to {}: {}",
                folder.join("A/x.flac").display(),
                folder.display(),
                std::io::Error::from_raw_os_error(13) // EACCES
            ))
        );
        assert!(folder.join("A").is_dir());
    }

    #[test]
    fn a_forget_that_did_not_remove_one_item_is_a_warning() {
        let (p, l) = (
            Path::new("/music/alice/A/x.flac"),
            Path::new("/music/alice"),
        );
        assert_eq!(forget_note(&ForgetOutcome::Removed, p, l), None);
        assert_eq!(
            forget_note(&ForgetOutcome::NotInLibrary, p, l).as_deref(),
            Some("/music/alice/A/x.flac was not in the library of /music/alice")
        );
        assert_eq!(
            forget_note(&ForgetOutcome::Several(2), p, l).as_deref(),
            Some(
                "Left /music/alice/A/x.flac in the library of /music/alice: 2 items have that path"
            )
        );
        // import_queue/mod.rs:33 WORKER_STOPPED, what ImportQueue::forget reports for a worker that went away.
        assert_eq!(
            forget_note(&ForgetOutcome::Failed("import worker stopped".into()), p, l).as_deref(),
            Some("Could not remove /music/alice/A/x.flac from the library of /music/alice: import worker stopped")
        );
    }

    #[test]
    fn guard_refusals_keep_their_text() {
        use FailureCode::*;
        use RetryAdvice::*;
        let cause = |service, raw: &str| Some(Cause::new(service, None, raw));
        for (f, code, stage, retry, message, cause) in [
            (
                song_not_found(),
                UnknownHandle,
                Stage::Input,
                NotRetryable,
                "Song not found",
                None,
            ),
            (
                blocked_by_other_user(),
                DeleteBlockedByOtherUser,
                Stage::Delete,
                NotRetryable,
                "Another listener rated this track or has it in their favorites or a playlist",
                None,
            ),
            (
                veto_unknown(),
                DeleteVetoUnknown,
                Stage::Delete,
                SameSourceLater,
                VETO,
                None,
            ),
            (
                in_use(),
                DeleteInUse,
                Stage::Delete,
                SameSourceLater,
                "A download or import that is not finished wants this track",
                None,
            ),
            (
                changed_since_check(),
                DeleteChangedSincePreview,
                Stage::Delete,
                SameSourceLater,
                "The file changed after it was checked",
                None,
            ),
            (
                // EACCES
                delete_failed(&std::io::Error::from_raw_os_error(13)),
                DeleteFailed,
                Stage::Delete,
                SameSourceLater,
                "Could not delete the file",
                cause(Service::Filesystem, "Permission denied (os error 13)"),
            ),
            (
                removal_unconfirmed("task 7 panicked"),
                DeleteFailed,
                Stage::Delete,
                SameSourceLater,
                "The file may have been deleted: the removal stopped before it reported",
                cause(Service::Soulful, "task 7 panicked"),
            ),
        ] {
            assert_eq!(
                (f.code, f.stage, f.retry, f.message.as_str(), f.cause),
                (code, stage, retry, message, cause)
            );
            assert_eq!(f.user_action, None);
        }
    }

    #[tokio::test]
    async fn a_reported_file_is_checked_as_the_song_whose_file_it_is() {
        let lib = Library::new().await;
        // Found first by the same search, and another file.
        lib.song("s0", "alice/B/w.flac", b"audio");
        let library = lib.root.join("music/alice");
        let item = |rel: &str| ImportedItem {
            path: rel.into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let checked = lib
            .guard()
            .check_file(&lib.alice(), &item("A/x.flac"), &library, &[])
            .await
            .unwrap();
        assert_eq!(
            (checked.song.id.as_str(), checked.path),
            ("s1", canonical(&lib, "music/alice/A/x.flac"))
        );

        let refused = |r: Result<Checked, Failure>| match r {
            Err(f) => (f.code, f.message),
            Ok(c) => panic!("allowed {c:?}"),
        };
        assert_eq!(
            refused(
                lib.guard()
                    .check_file(&lib.alice(), &item("A/gone.flac"), &library, &[])
                    .await
            ),
            (
                FailureCode::DeletePathUnresolved,
                "No file at the path beets reported".to_string()
            )
        );
        std::fs::write(library.join("A/z.flac"), b"audio").unwrap();
        assert_eq!(
            refused(
                lib.guard()
                    .check_file(&lib.alice(), &item("A/z.flac"), &library, &[])
                    .await
            ),
            (
                FailureCode::DeletePathUnresolved,
                "Navidrome has no song for this file".to_string()
            )
        );
    }

    #[tokio::test]
    async fn the_files_own_song_says_why_it_cannot_be_checked() {
        let item = ImportedItem {
            path: "A/x.flac".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };
        let lib = Library::new().await;
        let library = lib.root.join("music/alice");
        let x = canonical(&lib, "music/alice/A/x.flac");
        let s1 = lib.record("s1");
        for (record, expected) in [
            (
                NativeSong {
                    size: 9,
                    ..s1.clone()
                },
                "The file has 5 bytes, Navidrome's song has 9".to_string(),
            ),
            (
                NativeSong {
                    missing: true,
                    ..s1.clone()
                },
                "Navidrome lists the file of this song as missing".to_string(),
            ),
        ] {
            lib.fake.file(record, "al1");
            let f = lib
                .guard()
                .check_file(&lib.alice(), &item, &library, &[])
                .await
                .unwrap_err();
            assert_eq!(
                (f.code, f.message),
                (FailureCode::DeletePathUnresolved, expected)
            );
        }
        // A song taken for the item whose library is not on this machine, and whose root the
        // item's file cannot prove (Navidrome read another modification time), says so.
        lib.fake.file(
            NativeSong {
                library_path: lib.root.join("elsewhere").to_string_lossy().into_owned(),
                updated_at: "2026-10-03T21:14:09.583201447Z".parse().unwrap(),
                ..s1
            },
            "al1",
        );
        let f = lib
            .guard()
            .check_file(&lib.alice(), &item, &library, &[])
            .await
            .unwrap_err();
        assert_eq!(f.message, "No folder at this song's library root");
        assert!(x.exists());
    }

    #[tokio::test]
    async fn pruned_removes_orphaned_sidecars_and_cover_art_when_album_folder_becomes_empty() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // Case 1: Last track deleted -> orphaned .lrc, cover.jpg, and empty album/artist dirs are removed.
        let album_dir = root.join("Artist/Album");
        std::fs::create_dir_all(&album_dir).unwrap();
        let deleted_audio = album_dir.join("01 Song.flac");
        std::fs::write(album_dir.join("01 Song.lrc"), b"[00:01] line").unwrap();
        std::fs::write(album_dir.join("cover.jpg"), b"jpeg").unwrap();

        pruned(&deleted_audio, root).await.unwrap();
        assert!(!album_dir.join("01 Song.lrc").exists());
        assert!(!album_dir.join("cover.jpg").exists());
        assert!(!album_dir.exists(), "empty album folder should be pruned");
        assert!(!root.join("Artist").exists(), "empty artist folder should be pruned");
        assert!(root.is_dir(), "library root must stay");

        // Case 2: Sibling audio track still exists -> delete only deleted track's .lrc, keep cover.jpg & sibling .lrc.
        let album_dir2 = root.join("Band/LP");
        std::fs::create_dir_all(&album_dir2).unwrap();
        std::fs::write(album_dir2.join("01 First.lrc"), b"first lyrics").unwrap();
        std::fs::write(album_dir2.join("02 Second.flac"), b"audio").unwrap();
        std::fs::write(album_dir2.join("02 Second.lrc"), b"second lyrics").unwrap();
        std::fs::write(album_dir2.join("cover.jpg"), b"jpeg").unwrap();

        pruned(&album_dir2.join("01 First.flac"), root).await.unwrap();
        assert!(!album_dir2.join("01 First.lrc").exists());
        assert!(album_dir2.join("02 Second.flac").exists());
        assert!(album_dir2.join("02 Second.lrc").exists());
        assert!(album_dir2.join("cover.jpg").exists());

        // Case 3: Replacement left a same-stem FLAC alongside deleted MP3 -> keep shared .lrc and cover.jpg!
        let album_dir3 = root.join("Upgrade/LP");
        std::fs::create_dir_all(&album_dir3).unwrap();
        std::fs::write(album_dir3.join("01 Track.flac"), b"lossless").unwrap();
        std::fs::write(album_dir3.join("01 Track.lrc"), b"lyrics").unwrap();
        std::fs::write(album_dir3.join("cover.jpg"), b"jpeg").unwrap();

        pruned(&album_dir3.join("01 Track.mp3"), root).await.unwrap();
        assert!(album_dir3.join("01 Track.flac").exists());
        assert!(
            album_dir3.join("01 Track.lrc").exists(),
            "shared-stem lyrics must survive lossy->lossless replacement"
        );
        assert!(album_dir3.join("cover.jpg").exists());
    }

    #[tokio::test]
    async fn check_file_with_upgrade_only_bypasses_unreadable_listener_for_verified_lossless_upgrade(
    ) {
        let lib = Library::new().await;
        lib.song("s-mp3", "alice/A/track.mp3", b"lossy-mp3");
        lib.fake.file(
            NativeSong {
                suffix: "mp3".into(),
                ..lib.record("s-mp3")
            },
            "al1",
        );
        lib.fake.admin("alice");
        lib.fake.users_are(&["alice", "bob"]);

        let library = lib.root.join("music/alice");
        let item = ImportedItem {
            path: "A/track.mp3".into(),
            recording_mbid: None,
            artist: "Marrow Choir".into(),
            title: "O Holy Night".into(),
            album: "Winter Songs".into(),
            beets_id: None,
            release_mbid: None,
            match_per_mille: None,
        };

        // Bob has a stale/unreadable Navidrome session.
        lib.fake.unreadable("bob", || {
            crate::services::NavidromeLookupError::Client(soulbeet::NavidromeError::Subsonic {
                code: 40,
                message: "Wrong username or password".into(),
            })
        });

        // 1. MP3-to-MP3 duplicate (incoming_is_lossless = false, and check_file default):
        //    MUST NOT bypass Bob's unreadable session!
        let err_default = lib
            .guard()
            .check_file(&lib.alice(), &item, &library, &[])
            .await
            .unwrap_err();
        assert_eq!(err_default.code, FailureCode::DeleteVetoUnknown);

        let err_mp3_dup = lib
            .guard()
            .check_file_with_upgrade(&lib.alice(), &item, &library, &[], false)
            .await
            .unwrap_err();
        assert_eq!(err_mp3_dup.code, FailureCode::DeleteVetoUnknown);

        // 2. MP3-to-FLAC verified lossless upgrade (incoming_is_lossless = true):
        //    DOES bypass Bob's unreadable session!
        let checked = lib
            .guard()
            .check_file_with_upgrade(&lib.alice(), &item, &library, &[], true)
            .await
            .expect("verified lossy-to-lossless upgrade must bypass unreadable listener");
        assert_eq!(checked.song.id, "s-mp3");

        // 3. Even with incoming_is_lossless = true, a FLAC-to-FLAC replacement does NOT bypass
        //    an unreadable listener.
        let flac_item = ImportedItem {
            path: "A/x.flac".into(),
            ..item.clone()
        };
        let err_flac = lib
            .guard()
            .check_file_with_upgrade(&lib.alice(), &flac_item, &library, &[], true)
            .await
            .unwrap_err();
        assert_eq!(err_flac.code, FailureCode::DeleteVetoUnknown);

        // 4. When Bob IS readable and explicitly vetoes (starred / rated / playlisted), even a
        //    verified MP3-to-FLAC upgrade MUST honor Bob's veto!
        lib.fake.readable("bob");
        lib.fake.stars("bob", "s-mp3");
        let err_starred = lib
            .guard()
            .check_file_with_upgrade(&lib.alice(), &item, &library, &[], true)
            .await
            .unwrap_err();
        assert_eq!(err_starred.code, FailureCode::DeleteBlockedByOtherUser);
    }

    #[tokio::test]
    async fn carry_out_prunes_pending_import_annotation_restores_for_deleted_file() {
        let lib = Library::new().await;
        let checked = checked(&lib).await;
        let target_path = checked.path.clone();
        let folder = checked.folder.clone();

        sqlx::query(
            "INSERT INTO library_import_annotation_restores (user_id, destination, restore_json)
             VALUES ('alice', ?, '{}')",
        )
        .bind(target_path.to_string_lossy().as_ref())
        .execute(&lib.db)
        .await
        .unwrap();

        let stub = StubImporter::new();
        lib.guard()
            .carry_out(
                &lib.alice(),
                checked,
                DeletionReason::Disliked,
                &Origin::Auto,
                ForgetVia::Worker {
                    importer: &stub,
                    library: &folder,
                },
            )
            .await
            .unwrap();

        let remaining: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM library_import_annotation_restores WHERE destination = ?",
        )
        .bind(target_path.to_string_lossy().as_ref())
        .fetch_one(&lib.db)
        .await
        .unwrap();
        assert_eq!(remaining, 0);
    }
}
