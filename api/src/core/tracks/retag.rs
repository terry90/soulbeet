//! Re-tagging and MusicBrainz re-matching of existing library tracks via beets without losing
//! Navidrome song IDs, ratings, stars, play counts, or playlist entries.
//!
//! By default (`relocate: false`), tags are written in place while keeping the file at its exact
//! path, so Navidrome updates the existing `media_file` row in place.
//! When `relocate: true`, Soulbeet runs a 2-scan dance:
//!   1. Write tags in place (path unchanged).
//!   2. Trigger Navidrome scan #1 and wait until it completes (Navidrome updates tags + PID on the
//!      existing `song_id`).
//!   3. Run `beet move` (`relocate_file`), move track sidecars, and prune empty folders.
//!   4. Trigger Navidrome scan #2 and verify `song_id` survived.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;
use shared::download::MatchChoices;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use soulbeet::navidrome::models::NativeSong;
use soulbeet::{
    BeetsTrackInfo, DriverChoice, ImportMode, ImportOutcome, SkipReason, TagEdits,
};
use tracing::{info, warn};

use super::{
    can_trigger_scan, find_sidecars, is_inside_discovery, transfer_sidecars, trigger_and_wait_scan,
    wait_for_idle_scan, ScanWaitOutcome, TrackSelection, ALBUM_MAX_TRACKS, IDLE_SCAN_WAIT_MAX,
    SCAN_WAIT_MAX, SONGS_PER_CALL,
};
use crate::auth::UserCtx;
use crate::core::database_failure;
use crate::core::delete_guard::quota::deleting_app_in;
use crate::core::delete_guard::{paths, rules, Guard, Origin};
use crate::core::index::NavidromeOf;
use crate::core::library::{album_not_found, SongFacts};
use crate::folder_policy::{below_stored, PolicyRows};
use crate::import_queue::ImportQueue;
use crate::models::discovery_playlist::DiscoveryTrackRow;

#[derive(Debug, Clone)]
pub enum RetagMode {
    /// Direct tag field edits applied with `beet modify -y -M -w`.
    Direct(TagEdits),
    /// MusicBrainz re-match applied with `beet import -C -M` (and `-p -W` on dry_run).
    Rematch {
        choice: DriverChoice,
        album_mode: bool,
    },
}

#[derive(Debug, Clone)]
pub struct RetagRequest {
    pub selection: TrackSelection,
    pub mode: RetagMode,
    pub dry_run: bool,
    pub relocate: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct RetagItemSuccess {
    pub song_id: String,
    /// `"would_retag"`, `"retagged"`, `"retagged_pending_scan"`, or `"retagged_relocated"`.
    pub status: String,
    pub song: SongFacts,
    pub file: String,
    pub new_file: Option<String>,
    pub song_id_preserved: Option<bool>,
    pub beets: Option<BeetsTrackInfo>,
    pub candidates: Option<MatchChoices>,
    pub warnings: Vec<String>,
}

#[derive(Debug)]
pub struct RetagEntry {
    pub song_id: String,
    pub outcome: Result<RetagItemSuccess, Failure>,
    /// Match Picker candidates returned by beets on rematch preview, apply, or `NoMatch`.
    pub candidates: Option<MatchChoices>,
}

impl RetagEntry {
    fn ok(song_id: String, success: RetagItemSuccess) -> Self {
        let candidates = success.candidates.clone();
        Self {
            song_id,
            outcome: Ok(success),
            candidates,
        }
    }

    fn err(song_id: String, failure: Failure, candidates: Option<MatchChoices>) -> Self {
        Self {
            song_id,
            outcome: Err(failure),
            candidates,
        }
    }
}

#[derive(Debug)]
pub struct RetagReport {
    pub dry_run: bool,
    pub relocated: bool,
    pub scan_status: Option<String>,
    pub entries: Vec<RetagEntry>,
}

struct CheckedTrack {
    idx: usize,
    song: NativeSong,
    folder_root: PathBuf,
    file: PathBuf,
}

fn is_disc_dir_name(dir: &Path) -> bool {
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.trim().to_ascii_lowercase();
    for prefix in ["disc ", "disk ", "cd ", "disc", "disk", "cd"] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            let trimmed = rest.trim();
            if !trimmed.is_empty() && trimmed.chars().all(|c| c.is_ascii_digit()) {
                return true;
            }
        }
    }
    false
}

/// Groups checked tracks by `(folder_root, album_dir)` preserving first-seen order so
/// album rematches invoke beets once per album directory instead of once per file.
///
/// When selected tracks live inside disc subdirectories (`Disc 1`, `CD 2`, etc.) sharing an
/// album parent directory with no unrelated direct audio files, no non-disc subdirectories,
/// and every audio file across all disc subdirectories explicitly selected, they collapse into
/// one group under the shared album parent directory.
fn group_by_album_dir(tracks: Vec<CheckedTrack>) -> Vec<(PathBuf, PathBuf, Vec<CheckedTrack>)> {
    let mut disc_candidates: HashMap<(PathBuf, PathBuf), Vec<PathBuf>> = HashMap::new();
    for track in &tracks {
        let Some(parent_dir) = track.file.parent() else {
            continue;
        };
        if !is_disc_dir_name(parent_dir) {
            continue;
        }
        let Some(album_parent) = parent_dir.parent() else {
            continue;
        };
        if album_parent != track.folder_root && album_parent.starts_with(&track.folder_root) {
            disc_candidates
                .entry((track.folder_root.clone(), album_parent.to_path_buf()))
                .or_default()
                .push(track.file.clone());
        }
    }

    let collapsed_multi_disc: HashSet<(PathBuf, PathBuf)> = disc_candidates
        .into_iter()
        .filter(|((folder_root, album_parent), files)| {
            let refs: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
            all_dir_audio_selected_paths(folder_root, album_parent, &refs)
        })
        .map(|(key, _)| key)
        .collect();

    let mut groups: Vec<(PathBuf, PathBuf, Vec<CheckedTrack>)> = Vec::new();
    let mut index_by_key: HashMap<(PathBuf, PathBuf), usize> = HashMap::new();
    for track in tracks {
        let immediate_parent = track
            .file
            .parent()
            .unwrap_or(&track.folder_root)
            .to_path_buf();
        let group_dir = if is_disc_dir_name(&immediate_parent) {
            immediate_parent
                .parent()
                .map(Path::to_path_buf)
                .filter(|album_parent| {
                    collapsed_multi_disc
                        .contains(&(track.folder_root.clone(), album_parent.clone()))
                })
                .unwrap_or(immediate_parent)
        } else {
            immediate_parent
        };
        let key = (track.folder_root.clone(), group_dir.clone());
        let pos = *index_by_key.entry(key).or_insert_with(|| {
            let idx = groups.len();
            groups.push((track.folder_root.clone(), group_dir, Vec::new()));
            idx
        });
        groups[pos].2.push(track);
    }
    groups
}

