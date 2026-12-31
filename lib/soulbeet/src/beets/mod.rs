mod classify;
mod library;
mod overlay;
mod probe;
mod report;
mod runner;

pub use probe::{python_from_shebang, resolve_on_path};
pub use runner::{run_beet, RunEnd, RunLimits, RunOutcome, RunSpec, Stream};

use crate::audio::count_audio_files;
use crate::{
    BeetsTrackInfo, DriverChoice, DuplicateRun, FailKind, ForgetOutcome, ImportMode, ImportOutcome,
    ImportPlacement, ImportResult, MusicImporter, PruneOutcome, RegisterDuplicates,
    RegisterOutcome, Relocation, TagEdits,
};
use classify::{parse_run_log, Classifier, RunLogAction};
use overlay::{OverlayCache, OverlayError, OverlayFile, ResolvedConfig};
use probe::{assess, fingerprint, run_probe, Fingerprint, ProbeFailure, ProbeReport};
use report::Report;
pub use report::{
    collect_skipped_choices, duplicate_note, is_partial_import, DuplicateNote, TaskChoices,
};
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage, UserAction, UserActionCode};
use shared::system::ImporterHealth;
use std::ffi::OsString;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::{info, warn};

const IMPORT_PY: &str = include_str!("import.py");

/// Why a run that needs the Python of beet cannot start.
const NO_PYTHON: &str = "Cannot determine the Python that runs beet. Set BEETS_PYTHON.";

/// Where beets is and how to run it. Resolved once at startup.
#[derive(Debug, Clone)]
pub struct BeetsSettings {
    /// The `-c` config file.
    pub config: PathBuf,
    /// Optional overlay YAML merged on top of `config` (`BEETS_CONFIG_OVERLAY`).
    pub config_overlay: Option<PathBuf>,
    /// The `beet` executable.
    pub beet: PathBuf,
    /// The interpreter that runs `beet`, for the config check and imports.
    pub python: Option<PathBuf>,
    /// The folder that holds each music folder's library database, on the
    /// disk of Soulbeet's own data rather than with the music
    /// (`library::library_folder`).
    pub libraries: PathBuf,
    pub limits: RunLimits,
    /// Where imports ask in place of musicbrainz.org (`musicbrainz::lookups`).
    pub musicbrainz: Option<SocketAddr>,
}

#[derive(Default)]
struct HealthState {
    health: ImporterHealth,
    /// The last report the probe produced, kept through later failed checks.
    report: Option<ProbeReport>,
    /// None until the first check finished.
    fingerprint: Option<Fingerprint>,
    /// Bumped by every finished check.
    generation: u64,
    /// When the last check timed out. None if it finished.
    timed_out_at: Option<Instant>,
    /// Number of consecutive timeouts; resets to 0 on any completed check.
    consecutive_timeouts: u32,
}

/// A timed-out check says nothing about the config, so it is repeated even
/// when no file changed. Cold-start timeouts retry quickly once the OS page
/// cache is warm, then back off exponentially up to 5 minutes so a genuinely
/// wedged plugin does not churn subprocesses.
const TIMEOUT_RECHECK_INITIAL: Duration = Duration::from_secs(30);
const TIMEOUT_RECHECK_MAX: Duration = Duration::from_secs(5 * 60);

fn timeout_recheck_delay(consecutive_timeouts: u32) -> Duration {
    let shift = consecutive_timeouts.saturating_sub(1).min(4);
    let secs = TIMEOUT_RECHECK_INITIAL
        .as_secs()
        .saturating_mul(1u64 << shift);
    Duration::from_secs(secs).min(TIMEOUT_RECHECK_MAX)
}

struct ResolvedSettings {
    settings: BeetsSettings,
    _overlay_guard: Option<std::sync::Arc<OverlayFile>>,
}

impl std::ops::Deref for ResolvedSettings {
    type Target = BeetsSettings;

    fn deref(&self) -> &Self::Target {
        &self.settings
    }
}

pub struct BeetsImporter {
    settings: BeetsSettings,
    overlay: OverlayCache,
    state: std::sync::Mutex<HealthState>,
    /// Held for the whole of a config check, so only one runs at a time.
    refresh_gate: tokio::sync::Mutex<()>,
}

impl BeetsImporter {
    pub fn new(settings: BeetsSettings) -> Self {
        BeetsImporter {
            settings,
            overlay: OverlayCache::new(),
            state: Default::default(),
            refresh_gate: Default::default(),
        }
    }

    async fn resolve_config(&self) -> Result<ResolvedConfig, OverlayError> {
        match self.settings.config_overlay.as_deref() {
            Some(overlay) => {
                self.overlay
                    .resolve(&self.settings.config, overlay, self.settings.python.as_deref())
                    .await
            }
            None => Ok(ResolvedConfig::direct(self.settings.config.clone())),
        }
    }

