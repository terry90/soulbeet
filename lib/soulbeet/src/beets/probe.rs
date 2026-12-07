//! Checks the beets config by running probe.py, which loads it the way
//! `beet -c` does, and turns the report into importer health.

use super::runner::{run_beet, RunEnd, RunLimits, RunSpec, Stream};
use serde::Deserialize;
use shared::system::{HealthIssue, HealthLevel, ImporterHealth};
use std::ffi::OsStr;
use std::io::Read;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const PROBE_PY: &str = include_str!("probe.py");

/// beatport and tidal log in on `import_begin`, which the probe never fires.
const LOGIN_AT_IMPORT: [&str; 2] = ["beatport", "tidal"];
/// chroma's source; it looks matches up through MusicBrainz.
const ACOUSTID: &str = "Acoustid";

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct PluginError {
    pub plugin: String,
    pub error: String,
}

/// What probe.py found. The JSON keys are shared with the pytest suite and the
/// CI image check.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ProbeReport {
    pub fatal: Option<String>,
    pub loaded: Vec<String>,
    pub plugin_errors: Vec<PluginError>,
    pub metadata_sources: Vec<String>,
    /// Candidate-producing metadata sources that currently incur a non-zero
    /// `data_source` distance penalty on untagged imports (more than one
    /// metadata source plugin loaded, with both `match.distance_weights.data_source`
    /// and the source's `data_source_mismatch_penalty` > 0).
    #[serde(default)]
    pub data_source_penalty_sources: Vec<String>,
    /// The base config beets reads under the `-c` overlay, whether or not it exists.
    pub user_config_path: Option<String>,
    /// Absolute, resolved against the cwd the way beets resolves them.
    pub pluginpath: Vec<String>,
    pub autotag: bool,
    /// Whether beets has what import.py hooks into (beets 2.8 to 2.11).
    pub import_hook: bool,
}

#[derive(Debug)]
pub enum ProbeFailure {
    NoPython,
    OverlayFailed(String),
    Timeout { elapsed: Duration, tail: String },
    CouldNotRun(String),
    NoReport { exit: Option<i32>, tail: String },
}

pub(crate) async fn run_probe(
    python: Option<&Path>,
    config: &Path,
) -> Result<ProbeReport, ProbeFailure> {
    probe_with(python, PROBE_PY, config, RunLimits::PROBE).await
}

async fn probe_with(
    python: Option<&Path>,
    script: &str,
    config: &Path,
    limits: RunLimits,
) -> Result<ProbeReport, ProbeFailure> {
    let python = python.ok_or(ProbeFailure::NoPython)?;
    let spec = RunSpec {
        program: python,
        args: vec!["-P".into(), "-c".into(), script.into(), config.into()],
        limits,
    };
    let mut last_stdout = String::new();
    let mut on_line = |stream: Stream, line: &str| {
        if stream == Stream::Stdout && !line.trim().is_empty() {
            last_stdout = line.to_string();
        }
    };
    let started = Instant::now();
    let outcome = run_beet(spec, &mut on_line).await;
    match outcome.end {
        RunEnd::SpawnFailed(e) => Err(ProbeFailure::CouldNotRun(format!(
            "{}: {e}",
            python.display()
        ))),
        RunEnd::Idle | RunEnd::Total => Err(ProbeFailure::Timeout {
            elapsed: started.elapsed(),
            tail: outcome.tail,
        }),
        RunEnd::Exited(status) => {
            serde_json::from_str(&last_stdout).map_err(|_| ProbeFailure::NoReport {
                exit: status.code(),
                tail: outcome.tail,
            })
        }
    }
}

fn issue(
    severity: HealthLevel,
    title: impl Into<String>,
    detail: impl Into<String>,
) -> HealthIssue {
    HealthIssue {
        severity,
        title: title.into(),
        detail: detail.into(),
    }
}

fn list_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "none".to_string()
    } else {
        items.join(", ")
    }
}

