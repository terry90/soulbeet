//! Unified BPM sanitization, ID3/Sonic octave reconciliation, display formatting,
//! and tempo compatibility helpers shared across server, core engines, and offline clients.

/// Minimum physically plausible musical tempo in BPM.
pub const BPM_MIN_VALID: f32 = 30.0;

/// Maximum physically plausible musical tempo in BPM.
pub const BPM_MAX_VALID: f32 = 260.0;

/// Returns `Some(raw)` iff `raw` is finite and within `[BPM_MIN_VALID, BPM_MAX_VALID]`.
/// Rejects `NaN`, infinities, non-positive values, and corrupted tags such as `0`, `12`, or `12000`.
pub fn sanitize_bpm(raw: f32) -> Option<f32> {
    (raw.is_finite() && (BPM_MIN_VALID..=BPM_MAX_VALID).contains(&raw)).then_some(raw)
}

/// Reconciles an audio-analyzed BPM (`sonic_bpm`) with an ID3/library tag BPM (`id3_bpm`).
///
/// Rules:
/// - Both inputs are sanitized first via [`sanitize_bpm`].
/// - If only one input is valid, it is returned.
/// - If both are valid:
///   - Direct agreement (`ratio <= 1.08`): trusts `sonic_bpm` (measured waveform precision).
///   - Octave agreement (`ratio` within +-8% of `2.0`, i.e. `[1.84, 2.16]`): trusts `id3_bpm`
///     when `id3_bpm` is in `[50.0, 200.0]`, snapping doubled/halved beat-tracker estimates to the
///     corroborated musical octave without letting extreme tags drag a normal tempo.
///   - 3:2 triplet agreement (`ratio` within +-5% of `1.5`, i.e. `[1.425, 1.575]`): trusts
///     `id3_bpm` when `id3_bpm` is in `[55.0, 190.0]`.
///   - Unrelated disagreement: trusts `sonic_bpm` (measured waveform beats an uncorroborated tag).
pub fn resolve_effective_bpm(sonic_bpm: Option<f32>, id3_bpm: Option<f32>) -> Option<f32> {
    let sonic = sonic_bpm.and_then(sanitize_bpm);
    let id3 = id3_bpm.and_then(sanitize_bpm);

    match (sonic, id3) {
        (None, None) => None,
        (Some(s), None) => Some(s),
        (None, Some(i)) => Some(i),
        (Some(s), Some(i)) => {
            const EPS: f64 = 1e-6;
            let ratio = f64::from(s.max(i)) / f64::from(s.min(i));

            if ratio <= 1.08 + EPS {
                return Some(s);
            }

            if (ratio - 2.0).abs() / 2.0 <= 0.08 + EPS {
                return if (50.0..=200.0).contains(&i) {
                    Some(i)
                } else {
                    Some(s)
                };
            }

            if (ratio - 1.5).abs() / 1.5 <= 0.05 + EPS {
                return if (55.0..=190.0).contains(&i) {
                    Some(i)
                } else {
                    Some(s)
                };
            }

            Some(s)
        }
    }
}

/// Converts a raw BPM to a rounded display/filter integer pace iff it passes [`sanitize_bpm`].
pub fn bpm_to_pace_u16(bpm: f32) -> Option<u16> {
    sanitize_bpm(bpm).map(|b| b.round() as u16)
}

/// Warm human-readable tempo label for a rounded BPM value.
pub fn tempo_label(bpm: u16) -> &'static str {
    if bpm < 85 {
        "Slow"
    } else if bpm < 105 {
        "Steady"
    } else if bpm < 124 {
        "Mid-tempo"
    } else if bpm < 142 {
        "Driving"
    } else {
        "Fast"
    }
}

