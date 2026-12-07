use serde::{Deserialize, Serialize};

/// Minimum allowed preamp adjustment in dB exposed by client settings.
pub const MIN_PREAMP_DB: f32 = -6.0;
/// Maximum allowed preamp adjustment in dB exposed by client settings.
pub const MAX_PREAMP_DB: f32 = 6.0;
/// Lower safety clamp for the final linear gain multiplier.
pub const MIN_LINEAR_GAIN: f32 = 0.05;
/// Upper safety clamp for the final linear gain multiplier.
pub const MAX_LINEAR_GAIN: f32 = 4.0;

/// ReplayGain loudness metadata parsed from OpenSubsonic `replayGain` objects
/// or Navidrome native `rg*` song fields.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplayGainInfo {
    #[serde(default)]
    pub track_gain: Option<f32>,
    #[serde(default)]
    pub album_gain: Option<f32>,
    #[serde(default)]
    pub track_peak: Option<f32>,
    #[serde(default)]
    pub album_peak: Option<f32>,
}

impl ReplayGainInfo {
    /// Returns `true` when none of the ReplayGain fields are present.
    pub fn is_empty(&self) -> bool {
        self.track_gain.is_none()
            && self.album_gain.is_none()
            && self.track_peak.is_none()
            && self.album_peak.is_none()
    }

    /// Strips non-finite gains and non-finite or non-positive peaks, returning `None`
    /// if no usable ReplayGain metadata remains.
    pub fn sanitized(self) -> Option<Self> {
        let cleaned = Self {
            track_gain: self.track_gain.filter(|v| v.is_finite()),
            album_gain: self.album_gain.filter(|v| v.is_finite()),
            track_peak: self.track_peak.filter(|v| v.is_finite() && *v > 0.0),
            album_peak: self.album_peak.filter(|v| v.is_finite() && *v > 0.0),
        };
        (!cleaned.is_empty()).then_some(cleaned)
    }
}

/// User-selected ReplayGain normalization strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayGainMode {
    Off,
    #[default]
    Track,
    Album,
    Auto,
}

impl ReplayGainMode {
    pub const ALL: [Self; 4] = [Self::Off, Self::Track, Self::Album, Self::Auto];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
            Self::Auto => "auto",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" | "no" | "none" => Self::Off,
            "album" => Self::Album,
            "auto" => Self::Auto,
            _ => Self::Track,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Track => "Track",
            Self::Album => "Album",
            Self::Auto => "Auto",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::Off => "Disable automatic loudness normalization.",
            Self::Track => "Normalize every track to a consistent perceived loudness.",
            Self::Album => "Preserve album dynamics using album gain when available.",
            Self::Auto => "Use album gain for full albums, and track gain for playlists, mixes, and shuffle.",
        }
    }
}

/// Clamps a user preamp value in dB to `MIN_PREAMP_DB..=MAX_PREAMP_DB`, defaulting
/// non-finite values to `0.0`.
pub fn sanitize_preamp_db(preamp_db: f32) -> f32 {
    if preamp_db.is_finite() {
        preamp_db.clamp(MIN_PREAMP_DB, MAX_PREAMP_DB)
    } else {
        0.0
    }
}

