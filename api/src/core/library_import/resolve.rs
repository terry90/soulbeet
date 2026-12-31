//! Match Picker resolution for `needs_decision` and `failed` library import items.

use crate::auth::{UserCtx, UserId};
use crate::core::database_failure;
use crate::core::index::{NavidromeOf, ServerNavidrome};
use crate::core::library_import::runner::{
    classify_import_result, emit_batch_event, get_batch_detail_in, is_source_in_place,
    match_annotations_to_imported, record_import_result_in, remaining_files,
    restore_navidrome_annotations, snapshot_navidrome_annotations,
    trigger_navidrome_scan_best_effort, LibraryImportCoordinator, ANNOTATION_RESTORE_SCAN_WAIT_MAX,
    COORDINATOR,
};
use crate::core::library_import::scan::validated_unit_files_in;
use crate::core::library_import::tag_edits::PendingTagEdits;
use crate::db::DB;
use crate::import_queue::{
    musicbrainz_id, stamp_tags_on_files, validate_tag_overrides_for_mode, Duplicates, ImportJob,
    ImportQueue, IMPORT_QUEUE,
};
use crate::models::library_import::{
    claim_item_for_resolve_in, dismiss_item_cas_in, get_item_for_user_in, update_item_result_in,
    update_item_result_with_remaining_in, ManifestFile,
};
use shared::download::{AsIsTagOverrides, ImportChoice};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use shared::library_import::{
    LibraryImportBatchDetail, LibraryImportItem, LibraryImportItemStatus, LibraryImportMode,
    LibraryImportResolveAction,
};
use soulbeet::{
    DriverChoice, DuplicateRun, ImportMode, ImportOutcome, ImportPlacement, RegisterDuplicates,
};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// RAII temporary staging directory used when applying `AsIsWithTags` to an external
/// (`!in_place`) source file so the original external file is never mutated.
struct TempStagingDir(PathBuf);

impl TempStagingDir {
    fn create() -> std::io::Result<Self> {
        Self::create_in(&std::env::temp_dir())
    }

