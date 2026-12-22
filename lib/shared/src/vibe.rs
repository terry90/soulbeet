use serde::{Deserialize, Serialize};

use crate::recommendation::{ContextualMixTrack, HourWindow, WeatherCondition};

/// Capability tier describing how much audio character analysis is available for the
/// current user's library.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioAnalysisTier {
    /// At least 40 library tracks have full sound character and style analysis.
    FullAudio,
    /// Some library tracks have energy/pace analysis, or fewer than 40 tracks have full profiles.
    BasicAudio,
    /// No audio analysis is available; filtering runs on library metadata (genres, moods, eras, ID3 BPM, ratings).
    #[default]
    LibraryOnly,
}

/// Tactile listener-friendly feel chips used in Play a Mood and Living Mixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VibeFeel {
    Acoustic,
    Instrumental,
    Vocals,
    Danceable,
    Chill,
    Warm,
    Upbeat,
    Melancholic,
    Moody,
    LateNight,
    Party,
    Intimate,
    HighEnergy,
}

impl VibeFeel {
    /// Curated default set of feel chips presented in Play a Mood.
    pub const PRIMARY: &'static [VibeFeel] = &[
        VibeFeel::Acoustic,
        VibeFeel::Instrumental,
        VibeFeel::Vocals,
        VibeFeel::Chill,
        VibeFeel::Warm,
        VibeFeel::Upbeat,
        VibeFeel::Danceable,
        VibeFeel::Moody,
        VibeFeel::LateNight,
        VibeFeel::Intimate,
    ];

    /// Warm, listener-friendly display label.
    pub const fn label(self) -> &'static str {
        match self {
            VibeFeel::Acoustic => "Acoustic",
            VibeFeel::Instrumental => "Instrumental",
            VibeFeel::Vocals => "Vocals",
            VibeFeel::Danceable => "Danceable",
            VibeFeel::Chill => "Chill",
            VibeFeel::Warm => "Warm",
            VibeFeel::Upbeat => "Upbeat",
            VibeFeel::Melancholic => "Melancholic",
            VibeFeel::Moody => "Moody",
            VibeFeel::LateNight => "Late Night",
            VibeFeel::Party => "Party",
            VibeFeel::Intimate => "Intimate",
            VibeFeel::HighEnergy => "High Energy",
        }
    }
}

/// Library rotation filter for Play a Mood and Living Mixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VibeRotation {
    #[default]
    AllLibrary,
    FavoritesOnly,
    Unheard,
    Rediscover,
}

impl VibeRotation {
    pub const ALL: &'static [VibeRotation] = &[
        VibeRotation::AllLibrary,
        VibeRotation::FavoritesOnly,
        VibeRotation::Unheard,
        VibeRotation::Rediscover,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            VibeRotation::AllLibrary => "All Library",
            VibeRotation::FavoritesOnly => "Favorites",
            VibeRotation::Unheard => "Unheard",
            VibeRotation::Rediscover => "Rediscover",
        }
    }
}

/// Flat, typed mood and audio-character filter stored inside `MixSelectionRules.vibe`
/// and submitted by Play a Mood. Uses integer/enum bounds so `MixSelectionRules` keeps `Eq`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VibeFilter {
    /// Optional minimum energy percentage in `0..=100`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_min: Option<u8>,
    /// Optional maximum energy percentage in `0..=100`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_max: Option<u8>,
    /// Optional minimum pace in BPM (`30..=260`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_min: Option<u16>,
    /// Optional maximum pace in BPM (`30..=260`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm_max: Option<u16>,
    /// Selected feel chips.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub feels: Vec<VibeFeel>,
    /// Selected style or genre labels (OR-matched across analyzed styles and library tags).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<String>,
    /// Inclusive release year range, e.g. `(1990, 1999)`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub year_range: Option<(u16, u16)>,
    /// Rotation filter (`all_library`, `favorites_only`, `unheard`, `rediscover`).
    #[serde(default)]
    pub rotation: VibeRotation,
}

impl VibeFilter {
    pub fn is_empty(&self) -> bool {
        self.energy_min.is_none()
            && self.energy_max.is_none()
            && self.bpm_min.is_none()
            && self.bpm_max.is_none()
            && self.feels.is_empty()
            && self.styles.is_empty()
            && self.year_range.is_none()
            && self.rotation == VibeRotation::AllLibrary
    }