/// True when `parent_dir` is a subdirectory of `folder_root`, contains no symlinks and no
/// unrelated subdirectories (only clean multi-disc subdirectories when all direct audio files
/// are absent), and every audio file inside `parent_dir` (or across all of its disc
/// subdirectories) is accounted for in `selected_files`.
fn all_dir_audio_selected_paths(
    folder_root: &Path,
    parent_dir: &Path,
    selected_files: &[&Path],
) -> bool {
    let canon_root =
        std::fs::canonicalize(folder_root).unwrap_or_else(|_| folder_root.to_path_buf());
    let canon_dir = std::fs::canonicalize(parent_dir).unwrap_or_else(|_| parent_dir.to_path_buf());
    if canon_dir == canon_root || !canon_dir.starts_with(&canon_root) {
        return false;
    }
    let selected: HashSet<PathBuf> = selected_files
        .iter()
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()))
        .collect();
    let Ok(entries) = std::fs::read_dir(&canon_dir) else {
        return false;
    };

    let mut direct_audio_count = 0usize;
    let mut disc_audio_count = 0usize;
    let mut has_disc_subdir = false;

    for entry in entries {
        let Ok(entry) = entry else {
            return false;
        };
        let p = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&p) else {
            return false;
        };
        if meta.file_type().is_symlink() {
            return false;
        }
        if meta.is_dir() {
            if !is_disc_dir_name(&p) {
                return false;
            }
            has_disc_subdir = true;
            let Ok(sub_entries) = std::fs::read_dir(&p) else {
                return false;
            };
            for sub_entry in sub_entries {
                let Ok(sub_entry) = sub_entry else {
                    return false;
                };
                let sub_p = sub_entry.path();
                let Ok(sub_meta) = std::fs::symlink_metadata(&sub_p) else {
                    return false;
                };
                if sub_meta.file_type().is_symlink() || sub_meta.is_dir() {
                    return false;
                }
                if sub_meta.is_file() && soulbeet::audio::is_audio_path(&sub_p) {
                    disc_audio_count += 1;
                    let canon = std::fs::canonicalize(&sub_p).unwrap_or(sub_p);
                    if !selected.contains(&canon) {
                        return false;
                    }
                }
            }
        } else if meta.is_file() && soulbeet::audio::is_audio_path(&p) {
            direct_audio_count += 1;
            let canon = std::fs::canonicalize(&p).unwrap_or(p);
            if !selected.contains(&canon) {
                return false;
            }
        }
    }

    if has_disc_subdir && direct_audio_count > 0 {
        return false;
    }

    let total_audio_count = direct_audio_count + disc_audio_count;
    total_audio_count > 0 && total_audio_count == selected.len()
}

/// True when `parent_dir` is safe to pass to beets `ImportMode::Album` for `group`.
fn all_dir_audio_selected(folder_root: &Path, parent_dir: &Path, group: &[CheckedTrack]) -> bool {
    let selected: Vec<&Path> = group.iter().map(|t| t.file.as_path()).collect();
    all_dir_audio_selected_paths(folder_root, parent_dir, &selected)
}

/// Chooses source paths for an album rematch batch: passes `[parent_dir]` whenever it is
/// safe to treat the directory as one album (preventing beets' per-file `missing_tracks`
/// failures), or falls back to the explicit file paths when unrelated files or subdirectories
/// live alongside. Used identically for both dry-run previews and real execution.
fn album_rematch_sources(
    folder_root: &Path,
    parent_dir: &Path,
    group: &[CheckedTrack],
) -> Vec<PathBuf> {
    if all_dir_audio_selected(folder_root, parent_dir, group) {
        vec![parent_dir.to_path_buf()]
    } else {
        group.iter().map(|t| t.file.clone()).collect()
    }
}

/// Why nothing was matched again. A lookup that was refused says so: the files are as they were,
/// and the same call works once the service answers.
fn rematch_failure(what: &str, outcome: &ImportOutcome) -> Failure {
    let code = match outcome {
        ImportOutcome::LookupFailed { .. } => FailureCode::ImportLookupFailed,
        _ => FailureCode::RetagFailed,
    };
    let message = format!("Could not re-match {what}: {outcome}");
    Failure::new(code, Stage::Retag, RetryAdvice::SameSourceLater, message)
}

