use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::features::l2_normalize;
use super::index::SonicSemanticMeta;

pub const DEFAULT_SONIC_DIR: &str = "/opt/sonic";
pub const DEFAULT_SONIC_MODEL_NAME: &str = "discogs-effnet-bsdynamic-1";
pub const DEFAULT_SONIC_MODEL_FILE: &str = "discogs-effnet-bsdynamic-1.onnx";
pub const FALLBACK_SONIC_MODEL_FILE: &str = "discogs-effnet-bs64-1.onnx";
pub const DEFAULT_TRACK_TIMEOUT: Duration = Duration::from_secs(50);

const MAX_STDERR_LINES: usize = 32;

/// Result of probing the local filesystem and PATH for the Python/ONNX sonic runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SonicRuntimeInfo {
    pub available: bool,
    pub sonic_dir: PathBuf,
    pub worker_script: PathBuf,
    pub model_path: PathBuf,
    pub site_packages: PathBuf,
    pub python_bin: Option<PathBuf>,
    pub ffmpeg_bin: Option<PathBuf>,
    pub model_name: String,
    pub missing_reason: Option<String>,
}

/// Probes the local environment for the sonic analysis worker, ONNX model, site-packages,
/// `python3`, and `ffmpeg`.
///
/// Overrides for local development/testing:
/// - `SOULBEET_SONIC_DIR` (defaults to `/opt/sonic`)
/// - `SOULBEET_FFMPEG_BIN` (defaults to `/usr/local/bin/ffmpeg` or `ffmpeg` on `PATH`)
/// - `SOULBEET_PYTHON_BIN` (defaults to `python3` on `PATH`)
pub fn probe_sonic_runtime() -> SonicRuntimeInfo {
    let sonic_dir = std::env::var("SOULBEET_SONIC_DIR")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SONIC_DIR));

    let ffmpeg_override = std::env::var("SOULBEET_FFMPEG_BIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let python_override = std::env::var("SOULBEET_PYTHON_BIN")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let model_override = std::env::var("SOULBEET_SONIC_MODEL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut info = probe_sonic_runtime_with(
        &sonic_dir,
        ffmpeg_override.as_deref(),
        python_override.as_deref(),
    );
    if let Some(custom_model) = model_override {
        let custom_path = PathBuf::from(custom_model);
        if custom_path.is_file() {
            info.model_name = custom_path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_SONIC_MODEL_NAME)
                .to_string();
            info.model_path = custom_path;
            // Recompute availability with the overridden model path.
            let mut missing = Vec::new();
            if !info.worker_script.is_file() {
                missing.push(format!("worker script ({})", info.worker_script.display()));
            }
            if !info.site_packages.is_dir() {
                missing.push(format!("site-packages ({})", info.site_packages.display()));
            }
            if info.python_bin.is_none() {
                missing.push("python3 binary".to_string());
            }
            if info.ffmpeg_bin.is_none() {
                missing.push("ffmpeg binary".to_string());
            }
            info.available = missing.is_empty();
            info.missing_reason = (!info.available).then(|| format!("missing {}", missing.join(", ")));
        }
    }
    info
}