    /// Concise, human-readable summary pills describing the active criteria.
    pub fn summary_tags(&self) -> Vec<String> {
        let mut tags = Vec::new();
        if let Some(label) = describe_energy_band(self.energy_min, self.energy_max) {
            tags.push(label);
        }
        match (self.bpm_min, self.bpm_max) {
            (Some(lo), Some(hi)) => tags.push(format!("{lo}-{hi} BPM")),
            (Some(lo), None) => tags.push(format!("{lo}+ BPM")),
            (None, Some(hi)) => tags.push(format!("Up to {hi} BPM")),
            (None, None) => {}
        }
        for feel in &self.feels {
            tags.push(feel.label().to_string());
        }
        for style in self.styles.iter().take(3) {
            let trimmed = style.trim();
            if !trimmed.is_empty() {
                tags.push(trimmed.to_string());
            }
        }
        if let Some((start, end)) = self.year_range {
            if start % 10 == 0 && end == start.saturating_add(9) {
                tags.push(format!("{start}s"));
            } else if start == end {
                tags.push(start.to_string());
            } else {
                tags.push(format!("{start}-{end}"));
            }
        }
        if self.rotation != VibeRotation::AllLibrary {
            tags.push(self.rotation.label().to_string());
        }
        tags
    }

    /// Generates a warm default mix title when saving or playing an unnamed mood filter.
    pub fn suggested_title(&self) -> String {
        if self.is_empty() {
            return "Library Mix".to_string();
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(first_feel) = self.feels.first() {
            parts.push(first_feel.label().to_string());
        } else if let Some(band) = describe_energy_short(self.energy_min, self.energy_max) {
            parts.push(band.to_string());
        }
        if let Some(first_style) = self.styles.first() {
            let trimmed = first_style.trim();
            if !trimmed.is_empty() {
                parts.push(trimmed.to_string());
            }
        }
        if let Some((start, end)) = self.year_range {
            if start % 10 == 0 && end == start.saturating_add(9) {
                parts.push(format!("{start}s"));
            } else {
                parts.push(format!("{start}-{end}"));
            }
        }
        if parts.is_empty() && self.rotation != VibeRotation::AllLibrary {
            parts.push(self.rotation.label().to_string());
        }
        if parts.is_empty() {
            if let Some(label) = self.summary_tags().into_iter().next() {
                return format!("{label} Mix");
            }
            return "Custom Mood Mix".to_string();
        }
        format!("{} Mix", parts.join(" "))
    }
}

fn describe_energy_band(min: Option<u8>, max: Option<u8>) -> Option<String> {
    match (min, max) {
        (None, None) => None,
        (None, Some(hi)) if hi <= 35 => Some("Quiet & calm".to_string()),
        (None, Some(hi)) if hi <= 55 => Some("Mellow energy".to_string()),
        (Some(lo), None) if lo >= 70 => Some("Electric energy".to_string()),
        (Some(lo), None) if lo >= 55 => Some("Lively energy".to_string()),
        (Some(lo), Some(hi)) if hi <= 45 => Some(format!("Calm energy ({lo}-{hi}%)")),
        (Some(lo), Some(hi)) if lo >= 60 => Some(format!("High energy ({lo}-{hi}%)")),
        (Some(lo), Some(hi)) => Some(format!("Mid energy ({lo}-{hi}%)")),
        (Some(lo), None) => Some(format!("Energy {lo}%+")),
        (None, Some(hi)) => Some(format!("Energy up to {hi}%")),
    }
}

fn describe_energy_short(min: Option<u8>, max: Option<u8>) -> Option<&'static str> {
    match (min, max) {
        (None, None) => None,
        (_, Some(hi)) if hi <= 45 => Some("Calm"),
        (Some(lo), _) if lo >= 65 => Some("High Energy"),
        (Some(lo), _) if lo >= 50 => Some("Lively"),
        _ => Some("Warm"),
    }
}

/// Curated 1-tap default mood preset for immediate playback out of the box.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VibePreset {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub filter: VibeFilter,
}

/// The four moods to start from. The Android app reads the same file.
pub fn quick_moods() -> Vec<VibePreset> {
    serde_json::from_str(include_str!("../resources/quick_moods.json"))
        .expect("a test reads this file")
}