    async fn resolved_settings(&self) -> Result<ResolvedSettings, String> {
        let (effective, guard) = self
            .resolve_config()
            .await
            .map_err(|e| e.message())?
            .into_parts();
        let mut resolved = self.settings.clone();
        resolved.config = effective;
        resolved.config_overlay = None;
        Ok(ResolvedSettings {
            settings: resolved,
            _overlay_guard: guard,
        })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, HealthState> {
        // The state stays consistent even if a holder panicked: every write is
        // a plain field assignment.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// One import run, before `with_own_action`.
    async fn run_import(
        &self,
        sources: &[&Path],
        target: &Path,
        mode: ImportMode,
        choice: &DriverChoice,
        duplicates: DuplicateRun,
        placement: ImportPlacement,
    ) -> ImportResult {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let s = &s;
        let Some(python) = s.python.as_deref() else {
            return ImportResult::failed(FailKind::Setup, NO_PYTHON.into());
        };
        if let Err(e) = tokio::fs::create_dir_all(target).await {
            return ImportResult::failed(
                FailKind::TargetUnwritable,
                format!("Could not create library folder {}: {e}", target.display()),
            );
        }
        // beets prompts instead of creating a missing library db directory.
        let db_folder = library::library_folder(&s.libraries, target);
        if let Err(e) = tokio::fs::create_dir_all(&db_folder).await {
            return ImportResult::failed(
                FailKind::Setup,
                format!(
                    "Could not create the folder of the beets library database {}: {e}",
                    db_folder.display()
                ),
            );
        }
        let db = match library::library_db(s, target).await {
            Ok(db) => db,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let submitted = count_audio_files(sources).await;
        let (run_log, report_file) = match (TempFile::create("log"), TempFile::create("json")) {
            (Ok(log), Ok(report)) => (log, report),
            (Err(e), _) | (_, Err(e)) => {
                return ImportResult::failed(
                    FailKind::Setup,
                    format!("Could not create the beets run files: {e}"),
                )
            }
        };
        // -A leaves no marker in beets' output.
        let autotag_off = *choice == DriverChoice::AsIs
            || self.state().report.as_ref().is_some_and(|r| !r.autotag);

        info!(
            "beets import into {} ({mode:?}, {choice:?}, {duplicates:?}, {placement:?}): {:?}",
            target.display(),
            sources
        );
        let started = Instant::now();
        let mut classifier = Classifier::new(mode, target, submitted, autotag_off);
        let beet_args = import_args(s, &db, sources, target, mode, &run_log.0);
        let spec = RunSpec {
            program: python,
            args: driver_args(s, &report_file.0, duplicates, choice, placement, beet_args),
            limits: s.limits,
        };
        let run = run_beet(spec, &mut |stream, line| classifier.feed(stream, line)).await;
        let entries = match tokio::fs::read_to_string(&run_log.0).await {
            Ok(text) => parse_run_log(&text),
            Err(e) => {
                warn!("Could not read beets run log {}: {e}", run_log.0.display());
                Vec::new()
            }
        };
        drop(run_log);
        let report = read_report(&run.end, &report_file.0).await;
        drop(report_file);

        let skipped_paths: Vec<String> = entries
            .iter()
            .filter(|e| e.action == RunLogAction::Skip)
            .flat_map(|e| e.paths.iter().cloned())
            .collect();
        let result = classifier.finish(&run.end, &s.limits, &entries, run.tail);
        let result = match report {
            Some(report) => {
                report.apply_with_skipped_paths(result, mode, choice, target, &skipped_paths)
            }
            None => result,
        };
        info!(
            "beets import into {} {} after {:.1}s: {result}",
            target.display(),
            outcome_kind(&result.outcome),
            started.elapsed().as_secs_f64()
        );
        if matches!(
            result.outcome,
            ImportOutcome::Failed { .. }
                | ImportOutcome::TimedOut { .. }
                | ImportOutcome::LookupFailed { .. }
        ) {
            warn!("beets output tail:\n{}", result.output_tail);
        }
        result
    }

    /// Registers a batch of existing `sources` inside `target`'s beets DB in a single run
    /// (as-is, in-place without moving/copying/writing tags, no plugins) using `duplicates`.
    async fn run_register_in_place_batch(
        &self,
        sources: &[&Path],
        target: &Path,
        mode: ImportMode,
        duplicates: RegisterDuplicates,
    ) -> ImportResult {
        if sources.is_empty() {
            return ImportResult::nothing_to_import();
        }
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let s = &s;
        let Some(python) = s.python.as_deref() else {
            return ImportResult::failed(FailKind::Setup, NO_PYTHON.into());
        };
        if let Err(e) = tokio::fs::create_dir_all(target).await {
            return ImportResult::failed(
                FailKind::TargetUnwritable,
                format!("Could not create library folder {}: {e}", target.display()),
            );
        }
        let db_folder = library::library_folder(&s.libraries, target);
        if let Err(e) = tokio::fs::create_dir_all(&db_folder).await {
            return ImportResult::failed(
                FailKind::Setup,
                format!(
                    "Could not create the folder of the beets library database {}: {e}",
                    db_folder.display()
                ),
            );
        }
        let db = match library::library_db(s, target).await {
            Ok(db) => db,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let submitted = count_audio_files(sources).await;
        let (run_log, report_file) = match (TempFile::create("log"), TempFile::create("json")) {
            (Ok(log), Ok(report)) => (log, report),
            (Err(e), _) | (_, Err(e)) => {
                return ImportResult::failed(
                    FailKind::Setup,
                    format!("Could not create the beets run files: {e}"),
                )
            }
        };
        let beet_args = import_args(s, &db, sources, target, mode, &run_log.0);
        let dup_arg = match duplicates {
            RegisterDuplicates::Skip => "skip",
            RegisterDuplicates::KeepNoRemove => "keep-no-remove",
        };
        let mut args: Vec<OsString> = vec![
            "-P".into(),
            "-c".into(),
            IMPORT_PY.into(),
            report_file.0.clone().into(),
            dup_arg.into(),
            "register".into(),
        ];
        if matches!(duplicates, RegisterDuplicates::Skip) {
            args.push("--files-only".into());
        }
        args.push("--".into());
        args.extend(beet_args);
        let spec = RunSpec {
            program: python,
            args,
            limits: s.limits,
        };
        let mut classifier = Classifier::new(mode, target, submitted, true);
        let run = run_beet(spec, &mut |stream, line| classifier.feed(stream, line)).await;
        let entries = tokio::fs::read_to_string(&run_log.0)
            .await
            .map(|text| parse_run_log(&text))
            .unwrap_or_default();
        drop(run_log);
        let report = read_report(&run.end, &report_file.0).await;
        drop(report_file);
        let skipped_paths: Vec<String> = entries
            .iter()
            .filter(|e| e.action == RunLogAction::Skip)
            .flat_map(|e| e.paths.iter().cloned())
            .collect();
        let result = classifier.finish(&run.end, &s.limits, &entries, run.tail);
        match report {
            Some(report) => report.apply_with_skipped_paths(
                result,
                mode,
                &DriverChoice::AsIs,
                target,
                &skipped_paths,
            ),
            None => result,
        }
    }

    /// Registers an existing file in `target`'s beets DB without moving, copying, writing tags,
    /// or deleting duplicates.
    async fn run_register_in_place(&self, target: &Path, file: &Path) -> RegisterOutcome {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return RegisterOutcome::Failed(e),
        };
        self.run_register_in_place_with(&s, target, file, true).await
    }

    async fn run_register_in_place_with(
        &self,
        s: &BeetsSettings,
        target: &Path,
        file: &Path,
        check_existing: bool,
    ) -> RegisterOutcome {
        if check_existing {
            match library::item_ids_at(s, target, file).await {
                Ok(ids) if !ids.is_empty() => return RegisterOutcome::AlreadyInLibrary,
                Ok(_) => {}
                Err(e) => return RegisterOutcome::Failed(e),
            }
        }
        let Some(python) = s.python.as_deref() else {
            return RegisterOutcome::Failed(NO_PYTHON.into());
        };
        let db_folder = library::library_folder(&s.libraries, target);
        if let Err(e) = tokio::fs::create_dir_all(&db_folder).await {
            return RegisterOutcome::Failed(format!(
                "Could not create the folder of the beets library database {}: {e}",
                db_folder.display()
            ));
        }
        let db = match library::library_db(s, target).await {
            Ok(db) => db,
            Err(e) => return RegisterOutcome::Failed(e),
        };
        let (run_log, report_file) = match (TempFile::create("log"), TempFile::create("json")) {
            (Ok(log), Ok(report)) => (log, report),
            (Err(e), _) | (_, Err(e)) => {
                return RegisterOutcome::Failed(format!(
                    "Could not create the beets run files: {e}"
                ))
            }
        };
        let beet_args = import_args(s, &db, &[file], target, ImportMode::Singleton, &run_log.0);
        let mut args: Vec<OsString> = vec![
            "-P".into(),
            "-c".into(),
            IMPORT_PY.into(),
            report_file.0.clone().into(),
            "keep-no-remove".into(),
            "register".into(),
            "--".into(),
        ];
        args.extend(beet_args);
        let spec = RunSpec {
            program: python,
            args,
            limits: s.limits,
        };
        let mut classifier = Classifier::new(ImportMode::Singleton, target, 1, true);
        let run = run_beet(spec, &mut |stream, line| classifier.feed(stream, line)).await;
        drop(run_log);
        drop(report_file);
        match run.end {
            RunEnd::Exited(status) if status.success() => RegisterOutcome::Registered,
            RunEnd::Exited(status) => RegisterOutcome::Failed(format!(
                "beet register failed ({status}): {}",
                run.tail
            )),
            RunEnd::Idle | RunEnd::Total => {
                RegisterOutcome::Failed("beet register timed out".into())
            }
            RunEnd::SpawnFailed(e) => {
                RegisterOutcome::Failed(format!("Could not start beets: {e}"))
            }
        }
    }

    /// Re-matches `sources` in place inside `target` (never moving or copying), optionally as
    /// a dry run (`--dry-run`) so beets returns candidates without touching disk or DB.
    async fn run_rematch_in_place(
        &self,
        sources: &[&Path],
        target: &Path,
        mode: ImportMode,
        choice: &DriverChoice,
        pretend: bool,
    ) -> ImportResult {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let s = &s;
        let Some(python) = s.python.as_deref() else {
            return ImportResult::failed(FailKind::Setup, NO_PYTHON.into());
        };
        let db_folder = library::library_folder(&s.libraries, target);
        if let Err(e) = tokio::fs::create_dir_all(&db_folder).await {
            return ImportResult::failed(
                FailKind::Setup,
                format!(
                    "Could not create the folder of the beets library database {}: {e}",
                    db_folder.display()
                ),
            );
        }
        let db = match library::library_db(s, target).await {
            Ok(db) => db,
            Err(e) => return ImportResult::failed(FailKind::Setup, e),
        };
        let submitted = count_audio_files(sources).await;
        let (run_log, report_file) = match (TempFile::create("log"), TempFile::create("json")) {
            (Ok(log), Ok(report)) => (log, report),
            (Err(e), _) | (_, Err(e)) => {
                return ImportResult::failed(
                    FailKind::Setup,
                    format!("Could not create the beets run files: {e}"),
                )
            }
        };
        let autotag_off = *choice == DriverChoice::AsIs
            || self.state().report.as_ref().is_some_and(|r| !r.autotag);
        let beet_args = import_args(s, &db, sources, target, mode, &run_log.0);
        let dup_arg = if pretend {
            "keep-no-remove"
        } else {
            "replace-same-path"
        };
        let mut args: Vec<OsString> = vec![
            "-P".into(),
            "-c".into(),
            IMPORT_PY.into(),
            report_file.0.clone().into(),
            dup_arg.into(),
        ];
        args.extend(choice_args(choice));
        args.push("--placement=in-place".into());
        // A whole-folder rematch is still supported. Individual audio
        // paths must never be expanded into directories on the Python side.
        if sources.iter().all(|p| crate::audio::is_audio_path(p)) {
            args.push("--files-only".into());
        }
        if pretend {
            args.push("--dry-run".into());
        }
        args.extend(musicbrainz_arg(s));
        args.push("--".into());
        args.extend(beet_args);
        let spec = RunSpec {
            program: python,
            args,
            limits: s.limits,
        };
        let mut classifier = Classifier::new(mode, target, submitted, autotag_off);
        let run = run_beet(spec, &mut |stream, line| classifier.feed(stream, line)).await;
        let entries = tokio::fs::read_to_string(&run_log.0)
            .await
            .map(|text| parse_run_log(&text))
            .unwrap_or_default();
        drop(run_log);
        let report = read_report(&run.end, &report_file.0).await;
        drop(report_file);
        let skipped_paths: Vec<String> = entries
            .iter()
            .filter(|e| e.action == RunLogAction::Skip)
            .flat_map(|e| e.paths.iter().cloned())
            .collect();
        let result = classifier.finish(&run.end, &s.limits, &entries, run.tail);
        match report {
            Some(report) => {
                report.apply_with_skipped_paths(result, mode, choice, target, &skipped_paths)
            }
            None => result,
        }
    }
}

/// A file of one import run in the temp dir, removed when dropped.
struct TempFile(PathBuf);

impl TempFile {
    fn create(extension: &str) -> std::io::Result<TempFile> {
        let dir = std::env::temp_dir();
        loop {
            let name = format!("soulbeet-import-{}.{extension}", rand::random::<u64>());
            let path = dir.join(name);
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
            {
                Ok(_) => return Ok(TempFile(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Err(e) = std::fs::remove_file(&self.0) {
            warn!("Could not remove {}: {e}", self.0.display());
        }
    }
}

/// `beet import` of `sources` into `target`, whose library database is `db`.
fn import_args(
    s: &BeetsSettings,
    db: &Path,
    sources: &[&Path],
    target: &Path,
    mode: ImportMode,
    run_log: &Path,
) -> Vec<OsString> {
    debug_assert!(
        s.config_overlay.is_none(),
        "caller must resolve config_overlay before invoking beet"
    );
    let mut args: Vec<OsString> = vec![
        "-v".into(),
        "-c".into(),
        s.config.clone().into(),
        "-l".into(),
        db.into(),
        "-d".into(),
        target.into(),
        "import".into(),
        "-q".into(),
        // Every source is a batch folder only a retry imports again, so the
        // user's import history and resume state could only make beets skip it.
        "--noincremental".into(),
        "--noresume".into(),
        "--log".into(),
        run_log.into(),
    ];
    if mode == ImportMode::Singleton {
        args.push("-s".into());
    }
    args.extend(sources.iter().map(|p| p.as_os_str().to_owned()));
    args
}

/// How import.py is told where to ask in place of musicbrainz.org.
fn musicbrainz_arg(settings: &BeetsSettings) -> Option<OsString> {
    let address = settings.musicbrainz?;
    Some(format!("--musicbrainz={address}").into())
}

/// CHOICE as import.py takes it.
fn choice_args(choice: &DriverChoice) -> Vec<OsString> {
    match choice {
        DriverChoice::Auto => vec!["auto".into()],
        DriverChoice::AutoFor { mbid } => {
            vec!["auto".into(), format!("--asked-for={mbid}").into()]
        }
        DriverChoice::AsIs => vec!["asis".into()],
        DriverChoice::Pick { data_source, id } => {
            vec!["pick".into(), data_source.into(), id.into()]
        }
    }
}

/// Runs import.py, which runs beets' own CLI with `beet_args`.
fn driver_args(
    settings: &BeetsSettings,
    report: &Path,
    duplicates: DuplicateRun,
    choice: &DriverChoice,
    placement: ImportPlacement,
    beet_args: Vec<OsString>,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-P".into(), "-c".into(), IMPORT_PY.into(), report.into()];
    args.push(match duplicates {
        DuplicateRun::AsConfigured => "as-configured".into(),
        DuplicateRun::ReportRemovals => "report-removals".into(),
        DuplicateRun::Skip => "skip".into(),
        DuplicateRun::Replace => "replace".into(),
    });
    args.extend(choice_args(choice));
    match placement {
        ImportPlacement::Default => {}
        ImportPlacement::CopyOnly => args.push("--placement=copy".into()),
        ImportPlacement::MoveInPlace => args.push("--placement=move".into()),
        ImportPlacement::InPlaceNoMove => args.push("--placement=in-place".into()),
    }
    if placement != ImportPlacement::Default {
        args.push("--files-only".into());
    }
    args.extend(musicbrainz_arg(settings));
    args.push("--".into());
    args.extend(beet_args);
    args
}

/// `result` with what a person does about it, for the failures only a person
/// can fix: beets' own setup, and a full disk. The action quotes the result's
/// text.
fn with_own_action(result: ImportResult) -> ImportResult {
    let action = match &result.outcome {
        ImportOutcome::Failed {
            kind: FailKind::Setup,
            ..
        } => fix_beets(&result.to_string()),
        // Once there is space, the same files import.
        ImportOutcome::Failed {
            kind: FailKind::DiskFull,
            ..
        } => free_disk_space(&result.to_string()),
        _ => return result,
    };
    result.with_user_action(action)
}

/// What a person fixes in the beets setup, `problem` saying what is wrong.
fn fix_beets(problem: &str) -> UserAction {
    UserAction::new(
        UserActionCode::FixImporter,
        format!("Fix the beets setup: {problem}"),
        "Settings > System",
    )
}

/// Space for what beets could not write, which `message`, the row's text,
/// names.
fn free_disk_space(message: &str) -> UserAction {
    UserAction::new(
        UserActionCode::FreeDiskSpace,
        format!("Free disk space: {message}"),
        "The disk that holds the path in the message",
    )
}

fn outcome_kind(outcome: &ImportOutcome) -> &'static str {
    match outcome {
        ImportOutcome::Imported { .. } => "imported",
        ImportOutcome::Skipped(_) => "skipped",
        ImportOutcome::LookupFailed { .. } => "lookup failed",
        ImportOutcome::Failed { .. } => "failed",
        ImportOutcome::TimedOut { .. } => "timed out",
        ImportOutcome::Refused { .. } => "refused",
    }
}

#[async_trait::async_trait]
impl MusicImporter for BeetsImporter {
    async fn import(
        &self,
        sources: &[&Path],
        target: &Path,
        mode: ImportMode,
        choice: &DriverChoice,
        duplicates: DuplicateRun,
    ) -> ImportResult {
        with_own_action(
            self.run_import(
                sources,
                target,
                mode,
                choice,
                duplicates,
                ImportPlacement::Default,
            )
            .await,
        )
    }

    async fn import_with_placement(
        &self,
        sources: &[&Path],
        target: &Path,
        mode: ImportMode,
        choice: &DriverChoice,
        duplicates: DuplicateRun,
        placement: ImportPlacement,
    ) -> ImportResult {
        with_own_action(
            self.run_import(sources, target, mode, choice, duplicates, placement)
                .await,
        )
    }

    async fn indexed_paths(
        &self,
        library: &Path,
    ) -> std::result::Result<std::collections::HashSet<PathBuf>, String> {
        library::indexed_paths(&self.settings, library).await
    }

    async fn register_in_place_batch(
        &self,
        sources: &[&Path],
        library: &Path,
        mode: ImportMode,
        duplicates: RegisterDuplicates,
    ) -> ImportResult {
        with_own_action(
            self.run_register_in_place_batch(sources, library, mode, duplicates)
                .await,
        )
    }

    async fn relocate(&self, library: &Path, item_ids: &[u64]) -> Relocation {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => {
                return Relocation {
                    now: Vec::new(),
                    failure: Some(Failure::new(
                        FailureCode::ImporterBroken,
                        Stage::Import,
                        RetryAdvice::NeedsUser,
                        e,
                    )),
                };
            }
        };
        library::move_items(&s, library, item_ids).await
    }

    async fn relocate_file(&self, library: &Path, file: &Path) -> Relocation {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => {
                return Relocation {
                    now: Vec::new(),
                    failure: Some(Failure::new(
                        FailureCode::ImporterBroken,
                        Stage::Retag,
                        RetryAdvice::NeedsUser,
                        e,
                    )),
                };
            }
        };
        library::relocate_file(&s, library, file).await
    }

    fn refused(&self, issue: String) -> ImportResult {
        let action = fix_beets(&issue);
        ImportResult::refused(issue).with_user_action(action)
    }

    async fn forget(&self, library: &Path, file: &Path) -> ForgetOutcome {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return ForgetOutcome::Failed(e),
        };
        library::forget_item(&s, library, file).await
    }

    async fn register_in_place(&self, library: &Path, file: &Path) -> RegisterOutcome {
        self.run_register_in_place(library, file).await
    }

    async fn inspect_file(
        &self,
        library: &Path,
        file: &Path,
    ) -> std::result::Result<Option<BeetsTrackInfo>, String> {
        let s = self.resolved_settings().await?;
        library::inspect_file(&s, library, file).await
    }

    async fn modify_tags(
        &self,
        library: &Path,
        file: &Path,
        edits: &TagEdits,
    ) -> std::result::Result<BeetsTrackInfo, Failure> {
        let s = self.resolved_settings().await.map_err(|e| {
            Failure::new(
                FailureCode::ImporterBroken,
                Stage::Retag,
                RetryAdvice::NeedsUser,
                e,
            )
        })?;
        let ids = library::item_ids_at(&s, library, file)
            .await
            .map_err(|e| {
                Failure::new(
                    FailureCode::RetagFailed,
                    Stage::Retag,
                    RetryAdvice::SameSourceLater,
                    format!("Could not read the folder's beets library: {e}"),
                )
            })?;
        let id = match ids.as_slice() {
            [id] => *id,
            [] => {
                if let RegisterOutcome::Failed(e) =
                    self.run_register_in_place_with(&s, library, file, false).await
                {
                    return Err(Failure::new(
                        FailureCode::RetagFailed,
                        Stage::Retag,
                        RetryAdvice::SameSourceLater,
                        format!("Could not register the file in beets before editing tags: {e}"),
                    ));
                }
                let ids = library::item_ids_at(&s, library, file)
                    .await
                    .map_err(|e| {
                        Failure::new(
                            FailureCode::RetagFailed,
                            Stage::Retag,
                            RetryAdvice::SameSourceLater,
                            format!("Could not read the registered beets item: {e}"),
                        )
                    })?;
                match ids.as_slice() {
                    [id] => *id,
                    _ => {
                        return Err(Failure::new(
                            FailureCode::RetagFailed,
                            Stage::Retag,
                            RetryAdvice::NotRetryable,
                            "The track could not be located uniquely in the folder's beets library after registration",
                        ));
                    }
                }
            }
            several => {
                return Err(Failure::new(
                    FailureCode::RetagFailed,
                    Stage::Retag,
                    RetryAdvice::NotRetryable,
                    format!(
                        "Cannot edit tags: {} beets items match this file's path",
                        several.len()
                    ),
                ));
            }
        };
        library::modify_tags_by_id(&s, library, id, file, edits).await
    }

    async fn rematch_in_place(
        &self,
        sources: &[&Path],
        library: &Path,
        mode: ImportMode,
        choice: &DriverChoice,
        pretend: bool,
    ) -> ImportResult {
        with_own_action(
            self.run_rematch_in_place(sources, library, mode, choice, pretend)
                .await,
        )
    }

    async fn prune(&self, library: &Path) -> PruneOutcome {
        let s = match self.resolved_settings().await {
            Ok(s) => s,
            Err(e) => return PruneOutcome::Failed(e),
        };
        library::prune_items(&s, library).await
    }

    fn health(&self) -> ImporterHealth {
        self.state().health.clone()
    }

    async fn refresh_health(&self) -> ImporterHealth {
        let seen = self.state().generation;
        let _gate = self.refresh_gate.lock().await;
        let (previous, last_report) = {
            let state = self.state();
            if state.generation != seen {
                // A check finished while this caller waited for the gate.
                return state.health.clone();
            }
            (state.health.clone(), state.report.clone())
        };

        let s = &self.settings;
        let overlay = s.config_overlay.as_deref();
        // Taken before the probe, so an edit made while it runs still reads
        // as a change on the next poll.
        let before = fingerprint(&s.config, overlay, last_report.as_ref()).await;
        let probe_started = Instant::now();
        let probe = match self.resolve_config().await {
            Ok(effective) => run_probe(s.python.as_deref(), effective.path()).await,
            Err(OverlayError::NoPython) => Err(ProbeFailure::NoPython),
            Err(OverlayError::Timeout { elapsed, tail }) => {
                Err(ProbeFailure::Timeout { elapsed, tail })
            }
            Err(OverlayError::Failed(why)) => Err(ProbeFailure::OverlayFailed(why)),
        };
        let probe_elapsed = probe_started.elapsed();
        let health = assess(&s.config, overlay, &probe);
        let timed_out = matches!(probe, Err(ProbeFailure::Timeout { .. }));
        if let Err(ProbeFailure::Timeout { elapsed, ref tail }) = probe {
            let attempt = self.state().consecutive_timeouts.saturating_add(1);
            let next_delay = timeout_recheck_delay(attempt);
            let last_line = tail
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(str::trim)
                .unwrap_or("no output");
            warn!(
                "beets config check timed out after {}s (attempt {attempt}, retry in {}s; last output: {last_line})",
                elapsed.as_secs(),
                next_delay.as_secs()
            );
        } else if let Ok(ref rep) = probe {
            if health.level != previous.level || probe_elapsed >= Duration::from_secs(5) {
                info!(
                    "beets config check finished in {:.1}s ({} plugins, {} metadata sources)",
                    probe_elapsed.as_secs_f32(),
                    rep.loaded.len(),
                    rep.metadata_sources.len()
                );
            }
        }
        // A failed check says nothing about which files matter, so the last
        // report keeps naming them.
        let report = probe.ok().or(last_report);
        let after = fingerprint(&s.config, overlay, report.as_ref())
            .await
            .backdated(&before);

        if health.level != previous.level {
            info!(
                "beets health: {} -> {}",
                previous.level.chip(),
                health.level.chip()
            );
        }
        if !timed_out && health.issues != previous.issues {
            for issue in &health.issues {
                warn!("beets: {} ({})", issue.title, issue.detail);
            }
        }

        let mut state = self.state();
        state.health = health.clone();
        state.report = report;
        state.fingerprint = Some(after);
        state.timed_out_at = timed_out.then(Instant::now);
        state.consecutive_timeouts = if timed_out {
            state.consecutive_timeouts.saturating_add(1)
        } else {
            0
        };
        state.generation += 1;
        health
    }

    async fn health_stale(&self) -> bool {
        if self.refresh_gate.try_lock().is_err() {
            return false;
        }
        let (stored, report, timed_out_at, consecutive_timeouts) = {
            let state = self.state();
            (
                state.fingerprint.clone(),
                state.report.clone(),
                state.timed_out_at,
                state.consecutive_timeouts,
            )
        };
        if timed_out_at
            .is_some_and(|at| at.elapsed() >= timeout_recheck_delay(consecutive_timeouts))
        {
            return true;
        }
        match stored {
            None => true,
            Some(stored) => {
                fingerprint(
                    &self.settings.config,
                    self.settings.config_overlay.as_deref(),
                    report.as_ref(),
                )
                .await
                    != stored
            }
        }
    }
}

/// The driver's report of a run that exited on its own. A driver that was
/// killed or never started writes none, so only a missing or invalid report
/// after an exit is worth a warning.
async fn read_report(end: &RunEnd, path: &Path) -> Option<Report> {
    if !matches!(end, RunEnd::Exited(status) if status.code().is_some()) {
        return None;
    }
    let report = match tokio::fs::read_to_string(path).await {
        Ok(text) => Report::parse(&text).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    };
    report
        .inspect_err(|e| {
            warn!("No usable report from the beets import, judging it by its output: {e}")
        })
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SkipReason;
    use shared::system::HealthLevel;
    use tokio::io::AsyncWriteExt;

    const SHORT: RunLimits = RunLimits {
        idle: Duration::from_secs(10),
        total: Duration::from_secs(30),
        drain: Duration::from_secs(1),
    };

    /// Writes an executable script. A child process writes it, so no fd in
    /// this process ever has it open for writing: a fork from another test
    /// thread would inherit such an fd and exec would fail with ETXTBSY.
    pub(super) async fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        let mut child = tokio::process::Command::new("/bin/sh")
            .arg("-c")
            .arg("cat > \"$0\" && chmod 755 \"$0\"")
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin
            .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
            .await
            .unwrap();
        drop(stdin);
        assert!(child.wait().await.unwrap().success());
        path
    }

    fn settings(dir: &Path, beet: PathBuf, python: Option<PathBuf>) -> BeetsSettings {
        let config = dir.join("config.yaml");
        std::fs::write(&config, "plugins: musicbrainz\n").unwrap();
        BeetsSettings {
            config,
            config_overlay: None,
            beet,
            python,
            libraries: dir.join("libraries"),
            limits: SHORT,
            musicbrainz: None,
        }
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn ready_report(pluginpath: &str) -> String {
        format!(
            r#"{{"fatal": null, "loaded": ["musicbrainz"], "plugin_errors": [], "metadata_sources": ["MusicBrainz"], "user_config_path": null, "pluginpath": ["{pluginpath}"], "autotag": true, "import_hook": true}}"#
        )
    }

    /// A python that records each call in calls.txt, fails while `fail`
    /// exists, and otherwise prints a Ready report naming `plugins` as the
    /// pluginpath.
    async fn fake_python(dir: &Path, delay: &str) -> PathBuf {
        let d = dir.display();
        let report = ready_report(&dir.join("plugins").to_string_lossy());
        script(
            dir,
            "python",
            &format!(
                "echo call >> '{d}/calls.txt'; sleep {delay}; \
                 [ -e '{d}/fail' ] && {{ echo broken >&2; exit 1; }}; echo '{report}'"
            ),
        )
        .await
    }

    async fn importer_with_python(dir: &Path, delay: &str) -> BeetsImporter {
        std::fs::create_dir_all(dir.join("plugins")).unwrap();
        let python = fake_python(dir, delay).await;
        BeetsImporter::new(settings(
            dir,
            PathBuf::from("/nonexistent/beet"),
            Some(python),
        ))
    }

    /// What the fake driver does on its next run.
    #[derive(Default)]
    struct DriverRun<'a> {
        stdout: &'a str,
        stderr: &'a str,
        runlog: &'a str,
        /// Written to the report path; None leaves the report as created.
        report: Option<&'a str>,
    }

    /// A python standing in for import.py: records its args NUL-separated in
    /// `args`, then plays back what `stage` left in the dir.
    async fn fake_driver(dir: &Path) -> PathBuf {
        script(
            dir,
            "python",
            &format!(
                "d='{}'; printf '%s\\0' \"$@\" > \"$d/args\"; report=$4; \
                 while [ $# -gt 0 ]; do [ \"$1\" = --log ] && cp \"$d/runlog\" \"$2\"; shift; done; \
                 [ -e \"$d/report\" ] && cp \"$d/report\" \"$report\"; \
                 cat \"$d/stdout\"; cat \"$d/stderr\" >&2; exit 0",
                dir.display()
            ),
        )
        .await
    }

    fn stage(dir: &Path, run: DriverRun) {
        std::fs::write(dir.join("stdout"), run.stdout).unwrap();
        std::fs::write(dir.join("stderr"), run.stderr).unwrap();
        std::fs::write(dir.join("runlog"), run.runlog).unwrap();
        match run.report {
            Some(report) => std::fs::write(dir.join("report"), report).unwrap(),
            None => {
                let _ = std::fs::remove_file(dir.join("report"));
            }
        }
    }

    fn driver_args_seen(dir: &Path) -> Vec<String> {
        let raw = std::fs::read(dir.join("args")).unwrap();
        let mut args: Vec<String> = raw
            .split(|b| *b == 0)
            .map(|a| String::from_utf8(a.to_vec()).unwrap())
            .collect();
        assert_eq!(args.pop().as_deref(), Some(""));
        args
    }

    async fn driver_importer(dir: &Path) -> BeetsImporter {
        let python = fake_driver(dir).await;
        BeetsImporter::new(settings(
            dir,
            PathBuf::from("/nonexistent/beet"),
            Some(python),
        ))
    }

    #[tokio::test]
    async fn every_import_is_told_where_to_ask_in_place_of_musicbrainz() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let mut importer = driver_importer(d).await;
        let (src, target) = (d.join("src"), d.join("lib"));
        for address in [None, Some(SocketAddr::from(([127, 0, 0, 1], 4242)))] {
            importer.settings.musicbrainz = address;
            for is_rematch in [false, true] {
                stage(d, SKIPPED);
                let (sources, choice) = ([src.as_path()], DriverChoice::Auto);
                let mode = ImportMode::Singleton;
                if is_rematch {
                    let run = importer.rematch_in_place(&sources, &target, mode, &choice, false);
                    run.await;
                } else {
                    let duplicates = DuplicateRun::AsConfigured;
                    let run = importer.import(&sources, &target, mode, &choice, duplicates);
                    run.await;
                }
                let args = driver_args_seen(d);
                let end = args.iter().position(|a| a == "--").unwrap();
                let told = args
                    .iter()
                    .position(|a| a == "--musicbrainz=127.0.0.1:4242");
                assert_eq!(told.is_some(), address.is_some(), "{args:?}");
                assert!(told.is_none_or(|told| told < end), "{args:?}");
            }
        }
    }

    /// A weak singleton run as beets prints it.
    const SKIPPED: DriverRun = DriverRun {
        stdout: "Skipping.\n",
        stderr: "Sending event: import_task_created\nFound 2 candidates.\n",
        runlog: "skip /src/a.mp3\n",
        report: None,
    };

    const TRACK_REPORT: &str = r#"{"tasks": [{"paths": ["/src/a.mp3"], "album": false, "candidates": [
        {"data_source": "MusicBrainz", "id": "dfeb96a7-f78a-4b04-93ce-c39e28c9a173",
         "artist": "Radiohead", "title": "Karma Police", "album": null, "year": null,
         "country": null, "disambig": null, "per_mille": 714, "differs": ["length"],
         "length": 263}]}], "pick_missing": false, "refused": null, "duplicates": [], "items": []}"#;

    fn file_name(path: &str) -> String {
        Path::new(path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[tokio::test]
    async fn import_runs_the_driver_with_the_choice_and_the_beet_args() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let s = &importer.settings;
        let target = d.join("lib");
        let src = d.join("src");
        let pick = DriverChoice::Pick {
            data_source: "MusicBrainz".into(),
            id: "dfeb96a7-f78a-4b04-93ce-c39e28c9a173".into(),
        };

        for (choice, words) in [
            (DriverChoice::Auto, vec!["auto"]),
            (
                DriverChoice::AutoFor {
                    mbid: "dfeb96a7-f78a-4b04-93ce-c39e28c9a173".into(),
                },
                vec!["auto", "--asked-for=dfeb96a7-f78a-4b04-93ce-c39e28c9a173"],
            ),
            (DriverChoice::AsIs, vec!["asis"]),
            (
                pick,
                vec![
                    "pick",
                    "MusicBrainz",
                    "dfeb96a7-f78a-4b04-93ce-c39e28c9a173",
                ],
            ),
        ] {
            for (mode, duplicates, token) in [
                (
                    ImportMode::Singleton,
                    DuplicateRun::AsConfigured,
                    "as-configured",
                ),
                (
                    ImportMode::Album,
                    DuplicateRun::ReportRemovals,
                    "report-removals",
                ),
                (ImportMode::Singleton, DuplicateRun::Skip, "skip"),
                (ImportMode::Singleton, DuplicateRun::Replace, "replace"),
            ] {
                stage(d, SKIPPED);
                let result = importer
                    .import(&[&src], &target, mode, &choice, duplicates)
                    .await;
                assert_eq!(
                    result.outcome,
                    ImportOutcome::Skipped(SkipReason::NoMatch {
                        candidates: Some(2)
                    })
                );

                let args = driver_args_seen(d);
                assert_eq!(args[..3], ["-P", "-c", IMPORT_PY].map(str::to_string));
                let report = PathBuf::from(&args[3]);
                assert_eq!(report.parent(), Some(std::env::temp_dir().as_path()));
                let name = file_name(&args[3]);
                assert!(
                    name.starts_with("soulbeet-import-") && name.ends_with(".json"),
                    "{name}"
                );
                assert!(!report.exists(), "report left behind");

                assert_eq!(args[4], token);
                let after = 5 + words.len();
                assert_eq!(args[5..after], words[..]);
                assert_eq!(args[after], "--");

                let beet_args = &args[after + 1..];
                let db = library::library_folder(&s.libraries, &target).join(".beets_library.db");
                let expected_head = [
                    "-v",
                    "-c",
                    &s.config.to_string_lossy(),
                    "-l",
                    &db.to_string_lossy(),
                    "-d",
                    &target.to_string_lossy(),
                    "import",
                    "-q",
                    "--noincremental",
                    "--noresume",
                    "--log",
                ]
                .map(str::to_string);
                assert_eq!(beet_args[..12], expected_head);

                let log = PathBuf::from(&beet_args[12]);
                assert_eq!(log.parent(), Some(std::env::temp_dir().as_path()));
                let name = file_name(&beet_args[12]);
                assert!(
                    name.starts_with("soulbeet-import-") && name.ends_with(".log"),
                    "{name}"
                );
                assert!(!log.exists(), "run log left behind");

                let rest = &beet_args[13..];
                let src = src.to_string_lossy().into_owned();
                match mode {
                    ImportMode::Singleton => assert_eq!(rest, ["-s".to_string(), src]),
                    ImportMode::Album => assert_eq!(rest, [src]),
                }
            }
        }
    }

    #[tokio::test]
    async fn a_skipped_automatic_import_carries_the_reported_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let src = d.join("src");

        stage(
            d,
            DriverRun {
                report: Some(TRACK_REPORT),
                ..SKIPPED
            },
        );
        let result = importer
            .import(
                &[&src],
                &d.join("lib"),
                ImportMode::Singleton,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(result.to_string(), "No close match (2 candidates)");
        let choices = result.choices.expect("no choices");
        assert_eq!(choices.kind, shared::download::MatchKind::Track);
        let [candidate] = &choices.candidates[..] else {
            panic!("{choices:?}")
        };
        assert_eq!(candidate.title, "Karma Police");
        assert_eq!(candidate.per_mille, 714);

        // The same report from an as-is run offers nothing.
        let result = importer
            .import(
                &[&src],
                &d.join("lib"),
                ImportMode::Singleton,
                &DriverChoice::AsIs,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(result.choices, None);
    }

    #[tokio::test]
    async fn a_pick_the_source_does_not_have_fails_with_its_id() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let id = "dfeb96a7-f78a-4b04-93ce-c39e28c9a173";
        let pick = DriverChoice::Pick {
            data_source: "MusicBrainz".into(),
            id: id.into(),
        };

        stage(
            d,
            DriverRun {
                stdout: "",
                stderr: "Sending event: import_task_created\n\
                         soulbeet: MusicBrainz has no single match for dfeb96a7 (0 found)\n",
                report: Some(
                    r#"{"tasks": [], "pick_missing": true, "refused": null, "duplicates": [], "items": []}"#,
                ),
                ..SKIPPED
            },
        );
        let result = importer
            .import(
                &[&d.join("src")],
                &d.join("lib"),
                ImportMode::Singleton,
                &pick,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(
            result.outcome,
            ImportOutcome::Failed {
                kind: FailKind::ChoiceInvalid,
                message: format!("MusicBrainz has no recording {id}")
            }
        );
        assert_eq!(result.choices, None);
    }

    #[tokio::test]
    async fn as_is_imports_are_untagged_or_refused() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let src = d.join("src");
        let lib = d.join("lib");

        // -A prints no marker; only the choice says the import was as-is.
        stage(
            d,
            DriverRun {
                stderr: "Sending event: import_task_created\nSending event: item_imported\n",
                report: Some(
                    r#"{"tasks": [], "pick_missing": false, "refused": null, "duplicates": [], "items": []}"#,
                ),
                ..Default::default()
            },
        );
        let result = importer
            .import(
                &[&src],
                &lib,
                ImportMode::Singleton,
                &DriverChoice::AsIs,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(result.to_string(), "Imported as-is (untagged)");
        let result = importer
            .import(
                &[&src],
                &lib,
                ImportMode::Singleton,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(result.to_string(), "Imported");

        let why = "Import as-is needs artist and title tags, and 1 file lacks them: a.mp3";
        let refused = format!(
            r#"{{"tasks": [], "pick_missing": false, "refused": "{why}", "duplicates": [], "items": []}}"#
        );
        stage(
            d,
            DriverRun {
                stderr: &format!("soulbeet: {why}\n"),
                report: Some(&refused),
                ..Default::default()
            },
        );
        let result = importer
            .import(
                &[&src],
                &lib,
                ImportMode::Singleton,
                &DriverChoice::AsIs,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(
            result.outcome,
            ImportOutcome::Failed {
                kind: FailKind::AsIsMissingTags,
                message: why.into()
            }
        );
    }

    #[tokio::test]
    async fn without_a_usable_report_the_output_decides() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let no_match = ImportOutcome::Skipped(SkipReason::NoMatch {
            candidates: Some(2),
        });

        for report in [None, Some("not json"), Some(r#"{"tasks": [{}]}"#)] {
            stage(d, DriverRun { report, ..SKIPPED });
            let result = importer
                .import(
                    &[&d.join("src")],
                    &d.join("lib"),
                    ImportMode::Singleton,
                    &DriverChoice::Auto,
                    DuplicateRun::AsConfigured,
                )
                .await;
            assert_eq!(result.outcome, no_match, "{report:?}");
            assert_eq!(result.choices, None);
        }
    }

    #[tokio::test]
    async fn only_a_run_that_exited_has_its_report_read() {
        use std::os::unix::process::ExitStatusExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        tokio::fs::write(
            &path,
            r#"{"tasks": [], "pick_missing": false, "refused": null, "duplicates": [], "items": []}"#,
        )
        .await
        .unwrap();

        let exited = |raw| RunEnd::Exited(std::process::ExitStatus::from_raw(raw));
        // Exit code 1, as after a beets crash, still comes with a report.
        for code in [0, 1] {
            assert!(read_report(&exited(code << 8), &path).await.is_some());
        }
        for end in [
            // Killed by SIGKILL.
            exited(9),
            RunEnd::Idle,
            RunEnd::Total,
            RunEnd::SpawnFailed(std::io::Error::other("no python")),
        ] {
            assert!(read_report(&end, &path).await.is_none(), "{end:?}");
        }
    }

    #[tokio::test]
    async fn import_without_python_fails() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = BeetsImporter::new(settings(d, PathBuf::from("/nonexistent/beet"), None));
        let result = importer
            .import(
                &[&d.join("src")],
                &d.join("lib"),
                ImportMode::Album,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(
            result.outcome,
            ImportOutcome::Failed {
                kind: FailKind::Setup,
                message: "Cannot determine the Python that runs beet. Set BEETS_PYTHON.".into()
            }
        );
        assert!(!d.join("lib").exists());
    }

    #[tokio::test]
    async fn import_creates_a_missing_target() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        stage(d, DriverRun::default());

        let target = d.join("new/library");
        importer
            .import(
                &[&d.join("src")],
                &target,
                ImportMode::Album,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert!(target.is_dir());

        let blocked = d.join("config.yaml").join("library");
        let result = importer
            .import(
                &[&d.join("src")],
                &blocked,
                ImportMode::Album,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert!(matches!(
            result.outcome,
            ImportOutcome::Failed {
                kind: FailKind::TargetUnwritable,
                ..
            }
        ));
        let text = result.to_string();
        assert!(
            text.starts_with(&format!(
                "Could not create library folder {}: ",
                blocked.display()
            )),
            "{text}"
        );
    }

    /// A library db an earlier version kept in the music folder, often a
    /// network share, is moved to the libraries folder before beets opens it.
    #[tokio::test]
    async fn an_import_uses_the_folders_db_moved_out_of_the_music_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        stage(d, DriverRun::default());
        let target = d.join("lib");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join(".beets_library.db"), b"items").unwrap();

        importer
            .import(
                &[&d.join("src")],
                &target,
                ImportMode::Album,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;

        let db = library::library_folder(&importer.settings.libraries, &target)
            .join(".beets_library.db");
        assert_eq!(std::fs::read(&db).unwrap(), b"items");
        assert!(!target.join(".beets_library.db").exists());
        let args = driver_args_seen(d);
        let l = args.iter().position(|a| a == "-l").expect("no -l");
        assert_eq!(args[l + 1], db.to_string_lossy());
    }

    #[tokio::test]
    async fn health_is_checking_until_the_first_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0").await;

        assert_eq!(importer.health().level, HealthLevel::Checking);
        assert!(importer.health_stale().await);

        let health = importer.refresh_health().await;
        assert_eq!(health.level, HealthLevel::Ready, "{health:?}");
        assert_eq!(importer.health(), health);
        assert!(!importer.health_stale().await);
    }

    #[tokio::test]
    async fn concurrent_refreshes_run_one_probe() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0.3").await;

        let results = futures::future::join_all((0..8).map(|_| importer.refresh_health())).await;
        assert!(results.iter().all(|h| h.level == HealthLevel::Ready));
        assert_eq!(lines(&dir.path().join("calls.txt")).len(), 1);
    }

    #[tokio::test]
    async fn health_is_not_stale_while_a_refresh_runs() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0.5").await;

        let refresh = importer.refresh_health();
        let check = async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            importer.health_stale().await
        };
        let (_, stale) = tokio::join!(refresh, check);
        assert!(!stale);
    }

    #[tokio::test]
    async fn health_is_stale_after_the_config_changes() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0").await;
        importer.refresh_health().await;
        assert!(!importer.health_stale().await);

        let config = &importer.settings.config;
        let tmp = dir.path().join("config.yaml.new");
        std::fs::write(&tmp, "plugins: musicbrainz chroma\n").unwrap();
        std::fs::rename(&tmp, config).unwrap();
        assert!(importer.health_stale().await);

        importer.refresh_health().await;
        assert!(!importer.health_stale().await);
        std::fs::write(dir.path().join("plugins/new.py"), "").unwrap();
        assert!(importer.health_stale().await);
    }

    #[test]
    fn timeout_recheck_delay_backs_off_and_caps() {
        assert_eq!(timeout_recheck_delay(0), Duration::from_secs(30));
        assert_eq!(timeout_recheck_delay(1), Duration::from_secs(30));
        assert_eq!(timeout_recheck_delay(2), Duration::from_secs(60));
        assert_eq!(timeout_recheck_delay(3), Duration::from_secs(120));
        assert_eq!(timeout_recheck_delay(4), Duration::from_secs(240));
        assert_eq!(timeout_recheck_delay(5), TIMEOUT_RECHECK_MAX);
        assert_eq!(timeout_recheck_delay(20), TIMEOUT_RECHECK_MAX);
    }

    #[tokio::test]
    async fn a_timed_out_check_goes_stale_after_the_recheck_time() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0").await;
        importer.refresh_health().await;
        assert!(!importer.health_stale().await);

        {
            let mut st = importer.state();
            st.timed_out_at = Some(Instant::now());
            st.consecutive_timeouts = 1;
        }
        assert!(!importer.health_stale().await);
        let past_initial = Instant::now()
            .checked_sub(TIMEOUT_RECHECK_INITIAL + Duration::from_secs(1))
            .expect("uptime shorter than the initial recheck time");
        importer.state().timed_out_at = Some(past_initial);
        assert!(importer.health_stale().await);

        // Second consecutive timeout backs off to 60s, so 31s is not stale yet.
        importer.state().consecutive_timeouts = 2;
        assert!(!importer.health_stale().await);
        let past_second = Instant::now()
            .checked_sub(timeout_recheck_delay(2) + Duration::from_secs(1))
            .expect("uptime shorter than the second recheck time");
        importer.state().timed_out_at = Some(past_second);
        assert!(importer.health_stale().await);

        // A successful refresh clears timeout state and resets backoff.
        importer.refresh_health().await;
        assert!(!importer.health_stale().await);
        assert_eq!(importer.state().consecutive_timeouts, 0);
    }

    #[tokio::test]
    async fn a_failed_check_still_watches_the_last_known_plugin_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let importer = importer_with_python(dir.path(), "0").await;
        importer.refresh_health().await;

        std::fs::write(dir.path().join("fail"), "").unwrap();
        let health = importer.refresh_health().await;
        assert_eq!(health.level, HealthLevel::Broken, "{health:?}");
        assert!(!importer.health_stale().await);

        std::fs::write(dir.path().join("plugins/fixed.py"), "").unwrap();
        assert!(importer.health_stale().await);
    }

    #[tokio::test]
    async fn forgetting_reads_the_item_through_prompt_noise_and_passes_the_library_dir() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let beet = script(
            d,
            "beet",
            &format!(
                "echo \"$*\" >> '{}/args.txt'; \
                 case \" $* \" in *\" ls \"*) echo 'Enter the code: @@sb@@7'; echo noise;; esac",
                d.display()
            ),
        )
        .await;
        let s = settings(d, beet, None);
        let root = d.join("music");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join(".beets_library.db"), "").unwrap();

        let outcome = library::forget_item(&s, &root, Path::new("/m/a.flac")).await;

        assert!(matches!(outcome, ForgetOutcome::Removed), "{outcome:?}");
        let calls = lines(&d.join("args.txt"));
        assert_eq!(calls.len(), 2);
        assert!(
            calls[1].contains(" remove ") && calls[1].ends_with("id:7"),
            "{}",
            calls[1]
        );
        for call in &calls {
            assert!(
                call.contains(&format!("-d {}", root.display())),
                "no -d root in {call}"
            );
        }
    }

    #[tokio::test]
    async fn forgetting_retries_once_when_the_db_is_locked() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let beet = script(
            d,
            "beet",
            &format!(
                "if [ ! -e '{d}/locked-once' ]; then : > '{d}/locked-once'; \
                   echo 'database access error: database is locked' >&2; exit 1; fi; \
                 case \" $* \" in *\" ls \"*) echo '@@sb@@7';; esac",
                d = d.display()
            ),
        )
        .await;
        let s = settings(d, beet, None);
        std::fs::write(d.join(".beets_library.db"), "").unwrap();

        let outcome = library::forget_item(&s, d, Path::new("/m/a.flac")).await;
        assert!(matches!(outcome, ForgetOutcome::Removed), "{outcome:?}");
    }

    /// beets words what a person does about its own setup and a full disk,
    /// quoting the row's text; it has nothing to ask for other failures.
    #[test]
    fn a_setup_failure_and_a_full_disk_say_what_to_do() {
        let start = "Could not start beets: No such file or directory (os error 2)";
        let setup = with_own_action(ImportResult::failed(FailKind::Setup, start.into()));
        assert_eq!(
            setup.user_action,
            Some(UserAction::new(
                UserActionCode::FixImporter,
                format!("Fix the beets setup: {start}"),
                "Settings > System",
            ))
        );

        let full =
            "Error: No space left on device while copying /src/01.flac to /music/A/B/01.flac";
        let mut disk = ImportResult::failed(FailKind::DiskFull, full.into());
        disk.tasks = crate::TaskCount {
            imported: 1,
            total: 3,
        };
        let disk = with_own_action(disk);
        assert_eq!(
            disk.user_action,
            Some(UserAction::new(
                UserActionCode::FreeDiskSpace,
                format!("Free disk space: {full} (1 of 3 imported)"),
                "The disk that holds the path in the message",
            ))
        );

        for (kind, message) in [
            (FailKind::Beets, "beets exited with code 1"),
            (
                FailKind::TargetUnwritable,
                "Error: Permission denied while creating /music/A",
            ),
        ] {
            let result = with_own_action(ImportResult::failed(kind, message.into()));
            assert_eq!(result.user_action, None, "{kind:?}");
        }
    }

    /// The production path: `import` and `refused` carry beets' action.
    #[tokio::test]
    async fn an_import_beets_cannot_run_asks_for_the_beets_setup() {
        let dir = tempfile::tempdir().unwrap();
        let importer = BeetsImporter::new(settings(
            dir.path(),
            PathBuf::from("/nonexistent/beet"),
            None,
        ));
        let result = importer
            .import(
                &[dir.path()],
                dir.path(),
                ImportMode::Album,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(
            result.user_action.map(|a| a.what),
            Some(
                "Fix the beets setup: Cannot determine the Python that runs beet. Set BEETS_PYTHON."
                    .to_string()
            )
        );

        let refused = importer.refused("No metadata source plugin loaded".into());
        assert_eq!(
            refused.outcome,
            ImportOutcome::Refused {
                issue: "No metadata source plugin loaded".into()
            }
        );
        assert_eq!(
            refused.user_action,
            Some(UserAction::new(
                UserActionCode::FixImporter,
                "Fix the beets setup: No metadata source plugin loaded",
                "Settings > System",
            ))
        );
    }

    #[tokio::test]
    async fn placement_and_rematch_pass_driver_flags_not_invalid_beet_options() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let src = d.join("src");
        let target = d.join("lib");

        for (placement, expected_flag) in [
            (ImportPlacement::CopyOnly, "--placement=copy"),
            (ImportPlacement::MoveInPlace, "--placement=move"),
            (ImportPlacement::InPlaceNoMove, "--placement=in-place"),
        ] {
            stage(d, SKIPPED);
            importer
                .import_with_placement(
                    &[&src],
                    &target,
                    ImportMode::Singleton,
                    &DriverChoice::Auto,
                    DuplicateRun::ReportRemovals,
                    placement,
                )
                .await;
            let args = driver_args_seen(d);
            let sep = args.iter().position(|a| a == "--").expect("missing --");
            assert!(args[..sep].iter().any(|a| a == "--files-only"));
            assert!(
                args[..sep].iter().any(|a| a == expected_flag),
                "expected {expected_flag} before -- in {args:?}"
            );
            assert!(
                !args[sep + 1..].iter().any(|a| a == "-M"),
                "beet import must never receive -M: {:?}",
                &args[sep + 1..]
            );
        }

        for pretend in [false, true] {
            stage(d, SKIPPED);
            importer
                .rematch_in_place(
                    &[&src],
                    &target,
                    ImportMode::Album,
                    &DriverChoice::Auto,
                    pretend,
                )
                .await;
            let args = driver_args_seen(d);
            let sep = args.iter().position(|a| a == "--").expect("missing --");
            let expected_dup = if pretend {
                "keep-no-remove"
            } else {
                "replace-same-path"
            };
            assert_eq!(
                args[4], expected_dup,
                "rematch duplicates mode mismatch for pretend={pretend}: {args:?}"
            );
            assert!(
                args[..sep].iter().any(|a| a == "--placement=in-place"),
                "rematch must pass --placement=in-place before --: {args:?}"
            );
            assert_eq!(
                args[..sep].iter().any(|a| a == "--dry-run"),
                pretend,
                "rematch dry-run mismatch for pretend={pretend}: {args:?}"
            );
            let beet_subargs = &args[sep + 1..];
            assert!(
                !beet_subargs.iter().any(|a| a == "-M" || a == "-p"),
                "beet import must never receive -M or -p: {beet_subargs:?}"
            );
        }
    }

    #[tokio::test]
    async fn register_in_place_batch_passes_skip_or_keep_no_remove_flag() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let importer = driver_importer(d).await;
        let src = d.join("src");
        let target = d.join("lib");

        for (policy, expected_dup) in [
            (RegisterDuplicates::Skip, "skip"),
            (RegisterDuplicates::KeepNoRemove, "keep-no-remove"),
        ] {
            stage(d, SKIPPED);
            importer
                .register_in_place_batch(&[&src], &target, ImportMode::Album, policy)
                .await;
            let args = driver_args_seen(d);
            assert_eq!(
                args[4], expected_dup,
                "expected {expected_dup} for {policy:?}, got {args:?}"
            );
            assert_eq!(args[5], "register");
        }
    }

    #[test]
    fn replace_same_path_dedupes_prior_db_rows_and_empty_albums_without_deleting_files() {
        let script = r#"
import ast, os, sys

src = sys.stdin.read()
tree = ast.parse(src, filename="import.py")

# Extract DUPLICATES, KEEPS_LIBRARY, and _dedupe_same_path_items directly from import.py.
wanted_assigns = {"DUPLICATES", "KEEPS_LIBRARY"}
wanted_funcs = {"_dedupe_same_path_items"}
ns = {}

class _FakeUtil:
    @staticmethod
    def normpath(p):
        return os.path.normpath(p)

ns["util"] = _FakeUtil

for node in tree.body:
    if isinstance(node, ast.Assign):
        names = {t.id for t in node.targets if isinstance(t, ast.Name)}
        if names & wanted_assigns:
            exec(compile(ast.Module(body=[node], type_ignores=[]), "import.py", "exec"), ns)
    elif isinstance(node, ast.FunctionDef) and node.name in wanted_funcs:
        exec(compile(ast.Module(body=[node], type_ignores=[]), "import.py", "exec"), ns)

assert "replace-same-path" in ns["DUPLICATES"]
assert "replace-same-path" in ns["KEEPS_LIBRARY"]

class FakeItem:
    def __init__(self, lib, id, path, album_id=None):
        self.lib = lib
        self.id = id
        self.path = path
        self.album_id = album_id
        self.removed_calls = []

    def remove(self, delete=False, with_album=True):
        self.removed_calls.append((delete, with_album))
        self.lib._items = [i for i in self.lib._items if i.id != self.id]

class FakeAlbum:
    def __init__(self, lib, id):
        self.lib = lib
        self.id = id
        self.removed_calls = []

    def items(self):
        return [i for i in self.lib._items if i.album_id == self.id]

    def remove(self, delete=False, with_items=True):
        self.removed_calls.append((delete, with_items))
        self.lib._albums.pop(self.id, None)

class FakeLib:
    def __init__(self):
        self._items = []
        self._albums = {}

    def items(self):
        return list(self._items)

    def get_album(self, aid):
        return self._albums.get(aid)

lib = FakeLib()
# Prior album 10 has 2 tracks, both re-imported into new album 20.
old_alb = FakeAlbum(lib, 10)
# Prior album 11 has 2 tracks, only 1 of which shares a path with a newly imported singleton.
partial_alb = FakeAlbum(lib, 11)
new_alb = FakeAlbum(lib, 20)
lib._albums = {10: old_alb, 11: partial_alb, 20: new_alb}

old_a = FakeItem(lib, 1, b"/music/Artist/01.flac", album_id=10)
old_b = FakeItem(lib, 2, b"/music/Artist/02.flac", album_id=10)
old_c = FakeItem(lib, 3, b"/music/Other/01.flac", album_id=11)
other_d = FakeItem(lib, 4, b"/music/Other/02.flac", album_id=11)
new_a = FakeItem(lib, 5, b"/music/Artist/./01.flac", album_id=20)
new_b = FakeItem(lib, 6, b"/music/Artist/02.flac", album_id=20)
new_c = FakeItem(lib, 7, b"/music/Other/01.flac", album_id=None)
lib._items = [old_a, old_b, old_c, other_d, new_a, new_b, new_c]

ns["_dedupe_same_path_items"](lib, [new_a, new_b, new_c])

remaining_ids = sorted(i.id for i in lib.items())
assert remaining_ids == [4, 5, 6, 7], f"unexpected remaining items: {remaining_ids}"
for removed in (old_a, old_b, old_c):
    assert removed.removed_calls == [(False, False)], f"must remove DB-only: {removed.removed_calls}"
assert 10 not in lib._albums and old_alb.removed_calls == [(False, False)]
assert 11 in lib._albums and partial_alb.removed_calls == []
assert 20 in lib._albums and new_alb.removed_calls == []
"#;
        let mut child = std::process::Command::new("python3")
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("python3 must be available to validate import.py");
        use std::io::Write;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(IMPORT_PY.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(
            out.status.success(),
            "import.py replace-same-path test failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[tokio::test]
    async fn importer_resolves_overlay_for_health_import_and_library_ops() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let base = d.join("base.yaml");
        let overlay = d.join("override.yaml");
        let seen_probe_cfg = d.join("seen_probe_cfg");
        let seen_import_cfg = d.join("seen_import_cfg");
        let seen_beet_cfg = d.join("seen_beet_cfg");
        let merge_mode = d.join("merge_mode");
        std::fs::write(&base, "plugins: musicbrainz\n").unwrap();
        std::fs::write(&overlay, "match:\n  strong_rec_thresh: 0.25\n").unwrap();
        std::fs::write(&merge_mode, "ok").unwrap();

        let ready = ready_report(&d.display().to_string());
        // Fake python distinguishes merge.py (6 args: -P -c <script> <base> <overlay> <out>),
        // probe.py (4 args: -P -c <script> <cfg>), and import.py (args include "--").
        let python = script(
            d,
            "fake_python",
            &format!(
                r#"if [ "$#" -eq 6 ] && [ "$4" = "{base}" ]; then
    if [ "$(cat "{merge_mode}")" = "fail" ]; then
        echo "configuration error: bad overlay" >&2
        exit 1
    fi
    cat "$4" "$5" > "$6"
    exit 0
fi
if [ "$#" -eq 4 ]; then
    printf '%s' "$4" > "{seen_probe_cfg}"
    printf '%s\n' '{ready}'
    exit 0
fi
# import.py invocation: find the arg after -c following --
prev=""
after_sep=0
for arg in "$@"; do
    if [ "$arg" = "--" ]; then after_sep=1; continue; fi
    if [ "$after_sep" -eq 1 ] && [ "$prev" = "-c" ]; then
        printf '%s' "$arg" > "{seen_import_cfg}"
        break
    fi
    prev="$arg"
done
echo "Skipping /tmp/dummy."
"#,
                base = base.display(),
                merge_mode = merge_mode.display(),
                seen_probe_cfg = seen_probe_cfg.display(),
                seen_import_cfg = seen_import_cfg.display(),
                ready = ready,
            ),
        )
        .await;

        let beet = script(
            d,
            "fake_beet",
            &format!(
                r#"prev=""
for arg in "$@"; do
    if [ "$prev" = "-c" ]; then
        printf '%s' "$arg" > "{seen_beet_cfg}"
        break
    fi
    prev="$arg"
done
exit 0
"#,
                seen_beet_cfg = seen_beet_cfg.display(),
            ),
        )
        .await;

        let importer = BeetsImporter::new(BeetsSettings {
            config: base.clone(),
            config_overlay: Some(overlay.clone()),
            beet,
            python: Some(python),
            libraries: d.join("libraries"),
            limits: SHORT,
            musicbrainz: None,
        });

        // Health probe runs against the merged file, reports Overlay fact, and is not stale.
        let health = importer.refresh_health().await;
        assert_eq!(health.level, HealthLevel::Ready);
        assert!(health
            .facts
            .contains(&("Config".into(), base.display().to_string())));
        assert!(health
            .facts
            .contains(&("Overlay".into(), overlay.display().to_string())));
        let probed_cfg = PathBuf::from(std::fs::read_to_string(&seen_probe_cfg).unwrap());
        assert_ne!(probed_cfg, base);
        assert!(std::fs::read_to_string(&probed_cfg)
            .unwrap()
            .contains("strong_rec_thresh: 0.25"));
        assert!(!importer.health_stale().await);

        // Import passes the merged config (not raw base).
        let src = d.join("src");
        let target = d.join("lib");
        importer
            .import(
                &[&src],
                &target,
                ImportMode::Singleton,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert_eq!(
            PathBuf::from(std::fs::read_to_string(&seen_import_cfg).unwrap()),
            probed_cfg
        );

        // Library op (inspect_file) also passes the merged config.
        let db_dir = library::library_folder(&d.join("libraries"), &target);
        std::fs::create_dir_all(&db_dir).unwrap();
        std::fs::write(db_dir.join(".beets_library.db"), "").unwrap();
        let _ = importer.inspect_file(&target, &target.join("a.flac")).await;
        assert_eq!(
            PathBuf::from(std::fs::read_to_string(&seen_beet_cfg).unwrap()),
            probed_cfg
        );

        // Editing overlay marks health stale and surfaces overlay failure as Broken.
        std::fs::write(&merge_mode, "fail").unwrap();
        let tmp = d.join("override.tmp");
        std::fs::write(&tmp, "broken: [yaml\n").unwrap();
        std::fs::rename(&tmp, &overlay).unwrap();
        assert!(importer.health_stale().await);

        let broken = importer.refresh_health().await;
        assert_eq!(broken.level, HealthLevel::Broken);
        assert_eq!(broken.issues[0].title, "beets config overlay failed");
        assert!(broken.issues[0].detail.contains("bad overlay"));

        // Import also refuses/fails cleanly with the overlay error instead of using stale config.
        let failed = importer
            .import(
                &[&src],
                &target,
                ImportMode::Singleton,
                &DriverChoice::Auto,
                DuplicateRun::AsConfigured,
            )
            .await;
        assert!(matches!(
            failed.outcome,
            ImportOutcome::Failed {
                kind: FailKind::Setup,
                ref message,
            } if message.contains("bad overlay")
        ));
    }
}