/// Deterministic probe helper for unit tests and custom runtime directories.
pub fn probe_sonic_runtime_with(
    sonic_dir: &Path,
    ffmpeg_override: Option<&str>,
    python_override: Option<&str>,
) -> SonicRuntimeInfo {
    let worker_script = sonic_dir.join("worker.py");
    let model_path = resolve_model_path(sonic_dir);
    let model_name = model_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_SONIC_MODEL_NAME)
        .to_string();
    let site_packages = resolve_site_packages(sonic_dir);

    let python_bin = match python_override {
        Some(raw) => resolve_executable(raw),
        None => find_in_path("python3"),
    };

    let ffmpeg_bin = match ffmpeg_override {
        Some(raw) => resolve_executable(raw),
        None => {
            let local_bin = Path::new("/usr/local/bin/ffmpeg");
            if is_executable_file(local_bin) {
                Some(local_bin.to_path_buf())
            } else {
                find_in_path("ffmpeg")
            }
        }
    };

    let mut missing = Vec::new();
    if !worker_script.is_file() {
        missing.push(format!("worker script ({})", worker_script.display()));
    }
    if !model_path.is_file() {
        missing.push(format!("ONNX model ({})", model_path.display()));
    }
    if !site_packages.is_dir() {
        missing.push(format!("site-packages ({})", site_packages.display()));
    }
    if python_bin.is_none() {
        missing.push("python3 binary".to_string());
    }
    if ffmpeg_bin.is_none() {
        missing.push("ffmpeg binary".to_string());
    }

    let available = missing.is_empty();
    let missing_reason = (!available).then(|| format!("missing {}", missing.join(", ")));

    SonicRuntimeInfo {
        available,
        sonic_dir: sonic_dir.to_path_buf(),
        worker_script,
        model_path,
        site_packages,
        python_bin,
        ffmpeg_bin,
        model_name,
        missing_reason,
    }
}

fn resolve_model_path(sonic_dir: &Path) -> PathBuf {
    let primary = sonic_dir.join("models").join(DEFAULT_SONIC_MODEL_FILE);
    if primary.is_file() {
        return primary;
    }
    let fallback = sonic_dir.join("models").join(FALLBACK_SONIC_MODEL_FILE);
    if fallback.is_file() {
        return fallback;
    }
    primary
}

fn resolve_site_packages(sonic_dir: &Path) -> PathBuf {
    let preferred = sonic_dir.join("lib/python3.11/site-packages");
    if preferred.is_dir() {
        return preferred;
    }
    // Allow local dev environments with another python3.x directory under `<sonic_dir>/lib/`.
    if let Ok(entries) = std::fs::read_dir(sonic_dir.join("lib")) {
        let mut candidates: Vec<PathBuf> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let name = e.file_name();
                let name_str = name.to_string_lossy();
                if name_str.starts_with("python3.") {
                    let sp = e.path().join("site-packages");
                    if sp.is_dir() {
                        return Some(sp);
                    }
                }
                None
            })
            .collect();
        candidates.sort();
        if let Some(found) = candidates.into_iter().next() {
            return found;
        }
    }
    preferred
}

fn resolve_executable(raw: &str) -> Option<PathBuf> {
    let p = Path::new(raw);
    if p.components().count() > 1 {
        is_executable_file(p).then(|| p.to_path_buf())
    } else {
        find_in_path(raw)
    }
}

fn find_in_path(binary: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(binary);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Errors produced while spawning or communicating with a [`SonicWorkerProcess`].
#[derive(Debug, Error)]
pub enum SonicWorkerError {
    #[error("sonic runtime is unavailable: {0}")]
    Unavailable(String),
    #[error("failed to spawn sonic worker: {0}")]
    Spawn(String),
    #[error("sonic worker I/O error: {0}")]
    Io(String),
    #[error("sonic worker timed out after {0:?}")]
    Timeout(Duration),
    #[error("sonic worker exited unexpectedly{stderr}")]
    Crashed { stderr: String },
    #[error("sonic worker returned invalid response: {0}")]
    Protocol(String),
    #[error("sonic analysis failed: {0}")]
    AnalysisFailed(String),
}

/// Parsed audio analysis output for a single track.
#[derive(Debug, Clone, PartialEq)]
pub struct SonicAnalysisResult {
    pub bpm: Option<f32>,
    pub camelot_key: Option<String>,
    pub energy: Option<f32>,
    pub embedding: Vec<f32>,
    pub embedding_norm: Option<f32>,
    pub discogs_tags: Vec<(u16, f32)>,
    pub moodtheme_tags: Vec<(u8, f32)>,
    pub semantic: Option<Box<SonicSemanticMeta>>,
}

#[derive(Serialize)]
struct AnalyzeRequest<'a> {
    cmd: &'static str,
    input: &'a str,
    headers: &'a HashMap<String, String>,
}