/// Style or genre chip backed by real tracks in the user's library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleFacet {
    pub label: String,
    pub track_count: u32,
}

/// Release decade pill backed by real tracks in the user's library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecadeFacet {
    pub decade: u16,
    pub label: String,
    pub start_year: u16,
    pub end_year: u16,
    pub track_count: u32,
}

/// Capabilities, library facets, and curated 1-tap presets for Play a Mood.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VibeCapabilities {
    pub tier: AudioAnalysisTier,
    pub analyzed_tracks: u64,
    pub full_profile_tracks: u64,
    pub total_tracks: u64,
    pub indexing_active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_note: Option<String>,
    #[serde(default)]
    pub available_styles: Vec<StyleFacet>,
    #[serde(default)]
    pub available_decades: Vec<DecadeFacet>,
    #[serde(default)]
    pub presets: Vec<VibePreset>,
}

/// Live preview or 1-tap Play Now request for Play a Mood.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VibePreviewRequest {
    #[serde(default)]
    pub filter: VibeFilter,
    /// Number of preview/playable tracks to return (default 6 for live preview, up to 50 for Play Now).
    #[serde(default)]
    pub limit: Option<u16>,
    /// Optional shuffle seed for reshuffling or Play Now variety.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shuffle_seed: Option<u64>,
}

/// Response for `POST /api/vibe/preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VibePreviewResponse {
    pub matching_count: u32,
    pub eligible_total: u32,
    pub tier: AudioAnalysisTier,
    pub summary: String,
    #[serde(default)]
    pub summary_tags: Vec<String>,
    #[serde(default)]
    pub generated_title: String,
    #[serde(default)]
    pub tracks: Vec<ContextualMixTrack>,
}

/// Request to save a Play a Mood configuration as a personal Living Mix.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveVibeMixRequest {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    /// Optional explicit slug when updating an existing custom mix; derived from `title` when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    pub filter: VibeFilter,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hour_window: Option<HourWindow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub days_of_week: Vec<u8>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub weather_conditions: Vec<WeatherCondition>,
    /// When omitted, defaults to `true` if no schedule or weather trigger is set, else `false`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub always_surfaced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_tracks: Option<u32>,
    /// Optional visual accent token (e.g. `"leaf"`, `"accent"`, `"gold"`, `"sky"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
}

/// A playable track in the user's library that sounds similar to a seed track.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SimilarLibraryTrack {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_s: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<u8>,
    #[serde(default)]
    pub starred: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suffix: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    /// Warm human explanation of why this track fits (never a raw float score).
    pub match_reason: String,
}

/// Human-translated audio character profile and similar library tracks for one song.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrackSoundProfile {
    pub song_id: String,
    pub tier: AudioAnalysisTier,
    pub has_audio_profile: bool,
    /// Discrete 1..=5 visual energy segments.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub energy_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace_bpm: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pace_label: Option<String>,
    /// Human-readable musical key, e.g. `"A minor"` or `"C major"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub musical_key: Option<String>,
    /// Up to 4 warm character tags (e.g. `"Warm"`, `"Acoustic"`, `"Late-night calm"`).
    #[serde(default)]
    pub character_tags: Vec<String>,
    /// Up to 3 clean style/genre labels.
    #[serde(default)]
    pub styles: Vec<String>,
    /// Playable library tracks that sound similar to this track.
    #[serde(default)]
    pub similar_tracks: Vec<SimilarLibraryTrack>,
}

/// Comfort vs. exploration balance summary for Your Sound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListeningStylePortrait {
    /// Exploration balance in `0..=100` (higher means more exploring across the library).
    pub exploration_balance: u8,
    /// Complementary comfort percentage (`100 - exploration_balance`).
    pub comfort_pct: u8,
    /// Warm human title, e.g. `"Balanced Explorer"`.
    pub label: String,
    /// Warm editorial sentence describing the listener's habits.
    pub editorial_summary: String,
}

/// Compact stat tile for the Your Sound portrait grid.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RhythmStat {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Artist climbing in the user's recent listening rotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RisingArtistPortrait {
    pub name: String,
    pub recent_plays: u64,
    pub total_plays: u64,
    pub badge: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_id: Option<String>,
}