/// Enriches common beets plugin load errors with actionable configuration hints.
fn plugin_error_detail(plugin: &str, error: &str, config: &Path) -> String {
    let cfg = config.display();
    let hint = match plugin.to_ascii_lowercase().as_str() {
        "imagemagick" => Some(format!(
            "Hint: 'imagemagick' is a system image tool used by fetchart/embedart, not a beets plugin. Remove it from plugins: in {cfg}."
        )),
        "pillow" => Some(format!(
            "Hint: 'pillow' is a Python imaging library used by fetchart/embedart, not a beets plugin. Remove it from plugins: in {cfg}."
        )),
        "mbtwopass" => Some(format!(
            "Hint: 'mbtwopass' is a Soulbeet-bundled plugin in /opt/beets-plugins. Add /opt/beets-plugins to pluginpath: in {cfg}, or remove 'mbtwopass' from plugins: to use beets' built-in musicbrainz plugin directly."
        )),
        "mbenrich" => Some(format!(
            "Hint: 'mbenrich' is a Soulbeet-bundled plugin in /opt/beets-plugins. Add /opt/beets-plugins to pluginpath: in {cfg}, or remove 'mbenrich' from plugins: if you do not need MusicBrainz genres and singleton cover art."
        )),
        "replaygain" => Some(format!(
            "Hint: Install ffmpeg (or use the full Soulbeet image) and set replaygain.backend to ffmpeg, or remove 'replaygain' from plugins: in {cfg}."
        )),
        _ => None,
    };
    match hint {
        Some(hint) => format!("{error}\n{hint}"),
        None => error.to_string(),
    }
}

pub(crate) fn assess(
    config: &Path,
    overlay: Option<&Path>,
    probe: &Result<ProbeReport, ProbeFailure>,
) -> ImporterHealth {
    use HealthLevel::{Broken, Degraded};
    let mut facts = vec![("Config".to_string(), config.display().to_string())];
    if let Some(overlay) = overlay {
        facts.push(("Overlay".to_string(), overlay.display().to_string()));
    }
    let hint_target = overlay.unwrap_or(config);
    let mut issues = Vec::new();
    match probe {
        Err(ProbeFailure::NoPython) => issues.push(issue(
            Broken,
            "Cannot determine the Python that runs beet",
            "Set BEETS_PYTHON.",
        )),
        Err(ProbeFailure::OverlayFailed(why)) => issues.push(issue(
            Broken,
            "beets config overlay failed",
            why.clone(),
        )),
        Err(ProbeFailure::Timeout { elapsed, tail }) => {
            let last_line = tail
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .map(str::trim);
            let detail = match last_line {
                Some(line) => format!(
                    "Timed out after {}s (last stage: {line}). A plugin may be waiting on the network or for input, or Python startup may be slow on this host.",
                    elapsed.as_secs()
                ),
                None => format!(
                    "Timed out after {}s. A plugin may be waiting on the network or for input.",
                    elapsed.as_secs()
                ),
            };
            issues.push(issue(Degraded, "beets config check timed out", detail));
        }
        Err(ProbeFailure::CouldNotRun(why)) => issues.push(issue(
            Broken,
            "beets config check failed",
            format!("Could not run {why}"),
        )),
        Err(ProbeFailure::NoReport { exit, tail }) => {
            let ended = match exit {
                Some(code) => format!("Exited with code {code}."),
                None => "Killed by a signal.".to_string(),
            };
            let detail = if tail.is_empty() {
                ended
            } else {
                format!("{ended}\n{tail}")
            };
            issues.push(issue(Broken, "beets config check failed", detail));
        }
        Ok(report) => {
            facts.push((
                "Base config".to_string(),
                report
                    .user_config_path
                    .clone()
                    .unwrap_or_else(|| "unknown".to_string()),
            ));
            facts.push(("Plugins".to_string(), list_or_none(&report.loaded)));
            facts.push((
                "Metadata sources".to_string(),
                list_or_none(&report.metadata_sources),
            ));
            if let Some(fatal) = &report.fatal {
                // Nothing else matters while beets cannot start.
                issues.push(issue(Broken, "beets cannot start", fatal.clone()));
            } else {
                // Acoustid needs MusicBrainz, which is a usable source itself.
                if !report.metadata_sources.iter().any(|s| s != ACOUSTID) {
                    let detail = if report
                        .plugin_errors
                        .iter()
                        .any(|e| e.plugin.eq_ignore_ascii_case("musicbrainz"))
                    {
                        format!(
                            "musicbrainz is listed in plugins: in {}, but failed to load (see plugin error below).",
                            hint_target.display()
                        )
                    } else if let Some(ov) = overlay {
                        format!(
                            "No metadata source plugin is enabled in the merged config ({} + {}). Keep musicbrainz in plugins:.",
                            config.display(),
                            ov.display()
                        )
                    } else {
                        format!(
                            "BEETS_CONFIG replaces /app/beets_config.yaml. Add musicbrainz to plugins: in {}.",
                            config.display()
                        )
                    };
                    issues.push(issue(Broken, "No metadata source plugin loaded", detail));
                }
                if !report.import_hook {
                    issues.push(issue(
                        Broken,
                        "soulbeet cannot hook into this beets version's import",
                        "Soulbeet supports beets 2.8 to 2.11. Install one of those in the environment that runs beet, for example with pip install beets==2.11.0.",
                    ));
                }
                for e in &report.plugin_errors {
                    issues.push(issue(
                        Degraded,
                        format!("Plugin {} failed to load", e.plugin),
                        plugin_error_detail(&e.plugin, &e.error, hint_target),
                    ));
                }
                if !report.autotag {
                    issues.push(issue(
                        Degraded,
                        "import.autotag is off",
                        "Imports will not be tagged.",
                    ));
                }
                if report.metadata_sources.len() > 1
                    && !report.data_source_penalty_sources.is_empty()
                {
                    let penalized = report.data_source_penalty_sources.join(", ");
                    let all_sources = report.metadata_sources.join(", ");
                    let mb_snippet = if report
                        .data_source_penalty_sources
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case("musicbrainz"))
                    {
                        "\nmusicbrainz:\n  data_source_mismatch_penalty: 0.0"
                    } else {
                        ""
                    };
                    issues.push(issue(
                        Degraded,
                        "data_source mismatch penalty will block auto-imports",
                        format!(
                            "Multiple metadata source plugins are enabled ({all_sources}) with a non-zero data_source penalty for {penalized}. Beets penalizes freshly downloaded files without a prior data_source tag, pushing exact matches above strong_rec_thresh into manual review.\nAdd to {}:\nmatch:\n  distance_weights:\n    data_source: 0.0{mb_snippet}",
                            hint_target.display()
                        ),
                    ));
                }
                for name in LOGIN_AT_IMPORT {
                    if report.loaded.iter().any(|p| p == name) {
                        issues.push(issue(
                            Degraded,
                            format!("{name} logs in when an import starts"),
                            "Its login is not checked here.",
                        ));
                    }
                }
            }
        }
    }
    let level = issues
        .iter()
        .map(|i| i.severity)
        .max()
        .unwrap_or(HealthLevel::Ready);
    ImporterHealth {
        level,
        issues,
        facts,
    }
}