#[derive(Deserialize)]
struct WorkerResponse {
    ok: bool,
    #[serde(default)]
    bpm: Option<f32>,
    #[serde(default)]
    camelot_key: Option<String>,
    #[serde(default)]
    energy: Option<f32>,
    #[serde(default)]
    embedding: Vec<f32>,
    #[serde(default)]
    embedding_norm: Option<f32>,
    #[serde(default)]
    discogs_tags: Vec<(u16, f32)>,
    #[serde(default)]
    moodtheme_tags: Vec<(u8, f32)>,
    #[serde(default)]
    p_instrumental: Option<f32>,
    #[serde(default)]
    p_danceable: Option<f32>,
    #[serde(default)]
    p_acoustic: Option<f32>,
    #[serde(default)]
    p_aggressive: Option<f32>,
    #[serde(default)]
    p_relaxed: Option<f32>,
    #[serde(default)]
    p_happy: Option<f32>,
    #[serde(default)]
    p_sad: Option<f32>,
    #[serde(default)]
    p_party: Option<f32>,
    #[serde(default)]
    p_engagement: Option<f32>,
    #[serde(default)]
    p_approachability: Option<f32>,
    #[serde(default)]
    error: Option<String>,
}

fn parse_worker_response(line: &str) -> Result<SonicAnalysisResult, SonicWorkerError> {
    let trimmed = line.trim();
    let resp: WorkerResponse = serde_json::from_str(trimmed)
        .map_err(|e| SonicWorkerError::Protocol(format!("{e}: {trimmed}")))?;

    if !resp.ok {
        return Err(SonicWorkerError::AnalysisFailed(
            resp.error
                .unwrap_or_else(|| "unknown sonic worker failure".into()),
        ));
    }

    let mut embedding = resp.embedding;
    if embedding.is_empty() || !l2_normalize(&mut embedding) {
        return Err(SonicWorkerError::Protocol(
            "worker returned empty or zero-norm embedding".into(),
        ));
    }

    let discogs_tags: Vec<(u16, f32)> = resp
        .discogs_tags
        .into_iter()
        .filter(|&(idx, p)| idx < 400 && p.is_finite())
        .map(|(idx, p)| (idx, p.clamp(0.0, 1.0)))
        .collect();
    let moodtheme_tags: Vec<(u8, f32)> = resp
        .moodtheme_tags
        .into_iter()
        .filter(|&(idx, p)| idx < 56 && p.is_finite())
        .map(|(idx, p)| (idx, p.clamp(0.0, 1.0)))
        .collect();
    let heads = [
        resp.p_instrumental,
        resp.p_danceable,
        resp.p_acoustic,
        resp.p_aggressive,
        resp.p_relaxed,
        resp.p_happy,
        resp.p_sad,
        resp.p_party,
        resp.p_engagement,
        resp.p_approachability,
    ];
    let semantic = SonicSemanticMeta::from_raw(&discogs_tags, &moodtheme_tags, heads).map(Box::new);

    Ok(SonicAnalysisResult {
        bpm: resp.bpm.filter(|v| v.is_finite() && *v > 0.0),
        camelot_key: resp
            .camelot_key
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty()),
        energy: resp.energy.filter(|v| v.is_finite()),
        embedding,
        embedding_norm: resp.embedding_norm.filter(|v| v.is_finite() && *v > 0.0),
        discogs_tags,
        moodtheme_tags,
        semantic,
    })
}

/// Long-lived isolated Python worker process (`nice -n 15 python3 -I worker.py`) that analyzes
/// audio tracks via newline-delimited JSON on stdin/stdout.
///
/// Auth headers and stream URLs are passed exclusively over stdin JSON, never via command-line
/// arguments.
pub struct SonicWorkerProcess {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr_lines: Arc<Mutex<VecDeque<String>>>,
    stderr_task: Option<JoinHandle<()>>,
    timeout: Duration,
}