/// Decade share entry with explicit year bounds for 1-click Play a Mood prefill.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FavoriteEraPortrait {
    pub decade: u16,
    pub label: String,
    pub start_year: u16,
    pub end_year: u16,
    pub track_count: u32,
    pub share_pct: u8,
}

/// Top style or genre share entry for Your Sound.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignatureSoundPortrait {
    pub label: String,
    pub track_count: u32,
    pub share_pct: u8,
}

/// Fast, library-first listening insights portrait returned by `GET /api/vibe/your-sound`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct YourSoundPortrait {
    pub tier: AudioAnalysisTier,
    pub total_tracks: u32,
    pub total_plays: u64,
    pub played_tracks: u32,
    pub favorites_count: u32,
    pub explored_pct: u8,
    pub listening_style: ListeningStylePortrait,
    #[serde(default)]
    pub rhythm_stats: Vec<RhythmStat>,
    #[serde(default)]
    pub rising_artists: Vec<RisingArtistPortrait>,
    #[serde(default)]
    pub favorite_eras: Vec<FavoriteEraPortrait>,
    #[serde(default)]
    pub signature_sounds: Vec<SignatureSoundPortrait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sound_feel_summary: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recommendation::{MixSelectionRules, MixSortOrder};

    #[test]
    fn the_moods_to_start_from_can_be_read_and_each_asks_for_something() {
        let moods = quick_moods();
        let ids: Vec<&str> = moods.iter().map(|mood| mood.id.as_str()).collect();
        assert_eq!(ids, ["late_night_calm", "upbeat_sunny", "focus_instrumental", "deep_cuts"]);
        assert!(moods.iter().all(|mood| !mood.filter.is_empty()));
    }

    #[test]
    fn mix_selection_rules_backward_compat_without_vibe_field() {
        let legacy_json = r#"{
            "year_range": [1990, 1999],
            "min_rating": 4,
            "strict_match": true,
            "sort_order": "rating_then_plays"
        }"#;
        let rules: MixSelectionRules = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(rules.year_range, Some((1990, 1999)));
        assert_eq!(rules.min_rating, Some(4));
        assert!(rules.strict_match);
        assert_eq!(rules.sort_order, MixSortOrder::RatingThenPlays);
        assert_eq!(rules.vibe, None);
        assert_eq!(rules.accent, None);

        // Serializing without vibe must omit both optional fields cleanly.
        let serialized = serde_json::to_string(&rules).unwrap();
        assert!(!serialized.contains("\"vibe\""));
        assert!(!serialized.contains("\"accent\""));
    }

    #[test]
    fn mix_selection_rules_round_trips_with_vibe_filter_and_keeps_eq() {
        let filter = VibeFilter {
            energy_min: Some(20),
            energy_max: Some(55),
            bpm_min: Some(72),
            bpm_max: Some(108),
            feels: vec![VibeFeel::Chill, VibeFeel::LateNight],
            styles: vec!["Dream Pop".into(), "Trip Hop".into()],
            year_range: Some((1990, 1999)),
            rotation: VibeRotation::FavoritesOnly,
        };
        let rules = MixSelectionRules {
            year_range: Some((1990, 1999)),
            strict_match: true,
            accent: Some("accent".into()),
            vibe: Some(filter.clone()),
            ..Default::default()
        };

        let json = serde_json::to_string(&rules).unwrap();
        let decoded: MixSelectionRules = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, rules);
        assert_eq!(decoded.vibe, Some(filter));
        assert_eq!(decoded.accent.as_deref(), Some("accent"));
    }

    #[test]
    fn vibe_filter_summary_and_suggested_title_are_warm_and_jargon_free() {
        let filter = VibeFilter {
            energy_max: Some(40),
            bpm_min: Some(70),
            bpm_max: Some(105),
            feels: vec![VibeFeel::Acoustic, VibeFeel::LateNight],
            styles: vec!["Cool Jazz".into()],
            year_range: Some((1980, 1989)),
            rotation: VibeRotation::FavoritesOnly,
            ..Default::default()
        };
        let tags = filter.summary_tags();
        assert!(tags.iter().any(|t| t.contains("BPM")));
        assert!(tags.contains(&"Acoustic".to_string()));
        assert!(tags.contains(&"1980s".to_string()));
        assert!(tags.contains(&"Favorites".to_string()));
        assert_eq!(filter.suggested_title(), "Acoustic Cool Jazz 1980s Mix");
    }
}