/// Computes the linear amplitude multiplier for a track given its ReplayGain metadata,
/// selected mode, preamp adjustment in dB, album playback context, and clipping prevention flag.
///
/// - `Off`: always returns `1.0`.
/// - `Auto`: prefers album gain when `is_album_context` is true (falling back to track gain),
///   otherwise prefers track gain (falling back to album gain).
/// - `Album`: prefers album gain, falling back to track gain.
/// - `Track`: prefers track gain, falling back to album gain.
/// - When no finite gain tag is available, returns `1.0`.
/// - Applies `db = selected_gain + preamp_db`, converts via `10^(db / 20)`.
/// - When `prevent_clipping` is true and the matching peak is finite and `> 0.0`,
///   caps `linear = linear.min(1.0 / peak)`.
/// - Clamps the final linear gain to `0.05..=4.0` to protect against NaN, Inf, or corrupt tags.
pub fn compute_replay_gain_linear(
    rg: Option<&ReplayGainInfo>,
    mode: ReplayGainMode,
    preamp_db: f32,
    is_album_context: bool,
    prevent_clipping: bool,
) -> f32 {
    if mode == ReplayGainMode::Off {
        return 1.0;
    }
    let Some(info) = rg else {
        return 1.0;
    };

    let prefer_album = match mode {
        ReplayGainMode::Off => return 1.0,
        ReplayGainMode::Album => true,
        ReplayGainMode::Track => false,
        ReplayGainMode::Auto => is_album_context,
    };

    let track_gain = info.track_gain.filter(|v| v.is_finite());
    let album_gain = info.album_gain.filter(|v| v.is_finite());
    let track_peak = info.track_peak.filter(|v| v.is_finite() && *v > 0.0);
    let album_peak = info.album_peak.filter(|v| v.is_finite() && *v > 0.0);

    let (selected_gain, matching_peak) = if prefer_album {
        if let Some(g) = album_gain {
            (Some(g), album_peak)
        } else if let Some(g) = track_gain {
            (Some(g), track_peak)
        } else {
            (None, None)
        }
    } else if let Some(g) = track_gain {
        (Some(g), track_peak)
    } else if let Some(g) = album_gain {
        (Some(g), album_peak)
    } else {
        (None, None)
    };

    let Some(gain_db) = selected_gain else {
        return 1.0;
    };

    let safe_preamp = if preamp_db.is_finite() {
        preamp_db
    } else {
        0.0
    };
    let total_db = gain_db + safe_preamp;
    if !total_db.is_finite() {
        return 1.0;
    }

    let mut linear = 10f32.powf(total_db / 20.0);
    if linear.is_nan() {
        return 1.0;
    }

    if prevent_clipping {
        if let Some(peak) = matching_peak {
            let max_no_clip = 1.0 / peak;
            if max_no_clip.is_finite() && max_no_clip > 0.0 {
                linear = linear.min(max_no_clip);
            }
        }
    }

    linear.clamp(MIN_LINEAR_GAIN, MAX_LINEAR_GAIN)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx_eq(a: f32, b: f32, eps: f32) {
        assert!(
            (a - b).abs() <= eps,
            "expected {a} to be within {eps} of {b} (diff={})",
            (a - b).abs()
        );
    }

    #[test]
    fn off_mode_always_returns_unity() {
        let rg = ReplayGainInfo {
            track_gain: Some(-9.5),
            album_gain: Some(-7.2),
            track_peak: Some(1.0),
            album_peak: Some(1.0),
        };
        assert_eq!(
            compute_replay_gain_linear(Some(&rg), ReplayGainMode::Off, 4.0, true, true),
            1.0
        );
    }

    #[test]
    fn missing_metadata_returns_unity() {
        assert_eq!(
            compute_replay_gain_linear(None, ReplayGainMode::Track, 3.0, false, true),
            1.0
        );
        let empty = ReplayGainInfo::default();
        assert_eq!(
            compute_replay_gain_linear(Some(&empty), ReplayGainMode::Track, 3.0, false, true),
            1.0
        );
    }

    #[test]
    fn track_mode_prefers_track_gain_and_falls_back_to_album() {
        let both = ReplayGainInfo {
            track_gain: Some(-6.0),
            album_gain: Some(-12.0),
            track_peak: Some(0.95),
            album_peak: Some(0.99),
        };
        approx_eq(
            compute_replay_gain_linear(Some(&both), ReplayGainMode::Track, 0.0, true, true),
            10f32.powf(-6.0 / 20.0),
            1e-5,
        );

        let album_only = ReplayGainInfo {
            track_gain: None,
            album_gain: Some(-6.0),
            track_peak: None,
            album_peak: Some(0.95),
        };
        approx_eq(
            compute_replay_gain_linear(Some(&album_only), ReplayGainMode::Track, 0.0, false, true),
            10f32.powf(-6.0 / 20.0),
            1e-5,
        );
    }

    #[test]
    fn album_mode_prefers_album_gain_and_falls_back_to_track() {
        let both = ReplayGainInfo {
            track_gain: Some(-12.0),
            album_gain: Some(-6.0),
            track_peak: Some(0.95),
            album_peak: Some(0.98),
        };
        approx_eq(
            compute_replay_gain_linear(Some(&both), ReplayGainMode::Album, 0.0, false, true),
            10f32.powf(-6.0 / 20.0),
            1e-5,
        );

        let track_only = ReplayGainInfo {
            track_gain: Some(-6.0),
            album_gain: None,
            track_peak: Some(0.95),
            album_peak: None,
        };
        approx_eq(
            compute_replay_gain_linear(Some(&track_only), ReplayGainMode::Album, 0.0, true, true),
            10f32.powf(-6.0 / 20.0),
            1e-5,
        );
    }

    #[test]
    fn auto_mode_switches_by_album_context() {
        let rg = ReplayGainInfo {
            track_gain: Some(-10.0),
            album_gain: Some(-4.0),
            track_peak: Some(0.9),
            album_peak: Some(0.95),
        };
        approx_eq(
            compute_replay_gain_linear(Some(&rg), ReplayGainMode::Auto, 0.0, true, true),
            10f32.powf(-4.0 / 20.0),
            1e-5,
        );
        approx_eq(
            compute_replay_gain_linear(Some(&rg), ReplayGainMode::Auto, 0.0, false, true),
            10f32.powf(-10.0 / 20.0),
            1e-5,
        );
    }

    #[test]
    fn preamp_and_clipping_prevention_apply_correctly() {
        // +6 dB gain (~1.995x) with peak 0.8 -> clipping cap is 1.0 / 0.8 = 1.25.
        let rg = ReplayGainInfo {
            track_gain: Some(3.0),
            album_gain: None,
            track_peak: Some(0.8),
            album_peak: None,
        };
        approx_eq(
            compute_replay_gain_linear(Some(&rg), ReplayGainMode::Track, 3.0, false, true),
            1.25,
            1e-5,
        );
        // Without clipping prevention, full +6 dB (~1.9953) is returned.
        approx_eq(
            compute_replay_gain_linear(Some(&rg), ReplayGainMode::Track, 3.0, false, false),
            10f32.powf(6.0 / 20.0),
            1e-5,
        );
    }

    #[test]
    fn safety_clamps_protect_against_extreme_and_corrupt_tags() {
        let huge_boost = ReplayGainInfo {
            track_gain: Some(40.0),
            album_gain: None,
            track_peak: None,
            album_peak: None,
        };
        assert_eq!(
            compute_replay_gain_linear(Some(&huge_boost), ReplayGainMode::Track, 0.0, false, true),
            MAX_LINEAR_GAIN
        );

        let huge_cut = ReplayGainInfo {
            track_gain: Some(-60.0),
            album_gain: None,
            track_peak: None,
            album_peak: None,
        };
        assert_eq!(
            compute_replay_gain_linear(Some(&huge_cut), ReplayGainMode::Track, 0.0, false, true),
            MIN_LINEAR_GAIN
        );

        let corrupt_nan = ReplayGainInfo {
            track_gain: Some(f32::NAN),
            album_gain: Some(f32::INFINITY),
            track_peak: Some(f32::NAN),
            album_peak: Some(-1.0),
        };
        assert_eq!(
            compute_replay_gain_linear(Some(&corrupt_nan), ReplayGainMode::Track, f32::NAN, false, true),
            1.0
        );

        let corrupt_peak = ReplayGainInfo {
            track_gain: Some(0.0),
            album_gain: None,
            track_peak: Some(500.0),
            album_peak: None,
        };
        assert_eq!(
            compute_replay_gain_linear(Some(&corrupt_peak), ReplayGainMode::Track, 0.0, false, true),
            MIN_LINEAR_GAIN
        );
    }

    #[test]
    fn json_round_trip_matches_opensubsonic_camel_case() {
        let json = r#"{"trackGain":-7.25,"albumGain":-6.5,"trackPeak":0.988,"albumPeak":0.995}"#;
        let parsed: ReplayGainInfo = serde_json::from_str(json).unwrap();
        assert_eq!(parsed.track_gain, Some(-7.25));
        assert_eq!(parsed.album_gain, Some(-6.5));
        assert_eq!(parsed.track_peak, Some(0.988));
        assert_eq!(parsed.album_peak, Some(0.995));

        let empty: ReplayGainInfo = serde_json::from_str("{}").unwrap();
        assert!(empty.is_empty());
        assert_eq!(empty.sanitized(), None);
    }

    #[test]
    fn mode_and_preamp_sanitization() {
        assert_eq!(ReplayGainMode::default(), ReplayGainMode::Track);
        assert_eq!(ReplayGainMode::from_str_lossy("off"), ReplayGainMode::Off);
        assert_eq!(ReplayGainMode::from_str_lossy("ALBUM"), ReplayGainMode::Album);
        assert_eq!(ReplayGainMode::from_str_lossy("auto"), ReplayGainMode::Auto);
        assert_eq!(ReplayGainMode::from_str_lossy("unknown"), ReplayGainMode::Track);

        assert_eq!(sanitize_preamp_db(3.5), 3.5);
        assert_eq!(sanitize_preamp_db(12.0), MAX_PREAMP_DB);
        assert_eq!(sanitize_preamp_db(-20.0), MIN_PREAMP_DB);
        assert_eq!(sanitize_preamp_db(f32::NAN), 0.0);
    }
}