impl SonicWorkerProcess {
    /// Spawns a new worker process from a verified [`SonicRuntimeInfo`].
    pub fn spawn(runtime: &SonicRuntimeInfo) -> Result<Self, SonicWorkerError> {
        if !runtime.available {
            return Err(SonicWorkerError::Unavailable(
                runtime
                    .missing_reason
                    .clone()
                    .unwrap_or_else(|| "sonic runtime probe failed".into()),
            ));
        }
        let python_bin = runtime
            .python_bin
            .as_ref()
            .ok_or_else(|| SonicWorkerError::Unavailable("missing python3 binary".into()))?;
        let ffmpeg_bin = runtime
            .ffmpeg_bin
            .as_ref()
            .ok_or_else(|| SonicWorkerError::Unavailable("missing ffmpeg binary".into()))?;

        let mut cmd = if let Some(nice_bin) = find_in_path("nice") {
            let mut c = Command::new(nice_bin);
            c.arg("-n").arg("15").arg(python_bin);
            c
        } else {
            Command::new(python_bin)
        };

        cmd.arg("-I")
            .arg(&runtime.worker_script)
            .env("PYTHONPATH", &runtime.site_packages)
            .env("SOULBEET_SONIC_SITE_PACKAGES", &runtime.site_packages)
            .env("OMP_NUM_THREADS", "1")
            .env("ORT_INTRA_OP_NUM_THREADS", "1")
            .env("ORT_INTER_OP_NUM_THREADS", "1")
            .env("SOULBEET_SONIC_MODEL", &runtime.model_path)
            .env("SOULBEET_FFMPEG_BIN", ffmpeg_bin)
            .env("PYTHONUNBUFFERED", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(unix)]
        cmd.process_group(0);

        let mut child = cmd
            .spawn()
            .map_err(|e| SonicWorkerError::Spawn(e.to_string()))?;

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| SonicWorkerError::Spawn("missing child stdin".into()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SonicWorkerError::Spawn("missing child stdout".into()))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| SonicWorkerError::Spawn("missing child stderr".into()))?;