    fn create_in(parent: &Path) -> std::io::Result<Self> {
        let raw = parent.join(format!("soulbeet-import-stage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&raw)?;
        match std::fs::canonicalize(&raw) {
            Ok(path) => Ok(Self(path)),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&raw);
                Err(e)
            }
        }
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempStagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn item_not_found() -> Failure {
    Failure::new(
        FailureCode::UnknownHandle,
        Stage::Input,
        RetryAdvice::NotRetryable,
        "Library import item not found",
    )
}

fn wrong_item_state(status: LibraryImportItemStatus) -> Failure {
    Failure::new(
        FailureCode::WrongJobState,
        Stage::Import,
        RetryAdvice::NotRetryable,
        format!(
            "Library import item is {}, only needs_decision or failed items can be resolved",
            status.as_str()
        ),
    )
}

fn item_already_claimed() -> Failure {
    Failure::new(
        FailureCode::WrongJobState,
        Stage::Import,
        RetryAdvice::NotRetryable,
        "Library import item is already being resolved or is no longer in needs_decision or failed state",
    )
}

/// Resolves a single `needs_decision` or `failed` library import item (live DB & queue).
pub async fn resolve_item(
    actor: &UserCtx,
    item_id: &str,
    action: LibraryImportResolveAction,
) -> Result<LibraryImportBatchDetail, Failure> {
    resolve_item_in(
        COORDINATOR.clone(),
        &DB,
        &IMPORT_QUEUE,
        Arc::new(ServerNavidrome),
        actor,
        item_id,
        action,
    )
    .await
}

pub(crate) async fn resolve_item_in(
    coordinator: Arc<LibraryImportCoordinator>,
    db: &SqlitePool,
    queue: &ImportQueue,
    navidrome: Arc<dyn NavidromeOf>,
    actor: &UserCtx,
    item_id: &str,
    action: LibraryImportResolveAction,
) -> Result<LibraryImportBatchDetail, Failure> {
    let (batch, item) =
        get_item_for_user_in(db, item_id, &actor.user_id, actor.role.is_admin())
            .await
            .map_err(|e| database_failure(Stage::Import, e))?
            .ok_or_else(item_not_found)?;

    if !matches!(
        item.status,
        LibraryImportItemStatus::NeedsDecision | LibraryImportItemStatus::Failed
    ) {
        return Err(wrong_item_state(item.status));
    }

    match action {
        LibraryImportResolveAction::Dismiss => {
            // CRITICAL SAFETY INVARIANT: Dismiss NEVER deletes any file on disk.
            let Some((updated_batch, updated_item)) =
                dismiss_item_cas_in(db, &batch.id, &item.id)
                    .await
                    .map_err(|e| database_failure(Stage::Import, e))?
            else {
                return Err(item_already_claimed());
            };
            emit_batch_event(&updated_batch, Some(updated_item)).await;
            get_batch_detail_in(db, actor, Some(&batch.id), None, 50, 0).await
        }
        LibraryImportResolveAction::Choose(choice) => {
            let import_mode = if matches!(choice, ImportChoice::AsSingletons) {
                ImportMode::Singleton
            } else if item.is_album_dir {
                ImportMode::Album
            } else {
                ImportMode::Singleton
            };
            let (driver_choice, tag_overrides) =
                resolve_choice(&choice, batch.mode, &item, import_mode)?;

            if batch.mode != LibraryImportMode::TagAndOrganize
                && !is_source_in_place(&batch.source_path, &batch.target_path)
            {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NotRetryable,
                    "In-place library import modes require the source folder to be inside your library folder",
                ));
            }

            // Validate before claiming so symlink/escape/missing-file errors fail cleanly
            // without transitioning the item into importing.
            let (_, originals) = validated_unit_files_in(db, &batch, &item).await?;
            let original_files: Vec<_> = originals.into_iter().map(|entry| entry.path).collect();

            // Atomically claim the item (CAS) before writing tags or submitting to beets.
            let claimed = claim_item_for_resolve_in(db, &item.id)
                .await
                .map_err(|e| database_failure(Stage::Import, e))?;
            if !claimed {
                return Err(item_already_claimed());
            }

            let resolving_guard = coordinator.track_resolving(&item.id);
            let db_bg = db.clone();
            let queue_bg = queue.clone();
            let batch_bg = batch.clone();
            let item_bg = item.clone();

            // Run tagging, beets execution, DB result persistence, counter recalculation,
            // WS notification, and Navidrome scan inside a detached spawned task so a client
            // disconnect or proxy timeout can NEVER abandon the item in `importing`.
            let handle = tokio::spawn(async move {
                let _resolving_guard = resolving_guard;

                let in_place = is_source_in_place(&batch_bg.source_path, &batch_bg.target_path);
                let target_path = PathBuf::from(&batch_bg.target_path);
                let user_id = UserId::new(&batch_bg.user_id);
                let music_path = crate::config::CONFIG
                    .navidrome_music_path()
                    .map(PathBuf::from);
                // Navidrome validates the file size. Snapshot before even a
                // manual tag edit, then revalidate the files after the wait.
                let mut saved_annotations =
                    if in_place && batch_bg.mode == LibraryImportMode::TagAndOrganize {
                        snapshot_navidrome_annotations(
                            &db_bg,
                            navidrome.as_ref(),
                            &user_id,
                            Path::new(&batch_bg.source_path),
                            &original_files,
                            music_path.as_deref(),
                        )
                        .await
                    } else {
                        std::collections::HashMap::new()
                    };
                let edit_guard = if in_place && tag_overrides.is_some() {
                    Some(queue_bg.folder_locks().write(&target_path).await)
                } else {
                    None
                };
                let (canon_item_path, mut manifest) =
                    match validated_unit_files_in(&db_bg, &batch_bg, &item_bg).await {
                        Ok(p) => p,
                        Err(failure) => {
                            if let Ok((b, updated)) = update_item_result_in(
                                &db_bg,
                                &batch_bg.id,
                                &item_bg.id,
                                LibraryImportItemStatus::Failed,
                                None,
                                Some(&failure),
                                None,
                            )
                            .await
                            {
                                emit_batch_event(&b, Some(updated)).await;
                            }
                            return Err(failure);
                        }
                    };

                let unit_files: Vec<_> = manifest.iter().map(|entry| entry.path.clone()).collect();
                let mut _staging_guard: Option<TempStagingDir> = None;
                let mut pending_edits = None;
                let effective_files = if let Some(overrides) = tag_overrides {
                    if let Some(guard) = edit_guard {
                        match stamp_in_place_tags_with_cow(
                            guard,
                            &mut manifest,
                            import_mode,
                            &overrides,
                        )
                        .await
                        {
                            Ok(edits) => pending_edits = Some(edits),
                            Err(failure) => {
                                if let Ok((b, updated)) = update_item_result_with_remaining_in(
                                    &db_bg,
                                    &batch_bg.id,
                                    &item_bg.id,
                                    item_bg.status,
                                    item_bg.skip_kind.as_deref(),
                                    Some(&failure),
                                    item_bg.choices.as_ref(),
                                    Some(&manifest),
                                )
                                .await
                                {
                                    emit_batch_event(&b, Some(updated)).await;
                                }
                                return Err(failure);
                            }
                        }
                        unit_files.clone()
                    } else {
                        // External source folder: NEVER mutate the original file(s). Stage a
                        // copy in a temporary directory, write tags on the copy, and let
                        // beets CopyOnly from the staged copy before dropping the temp dir.
                        match stage_and_tag_external_item(
                            &canon_item_path,
                            &unit_files,
                            import_mode,
                            &overrides,
                        )
                        .await
                        {
                            Ok((staging, staged_files)) => {
                                _staging_guard = Some(staging);
                                staged_files
                            }
                            Err(failure) => {
                                if let Ok((b, updated)) = update_item_result_in(
                                    &db_bg,
                                    &batch_bg.id,
                                    &item_bg.id,
                                    item_bg.status,
                                    item_bg.skip_kind.as_deref(),
                                    Some(&failure),
                                    item_bg.choices.as_ref(),
                                )
                                .await
                                {
                                    emit_batch_event(&b, Some(updated)).await;
                                }
                                return Err(failure);
                            }
                        }
                    }
                } else {
                    unit_files.clone()
                };

                let result = match batch_bg.mode {
                    LibraryImportMode::TagAndOrganize => {
                        let placement = if in_place {
                            ImportPlacement::MoveInPlace
                        } else {
                            ImportPlacement::CopyOnly
                        };
                        queue_bg
                            .submit(ImportJob {
                                sources: effective_files.clone(),
                                files: effective_files.clone(),
                                stamps: None,
                                target: target_path.clone(),
                                mode: import_mode,
                                owner: None,
                                snapshot_target: false,
                                cleanup_root: None,
                                choice: driver_choice,
                                choices: item_bg.choices.clone().map(Arc::new),
                                duplicates: Duplicates::Skip,
                                last_run: None,
                                automatic_runs: Default::default(),
                                placement,
                            })
                            .await
                            .wait()
                            .await
                            .result
                    }
                    LibraryImportMode::TagInPlace => {
                        queue_bg
                            .import_in_place(
                                &target_path,
                                effective_files.clone(),
                                import_mode,
                                driver_choice,
                                DuplicateRun::Skip,
                            )
                            .await
                    }
                    LibraryImportMode::EnrichInPlace => {
                        queue_bg
                            .rematch_in_place(
                                &target_path,
                                effective_files.clone(),
                                import_mode,
                                driver_choice,
                                false,
                            )
                            .await
                    }
                    LibraryImportMode::RegisterAsIs => {
                        queue_bg
                            .register_in_place_batch(
                                &target_path,
                                effective_files.clone(),
                                import_mode,
                                RegisterDuplicates::Skip,
                            )
                            .await
                    }
                };

                let remaining = remaining_files(&result, &unit_files, &effective_files);
                let backup_identities = pending_edits
                    .as_ref()
                    .map(PendingTagEdits::backup_identities);
                let edit_failure = if let Some(edits) = pending_edits {
                    edits
                        .finish(
                            queue_bg.folder_locks(),
                            &target_path,
                            &result.outcome,
                            &remaining,
                        )
                        .await
                        .err()
                } else {
                    None
                };

                // Drop temporary staging directory now that beets has finished copying.
                drop(_staging_guard);

                if !remaining.is_empty() {
                    manifest.retain(|entry| remaining.contains(&entry.path));
                } else if backup_identities.is_none()
                    || matches!(result.outcome, ImportOutcome::Imported { .. })
                {
                    manifest.clear();
                }
                if edit_failure.is_none() {
                    if let Some(restored) = backup_identities {
                        for entry in &mut manifest {
                            if let Some(identity) = restored.get(&entry.path) {
                                entry.identity = *identity;
                            }
                        }
                    }
                }
                let (status, skip_kind, failure, choices) = if let Some(failure) = edit_failure {
                    (LibraryImportItemStatus::Failed, None, Some(failure), None)
                } else {
                    classify_import_result(
                        &result,
                        item_bg.is_album_dir,
                        item_bg.choices.as_ref(),
                        remaining.len(),
                    )
                };

                let pending_restores = match_annotations_to_imported(
                    &unit_files,
                    &target_path,
                    &result,
                    &mut saved_annotations,
                );

                let (updated_batch, updated_item) = record_import_result_in(
                    &db_bg,
                    &batch_bg,
                    &item_bg,
                    status,
                    skip_kind.as_deref(),
                    failure.as_ref(),
                    choices.as_ref(),
                    (!manifest.is_empty()).then_some(manifest.as_slice()),
                    &pending_restores,
                )
                .await
                .map_err(|e| database_failure(Stage::Import, e))?;

                emit_batch_event(&updated_batch, Some(updated_item)).await;
                if matches!(result.outcome, ImportOutcome::Imported { .. }) {
                    crate::events::notify_user(
                        &user_id,
                        &[
                            shared::events::StateDomain::Library,
                            shared::events::StateDomain::Mixes,
                        ],
                        None,
                        Some(updated_batch.id.clone()),
                    );
                    if !pending_restores.is_empty() {
                        restore_navidrome_annotations(
                            &db_bg,
                            navidrome.as_ref(),
                            &user_id,
                            &target_path,
                            music_path.as_deref(),
                            &pending_restores,
                            ANNOTATION_RESTORE_SCAN_WAIT_MAX,
                        )
                        .await;
                    } else {
                        trigger_navidrome_scan_best_effort(db_bg.clone(), navidrome, user_id);
                    }
                }
                Ok(())
            });

            match handle.await {
                Ok(Ok(())) => get_batch_detail_in(db, actor, Some(&batch.id), None, 50, 0).await,
                Ok(Err(failure)) => Err(failure),
                Err(join_err) => {
                    let failure = Failure::new(
                        FailureCode::ImportBeetsFailed,
                        Stage::Import,
                        RetryAdvice::SameSourceLater,
                        format!("Library import resolution task failed unexpectedly: {join_err}"),
                    );
                    if let Ok((b, updated)) = update_item_result_in(
                        db,
                        &batch.id,
                        &item.id,
                        LibraryImportItemStatus::Failed,
                        None,
                        Some(&failure),
                        item.choices.as_ref(),
                    )
                    .await
                    {
                        emit_batch_event(&b, Some(updated)).await;
                    }
                    Err(failure)
                }
            }
        }
    }
}