/// Checks and (when `!req.dry_run`) re-tags or re-matches tracks in place via beets.
pub(crate) async fn retag_tracks(
    guard: &Guard<'_>,
    navidrome: &dyn NavidromeOf,
    queue: &ImportQueue,
    ctx: &UserCtx,
    origin: &Origin,
    req: RetagRequest,
) -> Result<RetagReport, Failure> {
    let user = ctx.id();
    if let RetagMode::Direct(edits) = &req.mode {
        if edits.is_empty() {
            return Err(Failure::new(
                FailureCode::InvalidInput,
                Stage::Input,
                RetryAdvice::NotRetryable,
                "At least one tag field or rematch mode must be provided",
            ));
        }
    }

    let song_ids = match &req.selection {
        TrackSelection::Songs(ids) => {
            if ids.is_empty() || ids.len() > SONGS_PER_CALL {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!("Provide between 1 and {SONGS_PER_CALL} distinct song ids"),
                ));
            }
            ids.clone()
        }
        TrackSelection::Album(aid) => {
            let album = guard
                .listeners
                .album(&user, aid)
                .await
                .map_err(|e| e.failure(Stage::Retag, e.to_string()))?
                .ok_or_else(|| album_not_found(aid))?;
            if album.song.is_empty() {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "This album has no songs to re-tag",
                ));
            }
            if album.song.len() > ALBUM_MAX_TRACKS {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    format!(
                        "This album has {} tracks, over the {ALBUM_MAX_TRACKS}-track limit",
                        album.song.len()
                    ),
                ));
            }
            album.song.into_iter().map(|s| s.id).collect()
        }
    };

    if !req.dry_run {
        if let Origin::Mcp { grant_id } = origin {
            let mut conn = guard
                .db
                .acquire()
                .await
                .map_err(|e| database_failure(Stage::Retag, e))?;
            let _ = deleting_app_in(&mut conn, &user, grant_id)
                .await
                .map_err(|f| Failure {
                    stage: Stage::Retag,
                    ..f
                })?;
        }
    }

    let own_navi = navidrome
        .navidrome_of(&user)
        .await
        .map_err(|e| e.failure(Stage::Retag, e.to_string()))?;

    // Relocating requires an intermediate Navidrome scan so changing both tags and filename
    // never breaks Navidrome's song_id matching.
    if req.relocate && !req.dry_run && !can_trigger_scan(guard.db, navidrome, &user, &own_navi).await? {
        return Err(Failure::new(
            FailureCode::RetagRelocateNeedsScan,
            Stage::Retag,
            RetryAdvice::NeedsUser,
            "Relocating after re-tagging requires a linked Navidrome admin account to run an intermediate scan so song IDs and ratings are preserved; omit relocate (or set relocate: false) to re-tag in place",
        )
        .with_user_action(UserAction::new(
            UserActionCode::EnableIndexing,
            "Sign in to Soulbeet once as a Navidrome admin, or re-tag without relocate",
            "Soulbeet sign-in",
        )));
    }

    let rows = PolicyRows::load_in(guard.db)
        .await
        .map_err(|e| database_failure(Stage::Retag, e))?;
    let (policy_folders, _) = rows.inputs();
    let pending_discovery = DiscoveryTrackRow::pending_for_user_in(guard.db, &ctx.user_id)
        .await
        .map_err(|e| database_failure(Stage::Retag, e))?;

    let mut entries: Vec<Option<RetagEntry>> = (0..song_ids.len()).map(|_| None).collect();
    let mut checked: Vec<CheckedTrack> = Vec::new();

    for (idx, song_id) in song_ids.into_iter().enumerate() {
        let song = match guard.read_song(&user, &song_id).await {
            Ok(Some(s)) => s,
            Ok(None) => {
                entries[idx] = Some(RetagEntry::err(
                    song_id,
                    Failure::new(
                        FailureCode::UnknownHandle,
                        Stage::Retag,
                        RetryAdvice::NotRetryable,
                        "Navidrome has no song with this id that this account can see",
                    ),
                    None,
                ));
                continue;
            }
            Err(f) => {
                entries[idx] = Some(RetagEntry::err(
                    song_id,
                    Failure { stage: Stage::Retag, ..f },
                    None,
                ));
                continue;
            }
        };

        if pending_discovery
            .iter()
            .any(|t| t.song_id.as_deref() == Some(song.id.as_str()))
        {
            entries[idx] = Some(RetagEntry::err(
                song_id,
                Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "Cannot re-tag a pending discovery track; promote it into your library first",
                ),
                None,
            ));
            continue;
        }

        let (file, _) = match paths::local_file_learning(guard.db, &song, guard.music_path, &user).await
        {
            Ok(found) => found,
            Err(f) => {
                entries[idx] = Some(RetagEntry::err(
                    song_id,
                    Failure { stage: Stage::Retag, ..f },
                    None,
                ));
                continue;
            }
        };

        if pending_discovery
            .iter()
            .any(|t| std::fs::canonicalize(&t.path).is_ok_and(|staged| staged == file))
            || is_inside_discovery(&file, &policy_folders)
        {
            entries[idx] = Some(RetagEntry::err(
                song_id,
                Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    "Cannot re-tag a discovery track; promote it into your library first",
                ),
                None,
            ));
            continue;
        }

        let folder_root = match rules::owning_folders(&file, &policy_folders, &user) {
            Ok(root) => root.to_path_buf(),
            Err(f) => {
                entries[idx] = Some(RetagEntry::err(
                    song_id,
                    Failure { stage: Stage::Retag, ..f },
                    None,
                ));
                continue;
            }
        };

        if let Err(f) = rules::audio_file(&file) {
            entries[idx] = Some(RetagEntry::err(
                song_id,
                Failure { stage: Stage::Retag, ..f },
                None,
            ));
            continue;
        }

        let holding = rules::holding_folders(&file, &policy_folders);
        if let Err(f) = rules::not_in_use_in(guard.db, &holding, &song, &[]).await {
            entries[idx] = Some(RetagEntry::err(
                song_id,
                Failure { stage: Stage::Retag, ..f },
                None,
            ));
            continue;
        }

        checked.push(CheckedTrack {
            idx,
            song,
            folder_root,
            file,
        });
    }

    // Dry run: preview direct tag edits or run pretend rematch.
    if req.dry_run {
        match &req.mode {
            RetagMode::Direct(_) => {
                for track in checked {
                    let current = queue
                        .inspect_file(&track.folder_root, &track.file)
                        .await
                        .ok()
                        .flatten();
                    entries[track.idx] = Some(RetagEntry::ok(
                        track.song.id.clone(),
                        RetagItemSuccess {
                            song_id: track.song.id.clone(),
                            status: "would_retag".into(),
                            song: SongFacts::from(&track.song),
                            file: track.file.to_string_lossy().into_owned(),
                            new_file: None,
                            song_id_preserved: None,
                            beets: current,
                            candidates: None,
                            warnings: vec![],
                        },
                    ));
                }
            }
            RetagMode::Rematch {
                choice,
                album_mode: true,
            } => {
                for (folder_root, parent_dir, group) in group_by_album_dir(checked) {
                    let sources = album_rematch_sources(&folder_root, &parent_dir, &group);
                    let res = queue
                        .rematch_in_place(
                            &folder_root,
                            sources,
                            ImportMode::Album,
                            choice.clone(),
                            true,
                        )
                        .await;
                    for track in group {
                        entries[track.idx] = Some(RetagEntry::ok(
                            track.song.id.clone(),
                            RetagItemSuccess {
                                song_id: track.song.id.clone(),
                                status: "would_retag".into(),
                                song: SongFacts::from(&track.song),
                                file: track.file.to_string_lossy().into_owned(),
                                new_file: None,
                                song_id_preserved: None,
                                beets: None,
                                candidates: res.choices.clone(),
                                warnings: vec![],
                            },
                        ));
                    }
                }
            }
            RetagMode::Rematch {
                choice,
                album_mode: false,
            } => {
                for track in checked {
                    let res = queue
                        .rematch_in_place(
                            &track.folder_root,
                            vec![track.file.clone()],
                            ImportMode::Singleton,
                            choice.clone(),
                            true,
                        )
                        .await;
                    entries[track.idx] = Some(RetagEntry::ok(
                        track.song.id.clone(),
                        RetagItemSuccess {
                            song_id: track.song.id.clone(),
                            status: "would_retag".into(),
                            song: SongFacts::from(&track.song),
                            file: track.file.to_string_lossy().into_owned(),
                            new_file: None,
                            song_id_preserved: None,
                            beets: None,
                            candidates: res.choices,
                            warnings: vec![],
                        },
                    ));
                }
            }
        }
        return Ok(RetagReport {
            dry_run: true,
            relocated: false,
            scan_status: None,
            entries: entries.into_iter().flatten().collect(),
        });
    }

    if checked.is_empty() {
        return Ok(RetagReport {
            dry_run: false,
            relocated: false,
            scan_status: None,
            entries: entries.into_iter().flatten().collect(),
        });
    }

    let _ = wait_for_idle_scan(&own_navi, IDLE_SCAN_WAIT_MAX).await;

    struct Retagged {
        track: CheckedTrack,
        beets: Option<BeetsTrackInfo>,
        candidates: Option<MatchChoices>,
        warnings: Vec<String>,
    }

    let mut updated: Vec<Retagged> = Vec::new();
    match &req.mode {
        RetagMode::Direct(edits) => {
            for track in checked {
                match queue
                    .modify_tags(&track.folder_root, &track.file, edits.clone())
                    .await
                {
                    Ok(info) => {
                        info!("Modified tags in place for {}", track.file.display());
                        updated.push(Retagged {
                            track,
                            beets: Some(info),
                            candidates: None,
                            warnings: vec![],
                        });
                    }
                    Err(f) => {
                        entries[track.idx] = Some(RetagEntry::err(track.song.id, f, None));
                    }
                }
            }
        }
        RetagMode::Rematch {
            choice,
            album_mode: true,
        } => {
            for (folder_root, parent_dir, group) in group_by_album_dir(checked) {
                if group.is_empty() {
                    continue;
                }

                // rematch_in_place runs atomically with --placement=in-place and
                // duplicates=replace-same-path, so existing beets rows stay intact if
                // rematch skips or fails without needing a pre-forget/restore dance.
                // CoW hardlink isolation runs inside ImportQueue under the folder's write lock.
                let sources = album_rematch_sources(&folder_root, &parent_dir, &group);
                let res = queue
                    .rematch_in_place(
                        &folder_root,
                        sources,
                        ImportMode::Album,
                        choice.clone(),
                        false,
                    )
                    .await;

                match res.outcome {
                    ImportOutcome::Imported { warnings, .. } => {
                        info!(
                            "Re-matched album directory in place: {} ({} track(s))",
                            parent_dir.display(),
                            group.len()
                        );
                        for track in group {
                            let info = queue
                                .inspect_file(&folder_root, &track.file)
                                .await
                                .ok()
                                .flatten();
                            updated.push(Retagged {
                                track,
                                beets: info,
                                candidates: res.choices.clone(),
                                warnings: warnings.clone(),
                            });
                        }
                    }
                    ImportOutcome::Skipped(SkipReason::NoMatch { candidates }) => {
                        let msg = match candidates {
                            Some(n) => format!(
                                "No close MusicBrainz match ({n} candidates); file tags unchanged"
                            ),
                            None => "No close MusicBrainz match; file tags unchanged".into(),
                        };
                        for track in group {
                            entries[track.idx] = Some(RetagEntry::err(
                                track.song.id,
                                Failure::new(
                                    FailureCode::ImportNoMatch,
                                    Stage::Retag,
                                    RetryAdvice::NeedsDecision,
                                    msg.clone(),
                                ),
                                res.choices.clone(),
                            ));
                        }
                    }
                    other => {
                        let failure = rematch_failure("album", &other);
                        for track in group {
                            entries[track.idx] = Some(RetagEntry::err(
                                track.song.id,
                                failure.clone(),
                                res.choices.clone(),
                            ));
                        }
                    }
                }
            }
        }
        RetagMode::Rematch {
            choice,
            album_mode: false,
        } => {
            for track in checked {
                let res = queue
                    .rematch_in_place(
                        &track.folder_root,
                        vec![track.file.clone()],
                        ImportMode::Singleton,
                        choice.clone(),
                        false,
                    )
                    .await;
                match res.outcome {
                    ImportOutcome::Imported { warnings, .. } => {
                        let info = queue
                            .inspect_file(&track.folder_root, &track.file)
                            .await
                            .ok()
                            .flatten();
                        info!("Re-matched tags in place for {}", track.file.display());
                        updated.push(Retagged {
                            track,
                            beets: info,
                            candidates: res.choices,
                            warnings,
                        });
                    }
                    ImportOutcome::Skipped(SkipReason::NoMatch { candidates }) => {
                        let msg = match candidates {
                            Some(n) => format!(
                                "No close MusicBrainz match ({n} candidates); file tags unchanged"
                            ),
                            None => "No close MusicBrainz match; file tags unchanged".into(),
                        };
                        entries[track.idx] = Some(RetagEntry::err(
                            track.song.id,
                            Failure::new(
                                FailureCode::ImportNoMatch,
                                Stage::Retag,
                                RetryAdvice::NeedsDecision,
                                msg,
                            ),
                            res.choices,
                        ));
                    }
                    other => {
                        entries[track.idx] = Some(RetagEntry::err(
                            track.song.id,
                            rematch_failure("track", &other),
                            res.choices,
                        ));
                    }
                }
            }
        }
    }

    if updated.is_empty() {
        return Ok(RetagReport {
            dry_run: false,
            relocated: false,
            scan_status: None,
            entries: entries.into_iter().flatten().collect(),
        });
    }

    // Scan #1: Navidrome updates tags & PID in place on the existing song_id.
    let mut scan_outcome = trigger_and_wait_scan(
        guard.db,
        navidrome,
        &user,
        &own_navi,
        Stage::Retag,
        SCAN_WAIT_MAX,
    )
    .await;

    // Step 2 of the 2-scan dance when `relocate: true`.
    let mut any_relocated = false;
    let mut season_moved = false;
    let mut new_paths: Vec<Option<PathBuf>> = vec![None; updated.len()];
    if req.relocate {
        if scan_outcome == ScanWaitOutcome::Completed {
            for (i, item) in updated.iter_mut().enumerate() {
                let sidecars = find_sidecars(&item.track.file);
                let reloc = queue
                    .relocate_file(&item.track.folder_root, &item.track.file)
                    .await;
                if let Some(f) = reloc.failure {
                    item.warnings
                        .push(format!("Tags updated, but relocate failed: {}", f.message));
                    continue;
                }
                if let Some((_, rel_new)) = reloc.now.first() {
                    let abs_new = if rel_new.is_absolute() {
                        rel_new.clone()
                    } else {
                        item.track.folder_root.join(rel_new)
                    };
                    if abs_new != item.track.file {
                        any_relocated = true;
                        let new_stem = abs_new.file_stem().and_then(|s| s.to_str());
                        if let (Some(src_dir), Some(dst_dir)) =
                            (item.track.file.parent(), abs_new.parent())
                        {
                            let _write_guard =
                                queue.folder_locks().write(&item.track.folder_root).await;
                            item.warnings.extend(transfer_sidecars(
                                &sidecars,
                                src_dir,
                                dst_dir,
                                new_stem,
                            ));
                            let _ = crate::server_fns::cleanup_empty_ancestors(
                                src_dir,
                                &item.track.folder_root,
                            )
                            .await;
                        }
                        let root = &item.track.folder_root;
                        let stored = policy_folders
                            .iter()
                            .find(|f| f.user_id == ctx.user_id && f.path.as_ref() == Ok(root))
                            .map_or(root, |f| &f.stored_path);
                        match DiscoveryTrackRow::move_kept_in(
                            guard.db,
                            &ctx.user_id,
                            &item.track.song.id,
                            Some(&below_stored(stored, root, &item.track.file)),
                            &below_stored(stored, root, &abs_new),
                        )
                        .await
                        {
                            Ok(slug) => season_moved |= slug.is_some(),
                            Err(e) => warn!(
                                "Could not store the new place of song {}: {e}",
                                item.track.song.id
                            ),
                        }
                        new_paths[i] = Some(abs_new);
                    }
                }
            }
            if season_moved {
                // The playlist asks for the new path before the scan empties the old one.
                if let Err(e) = crate::server_fns::discovery::reconcile_in(
                    guard.db,
                    navidrome,
                    guard.music_path,
                    &user,
                )
                .await
                {
                    warn!("Could not update the seasonal playlists of {user} after a move: {e}");
                }
            }
            if any_relocated {
                // Scan #2: Navidrome matches the moved file to the updated PID and preserves song_id!
                scan_outcome = trigger_and_wait_scan(
                    guard.db,
                    navidrome,
                    &user,
                    &own_navi,
                    Stage::Retag,
                    SCAN_WAIT_MAX,
                )
                .await;
            }
        } else {
            for item in &mut updated {
                item.warnings.push(
                    "Skipped relocate because the intermediate Navidrome scan did not finish; tags were written in place so song_id stays safe".into(),
                );
            }
        }
    }

    let scan_status = Some(match &scan_outcome {
        ScanWaitOutcome::Completed => "completed".to_string(),
        ScanWaitOutcome::NoScanAccount => "no_scan_account".to_string(),
        ScanWaitOutcome::TimedOut => "timed_out".to_string(),
        ScanWaitOutcome::Failed(_) => "failed".to_string(),
    });

    for (mut item, moved_to) in updated.into_iter().zip(new_paths) {
        crate::navidrome_proxy::invalidate_transcode_song(&item.track.song.id);
        let (status, song_id_preserved, latest_song) = match &scan_outcome {
            ScanWaitOutcome::Completed => {
                match own_navi.get_native_song(&item.track.song.id).await {
                    Ok(Some(found)) if !found.missing => {
                        let status = if moved_to.is_some() {
                            "retagged_relocated"
                        } else {
                            "retagged"
                        };
                        (status.to_string(), Some(true), found)
                    }
                    _ => {
                        item.warnings.push(
                            "Navidrome scanned after re-tagging and did not return the original song_id".into(),
                        );
                        (
                            "retagged_pending_scan".to_string(),
                            Some(false),
                            item.track.song.clone(),
                        )
                    }
                }
            }
            _ => (
                "retagged_pending_scan".to_string(),
                None,
                item.track.song.clone(),
            ),
        };

        entries[item.track.idx] = Some(RetagEntry::ok(
            item.track.song.id.clone(),
            RetagItemSuccess {
                song_id: item.track.song.id,
                status,
                song: SongFacts::from(&latest_song),
                file: item.track.file.to_string_lossy().into_owned(),
                new_file: moved_to.map(|p| p.to_string_lossy().into_owned()),
                song_id_preserved,
                beets: item.beets,
                candidates: item.candidates,
                warnings: item.warnings,
            },
        ));
    }

    crate::events::notify_user(
        &user,
        &[
            shared::events::StateDomain::Library,
            shared::events::StateDomain::Mixes,
        ],
        None,
        None,
    );

    Ok(RetagReport {
        dry_run: false,
        relocated: any_relocated,
        scan_status,
        entries: entries.into_iter().flatten().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::UserId;
    use crate::core::delete_guard::test_support::Library;
    use crate::core::test_ctx;
    use crate::import_queue::test_support::{candidate, imported, no_match};
    use crate::import_queue::{ImportQueue, QueueDeps};
    use crate::ledger::JobEvent;
    use crate::test_navidrome::{user_body, NavidromeFor, NavidromeStub};
    use async_trait::async_trait;
    use shared::download::{DownloadEvent, MatchKind};
    use shared::system::ImporterHealth;
    use soulbeet::{
        DuplicateRun, ForgetOutcome, ImportResult, MusicImporter, PruneOutcome, RegisterDuplicates,
        RegisterOutcome, Relocation,
    };
    use sqlx::SqlitePool;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    type RematchCall = (PathBuf, Vec<PathBuf>, ImportMode, bool);
    type RegisterBatchCall = (PathBuf, Vec<PathBuf>, ImportMode, RegisterDuplicates);

    struct RecordingImporter {
        results: Mutex<VecDeque<ImportResult>>,
        rematches: Mutex<Vec<RematchCall>>,
        register_batches: Mutex<Vec<RegisterBatchCall>>,
        registers: Mutex<Vec<(PathBuf, PathBuf)>>,
        forgets: Mutex<Vec<(PathBuf, PathBuf)>>,
    }

    impl RecordingImporter {
        fn new(results: Vec<ImportResult>) -> Arc<Self> {
            Arc::new(Self {
                results: Mutex::new(results.into()),
                rematches: Mutex::new(Vec::new()),
                register_batches: Mutex::new(Vec::new()),
                registers: Mutex::new(Vec::new()),
                forgets: Mutex::new(Vec::new()),
            })
        }
    }

    #[async_trait]
    impl MusicImporter for RecordingImporter {
        async fn import(
            &self,
            _sources: &[&Path],
            _target: &Path,
            _mode: ImportMode,
            _choice: &DriverChoice,
            _duplicates: DuplicateRun,
        ) -> ImportResult {
            imported()
        }

        async fn forget(&self, library: &Path, file: &Path) -> ForgetOutcome {
            self.forgets
                .lock()
                .unwrap()
                .push((library.to_path_buf(), file.to_path_buf()));
            ForgetOutcome::Removed
        }

        async fn relocate(&self, _library: &Path, _ids: &[u64]) -> Relocation {
            Relocation {
                now: vec![],
                failure: None,
            }
        }

        async fn relocate_file(&self, _library: &Path, _file: &Path) -> Relocation {
            Relocation {
                now: vec![],
                failure: None,
            }
        }

        fn refused(&self, issue: String) -> ImportResult {
            ImportResult {
                outcome: ImportOutcome::Refused { issue },
                ..imported()
            }
        }

        async fn register_in_place(&self, library: &Path, file: &Path) -> RegisterOutcome {
            self.registers
                .lock()
                .unwrap()
                .push((library.to_path_buf(), file.to_path_buf()));
            RegisterOutcome::Registered
        }

        async fn register_in_place_batch(
            &self,
            sources: &[&Path],
            library: &Path,
            mode: ImportMode,
            duplicates: RegisterDuplicates,
        ) -> ImportResult {
            self.register_batches.lock().unwrap().push((
                library.to_path_buf(),
                sources.iter().map(|p| p.to_path_buf()).collect(),
                mode,
                duplicates,
            ));
            imported()
        }

        async fn inspect_file(
            &self,
            _library: &Path,
            _file: &Path,
        ) -> Result<Option<BeetsTrackInfo>, String> {
            Ok(None)
        }

        async fn modify_tags(
            &self,
            _library: &Path,
            _file: &Path,
            _edits: &TagEdits,
        ) -> Result<BeetsTrackInfo, Failure> {
            Err(Failure::new(
                FailureCode::RetagFailed,
                Stage::Retag,
                RetryAdvice::NotRetryable,
                "not used in rematch tests",
            ))
        }

        async fn rematch_in_place(
            &self,
            sources: &[&Path],
            library: &Path,
            mode: ImportMode,
            _choice: &DriverChoice,
            pretend: bool,
        ) -> ImportResult {
            self.rematches.lock().unwrap().push((
                library.to_path_buf(),
                sources.iter().map(|p| p.to_path_buf()).collect(),
                mode,
                pretend,
            ));
            self.results
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(imported)
        }

        async fn prune(&self, _library: &Path) -> PruneOutcome {
            PruneOutcome::Pruned {
                removed: 0,
                kept: 0,
            }
        }

        async fn indexed_paths(&self, _library: &Path) -> Result<HashSet<PathBuf>, String> {
            Ok(HashSet::new())
        }

        fn health(&self) -> ImporterHealth {
            ImporterHealth::default()
        }

        async fn refresh_health(&self) -> ImporterHealth {
            ImporterHealth::default()
        }

        async fn health_stale(&self) -> bool {
            false
        }
    }

    struct TestQueueDeps {
        db: SqlitePool,
        importer: Arc<RecordingImporter>,
        listeners: Arc<crate::core::delete_guard::test_support::FakeNavidrome>,
    }

    #[async_trait]
    impl QueueDeps for TestQueueDeps {
        async fn importer(&self) -> Result<Arc<dyn MusicImporter>, String> {
            Ok(self.importer.clone())
        }
        async fn emit(&self, _user: &UserId, _event: DownloadEvent) {}
        fn record(&self, _event: JobEvent) {}
        fn guard(&self) -> Guard<'_> {
            Guard::new(&self.db, self.listeners.as_ref(), None)
        }
    }

    fn album_choices(release_id: &str) -> MatchChoices {
        MatchChoices {
            kind: MatchKind::Album,
            candidates: vec![candidate("MusicBrainz", release_id)],
            missing_tags: false,
            job: None,
            files: None,
        }
    }

    #[tokio::test]
    async fn album_rematch_dry_run_groups_by_directory_and_uses_album_mode() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio2");
        let navi = NavidromeStub::start();
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let importer = RecordingImporter::new(vec![ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::NoMatch { candidates: Some(1) }),
            choices: Some(album_choices("rel-abc")),
            ..no_match(1)
        }]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        let report = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Album("al1".into()),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Auto,
                    album_mode: true,
                },
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();

        assert!(report.dry_run);
        assert_eq!(report.entries.len(), 2);
        for entry in &report.entries {
            let ok = entry.outcome.as_ref().unwrap();
            assert_eq!(ok.status, "would_retag");
            assert_eq!(
                ok.candidates.as_ref().map(|c| c.kind),
                Some(MatchKind::Album)
            );
            assert_eq!(
                ok.candidates.as_ref().unwrap().candidates[0].id,
                "rel-abc"
            );
        }

        let rematches = importer.rematches.lock().unwrap();
        assert_eq!(rematches.len(), 1, "expected 1 grouped album dry-run call");
        let canon_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        assert_eq!(rematches[0].0, canon_alice);
        assert_eq!(rematches[0].1, vec![canon_alice.join("A")]);
        assert_eq!(rematches[0].2, ImportMode::Album);
        assert!(rematches[0].3, "dry_run must pass pretend=true");
    }

    #[tokio::test]
    async fn album_rematch_no_match_rolls_back_in_album_mode_and_returns_match_choices() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio2");
        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getScanStatus",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#],
        );
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let importer = RecordingImporter::new(vec![ImportResult {
            outcome: ImportOutcome::Skipped(SkipReason::NoMatch { candidates: Some(2) }),
            choices: Some(album_choices("rel-pick-me")),
            ..no_match(2)
        }]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        let report = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Album("al1".into()),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Auto,
                    album_mode: true,
                },
                dry_run: false,
                relocate: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.entries.len(), 2);
        for entry in &report.entries {
            let err = entry.outcome.as_ref().unwrap_err();
            assert_eq!(err.code, FailureCode::ImportNoMatch);
            let choices = entry
                .candidates
                .as_ref()
                .expect("NoMatch entry must preserve MatchChoices");
            assert_eq!(choices.kind, MatchKind::Album);
            assert_eq!(choices.candidates[0].id, "rel-pick-me");
        }

        let canon_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        // Atomic rematch_in_place never forgets existing beets entries or runs rollback registration.
        assert!(
            importer.forgets.lock().unwrap().is_empty(),
            "rematch must not forget existing beets entries before rematch_in_place"
        );
        let rematches = importer.rematches.lock().unwrap();
        assert_eq!(rematches.len(), 1);
        assert_eq!(rematches[0].1, vec![canon_alice.join("A")]);
        assert_eq!(rematches[0].2, ImportMode::Album);
        assert!(!rematches[0].3);

        assert!(
            importer.registers.lock().unwrap().is_empty(),
            "rematch failure must not call register_in_place"
        );
        assert!(
            importer.register_batches.lock().unwrap().is_empty(),
            "rematch failure must not call register_in_place_batch"
        );
    }

    #[tokio::test]
    async fn album_rematch_execute_succeeds_in_one_directory_call() {
        let lib = Library::new().await;
        lib.song("s2", "alice/A/y.flac", b"audio2");
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:05Z"}}}"#,
            ],
        );
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let importer = RecordingImporter::new(vec![imported()]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        let report = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Album("al1".into()),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Pick {
                        data_source: "MusicBrainz".into(),
                        id: "rel-xyz".into(),
                    },
                    album_mode: true,
                },
                dry_run: false,
                relocate: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.entries.len(), 2);
        assert!(report.entries.iter().all(|e| e.outcome.is_ok()));
        let rematches = importer.rematches.lock().unwrap();
        assert_eq!(rematches.len(), 1);
        assert_eq!(rematches[0].2, ImportMode::Album);
    }

    #[tokio::test]
    async fn loose_track_alongside_album_subdir_never_passes_artist_directory() {
        let lib = Library::new().await;
        lib.song("s-loose", "alice/Artist/loose.flac", b"loose-audio");
        lib.song("s-loose2", "alice/Artist/loose2.flac", b"loose-audio-2");
        lib.song("s-sub", "alice/Artist/Album 1/01.flac", b"sub-audio");

        let canon_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        let artist_dir = canon_alice.join("Artist");
        let loose_file = artist_dir.join("loose.flac");
        let loose_file_2 = artist_dir.join("loose2.flac");

        let checked_single = vec![CheckedTrack {
            idx: 0,
            song: lib.record("s-loose"),
            folder_root: canon_alice.clone(),
            file: loose_file.clone(),
        }];
        assert!(
            !all_dir_audio_selected(&canon_alice, &artist_dir, &checked_single),
            "parent dir containing an unrelated Album 1 subdirectory must never be treated as a full album"
        );
        assert_eq!(
            album_rematch_sources(&canon_alice, &artist_dir, &checked_single),
            vec![loose_file.clone()]
        );

        // Even with 2 loose files selected, pretend dry-run and execute MUST pass only the
        // explicit loose file paths, never `/Artist`.
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":4,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":4,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":4,"lastScan":"2026-11-14T21:00:05Z"}}}"#,
            ],
        );
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

        let importer = RecordingImporter::new(vec![imported(), imported()]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        // Dry run (pretend = true) with 2 loose files alongside Album 1/ subdir
        let _ = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Songs(vec!["s-loose".into(), "s-loose2".into()]),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Auto,
                    album_mode: true,
                },
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();

        // Execute (pretend = false) with 1 loose file alongside Album 1/ subdir
        let _ = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Songs(vec!["s-loose".into()]),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Auto,
                    album_mode: true,
                },
                dry_run: false,
                relocate: false,
            },
        )
        .await
        .unwrap();

        let rematches = importer.rematches.lock().unwrap();
        assert_eq!(rematches.len(), 2);
        assert!(rematches[0].3, "first call should be pretend");
        assert_eq!(
            rematches[0].1,
            vec![loose_file.clone(), loose_file_2],
            "dry-run must pass only loose files, never Artist directory"
        );
        assert!(!rematches[1].3, "second call should be execute");
        assert_eq!(
            rematches[1].1,
            vec![loose_file],
            "execute must pass only loose.flac, never Artist directory"
        );
    }

    #[tokio::test]
    async fn multi_disc_album_collapses_to_shared_album_directory_when_all_discs_selected() {
        let lib = Library::new().await;
        lib.song("md-1", "alice/Album/Disc 1/01.flac", b"disc1-track1");
        lib.song("md-2", "alice/Album/Disc 2/01.flac", b"disc2-track1");

        let canon_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        let album_dir = canon_alice.join("Album");
        let d1_track = album_dir.join("Disc 1/01.flac");
        let d2_track = album_dir.join("Disc 2/01.flac");

        let groups = group_by_album_dir(vec![
            CheckedTrack {
                idx: 0,
                song: lib.record("md-1"),
                folder_root: canon_alice.clone(),
                file: d1_track,
            },
            CheckedTrack {
                idx: 1,
                song: lib.record("md-2"),
                folder_root: canon_alice.clone(),
                file: d2_track,
            },
        ]);
        assert_eq!(groups.len(), 1, "Disc 1 and Disc 2 should collapse into one album group");
        assert_eq!(groups[0].1, album_dir);
        assert_eq!(groups[0].2.len(), 2);
        assert_eq!(
            album_rematch_sources(&groups[0].0, &groups[0].1, &groups[0].2),
            vec![album_dir.clone()]
        );

        let navi = NavidromeStub::start();
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);
        let importer = RecordingImporter::new(vec![imported()]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        let _ = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Songs(vec!["md-1".into(), "md-2".into()]),
                mode: RetagMode::Rematch {
                    choice: DriverChoice::Auto,
                    album_mode: true,
                },
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();

        let rematches = importer.rematches.lock().unwrap();
        assert_eq!(rematches.len(), 1);
        assert_eq!(rematches[0].1, vec![album_dir]);
        assert_eq!(rematches[0].2, ImportMode::Album);
    }

    #[tokio::test]
    async fn multi_disc_album_partial_selection_does_not_pass_album_directory() {
        let lib = Library::new().await;
        lib.song("md-1", "alice/Album/Disc 1/01.flac", b"disc1-track1");
        lib.song("md-2", "alice/Album/Disc 2/01.flac", b"disc2-track1");

        let canon_alice = std::fs::canonicalize(lib.root.join("music/alice")).unwrap();
        let album_dir = canon_alice.join("Album");
        let d1_track = album_dir.join("Disc 1/01.flac");

        let partial = vec![CheckedTrack {
            idx: 0,
            song: lib.record("md-1"),
            folder_root: canon_alice.clone(),
            file: d1_track,
        }];
        assert!(
            !all_dir_audio_selected(&canon_alice, &album_dir, &partial),
            "Album directory with unselected Disc 2 track must not pass all_dir_audio_selected"
        );

        let groups = group_by_album_dir(partial);
        assert_eq!(groups.len(), 1);
        assert_ne!(
            groups[0].1, album_dir,
            "partial multi-disc selection must not collapse to parent Album directory"
        );
        let sources = album_rematch_sources(&groups[0].0, &groups[0].1, &groups[0].2);
        assert!(
            !sources.contains(&album_dir),
            "partial multi-disc selection must never pass Album directory, got {sources:?}"
        );
    }

    #[tokio::test]
    async fn a_song_without_a_match_or_an_answer_keeps_what_it_has() {
        use crate::core::jobs::test_support::lookup_refused;
        for (result, code) in [
            (no_match(1), FailureCode::ImportNoMatch),
            (lookup_refused(), FailureCode::ImportLookupFailed),
        ] {
            let lib = Library::new().await;
            lib.song("s2", "alice/A/y.flac", b"audio2");
            let navi = NavidromeStub::start();
            navi.answer(
                "/rest/getScanStatus",
                &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","type":"navidrome","serverVersion":"0.60.0","openSubsonic":true,"scanStatus":{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:00Z"}}}"#],
            );
            let navidrome = NavidromeFor(Ok(navi.client()));
            let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);

            let importer = RecordingImporter::new(vec![result]);
            let queue = ImportQueue::new(Arc::new(TestQueueDeps {
                db: lib.db.clone(),
                importer: importer.clone(),
                listeners: lib.fake.clone(),
            }));

            let report = retag_tracks(
                &guard,
                &navidrome,
                &queue,
                &test_ctx("alice"),
                &Origin::Ui,
                RetagRequest {
                    selection: TrackSelection::Songs(vec!["s2".into()]),
                    mode: RetagMode::Rematch {
                        choice: DriverChoice::Auto,
                        album_mode: false,
                    },
                    dry_run: false,
                    relocate: false,
                },
            )
            .await
            .unwrap();

            assert_eq!(report.entries.len(), 1);
            assert_eq!(
                report.entries[0].outcome.as_ref().unwrap_err().code,
                code
            );
            assert_eq!(std::fs::read(lib.root.join("music/alice/A/y.flac")).unwrap(), b"audio2");
            assert!(importer.forgets.lock().unwrap().is_empty());
            assert!(importer.registers.lock().unwrap().is_empty());
            assert!(importer.register_batches.lock().unwrap().is_empty());
            let rematches = importer.rematches.lock().unwrap();
            assert_eq!(rematches.len(), 1);
            assert_eq!(rematches[0].2, ImportMode::Singleton);
        }
    }

    #[tokio::test]
    async fn a_song_kept_from_a_season_stays_in_its_mix_when_relocate_moves_the_file() {
        use crate::core::discovery::test_support::{assert_polka_has, keep_from_polka};
        use crate::core::jobs::runner::Acquire;

        let lib = Library::new().await;
        let db = &lib.db;
        lib.song("polka-now", "alice/Act/Tune.flac", b"audio");
        let music = lib.root.join("music");
        // The folder is stored through a link, and Navidrome gave the kept file a new id.
        let home = lib.root.join("home");
        std::os::unix::fs::symlink(music.join("alice"), &home).unwrap();
        sqlx::query("UPDATE folders SET path = ? WHERE id = 'alice-music'")
            .bind(home.to_str().unwrap())
            .execute(db)
            .await
            .unwrap();
        let navi = NavidromeStub::start();
        navi.answer("/rest/getUser", &[&user_body(true)]);
        let scans = ["00", "00", "05", "05", "10"].map(|second| {
            format!(
                r#"{{"subsonic-response":{{"status":"ok","version":"1.16.1","scanStatus":{{"scanning":false,"count":2,"lastScan":"2026-11-14T21:00:{second}Z"}}}}}}"#
            )
        });
        navi.answer("/rest/getScanStatus", &scans.each_ref().map(String::as_str));
        keep_from_polka(db, &navi, "alice-music", &home.join("Act/Tune.flac")).await;
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(db, lib.fake.as_ref(), Some(&music));

        // The stub importer moves no file.
        let new = "Act/Album/01 Tune.flac";
        lib.write(&format!("alice/{new}"), b"audio");
        let (acquire, effects) = Acquire::for_test(db.clone());
        effects.importer().script_relocate(Relocation {
            now: vec![(1, new.into())],
            failure: None,
        });
        let report = retag_tracks(
            &guard,
            &navidrome,
            &acquire.queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Songs(vec!["polka-now".into()]),
                mode: RetagMode::Direct(TagEdits {
                    album: Some("Album".into()),
                    ..Default::default()
                }),
                dry_run: false,
                relocate: true,
            },
        )
        .await
        .unwrap();
        assert!(report.relocated, "{report:?}");
        std::fs::remove_file(music.join("alice/Act/Tune.flac")).unwrap();

        assert_polka_has(db, &navi, "alice-music", &format!("alice/{new}")).await;
        let asked = navi.asked();
        let last = |path: &str| asked.iter().rposition(|p| p == path).unwrap();
        assert!(
            last("/api/playlist/pl") < last("/rest/startScan"),
            "the playlist asks for the new path before the scan empties the old one"
        );
    }

    #[tokio::test]
    async fn retag_refuses_non_pending_discovery_folder_and_pending_path_match() {
        let lib = Library::new().await;
        // 1. Track inside lowercase `discovery/` folder with NO Pending DB row.
        lib.song("s-disc", "alice/discovery/Balanced/d.flac", b"disc-audio");
        // 2. Track with a Pending DB row matching ONLY by `path` (`song_id = NULL`).
        lib.song("s-pend-path", "alice/A/staged.flac", b"staged-audio");
        let staged_path = lib.root.join("music/alice/A/staged.flac");
        let alice_folder_id: String =
            sqlx::query_scalar("SELECT id FROM folders WHERE user_id = 'alice'")
                .fetch_one(&lib.db)
                .await
                .unwrap();
        lib.pending_track("dt-path", &alice_folder_id, "Balanced", &staged_path, None)
            .await;

        let navi = NavidromeStub::start();
        let navidrome = NavidromeFor(Ok(navi.client()));
        let guard = Guard::new(&lib.db, lib.fake.as_ref(), None);
        let importer = RecordingImporter::new(vec![]);
        let queue = ImportQueue::new(Arc::new(TestQueueDeps {
            db: lib.db.clone(),
            importer: importer.clone(),
            listeners: lib.fake.clone(),
        }));

        let report = retag_tracks(
            &guard,
            &navidrome,
            &queue,
            &test_ctx("alice"),
            &Origin::Ui,
            RetagRequest {
                selection: TrackSelection::Songs(vec!["s-disc".into(), "s-pend-path".into()]),
                mode: RetagMode::Direct(TagEdits {
                    title: Some("Edited".into()),
                    ..Default::default()
                }),
                dry_run: true,
                relocate: false,
            },
        )
        .await
        .unwrap();

        assert_eq!(report.entries.len(), 2);
        for entry in &report.entries {
            let err = entry
                .outcome
                .as_ref()
                .expect_err("discovery track must be refused for retag");
            assert_eq!(err.code, FailureCode::InvalidInput);
        }
    }
}