        let stderr_lines = Arc::new(Mutex::new(VecDeque::with_capacity(MAX_STDERR_LINES)));
        let stderr_buf = stderr_lines.clone();
        let stderr_task = tokio::spawn(async move {
            let mut reader = BufReader::new(stderr);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        let trimmed = line.trim_end().to_string();
                        if !trimmed.is_empty() {
                            if let Ok(mut guard) = stderr_buf.lock() {
                                if guard.len() >= MAX_STDERR_LINES {
                                    guard.pop_front();
                                }
                                guard.push_back(trimmed);
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
            stderr_lines,
            stderr_task: Some(stderr_task),
            timeout: DEFAULT_TRACK_TIMEOUT,
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Analyzes a single audio input (local file path or authenticated stream URL).
    pub async fn analyze(
        &mut self,
        input: &str,
        headers: &HashMap<String, String>,
    ) -> Result<SonicAnalysisResult, SonicWorkerError> {
        let req = AnalyzeRequest {
            cmd: "analyze",
            input,
            headers,
        };
        let mut payload =
            serde_json::to_string(&req).map_err(|e| SonicWorkerError::Protocol(e.to_string()))?;
        payload.push('\n');

        let deadline = Instant::now() + self.timeout;

        let write_res = {
            let stdin = self
                .stdin
                .as_mut()
                .ok_or_else(|| SonicWorkerError::Io("worker stdin already closed".into()))?;
            tokio::time::timeout_at(deadline, async {
                stdin.write_all(payload.as_bytes()).await?;
                stdin.flush().await
            })
            .await
        };

        match write_res {
            Err(_) => {
                self.force_kill().await;
                return Err(SonicWorkerError::Timeout(self.timeout));
            }
            Ok(Err(e)) => {
                let stderr = self.capture_stderr_after_exit().await;
                if !stderr.is_empty() {
                    return Err(SonicWorkerError::Crashed { stderr });
                }
                return Err(SonicWorkerError::Io(e.to_string()));
            }
            Ok(Ok(())) => {}
        }

        let mut line = String::new();
        let read_res = tokio::time::timeout_at(deadline, self.stdout.read_line(&mut line)).await;
        match read_res {
            Err(_) => {
                self.force_kill().await;
                return Err(SonicWorkerError::Timeout(self.timeout));
            }
            Ok(Err(e)) => {
                return Err(SonicWorkerError::Io(e.to_string()));
            }
            Ok(Ok(0)) => {
                let stderr = self.capture_stderr_after_exit().await;
                return Err(SonicWorkerError::Crashed { stderr });
            }
            Ok(Ok(_)) => {}
        }

        parse_worker_response(&line)
    }

    /// Gracefully closes stdin and terminates the worker process (and its process group on Unix).
    pub async fn shutdown(mut self) {
        drop(self.stdin.take());
        let exited = tokio::time::timeout(Duration::from_millis(500), self.child.wait()).await;
        if exited.is_err() {
            kill_child_process_group(&self.child);
            let _ = self.child.start_kill();
            let _ = self.child.wait().await;
        }
        if let Some(handle) = self.stderr_task.take() {
            let _ = tokio::time::timeout(Duration::from_millis(200), handle).await;
        }
    }

    async fn force_kill(&mut self) {
        drop(self.stdin.take());
        kill_child_process_group(&self.child);
        let _ = self.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
    }

    async fn capture_stderr_after_exit(&mut self) -> String {
        let _ = tokio::time::timeout(Duration::from_millis(250), self.child.wait()).await;
        if let Some(handle) = self.stderr_task.take() {
            let _ = tokio::time::timeout(Duration::from_millis(250), handle).await;
        }
        let tail = self
            .stderr_lines
            .lock()
            .map(|guard| guard.iter().cloned().collect::<Vec<_>>().join(" | "))
            .unwrap_or_default();
        if tail.is_empty() {
            String::new()
        } else {
            format!(": {tail}")
        }
    }
}

impl Drop for SonicWorkerProcess {
    fn drop(&mut self) {
        kill_child_process_group(&self.child);
        let _ = self.child.start_kill();
        if let Some(handle) = self.stderr_task.take() {
            handle.abort();
        }
    }
}

fn kill_child_process_group(child: &Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        if let Ok(pgid) = libc::pid_t::try_from(pid) {
            if pgid > 0 {
                // SAFETY: `cmd.process_group(0)` made this child the leader of its own process
                // group (`pgid == pid`). Calling `kill(-pgid, SIGKILL)` while `child.id()` is
                // still `Some` guarantees the child has not yet been reaped, so its PID cannot
                // have been recycled, and ensures spawned ffmpeg/ffprobe descendants are killed.
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
        }
    }
    #[cfg(not(unix))]
    let _ = child;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_stub_runtime(dir: &Path, script_body: &str) -> SonicRuntimeInfo {
        std::fs::create_dir_all(dir.join("models")).unwrap();
        std::fs::create_dir_all(dir.join("lib/python3.11/site-packages")).unwrap();
        std::fs::write(dir.join("worker.py"), script_body).unwrap();
        std::fs::write(dir.join("models").join(DEFAULT_SONIC_MODEL_FILE), b"dummy").unwrap();

        // Create a dummy executable ffmpeg script so tests do not depend on system ffmpeg.
        let fake_ffmpeg = dir.join("ffmpeg");
        std::fs::write(&fake_ffmpeg, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&fake_ffmpeg).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&fake_ffmpeg, perms).unwrap();
        }

        probe_sonic_runtime_with(dir, Some(fake_ffmpeg.to_str().unwrap()), None)
    }

    #[test]
    fn probe_reports_missing_artifacts_and_succeeds_when_present() {
        let tmp = tempfile::tempdir().unwrap();
        let missing = probe_sonic_runtime_with(tmp.path(), None, None);
        assert!(!missing.available);
        assert!(missing
            .missing_reason
            .as_deref()
            .unwrap_or("")
            .contains("worker script"));

        let present = make_stub_runtime(tmp.path(), "import sys\n");
        if present.python_bin.is_some() {
            assert!(present.available, "reason: {:?}", present.missing_reason);
            assert_eq!(present.model_name, DEFAULT_SONIC_MODEL_NAME);
        }
    }

    #[tokio::test]
    async fn worker_process_roundtrips_json_and_keeps_headers_out_of_argv() {
        let tmp = tempfile::tempdir().unwrap();
        let script = r#"
import json, os, sys
for line in sys.stdin:
    req = json.loads(line)
    if req.get("input") == "fail":
        print(json.dumps({"ok": False, "error": "corrupt stream"}), flush=True)
        continue
    assert len(sys.argv) == 1, f"unexpected argv: {sys.argv}"
    assert req["headers"].get("Authorization") == "Bearer secret-token"
    assert os.environ.get("OMP_NUM_THREADS") == "1"
    print(json.dumps({
        "ok": True,
        "bpm": 122.5,
        "camelot_key": "8A",
        "energy": 0.74,
        "embedding": [3.0, 4.0, 0.0]
    }), flush=True)
"#;
        let runtime = make_stub_runtime(tmp.path(), script);
        if !runtime.available {
            return;
        }

        let mut worker = SonicWorkerProcess::spawn(&runtime).unwrap();
        let mut headers = HashMap::new();
        headers.insert("Authorization".into(), "Bearer secret-token".into());

        let result = worker
            .analyze("http://127.0.0.1:4533/rest/stream?id=1", &headers)
            .await
            .unwrap();
        assert_eq!(result.bpm, Some(122.5));
        assert_eq!(result.camelot_key.as_deref(), Some("8A"));
        assert_eq!(result.energy, Some(0.74));
        assert!((result.embedding[0] - 0.6).abs() < 1e-5);
        assert!((result.embedding[1] - 0.8).abs() < 1e-5);
        assert_eq!(result.embedding_norm, None);
        assert!(result.discogs_tags.is_empty());
        assert!(result.moodtheme_tags.is_empty());
        assert_eq!(result.semantic, None);

        let err = worker.analyze("fail", &headers).await.unwrap_err();
        assert!(matches!(err, SonicWorkerError::AnalysisFailed(msg) if msg == "corrupt stream"));

        worker.shutdown().await;
    }

    #[test]
    fn parse_worker_response_supports_v1_and_v2_json_payloads() {
        let v1_json = r#"{
            "ok": true,
            "bpm": 118.0,
            "camelot_key": "7A",
            "energy": 0.62,
            "embedding": [3.0, 4.0]
        }"#;
        let v1 = parse_worker_response(v1_json).unwrap();
        assert_eq!(v1.bpm, Some(118.0));
        assert_eq!(v1.camelot_key.as_deref(), Some("7A"));
        assert_eq!(v1.energy, Some(0.62));
        assert_eq!(v1.embedding_norm, None);
        assert!(v1.discogs_tags.is_empty());
        assert!(v1.moodtheme_tags.is_empty());
        assert_eq!(v1.semantic, None);

        let v2_json = r#"{
            "ok": true,
            "bpm": 92.5,
            "camelot_key": "9B",
            "energy": 0.31,
            "embedding": [0.6, 0.8],
            "embedding_norm": 12.4,
            "discogs_tags": [[397, 0.84], [400, 0.99], [10, 1.5], [12, -0.2]],
            "moodtheme_tags": [[5, 0.72], [56, 0.90], [21, 0.61]],
            "p_instrumental": 0.91,
            "p_danceable": 0.18,
            "p_acoustic": 0.77,
            "p_aggressive": 0.04,
            "p_relaxed": 0.88,
            "p_happy": 0.42,
            "p_sad": 0.29,
            "p_party": 0.05,
            "p_engagement": 0.49,
            "p_approachability": 0.66
        }"#;
        let v2 = parse_worker_response(v2_json).unwrap();
        assert_eq!(v2.embedding_norm, Some(12.4));
        // Out-of-range indices (400 / 56) filtered, out-of-range probs clamped to [0, 1].
        assert_eq!(v2.discogs_tags, vec![(397, 0.84), (10, 1.0), (12, 0.0)]);
        assert_eq!(v2.moodtheme_tags, vec![(5, 0.72), (21, 0.61)]);
        let sem = v2.semantic.as_deref().expect("v2 semantic must be populated");
        assert!((sem.p_instrumental().unwrap() - 0.91).abs() < 1e-3);
        assert!((sem.p_danceable().unwrap() - 0.18).abs() < 1e-3);
        assert!((sem.p_acoustic().unwrap() - 0.77).abs() < 1e-3);
        assert!((sem.p_aggressive().unwrap() - 0.04).abs() < 1e-3);
        assert!((sem.p_relaxed().unwrap() - 0.88).abs() < 1e-3);
        assert!((sem.p_happy().unwrap() - 0.42).abs() < 1e-3);
        assert!((sem.p_sad().unwrap() - 0.29).abs() < 1e-3);
        assert!((sem.p_party().unwrap() - 0.05).abs() < 1e-3);
        assert!((sem.p_engagement().unwrap() - 0.49).abs() < 1e-3);
        assert!((sem.p_approachability().unwrap() - 0.66).abs() < 1e-3);
        assert!((sem.discogs_prob(397) - 0.84).abs() < 1e-3);
        assert!((sem.moodtheme_prob(5) - 0.72).abs() < 1e-3);
        assert!(sem.acoustic_domains().ost >= 0.83);

        // Non-positive embedding_norm is dropped.
        let zero_norm_json = r#"{"ok": true, "embedding": [1.0, 0.0], "embedding_norm": 0.0}"#;
        let zero_norm = parse_worker_response(zero_norm_json).unwrap();
        assert_eq!(zero_norm.embedding_norm, None);
    }