/// Computes symmetric tempo compatibility in `[0.0, 1.0]` between two BPM values.
///
/// Supports direct tempo matching within +-12% and half/double-time matching (`0.5x` / `2.0x`)
/// within +-8%. Non-finite or out-of-range values outside `[BPM_MIN_VALID, BPM_MAX_VALID]`
/// return `0.0`.
pub fn bpm_compatibility(a: f32, b: f32) -> f32 {
    let (Some(a), Some(b)) = (sanitize_bpm(a), sanitize_bpm(b)) else {
        return 0.0;
    };
    let ratio = f64::from(a).max(f64::from(b)) / f64::from(a).min(f64::from(b));

    const EPS: f64 = 1e-6;
    let direct_diff = ratio - 1.0;
    let direct = if direct_diff <= 0.12 + EPS {
        1.0 - 0.8 * (direct_diff / 0.12).min(1.0)
    } else {
        0.0
    };

    let half_double_diff = (ratio - 2.0).abs() / 2.0;
    let half_double = if half_double_diff <= 0.08 + EPS {
        0.85 * (1.0 - 0.8 * (half_double_diff / 0.08).min(1.0))
    } else {
        0.0
    };

    direct.max(half_double).clamp(0.0, 1.0) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_bpm_enforces_finite_valid_bounds() {
        assert_eq!(sanitize_bpm(BPM_MIN_VALID), Some(30.0));
        assert_eq!(sanitize_bpm(120.5), Some(120.5));
        assert_eq!(sanitize_bpm(BPM_MAX_VALID), Some(260.0));

        assert_eq!(sanitize_bpm(29.99), None);
        assert_eq!(sanitize_bpm(260.01), None);
        assert_eq!(sanitize_bpm(0.0), None);
        assert_eq!(sanitize_bpm(-5.0), None);
        assert_eq!(sanitize_bpm(12_000.0), None);
        assert_eq!(sanitize_bpm(f32::NAN), None);
        assert_eq!(sanitize_bpm(f32::INFINITY), None);
        assert_eq!(sanitize_bpm(f32::NEG_INFINITY), None);
    }

    #[test]
    fn resolve_effective_bpm_handles_octaves_triplets_and_disagreements() {
        // Only one valid source.
        assert_eq!(resolve_effective_bpm(None, None), None);
        assert_eq!(resolve_effective_bpm(Some(120.0), None), Some(120.0));
        assert_eq!(resolve_effective_bpm(None, Some(98.0)), Some(98.0));
        assert_eq!(resolve_effective_bpm(Some(0.0), Some(98.0)), Some(98.0));
        assert_eq!(resolve_effective_bpm(Some(120.0), Some(999.0)), Some(120.0));
        assert_eq!(
            resolve_effective_bpm(Some(f32::NAN), Some(12_000.0)),
            None
        );

        // Direct agreement prefers measured Sonic waveform BPM.
        assert_eq!(resolve_effective_bpm(Some(121.4), Some(120.0)), Some(121.4));
        assert_eq!(resolve_effective_bpm(Some(100.0), Some(108.0)), Some(100.0));

        // Octave agreement snaps to corroborated ID3 octave when musical (50..=200).
        assert_eq!(resolve_effective_bpm(Some(146.0), Some(73.0)), Some(73.0));
        // Ratio 140 / 73 = 1.9178 is inside [1.84, 2.16].
        assert_eq!(resolve_effective_bpm(Some(140.0), Some(73.0)), Some(73.0));
        assert_eq!(resolve_effective_bpm(Some(87.0), Some(174.0)), Some(174.0));

        // Extreme ID3 octave tags outside 50..=200 do not drag a normal tempo.
        assert_eq!(resolve_effective_bpm(Some(120.0), Some(240.0)), Some(120.0));
        assert_eq!(resolve_effective_bpm(Some(84.0), Some(42.0)), Some(84.0));

        // 3:2 triplet agreement snaps to musical ID3 (55..=190).
        assert_eq!(resolve_effective_bpm(Some(120.0), Some(80.0)), Some(80.0));
        assert_eq!(resolve_effective_bpm(Some(90.0), Some(135.0)), Some(135.0));
        // Extreme 3:2 ID3 outside 55..=190 keeps Sonic.
        assert_eq!(resolve_effective_bpm(Some(132.0), Some(198.0)), Some(132.0));
        assert_eq!(resolve_effective_bpm(Some(75.0), Some(50.0)), Some(75.0));

        // Unrelated disagreement prefers measured Sonic waveform BPM.
        assert_eq!(resolve_effective_bpm(Some(120.0), Some(85.0)), Some(120.0));
        assert_eq!(resolve_effective_bpm(Some(128.0), Some(95.0)), Some(128.0));
    }

    #[test]
    fn bpm_to_pace_u16_rounds_consistently_and_rejects_invalid() {
        assert_eq!(bpm_to_pace_u16(105.4), Some(105));
        assert_eq!(bpm_to_pace_u16(105.5), Some(106));
        assert_eq!(bpm_to_pace_u16(73.0), Some(73));
        assert_eq!(bpm_to_pace_u16(0.0), None);
        assert_eq!(bpm_to_pace_u16(-5.0), None);
        assert_eq!(bpm_to_pace_u16(29.9), None);
        assert_eq!(bpm_to_pace_u16(261.0), None);
        assert_eq!(bpm_to_pace_u16(12_000.0), None);
        assert_eq!(bpm_to_pace_u16(f32::NAN), None);
        assert_eq!(bpm_to_pace_u16(f32::INFINITY), None);
    }

    #[test]
    fn tempo_label_matches_expected_bands() {
        assert_eq!(tempo_label(72), "Slow");
        assert_eq!(tempo_label(84), "Slow");
        assert_eq!(tempo_label(85), "Steady");
        assert_eq!(tempo_label(104), "Steady");
        assert_eq!(tempo_label(105), "Mid-tempo");
        assert_eq!(tempo_label(123), "Mid-tempo");
        assert_eq!(tempo_label(124), "Driving");
        assert_eq!(tempo_label(141), "Driving");
        assert_eq!(tempo_label(142), "Fast");
        assert_eq!(tempo_label(174), "Fast");
    }

    #[test]
    fn bpm_compatibility_supports_direct_half_double_and_rejects_out_of_range() {
        assert_eq!(bpm_compatibility(120.0, 120.0), 1.0);
        assert_eq!(
            bpm_compatibility(120.0, 126.0),
            bpm_compatibility(126.0, 120.0)
        );
        assert!(bpm_compatibility(100.0, 110.0) > 0.25);
        assert!(bpm_compatibility(100.0, 112.0) > 0.0);
        assert_eq!(bpm_compatibility(100.0, 115.0), 0.0);

        // Half / double time
        assert!((bpm_compatibility(140.0, 70.0) - 0.85).abs() < 1e-6);
        assert!(bpm_compatibility(140.0, 74.0) > 0.0);
        assert!(bpm_compatibility(120.0, 240.0) > 0.8);
        assert_eq!(bpm_compatibility(140.0, 85.0), 0.0);

        // Invalid and out-of-range BPMs
        assert_eq!(bpm_compatibility(0.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(-120.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(15.0, 30.0), 0.0);
        assert_eq!(bpm_compatibility(12_000.0, 120.0), 0.0);
        assert_eq!(bpm_compatibility(f32::NAN, 120.0), 0.0);
        assert_eq!(bpm_compatibility(f32::INFINITY, 120.0), 0.0);
    }
}