fn resolve_choice(
    choice: &ImportChoice,
    batch_mode: LibraryImportMode,
    item: &LibraryImportItem,
    mode: ImportMode,
) -> Result<(DriverChoice, Option<AsIsTagOverrides>), Failure> {
    if batch_mode == LibraryImportMode::RegisterAsIs
        && matches!(
            choice,
            ImportChoice::Candidate { .. } | ImportChoice::MusicBrainz(_)
        )
    {
        return Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NeedsDecision,
            "Register-as-is batches do not run metadata matching; use as_is, as_is_with_tags, as_singletons, or dismiss",
        ));
    }
    match choice {
        ImportChoice::Auto => Ok((DriverChoice::Auto, None)),
        ImportChoice::AsIs => Ok((DriverChoice::AsIs, None)),
        ImportChoice::AsSingletons => {
            if !item.is_album_dir {
                return Err(Failure::new(
                    FailureCode::InvalidInput,
                    Stage::Input,
                    RetryAdvice::NeedsDecision,
                    "Importing as singletons is only supported for album imports",
                ));
            }
            let driver = match batch_mode {
                LibraryImportMode::RegisterAsIs => DriverChoice::AsIs,
                LibraryImportMode::TagAndOrganize
                | LibraryImportMode::TagInPlace
                | LibraryImportMode::EnrichInPlace => DriverChoice::Auto,
            };
            Ok((driver, None))
        }
        ImportChoice::AsIsWithTags(overrides) => {
            let mut valid =
                validate_tag_overrides_for_mode(overrides, mode).map_err(|r| r.failure)?;
            // Validation defaults a blank artist to the album artist for
            // downloads. Keep per-track credits when editing just the album.
            if mode == ImportMode::Album && overrides.artist.trim().is_empty() {
                valid.artist.clear();
            }
            Ok((DriverChoice::AsIs, Some(valid)))
        }
        ImportChoice::Candidate { data_source, id } => {
            let Some(choices) = &item.choices else {
                return Err(Failure::new(
                    FailureCode::ImportChoiceInvalid,
                    Stage::Input,
                    RetryAdvice::NeedsDecision,
                    "This import item has no matches to pick from",
                ));
            };
            let found = choices
                .candidates
                .iter()
                .any(|c| c.data_source == *data_source && c.id == *id);
            if !found {
                return Err(Failure::new(
                    FailureCode::ImportChoiceInvalid,
                    Stage::Input,
                    RetryAdvice::NeedsDecision,
                    "That match is not one beets found for this import item",
                ));
            }
            Ok((
                DriverChoice::Pick {
                    data_source: data_source.clone(),
                    id: id.clone(),
                },
                None,
            ))
        }
        ImportChoice::MusicBrainz(text) => {
            let id = musicbrainz_id(text, mode).map_err(|r| r.failure)?;
            Ok((
                DriverChoice::Pick {
                    data_source: "MusicBrainz".to_string(),
                    id,
                },
                None,
            ))
        }
    }
}

/// Hold the write lock through backup and tagging, then release it so the
/// queue can take the same lock while importing.
async fn stamp_in_place_tags_with_cow(
    write_guard: tokio::sync::OwnedRwLockWriteGuard<()>,
    manifest: &mut [ManifestFile],
    mode: ImportMode,
    overrides: &AsIsTagOverrides,
) -> Result<PendingTagEdits, Failure> {
    let mut files = manifest.to_vec();
    let overrides = overrides.clone();

    let (result, files) = tokio::task::spawn_blocking(move || {
        let _write_guard = write_guard;
        let result = PendingTagEdits::apply(&mut files, mode, &overrides);
        (result, files)
    })
    .await
    .map_err(|e| {
        Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            format!("Tag writer task panicked: {e}"),
        )
    })?;
    result.map_err(|e| {
        manifest.clone_from_slice(&files);
        Failure::new(
            FailureCode::ImportChoiceInvalid,
            Stage::Import,
            RetryAdvice::NeedsDecision,
            format!("Could not write tags before as-is import: {e}"),
        )
    })
}