    #[tokio::test]
    async fn worker_process_handles_timeout_and_crash_stderr() {
        let tmp = tempfile::tempdir().unwrap();
        let slow_script = r#"
import sys, time
for _ in sys.stdin:
    time.sleep(5)
"#;
        let runtime = make_stub_runtime(tmp.path(), slow_script);
        if !runtime.available {
            return;
        }
        let mut worker = SonicWorkerProcess::spawn(&runtime)
            .unwrap()
            .with_timeout(Duration::from_millis(150));
        let err = worker
            .analyze("/tmp/a.flac", &HashMap::new())
            .await
            .unwrap_err();
        assert!(matches!(err, SonicWorkerError::Timeout(_)));

        let crash_dir = tempfile::tempdir().unwrap();
        let crash_script = r#"
import sys
for _ in sys.stdin:
    print("fatal onnx boom", file=sys.stderr, flush=True)
    sys.exit(2)
"#;
        let crash_runtime = make_stub_runtime(crash_dir.path(), crash_script);
        let mut crash_worker = SonicWorkerProcess::spawn(&crash_runtime).unwrap();
        let err = crash_worker
            .analyze("/tmp/b.flac", &HashMap::new())
            .await
            .unwrap_err();
        match err {
            SonicWorkerError::Crashed { stderr } => {
                assert!(stderr.contains("fatal onnx boom"), "stderr was: {stderr}");
            }
            other => panic!("expected Crashed, got {other:?}"),
        }
    }
}
