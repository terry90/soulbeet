//! Resolves an optional `BEETS_CONFIG_OVERLAY` YAML file on top of the base
//! `BEETS_CONFIG` file into immutable, reference-counted generation files
//! inside a private `0700` temp directory so concurrent operations never see
//! an in-flight config unlinked or mutated underneath them.

use super::probe::{stamp, Stamp};
use super::runner::{run_beet, RunEnd, RunLimits, RunSpec, Stream};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MERGE_PY: &str = include_str!("merge.py");

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OverlayError {
    NoPython,
    Timeout { elapsed: Duration, tail: String },
    Failed(String),
}

impl OverlayError {
    pub(crate) fn message(&self) -> String {
        match self {
            OverlayError::NoPython => super::NO_PYTHON.to_string(),
            OverlayError::Timeout { elapsed, .. } => format!(
                "Timed out after {}s while merging BEETS_CONFIG_OVERLAY",
                elapsed.as_secs()
            ),
            OverlayError::Failed(msg) => msg.clone(),
        }
    }
}

/// Private `0700` directory holding immutable merged YAML generations.
/// Removed automatically once the cache and every in-flight `OverlayFile` drop.
#[derive(Debug)]
struct OverlayDir(PathBuf);

impl OverlayDir {
    fn create() -> Result<Self, std::io::Error> {
        let dir = std::env::temp_dir().join(format!(
            "soulbeet-beets-overlay-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::DirBuilder::new().mode(0o700).create(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for OverlayDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One immutable merged config generation. Unlinked when the last holder drops.
#[derive(Debug)]
pub(crate) struct OverlayFile {
    path: PathBuf,
    _dir: Arc<OverlayDir>,
}

impl Drop for OverlayFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Effective `-c` config path plus an optional RAII guard keeping the merged
/// generation file alive for the duration of an operation.
#[derive(Debug)]
pub(crate) struct ResolvedConfig {
    path: PathBuf,
    _guard: Option<Arc<OverlayFile>>,
}

impl ResolvedConfig {
    pub(crate) fn direct(path: PathBuf) -> Self {
        Self { path, _guard: None }
    }

    pub(crate) fn overlay(file: Arc<OverlayFile>) -> Self {
        let path = file.path.clone();
        Self {
            path,
            _guard: Some(file),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    pub(crate) fn into_parts(self) -> (PathBuf, Option<Arc<OverlayFile>>) {
        (self.path, self._guard)
    }
}

struct CacheState {
    dir: Option<Arc<OverlayDir>>,
    entry: Option<(Stamp, Stamp, Arc<OverlayFile>)>,
}

/// Caches the latest merged base + overlay YAML generation and regenerates a
/// fresh immutable file whenever either input file's metadata stamp changes or
/// the cached file disappears.
pub(crate) struct OverlayCache {
    next_gen: AtomicU64,
    state: tokio::sync::Mutex<CacheState>,
}

impl OverlayCache {
    pub(crate) fn new() -> Self {
        Self {
            next_gen: AtomicU64::new(1),
            state: tokio::sync::Mutex::new(CacheState {
                dir: None,
                entry: None,
            }),
        }
    }

    pub(crate) async fn resolve(
        &self,
        base: &Path,
        overlay: &Path,
        python: Option<&Path>,
    ) -> Result<ResolvedConfig, OverlayError> {
        self.resolve_with_limits(base, overlay, python, RunLimits::OVERLAY_MERGE)
            .await
    }

    async fn resolve_with_limits(
        &self,
        base: &Path,
        overlay: &Path,
        python: Option<&Path>,
        limits: RunLimits,
    ) -> Result<ResolvedConfig, OverlayError> {
        let mut guard = self.state.lock().await;

        // Take stamps before running merge.py so an edit made while it runs
        // invalidates the cache on the next call.
        let before_base = stamp(base).await;
        let before_overlay = stamp(overlay).await;

        if let (Some(b), Some(o)) = (&before_base, &before_overlay) {
            if let Some((cb, co, file)) = &guard.entry {
                if cb == b
                    && co == o
                    && tokio::fs::try_exists(&file.path).await.unwrap_or(false)
                {
                    return Ok(ResolvedConfig::overlay(Arc::clone(file)));
                }
            }
        }

        let Some(python) = python else {
            guard.entry = None;
            return Err(OverlayError::NoPython);
        };

        let dir = match &guard.dir {
            Some(existing) if tokio::fs::try_exists(&existing.0).await.unwrap_or(false) => {
                Arc::clone(existing)
            }
            _ => {
                let created = Arc::new(OverlayDir::create().map_err(|e| {
                    guard.entry = None;
                    OverlayError::Failed(format!(
                        "Could not create temp dir for BEETS_CONFIG_OVERLAY: {e}"
                    ))
                })?);
                guard.dir = Some(Arc::clone(&created));
                created
            }
        };

        let gen = self.next_gen.fetch_add(1, Ordering::Relaxed);
        let output_path = dir.0.join(format!("overlay-{gen}.yaml"));

        let spec = RunSpec {
            program: python,
            args: vec![
                "-P".into(),
                "-c".into(),
                MERGE_PY.into(),
                base.into(),
                overlay.into(),
                output_path.clone().into(),
            ],
            limits,
        };
        let mut stderr_lines = Vec::new();
        let started = Instant::now();
        let outcome = run_beet(spec, &mut |stream, line| {
            if stream == Stream::Stderr && !line.trim().is_empty() {
                stderr_lines.push(line.to_string());
            }
        })
        .await;

        match outcome.end {
            RunEnd::Exited(status) if status.success() => {
                let file = Arc::new(OverlayFile {
                    path: output_path,
                    _dir: dir,
                });
                guard.entry = before_base
                    .zip(before_overlay)
                    .map(|(b, o)| (b, o, Arc::clone(&file)));
                Ok(ResolvedConfig::overlay(file))
            }
            RunEnd::Exited(status) => {
                guard.entry = None;
                let _ = tokio::fs::remove_file(&output_path).await;
                let detail = if !stderr_lines.is_empty() {
                    stderr_lines.join("\n")
                } else if !outcome.tail.trim().is_empty() {
                    outcome.tail
                } else {
                    format!("merge exited with {status}")
                };
                Err(OverlayError::Failed(detail))
            }
            RunEnd::Idle | RunEnd::Total => {
                guard.entry = None;
                let _ = tokio::fs::remove_file(&output_path).await;
                Err(OverlayError::Timeout {
                    elapsed: started.elapsed(),
                    tail: outcome.tail,
                })
            }
            RunEnd::SpawnFailed(e) => {
                guard.entry = None;
                let _ = tokio::fs::remove_file(&output_path).await;
                Err(OverlayError::Failed(format!(
                    "Could not run {} to merge BEETS_CONFIG_OVERLAY: {e}",
                    python.display()
                )))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::io::AsyncWriteExt;

    async fn fake_python(dir: &Path, name: &str, body: &str) -> PathBuf {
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

    #[tokio::test]
    async fn caches_generations_preserves_in_flight_handles_and_cleans_up_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let base = d.join("base.yaml");
        let overlay = d.join("override.yaml");
        let calls = d.join("calls.log");
        let mode = d.join("mode");
        std::fs::write(&base, "plugins: musicbrainz\n").unwrap();
        std::fs::write(&overlay, "match:\n  strong_rec_thresh: 0.2\n").unwrap();
        std::fs::write(&mode, "ok").unwrap();

        let py = fake_python(
            d,
            "fake_python",
            &format!(
                r#"echo call >> "{calls}"
if [ "$(cat "{mode}")" = "fail" ]; then
    echo "configuration error: bad yaml in $5" >&2
    exit 1
fi
cat "$4" "$5" > "$6"
"#,
                calls = calls.display(),
                mode = mode.display(),
            ),
        )
        .await;

        let cache = OverlayCache::new();
        let first = cache.resolve(&base, &overlay, Some(&py)).await.unwrap();
        let first_path = first.path().to_path_buf();
        let temp_dir = first_path.parent().unwrap().to_path_buf();
        assert!(first_path.exists());
        assert_eq!(
            std::fs::metadata(&temp_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);

        // Second call with unchanged files hits cache (no second subprocess).
        let second = cache.resolve(&base, &overlay, Some(&py)).await.unwrap();
        assert_eq!(first.path(), second.path());
        assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 1);
        drop(second);

        // Editing overlay creates a NEW generation file while keeping `first` alive for in-flight readers.
        let tmp = d.join("override.tmp");
        std::fs::write(&tmp, "match:\n  strong_rec_thresh: 0.35\n").unwrap();
        std::fs::rename(&tmp, &overlay).unwrap();
        let updated = cache.resolve(&base, &overlay, Some(&py)).await.unwrap();
        assert_ne!(first.path(), updated.path());
        assert!(first_path.exists(), "in-flight generation must stay alive");
        assert!(std::fs::read_to_string(updated.path())
            .unwrap()
            .contains("0.35"));
        assert_eq!(std::fs::read_to_string(&calls).unwrap().lines().count(), 2);

        // Dropping `first` unlinks the superseded generation immediately.
        drop(first);
        assert!(!first_path.exists());

        // A failing merge clears the cache without unlinking an active in-flight handle (`updated`).
        let updated_path = updated.path().to_path_buf();
        std::fs::write(&mode, "fail").unwrap();
        let tmp2 = d.join("override2.tmp");
        std::fs::write(&tmp2, "bad: [yaml\n").unwrap();
        std::fs::rename(&tmp2, &overlay).unwrap();
        let err = cache.resolve(&base, &overlay, Some(&py)).await.unwrap_err();
        assert!(
            matches!(err, OverlayError::Failed(ref msg) if msg.contains("bad yaml")),
            "unexpected error: {err:?}"
        );
        assert!(
            updated_path.exists(),
            "failed concurrent refresh must not unlink an in-flight operation's config"
        );
        drop(updated);
        assert!(!updated_path.exists());

        // Dropping the cache removes the private 0700 temp directory.
        drop(cache);
        assert!(!temp_dir.exists());
    }

    #[tokio::test]
    async fn timeout_returns_overlay_timeout_variant() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let base = d.join("base.yaml");
        let overlay = d.join("override.yaml");
        std::fs::write(&base, "plugins: musicbrainz\n").unwrap();
        std::fs::write(&overlay, "match:\n  strong_rec_thresh: 0.2\n").unwrap();

        let py = fake_python(d, "slow_python", "sleep 5").await;
        let cache = OverlayCache::new();
        let err = cache
            .resolve_with_limits(
                &base,
                &overlay,
                Some(&py),
                RunLimits {
                    idle: Duration::from_millis(100),
                    total: Duration::from_millis(200),
                    drain: Duration::from_millis(100),
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(err, OverlayError::Timeout { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn missing_python_returns_no_python() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base.yaml");
        let overlay = dir.path().join("override.yaml");
        std::fs::write(&base, "plugins: musicbrainz\n").unwrap();
        std::fs::write(&overlay, "match:\n  strong_rec_thresh: 0.2\n").unwrap();

        let cache = OverlayCache::new();
        assert_eq!(
            cache.resolve(&base, &overlay, None).await.unwrap_err(),
            OverlayError::NoPython
        );
    }
}
