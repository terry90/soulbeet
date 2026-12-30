//! Which releases hold songs to listen to, and which of them a song is best shown with.
//! Shared by the live MusicBrainz lookups and the catalog builder.

/// Returns true when a MusicBrainz medium format represents non-audio video or
/// data-only media (DVD-Video, Blu-ray, VCD, LaserDisc, VHS, CD-ROM, Data CD, etc.)
/// so bonus video discs do not inflate audio album tracklists.
///
/// Explicitly preserves audio-only high-resolution formats like `DVD-Audio`,
/// `Blu-ray Audio`, and `SACD`.
pub fn is_non_audio_medium_format(format: Option<&str>) -> bool {
    let Some(raw) = format.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    let lower = raw.to_ascii_lowercase();

    // High-resolution audio formats that contain "dvd" or "blu-ray" in their names.
    if lower.contains("dvd-audio")
        || lower.contains("dvd audio")
        || lower.contains("blu-ray audio")
        || lower.contains("bluray audio")
        || lower.contains("pure audio")
    {
        return false;
    }

    lower.contains("dvd")
        || lower.contains("blu-ray")
        || lower.contains("bluray")
        || lower == "bd-r"
        || lower == "bd-rom"
        || lower == "vcd"
        || lower == "svcd"
        || lower.contains("video cd")
        || lower.contains("video")
        || lower.contains("laserdisc")
        || lower.contains("laser disc")
        || lower == "vhs"
        || lower == "s-vhs"
        || lower.contains("betamax")
        || lower.contains("betacam")
        || lower == "umd"
        || lower == "ced"
        || lower == "hi8"
        || lower == "video8"
        || lower == "minidv"
        || lower.contains("data cd")
        || lower.contains("cd-rom")
        || lower.contains("cdrom")
        || lower == "cd-i"
        || lower.contains("floppy")
}

/// Older releases may have no video flag. Only an explicit video is excluded.
pub fn is_audio_recording(video: Option<bool>) -> bool {
    video != Some(true)
}

/// Lower is the format a listener more likely wants.
pub fn format_preference_rank(format: Option<&str>) -> u8 {
    let Some(f) = format.map(|s| s.to_ascii_lowercase()) else {
        return 5;
    };
    if f.contains("digital") {
        0
    } else if f == "cd" || f.ends_with("xcd") || f.contains("cd") {
        1
    } else if f.contains("vinyl") {
        2
    } else if f.contains("sacd") || f.contains("dvd-audio") || f.contains("blu-ray audio") {
        3
    } else {
        4
    }
}

/// Lower is the country whose pressing is more likely the one meant.
pub fn country_preference_rank(country: Option<&str>) -> u8 {
    match country.map(str::trim) {
        Some("XW") => 0,
        Some("US") => 1,
        Some("GB") => 2,
        Some("XE") => 3,
        Some(c) if !c.is_empty() => 4,
        _ => 5,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrimaryType {
    Album,
    SingleOrEp,
    Other,
}

/// What a release and its group say of how canonical it is for the songs on it.
#[derive(Debug, Clone, Copy)]
pub struct ReleaseStanding {
    /// None when no editor gave the release a status.
    pub is_official: Option<bool>,
    pub primary: PrimaryType,
    pub has_secondary_type: bool,
    pub is_soundtrack: bool,
    pub is_compilation: bool,
    pub is_live: bool,
    /// A remix album or a DJ mix.
    pub is_remix: bool,
}

impl ReleaseStanding {
    /// Lower is more canonical:
    /// - 0: official studio album
    /// - 1: official single or EP
    /// - 2: official soundtrack album that is no compilation, live album or remix
    /// - 3: official compilation, official release of another plain type, album without a status
    /// - 4: official live album, remix or other secondary type
    /// - 5: anything else without a status
    /// - 6: promotion, bootleg, pseudo-release and the like
    pub fn tier(self) -> u8 {
        let is_plain_album = self.primary == PrimaryType::Album && !self.has_secondary_type;
        match self.is_official {
            Some(true) if is_plain_album => 0,
            Some(true) if self.primary == PrimaryType::SingleOrEp && !self.has_secondary_type => 1,
            Some(true)
                if self.primary == PrimaryType::Album
                    && self.is_soundtrack
                    && !(self.is_compilation || self.is_live || self.is_remix) =>
            {
                2
            }
            Some(true) if self.is_compilation || !self.has_secondary_type => 3,
            Some(true) => 4,
            None if is_plain_album => 3,
            None => 5,
            Some(false) => 6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_audio_medium_formats_are_filtered_while_audio_formats_are_preserved() {
        for rejected in [
            "DVD",
            "DVD-Video",
            "DVD-R",
            "Blu-ray",
            "Blu-ray-R",
            "VCD",
            "SVCD",
            "LaserDisc",
            "VHS",
            "Data CD",
            "CD-ROM",
            "HD-DVD",
            "DualDisc (DVD-Video side)",
        ] {
            assert!(
                is_non_audio_medium_format(Some(rejected)),
                "expected {rejected:?} to be filtered out as non-audio"
            );
        }
        for kept in [
            None,
            Some("CD"),
            Some("Enhanced CD"),
            Some("Digital Media"),
            Some("12\" Vinyl"),
            Some("Cassette"),
            Some("SACD"),
            Some("DVD-Audio"),
            Some("Blu-ray Audio"),
        ] {
            assert!(
                !is_non_audio_medium_format(kept),
                "expected {kept:?} to be preserved as audio"
            );
        }
    }

    #[test]
    fn a_song_is_shown_with_its_studio_album_before_a_single_a_compilation_and_a_bootleg() {
        let album = ReleaseStanding {
            is_official: Some(true),
            primary: PrimaryType::Album,
            has_secondary_type: false,
            is_soundtrack: false,
            is_compilation: false,
            is_live: false,
            is_remix: false,
        };
        let single = ReleaseStanding {
            primary: PrimaryType::SingleOrEp,
            ..album
        };
        let typed = ReleaseStanding {
            has_secondary_type: true,
            ..album
        };
        let tiers = [
            album,
            single,
            ReleaseStanding {
                is_soundtrack: true,
                ..typed
            },
            ReleaseStanding {
                is_compilation: true,
                is_soundtrack: true,
                ..typed
            },
            ReleaseStanding {
                is_live: true,
                ..typed
            },
            ReleaseStanding {
                is_official: None,
                ..single
            },
            ReleaseStanding {
                is_official: Some(false),
                ..album
            },
        ]
        .map(ReleaseStanding::tier);
        assert_eq!(tiers, [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(
            ReleaseStanding {
                is_official: None,
                ..album
            }
            .tier(),
            3
        );
    }
}