/// File identity and change times, enough to see an edit or an atomic replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Stamp {
    dev: u64,
    ino: u64,
    len: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl Stamp {
    fn of(meta: &std::fs::Metadata) -> Self {
        Stamp {
            dev: meta.dev(),
            ino: meta.ino(),
            len: meta.len(),
            mtime: (meta.mtime(), meta.mtime_nsec()),
            ctime: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

/// What a config check depends on: the `-c` file, the base config and the
/// pluginpath listings. beet runs fresh per import, so any change there can
/// change the result without the `-c` file being touched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fingerprint(Vec<(PathBuf, Option<Stamp>)>);

impl Fingerprint {
    /// This fingerprint with the stamps `earlier` holds for the same paths, so a
    /// change made after `earlier` was taken still reads as a change.
    pub(crate) fn backdated(mut self, earlier: &Fingerprint) -> Fingerprint {
        for (path, stamp) in &mut self.0 {
            if let Some((_, old)) = earlier.0.iter().find(|(p, _)| p == path) {
                *stamp = old.clone();
            }
        }
        self
    }
}

pub(super) async fn stamp(path: &Path) -> Option<Stamp> {
    tokio::fs::metadata(path).await.ok().map(|m| Stamp::of(&m))
}

pub(crate) async fn fingerprint(
    config: &Path,
    overlay: Option<&Path>,
    report: Option<&ProbeReport>,
) -> Fingerprint {
    let mut seen = vec![(config.to_path_buf(), stamp(config).await)];
    if let Some(overlay) = overlay {
        seen.push((overlay.to_path_buf(), stamp(overlay).await));
    }
    let Some(report) = report else {
        return Fingerprint(seen);
    };
    if let Some(base) = &report.user_config_path {
        let base = PathBuf::from(base);
        let s = stamp(&base).await;
        seen.push((base, s));
    }
    for dir in &report.pluginpath {
        let dir = PathBuf::from(dir);
        let s = stamp(&dir).await;
        seen.push((dir.clone(), s));
        let Ok(mut entries) = tokio::fs::read_dir(&dir).await else {
            continue;
        };
        let mut listing = Vec::new();
        while let Ok(Some(entry)) = entries.next_entry().await {
            let path = entry.path();
            let s = stamp(&path).await;
            listing.push((path, s));
        }
        listing.sort_by(|a, b| a.0.cmp(&b.0));
        seen.extend(listing);
    }
    Fingerprint(seen)
}

/// The interpreter of a `#!/abs/path/python...` line. `#!/usr/bin/env python3`
/// and distlib's `#!/bin/sh` launcher give None: the first would resolve
/// differently here than for beet, the second is not a python at all.
pub fn python_from_shebang(beet: &Path) -> Option<PathBuf> {
    let mut head = [0u8; 512];
    let n = std::fs::File::open(beet).ok()?.read(&mut head).ok()?;
    let first = head[..n].split(|&b| b == b'\n').next()?;
    let line = std::str::from_utf8(first).ok()?.strip_prefix("#!")?;
    let interpreter = Path::new(line.split_whitespace().next()?);
    let name = interpreter.file_name()?.to_str()?;
    (interpreter.is_absolute() && name.starts_with("python")).then(|| interpreter.to_path_buf())
}

/// The first executable file called `name` on PATH.
pub fn resolve_on_path(name: &str) -> Option<PathBuf> {
    resolve_in(name, &std::env::var_os("PATH")?)
}

fn resolve_in(name: &str, path: &OsStr) -> Option<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.join(name))
        .find(|candidate| {
            std::fs::metadata(candidate)
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::system::HealthLevel;
    use std::time::Duration;

    const CFG: &str = "/config/beets.yaml";

    fn report(sources: &[&str]) -> ProbeReport {
        ProbeReport {
            fatal: None,
            loaded: vec!["musicbrainz".into()],
            plugin_errors: vec![],
            metadata_sources: sources.iter().map(|s| s.to_string()).collect(),
            data_source_penalty_sources: vec![],
            user_config_path: Some("/tmp/.config/beets/config.yaml".into()),
            pluginpath: vec![],
            autotag: true,
            import_hook: true,
        }
    }

    fn assess_ok(r: ProbeReport) -> ImporterHealth {
        assess(Path::new(CFG), None, &Ok(r))
    }

    fn titles(h: &ImporterHealth) -> Vec<&str> {
        h.issues.iter().map(|i| i.title.as_str()).collect()
    }

    #[test]
    fn no_source_is_broken_and_names_the_config() {
        let h = assess_ok(report(&[]));
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["No metadata source plugin loaded"]);
        assert_eq!(
            h.issues[0].detail,
            "BEETS_CONFIG replaces /app/beets_config.yaml. Add musicbrainz to plugins: in /config/beets.yaml."
        );
    }

    #[test]
    fn acoustid_alone_is_not_a_usable_source() {
        let h = assess_ok(report(&["Acoustid"]));
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["No metadata source plugin loaded"]);
    }

    #[test]
    fn acoustid_with_musicbrainz_is_ready() {
        let h = assess_ok(report(&["Acoustid", "MusicBrainz"]));
        assert_eq!(h.level, HealthLevel::Ready);
        assert!(h.issues.is_empty());
    }

    #[test]
    fn data_source_penalty_with_multiple_sources_is_degraded() {
        let mut r = report(&["Acoustid", "MusicBrainz"]);
        r.loaded = vec!["chroma".into(), "musicbrainz".into()];
        r.data_source_penalty_sources = vec!["MusicBrainz".into()];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        assert_eq!(
            titles(&h),
            ["data_source mismatch penalty will block auto-imports"]
        );
        let detail = &h.issues[0].detail;
        assert!(detail.contains("Acoustid, MusicBrainz"), "{detail}");
        assert!(detail.contains(CFG), "{detail}");
        assert!(detail.contains("distance_weights:"), "{detail}");
        assert!(detail.contains("data_source: 0.0"), "{detail}");
        assert!(
            detail.contains("data_source_mismatch_penalty: 0.0"),
            "{detail}"
        );
    }

    #[test]
    fn data_source_penalty_without_musicbrainz_omits_musicbrainz_block() {
        let mut r = report(&["MusicBrainz", "Discogs"]);
        r.loaded = vec!["musicbrainz".into(), "discogs".into()];
        r.data_source_penalty_sources = vec!["Discogs".into()];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        let detail = &h.issues[0].detail;
        assert!(detail.contains("Discogs"), "{detail}");
        assert!(detail.contains("data_source: 0.0"), "{detail}");
        assert!(!detail.contains("musicbrainz:"), "{detail}");
    }

    #[test]
    fn shipped_beets_config_disables_data_source_penalty() {
        let config_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../beets_config.yaml");
        let raw = std::fs::read_to_string(&config_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", config_path.display()));

        // Minimal indentation-aware YAML path lookup for top-level / nested scalar keys.
        let mut stack: Vec<(usize, String)> = Vec::new();
        let mut values: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
                continue;
            }
            let indent = line.len() - line.trim_start_matches(' ').len();
            let Some((key, rest)) = trimmed.split_once(':') else {
                continue;
            };
            let key = key.trim();
            // Strip inline comments outside quotes.
            let val = rest.split('#').next().unwrap_or("").trim();
            while stack.last().is_some_and(|(i, _)| *i >= indent) {
                stack.pop();
            }
            stack.push((indent, key.to_string()));
            if !val.is_empty() {
                let path = stack
                    .iter()
                    .map(|(_, k)| k.as_str())
                    .collect::<Vec<_>>()
                    .join(".");
                values.insert(path, val.to_string());
            }
        }

        let ds_weight: f64 = values
            .get("match.distance_weights.data_source")
            .expect("match.distance_weights.data_source must be set in beets_config.yaml")
            .parse()
            .expect("match.distance_weights.data_source must be numeric");
        assert_eq!(ds_weight, 0.0);

        let mb_penalty: f64 = values
            .get("musicbrainz.data_source_mismatch_penalty")
            .expect("musicbrainz.data_source_mismatch_penalty must be set in beets_config.yaml")
            .parse()
            .expect("musicbrainz.data_source_mismatch_penalty must be numeric");
        assert_eq!(mb_penalty, 0.0);

        let search_limit: u32 = values
            .get("musicbrainz.search_limit")
            .expect("musicbrainz.search_limit must be set in beets_config.yaml")
            .parse()
            .expect("musicbrainz.search_limit must be an integer");
        assert_eq!(search_limit, 20);
    }

    #[test]
    fn fatal_is_broken_with_the_probe_text() {
        let mut r = report(&[]);
        r.fatal = Some("configuration error: x could not be read".into());
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["beets cannot start"]);
        assert_eq!(
            h.issues[0].detail,
            "configuration error: x could not be read"
        );
    }

    #[test]
    fn plugin_errors_with_a_source_are_degraded() {
        let mut r = report(&["MusicBrainz"]);
        r.plugin_errors = vec![
            PluginError {
                plugin: "fetchart".into(),
                error: "UserError: setting x is not recognized".into(),
            },
            PluginError {
                plugin: "web".into(),
                error: "ModuleNotFoundError: No module named 'flask'".into(),
            },
        ];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        assert_eq!(
            titles(&h),
            [
                "Plugin fetchart failed to load",
                "Plugin web failed to load"
            ]
        );
        assert_eq!(
            h.issues[1].detail,
            "ModuleNotFoundError: No module named 'flask'"
        );
        assert!(h.issues.iter().all(|i| i.severity == HealthLevel::Degraded));
    }

    #[test]
    fn smart_hints_for_common_plugin_misconfigurations() {
        let mut r = report(&["MusicBrainz"]);
        r.plugin_errors = vec![
            PluginError {
                plugin: "imagemagick".into(),
                error: "ModuleNotFoundError: No module named 'beetsplug.imagemagick'".into(),
            },
            PluginError {
                plugin: "pillow".into(),
                error: "ModuleNotFoundError: No module named 'beetsplug.pillow'".into(),
            },
            PluginError {
                plugin: "mbtwopass".into(),
                error: "ModuleNotFoundError: No module named 'beetsplug.mbtwopass'".into(),
            },
            PluginError {
                plugin: "mbenrich".into(),
                error: "ModuleNotFoundError: No module named 'beetsplug.mbenrich'".into(),
            },
            PluginError {
                plugin: "replaygain".into(),
                error: "UserError: replaygain initialization failed: could not find ffmpeg".into(),
            },
        ];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        assert!(h.issues[0].detail.contains("system image tool"));
        assert!(h.issues[0].detail.contains(CFG));
        assert!(h.issues[1].detail.contains("Python imaging library"));
        assert!(h.issues[2].detail.contains("/opt/beets-plugins"));
        assert!(h.issues[3].detail.contains("/opt/beets-plugins"));
        assert!(h.issues[4].detail.contains("Install ffmpeg"));
    }

    #[test]
    fn failed_musicbrainz_plugin_does_not_falsely_ask_to_add_it() {
        let mut r = report(&[]);
        r.loaded = vec![];
        r.plugin_errors = vec![PluginError {
            plugin: "musicbrainz".into(),
            error: "ImportError: broken dependency".into(),
        }];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Broken);
        assert!(h.issues[0].detail.contains("failed to load"));
        assert!(!h.issues[0].detail.contains("Add musicbrainz"));
        assert_eq!(h.issues[1].title, "Plugin musicbrainz failed to load");
        assert_eq!(h.issues[1].detail, "ImportError: broken dependency");
    }

    #[test]
    fn autotag_off_is_degraded() {
        let mut r = report(&["MusicBrainz"]);
        r.autotag = false;
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        assert_eq!(titles(&h), ["import.autotag is off"]);
        assert_eq!(h.issues[0].detail, "Imports will not be tagged.");
    }

    #[test]
    fn missing_import_hook_is_broken() {
        let mut r = report(&["MusicBrainz"]);
        r.import_hook = false;
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(
            titles(&h),
            ["soulbeet cannot hook into this beets version's import"]
        );
        assert_eq!(
            h.issues[0].detail,
            "Soulbeet supports beets 2.8 to 2.11. Install one of those in the environment that runs beet, for example with pip install beets==2.11.0."
        );
    }

    #[test]
    fn fatal_hides_a_missing_import_hook() {
        let mut r = report(&["MusicBrainz"]);
        r.fatal = Some("ModuleNotFoundError: No module named 'beets'".into());
        r.import_hook = false;
        assert_eq!(titles(&assess_ok(r)), ["beets cannot start"]);
    }

    #[test]
    fn beatport_and_tidal_are_degraded() {
        let mut r = report(&["MusicBrainz", "Beatport"]);
        r.loaded = vec!["musicbrainz".into(), "beatport".into(), "tidal".into()];
        let h = assess_ok(r);
        assert_eq!(h.level, HealthLevel::Degraded);
        assert_eq!(
            titles(&h),
            [
                "beatport logs in when an import starts",
                "tidal logs in when an import starts"
            ]
        );
        assert_eq!(h.issues[0].detail, "Its login is not checked here.");
    }

    #[test]
    fn facts_list_config_base_config_plugins_and_sources() {
        let mut r = report(&["MusicBrainz"]);
        r.loaded = vec!["musicbrainz".into(), "mbtwopass".into()];
        let h = assess_ok(r);
        assert_eq!(
            h.facts,
            [
                ("Config".to_string(), CFG.to_string()),
                (
                    "Base config".to_string(),
                    "/tmp/.config/beets/config.yaml".to_string()
                ),
                ("Plugins".to_string(), "musicbrainz, mbtwopass".to_string()),
                ("Metadata sources".to_string(), "MusicBrainz".to_string()),
            ]
        );
    }

    #[test]
    fn no_python_is_broken() {
        let h = assess(Path::new(CFG), None, &Err(ProbeFailure::NoPython));
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["Cannot determine the Python that runs beet"]);
        assert_eq!(h.issues[0].detail, "Set BEETS_PYTHON.");
    }

    #[test]
    fn timeout_is_degraded() {
        let h = assess(
            Path::new(CFG),
            None,
            &Err(ProbeFailure::Timeout {
                elapsed: Duration::from_secs(90),
                tail: String::new(),
            }),
        );
        assert_eq!(h.level, HealthLevel::Degraded);
        assert_eq!(titles(&h), ["beets config check timed out"]);
        assert_eq!(
            h.issues[0].detail,
            "Timed out after 90s. A plugin may be waiting on the network or for input."
        );

        let with_tail = assess(
            Path::new(CFG),
            None,
            &Err(ProbeFailure::Timeout {
                elapsed: Duration::from_secs(90),
                tail: "[probe  0.1s] importing beets\n[probe  4.2s] loading 20 plugins: chroma, musicbrainz\n".into(),
            }),
        );
        assert!(
            with_tail.issues[0]
                .detail
                .contains("last stage: [probe  4.2s] loading 20 plugins"),
            "{}",
            with_tail.issues[0].detail
        );
    }

    #[test]
    fn no_report_is_broken_with_exit_code_and_tail() {
        let failure = ProbeFailure::NoReport {
            exit: Some(1),
            tail: "ImportError: numpy.core.multiarray failed to import".into(),
        };
        let h = assess(Path::new(CFG), None, &Err(failure));
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["beets config check failed"]);
        assert!(
            h.issues[0].detail.contains("code 1"),
            "{}",
            h.issues[0].detail
        );
        assert!(h.issues[0].detail.contains("numpy.core.multiarray"));
    }

    #[test]
    fn could_not_run_is_broken() {
        let failure = ProbeFailure::CouldNotRun("/usr/bin/python3: not found".into());
        let h = assess(Path::new(CFG), None, &Err(failure));
        assert_eq!(h.level, HealthLevel::Broken);
        assert_eq!(titles(&h), ["beets config check failed"]);
        assert!(h.issues[0].detail.contains("/usr/bin/python3: not found"));
    }

    #[test]
    fn overlay_facts_and_errors_surface_overlay_path() {
        let overlay = Path::new("/config/override.yaml");
        let h_ok = assess(Path::new(CFG), Some(overlay), &Ok(report(&["MusicBrainz"])));
        assert_eq!(h_ok.level, HealthLevel::Ready);
        assert!(h_ok
            .facts
            .contains(&("Overlay".to_string(), "/config/override.yaml".to_string())));

        let h_fail = assess(
            Path::new(CFG),
            Some(overlay),
            &Err(ProbeFailure::OverlayFailed(
                "configuration error: /config/override.yaml could not be read".into(),
            )),
        );
        assert_eq!(h_fail.level, HealthLevel::Broken);
        assert_eq!(titles(&h_fail), ["beets config overlay failed"]);
        assert!(h_fail.issues[0].detail.contains("/config/override.yaml"));
        assert!(h_fail
            .facts
            .contains(&("Overlay".to_string(), "/config/override.yaml".to_string())));

        let h_no_src = assess(Path::new(CFG), Some(overlay), &Ok(report(&[])));
        assert_eq!(h_no_src.level, HealthLevel::Broken);
        assert!(h_no_src.issues[0].detail.contains("/config/override.yaml"));
        assert!(!h_no_src.issues[0].detail.contains("BEETS_CONFIG replaces"));
    }

    #[tokio::test]
    async fn fingerprint_tracks_overlay_creation_and_edits() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        let overlay = dir.path().join("override.yaml");
        std::fs::write(&config, "plugins: musicbrainz\n").unwrap();

        // Missing overlay still appears in fingerprint so creating it invalidates health.
        let missing = fingerprint(&config, Some(&overlay), None).await;
        std::fs::write(&overlay, "match:\n  strong_rec_thresh: 0.2\n").unwrap();
        let created = fingerprint(&config, Some(&overlay), None).await;
        assert_ne!(missing, created);

        let tmp = dir.path().join("override.tmp");
        std::fs::write(&tmp, "match:\n  strong_rec_thresh: 0.35\n").unwrap();
        std::fs::rename(&tmp, &overlay).unwrap();
        let updated = fingerprint(&config, Some(&overlay), None).await;
        assert_ne!(created, updated);
    }

    #[test]
    fn python_from_shebang_accepts_direct_paths_only() {
        let dir = tempfile::tempdir().unwrap();
        let script = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, body).unwrap();
            p
        };
        let direct = script("direct", "#!/usr/bin/python3\nimport sys\n");
        let env = script("env", "#!/usr/bin/env python3\nimport sys\n");
        let distlib = script(
            "distlib",
            "#!/bin/sh\n'''exec' \"/opt/venv/bin/python3\" \"$0\" \"$@\"\n' '''\nimport sys\n",
        );
        assert_eq!(
            python_from_shebang(&direct),
            Some(PathBuf::from("/usr/bin/python3"))
        );
        assert_eq!(python_from_shebang(&env), None);
        assert_eq!(python_from_shebang(&distlib), None);
        assert_eq!(python_from_shebang(&dir.path().join("missing")), None);
    }

    #[test]
    fn resolve_in_finds_the_first_executable() {
        use std::os::unix::fs::PermissionsExt;
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        std::fs::write(a.path().join("beet"), "").unwrap();
        let exe = b.path().join("beet");
        std::fs::write(&exe, "").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let path = std::env::join_paths([a.path(), b.path()]).unwrap();
        assert_eq!(resolve_in("beet", &path), Some(exe));
        assert_eq!(resolve_in("nothere", &path), None);
    }

    #[tokio::test]
    async fn fingerprint_changes_on_atomic_replace_and_new_plugin() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        let plugins = dir.path().join("plugins");
        std::fs::create_dir(&plugins).unwrap();
        std::fs::write(&config, "plugins: musicbrainz\n").unwrap();
        let mut r = report(&["MusicBrainz"]);
        r.pluginpath = vec![plugins.to_string_lossy().into_owned()];

        let first = fingerprint(&config, None, Some(&r)).await;
        assert_eq!(first, fingerprint(&config, None, Some(&r)).await);

        let tmp = dir.path().join("config.yaml.tmp");
        std::fs::write(&tmp, "plugins: chroma12345\n").unwrap();
        std::fs::rename(&tmp, &config).unwrap();
        let replaced = fingerprint(&config, None, Some(&r)).await;
        assert_ne!(first, replaced);

        std::fs::write(plugins.join("x.py"), "").unwrap();
        assert_ne!(replaced, fingerprint(&config, None, Some(&r)).await);
    }

    #[tokio::test]
    async fn fingerprint_sees_the_base_config_appear() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        std::fs::write(&config, "plugins: musicbrainz\n").unwrap();
        let base = dir.path().join("base.yaml");
        let mut r = report(&["MusicBrainz"]);
        r.user_config_path = Some(base.to_string_lossy().into_owned());

        let before = fingerprint(&config, None, Some(&r)).await;
        std::fs::write(&base, "import: {autotag: no}\n").unwrap();
        assert_ne!(before, fingerprint(&config, None, Some(&r)).await);
    }

    #[tokio::test]
    async fn a_backdated_fingerprint_keeps_a_change_made_in_between() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("config.yaml");
        let plugins = dir.path().join("plugins");
        std::fs::create_dir(&plugins).unwrap();
        std::fs::write(&config, "plugins: musicbrainz\n").unwrap();

        // Taken before the check knew about the pluginpath.
        let before = fingerprint(&config, None, None).await;
        std::fs::write(&config, "plugins: musicbrainz chroma\n").unwrap();
        let mut r = report(&["MusicBrainz"]);
        r.pluginpath = vec![plugins.to_string_lossy().into_owned()];
        let after = fingerprint(&config, None, Some(&r)).await;

        let stored = after.clone().backdated(&before);
        assert_ne!(stored, after);
        assert_ne!(stored, fingerprint(&config, None, Some(&r)).await);
        assert_eq!(after.clone().backdated(&after), after);
    }

    // A bash script stands in for python: `bash -P -c SCRIPT CFG` runs SCRIPT
    // with CFG as $0, the way python gets it as sys.argv[1].
    const BASH: &str = "/bin/bash";
    const SHORT: RunLimits = RunLimits {
        idle: Duration::from_secs(10),
        total: Duration::from_secs(30),
        drain: Duration::from_millis(300),
    };

    async fn fake(script: &str) -> Result<ProbeReport, ProbeFailure> {
        probe_with(Some(Path::new(BASH)), script, Path::new(CFG), SHORT).await
    }

    const REPORT_JSON: &str = r#"{"fatal": null, "loaded": ["musicbrainz"], "plugin_errors": [{"plugin": "web", "error": "boom"}], "metadata_sources": ["MusicBrainz"], "user_config_path": "/b/config.yaml", "pluginpath": ["/p"], "autotag": false, "import_hook": false}"#;

    #[tokio::test]
    async fn run_probe_parses_the_last_stdout_line() {
        let script = format!(
            "echo 'To authenticate, visit:'; echo noise >&2; [ \"$0\" = {CFG} ] || exit 9; echo '{REPORT_JSON}'"
        );
        let r = fake(&script).await.unwrap();
        assert_eq!(r.loaded, ["musicbrainz"]);
        assert_eq!(
            r.plugin_errors,
            [PluginError {
                plugin: "web".into(),
                error: "boom".into()
            }]
        );
        assert_eq!(r.user_config_path.as_deref(), Some("/b/config.yaml"));
        assert_eq!(r.pluginpath, ["/p"]);
        assert!(!r.autotag);
        assert!(!r.import_hook);
    }

    #[tokio::test]
    async fn run_probe_without_json_is_no_report() {
        match fake("echo 'Traceback: boom' >&2; exit 3").await {
            Err(ProbeFailure::NoReport { exit, tail }) => {
                assert_eq!(exit, Some(3));
                assert!(tail.contains("Traceback: boom"), "{tail}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn run_probe_times_out() {
        let limits = RunLimits {
            idle: Duration::from_millis(500),
            ..SHORT
        };
        let r = probe_with(
            Some(Path::new(BASH)),
            "echo '[probe 0.1s] loading plugins' >&2; sleep 5",
            Path::new(CFG),
            limits,
        )
        .await;
        match r {
            Err(ProbeFailure::Timeout { tail, .. }) => {
                assert!(tail.contains("[probe 0.1s] loading plugins"), "{tail}");
            }
            other => panic!("expected Timeout, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn run_probe_without_python() {
        let r = run_probe(None, Path::new(CFG)).await;
        assert!(matches!(r, Err(ProbeFailure::NoPython)));
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("python3");
        match probe_with(Some(&missing), "", Path::new(CFG), SHORT).await {
            Err(ProbeFailure::CouldNotRun(msg)) => {
                assert!(msg.contains(&*missing.to_string_lossy()), "{msg}")
            }
            other => panic!("{other:?}"),
        }
    }

    // The real script through the real runner: whether or not this python has
    // beets, a missing config must come back as a parsed report with `fatal`.
    #[tokio::test]
    async fn the_real_probe_always_reports_json() {
        let python = resolve_on_path("python3").expect("python3 on PATH");
        let dir = tempfile::tempdir().unwrap();
        let r = run_probe(Some(&python), &dir.path().join("missing.yaml")).await;
        match r {
            Ok(report) => {
                let fatal = report.fatal.as_deref().unwrap_or_default();
                assert!(
                    fatal.starts_with("configuration error:")
                        || fatal.starts_with("ModuleNotFoundError:"),
                    "{report:?}"
                );
            }
            Err(e) => panic!("{e:?}"),
        }
    }
}
