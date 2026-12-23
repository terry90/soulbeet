//! A group's score, on the one scale the picker compares every backend's groups on.

/// A file scored under this is not a match.
pub const MIN_SCORE_THRESHOLD: f64 = 0.6;

/// A group's score from its files' mean match score, the share of the wanted tracks it has, and
/// its files' mean quality score.
///
/// The weighted base score is scaled multiplicatively by `completeness` so incomplete albums
/// cannot pass the auto-select threshold (`0.70`) or outrank a complete album of lower format
/// quality, while complete albums and single-track queries (`completeness == 1.0`) preserve the
/// full `0.0..=1.0` scale.
pub fn group_score(mean_match: f64, completeness: f64, mean_quality: f64) -> f64 {
    let completeness = completeness.clamp(0.0, 1.0);
    let base = (mean_match * 0.3) + (completeness * 0.3) + (mean_quality * 0.4);
    base * completeness
}

/// The quality score `group_score` takes for a group: the mean of its files' `(is_lossless,
/// quality_score)`. A group that mixes lossless and lossy files is worth only its lossy ones, so
/// a few FLAC files cannot lift it over an all-lossless copy from a slower peer.
pub fn group_quality(files: impl IntoIterator<Item = (bool, f64)>) -> f64 {
    let (lossless, lossy): (Vec<_>, Vec<_>) = files.into_iter().partition(|(l, _)| *l);
    let counted = if lossy.is_empty() { lossless } else { lossy };
    if counted.is_empty() {
        return 0.0;
    }
    counted.iter().map(|(_, score)| score).sum::<f64>() / counted.len() as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mixed_group_is_worth_its_lossy_files() {
        let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
        assert!(close(group_quality([(true, 0.9), (true, 0.8)]), 0.85));
        assert!(close(group_quality([(false, 0.7), (false, 0.5)]), 0.6));
        let mixed = group_quality([(true, 1.0), (false, 0.7), (true, 1.0)]);
        assert!(close(mixed, 0.7));
        assert!(close(group_quality([]), 0.0));
    }

    #[test]
    fn complete_groups_and_singletons_preserve_weighted_scale() {
        for (m, q) in [(1.0, 1.0), (0.9, 0.85), (1.0, 0.70), (1.0, 0.50)] {
            let expected = (m * 0.3) + 0.3 + (q * 0.4);
            assert!((group_score(m, 1.0, q) - expected).abs() < 1e-12);
        }
        // Complete 16/16 fast open FLAC scores ~1.0; medium FLAC scores ~0.95-0.98.
        assert!((group_score(1.0, 1.0, 1.0) - 1.0).abs() < 1e-12);
        let medium_flac = group_score(1.0, 1.0, 0.90);
        assert!(
            (0.95..=1.0).contains(&medium_flac),
            "complete medium FLAC should score high: {medium_flac}"
        );
    }

    #[test]
    fn incomplete_flac_albums_cannot_pass_auto_select_or_beat_complete_mp3() {
        // 1/16 FLAC: must score near 0.05-0.10, far below 0.70.
        let one_of_16_flac = group_score(1.0, 1.0 / 16.0, 1.0);
        assert!(
            one_of_16_flac < 0.10,
            "1/16 FLAC scored too high: {one_of_16_flac}"
        );

        // 4/16 FLAC: must score well below 0.50 and never pass 0.70.
        let four_of_16_flac = group_score(1.0, 4.0 / 16.0, 1.0);
        assert!(
            four_of_16_flac < 0.30,
            "4/16 FLAC scored too high: {four_of_16_flac}"
        );

        // 12/16 FLAC must stay below 0.70 AND lose to a complete 16/16 MP3 320.
        let twelve_of_16_flac = group_score(1.0, 12.0 / 16.0, 1.0);
        let full_16_mp3_320 = group_score(1.0, 1.0, 0.70);
        assert!(
            twelve_of_16_flac < 0.70,
            "12/16 FLAC should not pass 0.70: {twelve_of_16_flac}"
        );
        assert!(
            full_16_mp3_320 > twelve_of_16_flac,
            "16/16 MP3 320 ({full_16_mp3_320}) must beat 12/16 FLAC ({twelve_of_16_flac})"
        );

        // Complete 16/16 FLAC still beats complete 16/16 MP3 320.
        let full_16_flac = group_score(1.0, 1.0, 0.95);
        assert!(full_16_flac > full_16_mp3_320);
        assert!(full_16_flac >= 0.95);
    }

    #[test]
    fn completeness_is_clamped_to_unit_interval() {
        assert_eq!(group_score(1.0, 0.0, 1.0), 0.0);
        assert_eq!(group_score(1.0, -0.5, 1.0), 0.0);
        assert!((group_score(1.0, 1.5, 1.0) - 1.0).abs() < 1e-12);
    }
}
