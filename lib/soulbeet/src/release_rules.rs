//! Which releases hold songs to listen to, and which of them a song is best shown with.
//! Shared by the live MusicBrainz lookups, the local catalog and its builder.

use std::collections::HashSet;

use shared::metadata::{AlbumEdition, CatalogAlbum};
use shared::search_norm::fold_search_text;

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

/// Like "CD", "2xCD" or "CD + 12\" Vinyl", from the format of each disc in order.
pub fn format_summary<'a>(discs: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut counts: Vec<(&str, usize)> = Vec::new();
    for format in discs.map(str::trim).filter(|format| !format.is_empty()) {
        match (counts.iter_mut()).find(|(known, _)| known.eq_ignore_ascii_case(format)) {
            Some((_, count)) => *count += 1,
            None => counts.push((format, 1)),
        }
    }
    let named = counts.iter().map(|(format, count)| match count {
        1 => format.to_string(),
        _ => format!("{count}x{format}"),
    });
    Some(named.collect::<Vec<_>>().join(" + ")).filter(|summary| !summary.is_empty())
}

/// The secondary types of albums in the order a discography lists them.
pub const SECONDARY_TYPES: [&str; 11] = [
    "Compilation",
    "Soundtrack",
    "Live",
    "Remix",
    "DJ-mix",
    "Mixtape/Street",
    "Demo",
    "Spokenword",
    "Interview",
    "Audiobook",
    "Audio drama",
];

const PRIMARY_TYPES: [&str; 5] = ["Album", "EP", "Single", "Broadcast", "Other"];

/// Where an album stands in a discography: albums, then EPs, then those of a secondary type,
/// then singles. Each oldest first, the undated last.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DiscographyPlace {
    is_single: bool,
    is_typed: bool,
    is_no_album: bool,
    typed: Vec<usize>,
    is_undated: bool,
    date: String,
    title: String,
}

impl DiscographyPlace {
    /// `types` are the primary one and the secondary ones, as MusicBrainz names them.
    pub fn of(types: &[String], date: Option<&str>, title: &str) -> Self {
        let is_single = types.iter().any(|kind| kind == "Single");
        let place = |kind: &String| SECONDARY_TYPES.iter().position(|known| known == kind);
        let mut typed: Vec<usize> = (types.iter())
            .filter(|kind| !is_single && !PRIMARY_TYPES.contains(&kind.as_str()))
            .map(|kind| place(kind).unwrap_or(SECONDARY_TYPES.len()))
            .collect();
        typed.sort_unstable();
        let date = date.unwrap_or_default().to_string();
        Self {
            is_single,
            is_typed: !typed.is_empty(),
            is_no_album: !is_single && !types.iter().any(|kind| kind == "Album"),
            typed,
            is_undated: date.is_empty(),
            date,
            title: fold_search_text(title),
        }
    }

    pub fn of_album(album: &CatalogAlbum) -> Self {
        let types = album.release_types.as_deref().unwrap_or_default();
        let date = (album.first_release_date.as_deref()).or(album.release_date.as_deref());
        Self::of(types, date, &album.title)
    }
}

/// The editions of one album as a listener chooses among them, the early and short ones first.
/// Two that nothing on the screen tells apart become one.
pub fn list_editions(mut editions: Vec<AlbumEdition>) -> Vec<AlbumEdition> {
    editions.sort_by_cached_key(|e| {
        (
            e.year.is_none(),
            e.year.clone(),
            e.track_count,
            e.disambiguation.is_some(),
            fold_search_text(&e.title),
            format_preference_rank(e.format.as_deref()),
            country_preference_rank(e.country.as_deref()),
            e.date.is_none(),
            e.date.clone(),
            e.id.clone(),
        )
    });
    let mut shown = HashSet::new();
    editions.retain(|e| {
        shown.insert(AlbumEdition {
            id: String::new(),
            ..e.clone()
        })
    });
    editions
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
    fn the_formats_of_several_discs_read_as_one() {
        let of = |discs: &[&str]| format_summary(discs.iter().copied());
        assert_eq!(of(&["CD"]).as_deref(), Some("CD"));
        assert_eq!(of(&["CD", "cd", " "]).as_deref(), Some("2xCD"));
        let mixed = of(&["CD", "12\" Vinyl", "CD"]);
        assert_eq!(mixed.as_deref(), Some("2xCD + 12\" Vinyl"));
        assert_eq!(of(&[""]), None);
    }

    #[test]
    fn pressings_stay_apart_when_a_listener_can_see_what_differs() {
        let edition = |id: &str, year: Option<&str>, barcode: &str| AlbumEdition {
            id: id.into(),
            title: "Night Ferry".into(),
            year: year.map(str::to_string),
            country: Some("DE".into()),
            disambiguation: None,
            track_count: 10,
            format: Some("CD".into()),
            release_group_id: None,
            date: year.map(str::to_string),
            barcode: Some(barcode.into()),
        };
        let listed = list_editions(vec![
            edition("undated", None, "1"),
            edition("later", Some("2001"), "1"),
            edition("same", Some("1994"), "1"),
            edition("first", Some("1994"), "1"),
            edition("other barcode", Some("1994"), "01"),
        ]);
        let ids: Vec<&str> = listed.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["first", "other barcode", "later", "undated"]);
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