/// Copies a validated external singleton file or album directory into a fresh temporary
/// staging directory and writes the requested tags onto the staged copy(ies) so external
/// source files are never mutated.
async fn stage_and_tag_external_item(
    canon_item: &Path,
    files: &[PathBuf],
    mode: ImportMode,
    overrides: &AsIsTagOverrides,
) -> Result<(TempStagingDir, Vec<PathBuf>), Failure> {
    let source = canon_item.to_path_buf();
    let audio_files = files.to_vec();
    let overrides = overrides.clone();

    tokio::task::spawn_blocking(move || -> Result<(TempStagingDir, Vec<PathBuf>), String> {
        if audio_files.is_empty() {
            return Err("No audio files found to stage and tag".to_string());
        }
        let staging = TempStagingDir::create()
            .map_err(|e| format!("Could not create temporary staging directory: {e}"))?;
        let merge_staged = |path: &Path, tags: &soulbeet::tags::WantedTags| {
            soulbeet::tags::merge_tags(path, tags).map_err(|e| e.to_string())
        };
        match mode {
            ImportMode::Singleton => {
                let file_name = source
                    .file_name()
                    .ok_or_else(|| "Source file has no filename".to_string())?;
                let staged_path = staging.path().join(file_name);
                std::fs::copy(&source, &staged_path)
                    .map_err(|e| format!("Could not copy external source file to staging: {e}"))?;
                stamp_tags_on_files(
                    std::slice::from_ref(&staged_path),
                    mode,
                    &overrides,
                    merge_staged,
                )?;
                Ok((staging, vec![staged_path]))
            }
            ImportMode::Album => {
                let dir_name = source
                    .file_name()
                    .ok_or_else(|| "Source album directory has no name".to_string())?;
                let staged_album_dir = staging.path().join(dir_name);
                std::fs::create_dir_all(&staged_album_dir)
                    .map_err(|e| format!("Could not create staged album directory: {e}"))?;
                let mut staged_files = Vec::with_capacity(audio_files.len());
                for file in &audio_files {
                    let rel = file
                        .strip_prefix(&source)
                        .map_err(|e| format!("Audio file is outside album directory: {e}"))?;
                    let dest = staged_album_dir.join(rel);
                    if let Some(parent) = dest.parent() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("Could not create staged subdirectory: {e}"))?;
                    }
                    std::fs::copy(file, &dest).map_err(|e| {
                        format!("Could not copy external album file to staging: {e}")
                    })?;
                    staged_files.push(dest);
                }
                stamp_tags_on_files(&staged_files, mode, &overrides, merge_staged)?;
                Ok((staging, staged_files))
            }
        }
    })
    .await
    .map_err(|e| {
        Failure::new(
            FailureCode::ImportBeetsFailed,
            Stage::Import,
            RetryAdvice::SameSourceLater,
            format!("External staging tag task panicked: {e}"),
        )
    })?
    .map_err(|e| {
        Failure::new(
            FailureCode::ImportChoiceInvalid,
            Stage::Import,
            RetryAdvice::NeedsDecision,
            format!("Could not write tags to staged copy before as-is import: {e}"),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::Role;
    use crate::core::delete_guard::unlink::FileId;
    use crate::db::test_db;
    use crate::import_queue::test_support::{
        candidate, imported, track_choices, RecordingDeps, StubImporter,
    };
    use crate::models::library_import::{
        create_batch_with_items_in, update_item_result_in, NewLibraryImportBatch,
        NewLibraryImportItem,
    };
    use crate::test_navidrome::NavidromeFor;
    use shared::library_import::{LibraryImportBatchStatus, LibraryImportOrigin};

    fn alice_ctx() -> UserCtx {
        UserCtx {
            user_id: "alice".into(),
            username: "alice".into(),
            role: Role::User,
        }
    }

    fn test_navidrome() -> Arc<dyn NavidromeOf> {
        Arc::new(NavidromeFor(Err(|| {
            crate::services::NavidromeLookupError::NotLinked
        })))
    }

    fn minimal_flac() -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend([0x80, 0, 0, 34]);
        out.extend(4096u16.to_be_bytes());
        out.extend(4096u16.to_be_bytes());
        out.extend([0; 6]);
        let packed: u64 = (44_100u64 << 44) | (15 << 36) | 4096;
        out.extend(packed.to_be_bytes());
        out.extend([0; 16]);
        let mut frame = vec![0xFF, 0xF8, 0xC9, 0x08, 0];
        let mut crc8 = 0u8;
        for &b in &frame {
            crc8 ^= b;
            for _ in 0..8 {
                crc8 = if crc8 & 0x80 != 0 {
                    (crc8 << 1) ^ 0x07
                } else {
                    crc8 << 1
                };
            }
        }
        frame.push(crc8);
        frame.extend([0x00, 0x00, 0x00]);
        let mut crc16 = 0u16;
        for &b in &frame {
            crc16 ^= u16::from(b) << 8;
            for _ in 0..8 {
                crc16 = if crc16 & 0x8000 != 0 {
                    (crc16 << 1) ^ 0x8005
                } else {
                    crc16 << 1
                };
            }
        }
        frame.extend(crc16.to_be_bytes());
        out.extend(frame);
        out
    }

    fn manifest_for(files: &[PathBuf]) -> Vec<ManifestFile> {
        files
            .iter()
            .map(|path| ManifestFile {
                path: path.clone(),
                identity: FileId::of(&path.symlink_metadata().unwrap()),
            })
            .collect()
    }

    async fn seed_needs_decision_item(
        db: &SqlitePool,
        lib: &Path,
        item_path: &Path,
    ) -> (String, String) {
        let user_exists: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users WHERE id = 'alice'")
            .fetch_one(db)
            .await
            .unwrap();
        if user_exists.0 == 0 {
            sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
                .execute(db)
                .await
                .unwrap();
        }
        let folder_exists: (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM folders WHERE id = 'f-alice'")
                .fetch_one(db)
                .await
                .unwrap();
        if folder_exists.0 == 0 {
            sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
                .bind(lib.to_str().unwrap())
                .execute(db)
                .await
                .unwrap();
        }

        let batch_id = uuid::Uuid::new_v4().to_string();
        let item_id = uuid::Uuid::new_v4().to_string();
        create_batch_with_items_in(
            db,
            &NewLibraryImportBatch {
                id: batch_id.clone(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: lib.to_string_lossy().into_owned(),
                source_path: lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: item_id.clone(),
                seq: 0,
                source_path: item_path.to_string_lossy().into_owned(),
                display_name: "track.flac".into(),
                is_album_dir: false,
                audio_files: vec![item_path.to_path_buf()],
            }],
        )
        .await
        .unwrap();

        let choices = track_choices(vec![candidate("MusicBrainz", "rec-1")]);
        update_item_result_in(
            db,
            &batch_id,
            &item_id,
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            Some(&choices),
        )
        .await
        .unwrap();

        (batch_id, item_id)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_as_is_with_tags_breaks_hardlink_and_imports() {
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let bob_lib = root.join("music/bob");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&bob_lib).unwrap();

        let bytes = minimal_flac();
        let alice_file = alice_lib.join("shared.flac");
        let bob_file = bob_lib.join("shared.flac");
        std::fs::write(&alice_file, &bytes).unwrap();
        std::fs::hard_link(&alice_file, &bob_file).unwrap();
        assert_eq!(std::fs::symlink_metadata(&alice_file).unwrap().nlink(), 2);

        let db = test_db::migrated().await;
        let (_batch_id, item_id) = seed_needs_decision_item(&db, &alice_lib, &alice_file).await;

        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));

        let detail = resolve_item_in(
            Arc::new(LibraryImportCoordinator::default()),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_id,
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Burial".into(),
                title: "Archangel".into(),
                album: Some("Untrue".into()),
                album_artist: None,
                year: None,
            })),
        )
        .await
        .unwrap();

        assert_eq!(detail.batch.imported_units, 1);
        assert_eq!(detail.batch.needs_decision_units, 0);
        assert_eq!(detail.items[0].status, LibraryImportItemStatus::Imported);

        // CoW broke the hardlink: Bob's copy has untouched original bytes and a distinct inode.
        assert_eq!(std::fs::symlink_metadata(&alice_file).unwrap().nlink(), 1);
        assert_eq!(std::fs::symlink_metadata(&bob_file).unwrap().nlink(), 1);
        assert_ne!(
            std::fs::symlink_metadata(&alice_file).unwrap().ino(),
            std::fs::symlink_metadata(&bob_file).unwrap().ino()
        );
        assert_eq!(std::fs::read(&bob_file).unwrap(), bytes);
        assert_ne!(std::fs::read(&alice_file).unwrap(), bytes);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn refused_tag_import_restores_file_and_original_hardlink() {
        use std::os::unix::fs::MetadataExt;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let lib = root.join("music");
        std::fs::create_dir(&lib).unwrap();
        let file = lib.join("track.flac");
        let shared = root.join("shared.flac");
        let bytes = minimal_flac();
        std::fs::write(&file, &bytes).unwrap();
        std::fs::hard_link(&file, &shared).unwrap();

        let db = test_db::migrated().await;
        let (_, item) = seed_needs_decision_item(&db, &lib, &file).await;
        let stub = Arc::new(StubImporter::new());
        stub.script(soulbeet::ImportResult::refused("Unavailable".into()));
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let detail = resolve_item_in(
            Arc::new(LibraryImportCoordinator::default()),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item,
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Burial".into(),
                title: "Archangel".into(),
                album: None,
                album_artist: None,
                year: None,
            })),
        )
        .await
        .unwrap();

        assert_eq!(stub.choices(), vec![DriverChoice::AsIs]);
        assert_eq!(detail.items[0].status, LibraryImportItemStatus::Failed);
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(
            file.metadata().unwrap().ino(),
            shared.metadata().unwrap().ino()
        );
        assert_eq!(lib.read_dir().unwrap().count(), 1);
    }

    #[tokio::test]
    async fn early_album_write_failure_updates_only_the_restored_identity() {
        use crate::core::tracks::cow::FolderMutationLocks;

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let files = [root.join("01.flac"), root.join("02.flac")];
        let bytes = minimal_flac();
        for path in &files {
            std::fs::write(path, &bytes).unwrap();
        }
        let mut manifest = manifest_for(&files);
        let scanned = manifest.clone();
        // A different, readable track arrives after validation. The first
        // write succeeds before we detect the replacement on the second.
        let saved = root.join("saved");
        std::fs::rename(&files[1], &saved).unwrap();
        std::fs::write(&files[1], &bytes).unwrap();
        let replacement = FileId::of(&files[1].metadata().unwrap());
        let overrides = AsIsTagOverrides {
            artist: "Burial".into(),
            title: String::new(),
            album: Some("Untrue".into()),
            album_artist: None,
            year: None,
        };
        let locks = FolderMutationLocks::new();
        assert!(stamp_in_place_tags_with_cow(
            locks.write(&root).await,
            &mut manifest,
            ImportMode::Album,
            &overrides,
        )
        .await
        .is_err());
        assert_eq!(std::fs::read(&files[0]).unwrap(), bytes);
        assert_ne!(manifest[0].identity, scanned[0].identity);
        assert_eq!(
            manifest[0].identity,
            FileId::of(&files[0].metadata().unwrap())
        );
        assert_eq!(manifest[1].identity, scanned[1].identity);
        assert_eq!(FileId::of(&files[1].metadata().unwrap()), replacement);
        assert_ne!(manifest[1].identity, replacement);

        std::fs::rename(&saved, &files[1]).unwrap();
        let edits = stamp_in_place_tags_with_cow(
            locks.write(&root).await,
            &mut manifest,
            ImportMode::Album,
            &overrides,
        )
        .await
        .unwrap();
        drop(edits);
        assert_eq!(root.read_dir().unwrap().count(), 2);
    }

    #[tokio::test]
    async fn cancelled_and_partial_album_edits_restore_unaccepted_files() {
        use crate::core::tracks::cow::FolderMutationLocks;
        use soulbeet::tags::{read_tags, write_tags, WantedTags};

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let files = [root.join("01.flac"), root.join("02.flac")];
        let original = WantedTags {
            title: "Dawn".into(),
            artist: "Guest".into(),
            album: "Old album".into(),
            album_artist: "Original credit".into(),
            date: Some("2004-01-03".into()),
            track_no: Some(7),
            track_total: Some(14),
            disc_no: Some(2),
            disc_total: Some(3),
            ..Default::default()
        };
        for path in &files {
            std::fs::write(path, minimal_flac()).unwrap();
            write_tags(path, &original).unwrap();
        }
        let before = std::fs::read(&files[0]).unwrap();
        let mut expected = read_tags(&files[0]).unwrap();
        let overrides = AsIsTagOverrides {
            artist: "Various Artists".into(),
            title: String::new(),
            album: Some("New album".into()),
            album_artist: None,
            year: None,
        };
        let locks = FolderMutationLocks::new();
        let edits = stamp_in_place_tags_with_cow(
            locks.write(&root).await,
            &mut manifest_for(&files),
            ImportMode::Album,
            &overrides,
        )
        .await
        .unwrap();
        assert_ne!(std::fs::read(&files[0]).unwrap(), before);
        drop(edits);
        for path in &files {
            assert_eq!(std::fs::read(path).unwrap(), before);
        }
        assert_eq!(root.read_dir().unwrap().count(), 2);

        let edits = stamp_in_place_tags_with_cow(
            locks.write(&root).await,
            &mut manifest_for(&files),
            ImportMode::Album,
            &overrides,
        )
        .await
        .unwrap();
        let mut result = imported();
        result.tasks.total = 2;
        result.imported_source_paths.push(files[0].clone());
        result.skipped_source_paths.push(files[1].clone());
        let remaining = remaining_files(&result, &files, &files);
        edits
            .finish(&locks, &root, &result.outcome, &remaining)
            .await
            .unwrap();

        expected.album = overrides.album;
        assert_eq!(read_tags(&files[0]).unwrap(), expected);
        assert_eq!(std::fs::read(&files[1]).unwrap(), before);
        assert_eq!(root.read_dir().unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_as_is_with_tags_refuses_symlinks_and_outside_paths_and_dismiss_keeps_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let outside = root.join("outside");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&outside).unwrap();

        let bytes = minimal_flac();
        let secret = outside.join("secret.flac");
        std::fs::write(&secret, &bytes).unwrap();
        let symlink_path = alice_lib.join("escape.flac");
        std::os::unix::fs::symlink(&secret, &symlink_path).unwrap();

        let db = test_db::migrated().await;
        let (_b1, item_symlink) = seed_needs_decision_item(&db, &alice_lib, &symlink_path).await;
        let (_b2, item_outside) = seed_needs_decision_item(&db, &alice_lib, &secret).await;

        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let action = LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(
            AsIsTagOverrides {
                artist: "Artist".into(),
                title: "Title".into(),
                album: None,
                album_artist: None,
                year: None,
            },
        ));

        let err1 = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_symlink,
            action.clone(),
        )
        .await
        .unwrap_err();
        assert_eq!(err1.code, FailureCode::InvalidInput);

        let err2 = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_outside,
            action,
        )
        .await
        .unwrap_err();
        assert_eq!(err2.code, FailureCode::InvalidInput);
        assert_eq!(std::fs::read(&secret).unwrap(), bytes);

        // Dismiss marks item Dismissed and NEVER deletes the file
        let real_file = alice_lib.join("keep_me.flac");
        std::fs::write(&real_file, &bytes).unwrap();
        let (_b3, item_keep) = seed_needs_decision_item(&db, &alice_lib, &real_file).await;
        let dismissed = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_keep,
            LibraryImportResolveAction::Dismiss,
        )
        .await
        .unwrap();
        assert_eq!(dismissed.items[0].status, LibraryImportItemStatus::Dismissed);
        assert_eq!(dismissed.batch.needs_decision_units, 0);
        assert!(real_file.exists());
    }

    #[tokio::test]
    async fn resolve_external_as_is_with_tags_stages_copy_and_leaves_source_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let external = root.join("music/incoming");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&external).unwrap();

        let original_bytes = minimal_flac();
        let external_file = external.join("untagged.flac");
        std::fs::write(&external_file, &original_bytes).unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
            .bind(alice_lib.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();

        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-ext".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: external.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagAndOrganize,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-ext".into(),
                seq: 0,
                source_path: external_file.to_string_lossy().into_owned(),
                display_name: "untagged.flac".into(),
                is_album_dir: false,
                audio_files: vec![external_file.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        update_item_result_in(
            &db,
            "b-ext",
            "i-ext",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            None,
        )
        .await
        .unwrap();

        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let detail = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-ext",
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Four Tet".into(),
                title: "Two Thousand and Seventeen".into(),
                album: Some("New Energy".into()),
                album_artist: None,
                year: None,
            })),
        )
        .await
        .unwrap();

        assert_eq!(detail.items[0].status, LibraryImportItemStatus::Imported);
        // Original external source file is 100% byte-for-byte untouched!
        assert_eq!(std::fs::read(&external_file).unwrap(), original_bytes);
        // Beets was called with CopyOnly from a temporary staged copy, which has now been cleaned up.
        assert_eq!(stub.placements(), vec![ImportPlacement::CopyOnly]);
        let seen = stub.seen();
        assert_eq!(seen.len(), 1);
        let staged_source = &seen[0].0[0];
        assert_ne!(staged_source, &external_file);
        assert_eq!(
            staged_source.file_name().and_then(|n| n.to_str()),
            Some("untagged.flac")
        );
        assert!(!staged_source.exists());
        assert!(!staged_source.parent().unwrap().exists());
    }

    #[tokio::test]
    async fn resolve_cas_blocks_concurrent_calls_and_detached_task_completes_on_caller_drop() {
        use crate::models::library_import::get_item_in;
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        std::fs::create_dir_all(&alice_lib).unwrap();
        let track = alice_lib.join("song.flac");
        std::fs::write(&track, minimal_flac()).unwrap();

        let db = test_db::migrated().await;
        let (_batch_id, item_id) = seed_needs_decision_item(&db, &alice_lib, &track).await;

        let stub = Arc::new(StubImporter::new().held());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        // Start a resolve call and drop its outer future as soon as beets is invoked
        // (simulating an HTTP client disconnect / reverse proxy timeout).
        let db_first = db.clone();
        let queue_first = queue.clone();
        let coord_first = coord.clone();
        let item_first = item_id.clone();
        let caller_handle = tokio::spawn(async move {
            resolve_item_in(
                coord_first,
                &db_first,
                &queue_first,
                test_navidrome(),
                &alice_ctx(),
                &item_first,
                LibraryImportResolveAction::Choose(ImportChoice::AsIs),
            )
            .await
        });

        tokio::time::timeout(Duration::from_secs(5), async {
            while stub.active() == 0 {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("resolve did not enter importer");

        // While item is claimed (`importing`), concurrent Choose and Dismiss both fail with WrongJobState.
        let err_choose = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_id,
            LibraryImportResolveAction::Choose(ImportChoice::AsIs),
        )
        .await
        .unwrap_err();
        assert_eq!(err_choose.code, FailureCode::WrongJobState);

        let err_dismiss = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &item_id,
            LibraryImportResolveAction::Dismiss,
        )
        .await
        .unwrap_err();
        assert_eq!(err_dismiss.code, FailureCode::WrongJobState);

        // Abort the caller future (disconnect) before releasing the importer.
        caller_handle.abort();
        let _ = caller_handle.await;

        // Release the held importer: the detached task MUST finish and persist `imported`.
        stub.release(1);
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let it = get_item_in(&db, &item_id).await.unwrap().unwrap();
                if it.status == LibraryImportItemStatus::Imported {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("detached resolve task did not complete after caller disconnect");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resolve_rejects_candidate_and_mbid_on_register_as_is_and_symlinks_in_album_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let outside = root.join("outside");
        let bad_album = alice_lib.join("Artist/BadAlbum");
        for p in [&alice_lib, &outside, &bad_album] {
            std::fs::create_dir_all(p).unwrap();
        }
        let secret = outside.join("secret.flac");
        std::fs::write(&secret, minimal_flac()).unwrap();
        std::fs::write(bad_album.join("01.flac"), minimal_flac()).unwrap();
        std::os::unix::fs::symlink(&secret, bad_album.join("02.flac")).unwrap();
        let reg_file = alice_lib.join("reg.flac");
        std::fs::write(&reg_file, minimal_flac()).unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
            .bind(alice_lib.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();

        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-reg".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::RegisterAsIs,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-reg".into(),
                seq: 0,
                source_path: reg_file.to_string_lossy().into_owned(),
                display_name: "reg.flac".into(),
                is_album_dir: false,
                audio_files: vec![reg_file.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        let choices = track_choices(vec![candidate("MusicBrainz", "rec-1")]);
        update_item_result_in(
            &db,
            "b-reg",
            "i-reg",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            Some(&choices),
        )
        .await
        .unwrap();

        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-alb".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-alb".into(),
                seq: 0,
                source_path: bad_album.to_string_lossy().into_owned(),
                display_name: "Artist/BadAlbum".into(),
                is_album_dir: true,
                audio_files: vec![bad_album.join("01.flac")],
            }],
        )
        .await
        .unwrap();
        update_item_result_in(
            &db,
            "b-alb",
            "i-alb",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            None,
        )
        .await
        .unwrap();

        let stub = Arc::new(StubImporter::new());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let err_cand = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-reg",
            LibraryImportResolveAction::Choose(ImportChoice::Candidate {
                data_source: "MusicBrainz".into(),
                id: "rec-1".into(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(err_cand.code, FailureCode::InvalidInput);

        let err_mbid = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-reg",
            LibraryImportResolveAction::Choose(ImportChoice::MusicBrainz(
                "0a2f7e4b-6c1d-4e8a-9b3f-5d7c1e2a4b6c".into(),
            )),
        )
        .await
        .unwrap_err();
        assert_eq!(err_mbid.code, FailureCode::InvalidInput);

        let err_symlink_alb = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-alb",
            LibraryImportResolveAction::Choose(ImportChoice::AsIs),
        )
        .await
        .unwrap_err();
        assert_eq!(err_symlink_alb.code, FailureCode::InvalidInput);
        assert_eq!(stub.calls(), 0);
    }

    #[test]
    fn resolve_choice_register_as_is_with_as_singletons_returns_driver_as_is() {
        let album_item = LibraryImportItem {
            id: "i-alb".into(),
            batch_id: "b-reg".into(),
            seq: 0,
            source_path: "/music/alice/Album".into(),
            display_name: "Album".into(),
            is_album_dir: true,
            file_count: 2,
            status: LibraryImportItemStatus::NeedsDecision,
            skip_kind: Some("no_match".into()),
            failure: None,
            choices: None,
            updated_at: String::new(),
        };
        let (driver, overrides) = resolve_choice(
            &ImportChoice::AsSingletons,
            LibraryImportMode::RegisterAsIs,
            &album_item,
            ImportMode::Singleton,
        )
        .unwrap();
        assert_eq!(driver, DriverChoice::AsIs);
        assert!(overrides.is_none());

        let (tag_driver, _) = resolve_choice(
            &ImportChoice::AsSingletons,
            LibraryImportMode::TagAndOrganize,
            &album_item,
            ImportMode::Singleton,
        )
        .unwrap();
        assert_eq!(tag_driver, DriverChoice::Auto);
    }

    #[tokio::test]
    async fn manual_album_tags_only_touch_the_scanned_files() {
        use crate::core::library_import::runner::start_batch_in;
        use crate::import_queue::test_support::no_match;
        use crate::models::library_import::{get_batch_in, list_items_for_batch_in};
        use sha2::{Digest, Sha256};
        use std::time::Duration;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let lib = root.join("alice");
        let album = lib.join("Artist/Album");
        std::fs::create_dir_all(album.join(".backup")).unwrap();
        let first = album.join("01 Dawn.flac");
        let second = album.join("02 Dusk.flac");
        let hidden = album.join(".backup/03 Spare.flac");
        let late = album.join("04 Late.flac");
        let original = minimal_flac();
        let hash = Sha256::digest(&original);
        for file in [&first, &second, &hidden] {
            std::fs::write(file, &original).unwrap();
        }

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db).await.unwrap();
        sqlx::query("INSERT INTO folder_roots (path) VALUES (?)")
            .bind(root.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)",
        )
        .bind(lib.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();
        let stub = Arc::new(StubImporter::new());
        stub.script(no_match(0));
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let batch = start_batch_in(
            coord.clone(),
            &db,
            queue.clone(),
            test_navidrome(),
            &alice_ctx(),
            None,
            LibraryImportMode::TagInPlace,
            LibraryImportOrigin::Ui,
        )
        .await
        .unwrap();
        assert_eq!((batch.total_units, batch.total_files), (1, 2));
        tokio::time::timeout(Duration::from_secs(5), async {
            while get_batch_in(&db, &batch.id).await.unwrap().unwrap().status
                != LibraryImportBatchStatus::Completed
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap();
        let (items, _) = list_items_for_batch_in(&db, &batch.id, None, 10, 0)
            .await
            .unwrap();
        assert_eq!(items[0].status, LibraryImportItemStatus::NeedsDecision);
        std::fs::write(&late, &original).unwrap();
        let action =
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Four Tet".into(),
                title: String::new(),
                album: Some("Parallel".into()),
                album_artist: None,
                year: Some("2020".into()),
            }));
        // A missing approved song cannot be replaced with a new arrival.
        let held = root.join("original.flac");
        std::fs::rename(&second, &held).unwrap();
        assert!(resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &items[0].id,
            action.clone(),
        )
        .await
        .is_err_and(|failure| failure.code == FailureCode::SourceFileChanged));
        assert_eq!(stub.calls(), 1);
        assert_eq!(Sha256::digest(std::fs::read(&first).unwrap()), hash);
        // Even a regular file of the same size at the same path is a replacement.
        std::fs::write(&second, &original).unwrap();
        assert!(resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &items[0].id,
            action.clone(),
        )
        .await
        .is_err_and(|failure| failure.code == FailureCode::SourceFileChanged));
        assert_eq!(stub.calls(), 1);
        // The folder is still there, but none of its songs.
        let aside = root.join("dawn.flac");
        std::fs::rename(&first, &aside).unwrap();
        std::fs::remove_file(&second).unwrap();
        assert!(resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &items[0].id,
            action.clone(),
        )
        .await
        .is_err_and(|failure| failure.code == FailureCode::ImportFilesGone));
        assert_eq!(stub.calls(), 1);
        std::fs::rename(aside, &first).unwrap();
        std::fs::rename(held, &second).unwrap();
        let detail = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            &items[0].id,
            action,
        )
        .await
        .unwrap();
        assert_eq!(detail.items[0].status, LibraryImportItemStatus::Imported);
        assert_eq!(stub.calls(), 2);
        for (sources, _) in stub.seen() {
            assert_eq!(sources, vec![first.clone(), second.clone()]);
        }
        for file in [&first, &second] {
            assert_ne!(Sha256::digest(std::fs::read(file).unwrap()), hash);
            let tags = soulbeet::tags::read_tags(file).unwrap();
            assert_eq!(tags.album.as_deref(), Some("Parallel"));
            assert_eq!(tags.track_total, Some(2));
        }
        for file in [&hidden, &late] {
            assert_eq!(Sha256::digest(std::fs::read(file).unwrap()), hash);
        }
    }

    #[tokio::test]
    async fn resolve_album_and_singleton_as_is_with_tags_respects_year_album_artist_and_external_isolation()
    {
        use soulbeet::tags::read_tags;

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let ext_album = root.join("external/DoubleAlbum");
        let ext_cd1 = ext_album.join("CD1");
        let ext_cd2 = ext_album.join("CD2");
        std::fs::create_dir_all(&alice_lib).unwrap();
        std::fs::create_dir_all(&ext_cd1).unwrap();
        std::fs::create_dir_all(&ext_cd2).unwrap();

        let orig = minimal_flac();
        let ext_t1 = ext_cd1.join("01 - Dawn.flac");
        let ext_t2 = ext_cd2.join("01 - Dusk.flac");
        std::fs::write(&ext_t1, &orig).unwrap();
        std::fs::write(&ext_t2, &orig).unwrap();

        let in_place_track = alice_lib.join("single.flac");
        std::fs::write(&in_place_track, &orig).unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
            .bind(alice_lib.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();

        // 1. External album AsIsWithTags stages & tags copy without mutating external files.
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-ext-alb".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: root.join("external").to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagAndOrganize,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 2,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-ext-alb".into(),
                seq: 0,
                source_path: ext_album.to_string_lossy().into_owned(),
                display_name: "DoubleAlbum".into(),
                is_album_dir: true,
                audio_files: vec![ext_t1.clone(), ext_t2.clone()],
            }],
        )
        .await
        .unwrap();
        update_item_result_in(
            &db,
            "b-ext-alb",
            "i-ext-alb",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            None,
        )
        .await
        .unwrap();

        // 2. In-place singleton AsIsWithTags writes year + album_artist.
        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-in-single".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagInPlace,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-in-single".into(),
                seq: 0,
                source_path: in_place_track.to_string_lossy().into_owned(),
                display_name: "single.flac".into(),
                is_album_dir: false,
                audio_files: vec![in_place_track.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        update_item_result_in(
            &db,
            "b-in-single",
            "i-in-single",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            None,
        )
        .await
        .unwrap();

        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        let detail_alb = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-ext-alb",
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Four Tet".into(),
                title: String::new(),
                album: Some("Parallel".into()),
                album_artist: Some("Kieran Hebden".into()),
                year: Some("2020".into()),
            })),
        )
        .await
        .unwrap();
        assert_eq!(detail_alb.items[0].status, LibraryImportItemStatus::Imported);
        assert_eq!(std::fs::read(&ext_t1).unwrap(), orig);
        assert_eq!(std::fs::read(&ext_t2).unwrap(), orig);
        assert_eq!(stub.choices()[0], DriverChoice::AsIs);
        assert_eq!(stub.placements()[0], ImportPlacement::CopyOnly);

        let detail_single = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-in-single",
            LibraryImportResolveAction::Choose(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Four Tet".into(),
                title: "Baby".into(),
                album: Some("Sixteen Oceans".into()),
                album_artist: Some("Kieran Hebden".into()),
                year: Some("2020".into()),
            })),
        )
        .await
        .unwrap();
        assert_eq!(detail_single.items[0].status, LibraryImportItemStatus::Imported);
        let written = read_tags(&in_place_track).unwrap();
        assert_eq!(written.artist.as_deref(), Some("Four Tet"));
        assert_eq!(written.title.as_deref(), Some("Baby"));
        assert_eq!(written.album.as_deref(), Some("Sixteen Oceans"));
        assert_eq!(written.album_artist.as_deref(), Some("Kieran Hebden"));
        assert_eq!(written.date.as_deref(), Some("2020"));
    }

    #[tokio::test]
    async fn resolve_in_place_tag_and_organize_preserves_navidrome_annotations() {
        use crate::test_navidrome::NavidromeStub;
        use soulbeet::{ImportResult, ImportedItem, TaskCount};

        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        let new_dir = alice_lib.join("Artist/Album");
        std::fs::create_dir_all(&new_dir).unwrap();

        let old_file = alice_lib.join("needs_decision_song.flac");
        let new_file = new_dir.join("01 Clean Title.flac");
        let flac_bytes = minimal_flac();
        let flac_size = flac_bytes.len();
        std::fs::write(&old_file, &flac_bytes).unwrap();
        std::fs::write(&new_file, &flac_bytes).unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash, role) VALUES ('alice', 'alice', 'x', 'user')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)")
            .bind(alice_lib.to_str().unwrap())
            .execute(&db)
            .await
            .unwrap();

        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-in-place-org".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::TagAndOrganize,
                status: LibraryImportBatchStatus::Completed,
                total_units: 1,
                total_files: 1,
                already_indexed_files: 0,
                origin: LibraryImportOrigin::Ui,
            },
            &[NewLibraryImportItem {
                id: "i-in-place-org".into(),
                seq: 0,
                source_path: old_file.to_string_lossy().into_owned(),
                display_name: "needs_decision_song.flac".into(),
                is_album_dir: false,
                audio_files: vec![old_file.to_path_buf()],
            }],
        )
        .await
        .unwrap();
        let choices = track_choices(vec![candidate("MusicBrainz", "rec-1")]);
        update_item_result_in(
            &db,
            "b-in-place-org",
            "i-in-place-org",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            Some(&choices),
        )
        .await
        .unwrap();

        let navi = NavidromeStub::start();
        navi.answer(
            "/rest/getUser",
            &[r#"{"subsonic-response":{"status":"ok","version":"1.16.1","user":{"username":"alice","adminRole":true}}}"#],
        );
        navi.answer(
            "/rest/getScanStatus",
            &[
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:00:00Z"}}}"#,
                r#"{"subsonic-response":{"status":"ok","version":"1.16.1","scanStatus":{"scanning":false,"count":1,"lastScan":"2026-11-14T21:05:00Z"}}}"#,
            ],
        );
        let before_songs = serde_json::json!([{
            "id": "old-manual-id",
            "title": "Messy Manual",
            "artist": "Old Artist",
            "album": "Old Album",
            "albumArtist": "Old Artist",
            "path": "needs_decision_song.flac",
            "size": flac_size,
            "libraryId": 2,
            "libraryPath": alice_lib.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z",
            "rating": 4,
            "starred": true
        }])
        .to_string();
        let after_songs = serde_json::json!([{
            "id": "new-manual-id",
            "title": "Clean Title",
            "artist": "Artist",
            "album": "Album",
            "albumArtist": "Artist",
            "path": "Artist/Album/01 Clean Title.flac",
            "size": flac_size,
            "libraryId": 2,
            "libraryPath": alice_lib.to_string_lossy(),
            "missing": false,
            "updatedAt": "2026-11-14T21:05:00Z",
            "rating": 0,
            "starred": false
        }])
        .to_string();
        navi.header("/api/song", "X-Total-Count", "1");
        navi.answer("/api/song", &[&before_songs, &after_songs]);
        navi.answer(
            "/api/playlist",
            &[r#"[{"id":"pl-manual","name":"Manual Favs","ownerName":"alice","public":false,"rules":null}]"#],
        );
        navi.answer(
            "/api/playlist/pl-manual",
            &[r#"{"id":"pl-manual","name":"Manual Favs","ownerName":"alice","songCount":1}"#],
        );
        let pl_tracks = serde_json::json!([{
            "id": "1",
            "playlistId": "pl-manual",
            "mediaFileId": "old-manual-id",
            "title": "Messy Manual",
            "artist": "Old Artist",
            "album": "Old Album",
            "albumArtist": "Old Artist",
            "path": "needs_decision_song.flac",
            "size": flac_size,
            "libraryId": 2,
            "libraryPath": "",
            "missing": false,
            "updatedAt": "2026-11-14T21:00:00Z"
        }])
        .to_string();
        navi.answer("/api/playlist/pl-manual/tracks", &[&pl_tracks, &pl_tracks]);

        let stub = Arc::new(StubImporter::new());
        stub.script(ImportResult {
            outcome: ImportOutcome::Imported {
                untagged: false,
                warnings: vec![],
                items: vec![ImportedItem {
                    path: PathBuf::from("Artist/Album/01 Clean Title.flac"),
                    recording_mbid: None,
                    artist: "Artist".into(),
                    title: "Clean Title".into(),
                    album: "Album".into(),
                    beets_id: Some(42),
                    release_mbid: None,
                    match_per_mille: Some(990),
                }],
                failure: None,
            },
            output_tail: "imported".into(),
            tasks: TaskCount {
                imported: 1,
                total: 1,
            },
            choices: None,
            user_action: None,
            removals: vec![],
            files: vec![],
            imported_source_paths: vec![old_file.clone()],
            skipped_source_paths: vec![],
        });
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());
        let navidrome: Arc<dyn NavidromeOf> = Arc::new(NavidromeFor(Ok(navi.client())));

        let detail = resolve_item_in(
            coord,
            &db,
            &queue,
            navidrome,
            &alice_ctx(),
            "i-in-place-org",
            LibraryImportResolveAction::Choose(ImportChoice::Candidate {
                data_source: "MusicBrainz".into(),
                id: "rec-1".into(),
            }),
        )
        .await
        .unwrap();

        assert_eq!(detail.items[0].status, LibraryImportItemStatus::Imported);
        assert_eq!(stub.placements(), vec![ImportPlacement::MoveInPlace]);

        let ratings = navi.posted("/rest/setRating");
        assert!(
            ratings
                .iter()
                .any(|b| b.contains("id=new-manual-id") && b.contains("rating=4")),
            "expected restored rating on new-manual-id, got {ratings:?}"
        );
        let stars = navi.posted("/rest/star");
        assert!(
            stars.iter().any(|b| b.contains("id=new-manual-id")),
            "expected restored star on new-manual-id, got {stars:?}"
        );
        let updates = navi.posted("/rest/updatePlaylist");
        assert!(
            updates.iter().any(|b| {
                b.contains("playlistId=pl-manual") && b.contains("songIdToAdd=new-manual-id")
            }),
            "expected restored playlist entry in pl-manual, got {updates:?}"
        );
    }

    #[tokio::test]
    async fn resolve_enrich_in_place_uses_rematch_and_dismiss_keeps_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(dir.path()).unwrap();
        let alice_lib = root.join("music/alice");
        std::fs::create_dir_all(&alice_lib).unwrap();
        let track1 = alice_lib.join("01.flac");
        let track2 = alice_lib.join("02.flac");
        std::fs::write(&track1, b"audio-1").unwrap();
        std::fs::write(&track2, b"audio-2").unwrap();

        let db = test_db::migrated().await;
        sqlx::query("INSERT INTO users (id, username, password_hash) VALUES ('alice', 'alice', 'x')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO folders (id, user_id, name, path) VALUES ('f-alice', 'alice', 'Music', ?)",
        )
        .bind(alice_lib.to_str().unwrap())
        .execute(&db)
        .await
        .unwrap();

        create_batch_with_items_in(
            &db,
            &NewLibraryImportBatch {
                id: "b-enrich".into(),
                user_id: "alice".into(),
                target_folder_id: "f-alice".into(),
                target_path: alice_lib.to_string_lossy().into_owned(),
                source_path: alice_lib.to_string_lossy().into_owned(),
                mode: LibraryImportMode::EnrichInPlace,
                status: LibraryImportBatchStatus::Completed,
                total_units: 2,
                total_files: 2,
                already_indexed_files: 2,
                origin: LibraryImportOrigin::Ui,
            },
            &[
                NewLibraryImportItem {
                    id: "i-pick".into(),
                    seq: 0,
                    source_path: track1.to_string_lossy().into_owned(),
                    display_name: "01.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![track1.to_path_buf()],
                },
                NewLibraryImportItem {
                    id: "i-dismiss".into(),
                    seq: 1,
                    source_path: track2.to_string_lossy().into_owned(),
                    display_name: "02.flac".into(),
                    is_album_dir: false,
                    audio_files: vec![track2.to_path_buf()],
                },
            ],
        )
        .await
        .unwrap();

        let choices = track_choices(vec![candidate("MusicBrainz", "rec-123")]);
        update_item_result_in(
            &db,
            "b-enrich",
            "i-pick",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            Some(&choices),
        )
        .await
        .unwrap();
        update_item_result_in(
            &db,
            "b-enrich",
            "i-dismiss",
            LibraryImportItemStatus::NeedsDecision,
            Some("no_match"),
            None,
            Some(&choices),
        )
        .await
        .unwrap();

        let stub = Arc::new(StubImporter::new());
        stub.script(imported());
        let queue = ImportQueue::new(RecordingDeps::new(stub.clone()));
        let coord = Arc::new(LibraryImportCoordinator::default());

        // Pick candidate -> must dispatch via rematch_in_place (not import_in_place, never forget).
        let picked = resolve_item_in(
            coord.clone(),
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-pick",
            LibraryImportResolveAction::Choose(ImportChoice::Candidate {
                data_source: "MusicBrainz".into(),
                id: "rec-123".into(),
            }),
        )
        .await
        .unwrap();
        assert_eq!(picked.batch.imported_units, 1);
        assert_eq!(stub.rematches().len(), 1);
        assert_eq!(stub.rematches()[0].1, vec![track1.clone()]);
        assert!(!stub.rematches()[0].2);
        assert!(stub.forgets().is_empty());

        // Dismiss -> leaves file completely untouched on disk.
        let dismissed = resolve_item_in(
            coord,
            &db,
            &queue,
            test_navidrome(),
            &alice_ctx(),
            "i-dismiss",
            LibraryImportResolveAction::Dismiss,
        )
        .await
        .unwrap();
        assert_eq!(dismissed.batch.needs_decision_units, 0);
        assert!(track2.exists(), "Dismiss must never delete audio files");
        assert!(stub.forgets().is_empty());
    }

    #[test]
    fn temp_staging_dir_canonicalizes_symlinked_parent() {
        let root = tempfile::tempdir().unwrap();
        let real_tmp = root.path().join("real_tmp");
        std::fs::create_dir_all(&real_tmp).unwrap();
        let linked_tmp = root.path().join("linked_tmp");
        std::os::unix::fs::symlink(&real_tmp, &linked_tmp).unwrap();

        let staging = TempStagingDir::create_in(&linked_tmp).unwrap();
        let canonical = std::fs::canonicalize(staging.path()).unwrap();
        assert_eq!(staging.path(), canonical.as_path());
        assert!(staging.path().starts_with(std::fs::canonicalize(&real_tmp).unwrap()));

        let created = staging.path().to_path_buf();
        drop(staging);
        assert!(!created.exists());
    }
}
