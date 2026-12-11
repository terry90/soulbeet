//! Shared Play a Mood, Living Mixes Studio, Track Sound Profile, and Your Sound UI components.
//!
//! Designed for both Web and Desktop with Refined Midnight Studio styling, warm human
//! music language, honest 3-tier adaptation, and strict narrow-width ergonomics.

pub mod living_mixes_studio;
pub mod play_a_mood;
pub mod track_sound_profile;
pub mod your_sound_portrait;

pub use living_mixes_studio::LivingMixesStudio;
pub use play_a_mood::{PlayAMoodPanel, SaveLivingMixModal};
pub use track_sound_profile::TrackSoundProfileSection;
pub use your_sound_portrait::YourSoundPortraitPanel;

use shared::recommendation::{HourWindow, WeatherCondition};

/// Cover art URL routing mode shared across Web and Desktop surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CoverArtMode {
    #[default]
    Web,
    Desktop,
}

impl CoverArtMode {
    /// Builds a platform-appropriate cover art URL for `cover_art_id`.
    pub fn url_for(self, cover_art_id: Option<&str>, size: u32) -> Option<String> {
        let id = cover_art_id?.trim();
        if id.is_empty() {
            return None;
        }
        match self {
            Self::Web => Some(crate::web_cover_art_url(id, size)),
            Self::Desktop => Some(format!("/cover-art/{}", crate::percent_encode_param(id))),
        }
    }
}

/// Top-level Discover sub-panels synchronized with `/discover?panel=...` on Web and
/// `DesktopStudio.discover_panel` on Desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiscoverSubPanel {
    #[default]
    ForYou,
    PlayAMood,
    LivingMixes,
    YourSound,
}

impl DiscoverSubPanel {
    pub const ALL: &'static [Self] = &[
        Self::ForYou,
        Self::PlayAMood,
        Self::LivingMixes,
        Self::YourSound,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::ForYou => "For You",
            Self::PlayAMood => "Play a Mood",
            Self::LivingMixes => "Living Mixes",
            Self::YourSound => "Your Sound",
        }
    }

    pub const fn query_value(self) -> Option<&'static str> {
        match self {
            Self::ForYou => None,
            Self::PlayAMood => Some("mood"),
            Self::LivingMixes => Some("mixes"),
            Self::YourSound => Some("sound"),
        }
    }

    pub fn from_query(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("mood") | Some("vibe") | Some("mixer") => Self::PlayAMood,
            Some("mixes") | Some("living") | Some("studio") => Self::LivingMixes,
            Some("sound") | Some("portrait") => Self::YourSound,
            _ => Self::ForYou,
        }
    }
}

/// Curated accent options for custom Living Mix sleeves.
pub const LIVING_MIX_ACCENTS: &[(&str, &str, &str)] = &[
    ("leaf", "Mint", "#00e58d"),
    ("accent", "Magenta", "#f472f4"),
    ("gold", "Amber", "#ffd166"),
    ("sky", "Sky", "#7dd3fc"),
    ("coral", "Coral", "#fb7185"),
];

/// Returns a Midnight Studio sleeve gradient for a custom accent token.
pub fn custom_mix_accent_gradient(accent: Option<&str>) -> &'static str {
    match accent.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("leaf") | Some("mint") => {
            "linear-gradient(135deg, #0d2b24 0%, #151430 56%, #100820 100%)"
        }
        Some("accent") | Some("magenta") => {
            "linear-gradient(135deg, #32103d 0%, #1e0c35 56%, #110722 100%)"
        }
        Some("gold") | Some("amber") => {
            "linear-gradient(135deg, #342113 0%, #22112a 56%, #130820 100%)"
        }
        Some("sky") => "linear-gradient(135deg, #10253f 0%, #171538 56%, #110921 100%)",
        Some("coral") => "linear-gradient(135deg, #361522 0%, #220e2e 56%, #130820 100%)",
        _ => "linear-gradient(135deg, #25103b 0%, #170b2b 56%, #10071e 100%)",
    }
}

/// Maps an integer energy percentage (`0..=100`) to warm human music copy.
pub fn energy_word(pct: u8) -> &'static str {
    match pct {
        0..=20 => "Quiet",
        21..=40 => "Mellow",
        41..=62 => "Warm",
        63..=82 => "Lively",
        _ => "Electric",
    }
}

/// Formats an `HourWindow` into a readable 24-hour range label.
pub fn format_hour_window(win: &HourWindow) -> String {
    format!("{:02}:00 to {:02}:00", win.start_hour, win.end_hour)
}

/// Formats ISO weekdays (`1` = Mon .. `7` = Sun) into a concise human phrase.
pub fn format_days_of_week(days: &[u8]) -> String {
    if days.is_empty() || days.len() >= 7 {
        return "Every day".to_string();
    }
    let mut sorted: Vec<u8> = days.iter().copied().filter(|d| (1..=7).contains(d)).collect();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted == [1, 2, 3, 4, 5] {
        return "Weekdays".to_string();
    }
    if sorted == [6, 7] {
        return "Weekends".to_string();
    }
    if sorted == [5, 6] {
        return "Fri & Sat".to_string();
    }
    let labels: Vec<&'static str> = sorted
        .into_iter()
        .map(|d| match d {
            1 => "Mon",
            2 => "Tue",
            3 => "Wed",
            4 => "Thu",
            5 => "Fri",
            6 => "Sat",
            7 => "Sun",
            _ => "",
        })
        .filter(|s| !s.is_empty())
        .collect();
    if labels.is_empty() {
        "Every day".to_string()
    } else {
        labels.join(", ")
    }
}

/// Warm display label for a weather trigger.
pub const fn format_weather_label(cond: WeatherCondition) -> &'static str {
    match cond {
        WeatherCondition::Rainy => "Rainy days",
        WeatherCondition::Snowy => "Snowy days",
        WeatherCondition::Stormy => "Stormy weather",
        WeatherCondition::Sunny => "Sunny skies",
    }
}

/// Sanitizes a human mix title into a valid custom Living Mix slug (`a-z0-9_`).
pub fn slugify_mix_title(title: &str) -> String {
    let mut out = String::with_capacity(title.len() + 8);
    out.push_str("custom_");
    let mut last_sep = true;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_sep = false;
        } else if !last_sep {
            out.push('_');
            last_sep = true;
        }
    }
    let trimmed = out.trim_end_matches('_');
    if trimmed == "custom" || trimmed.is_empty() {
        "custom_mix".to_string()
    } else if trimmed.len() > 48 {
        trimmed[..48].trim_end_matches('_').to_string()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discover_sub_panel_round_trips_query_values() {
        assert_eq!(DiscoverSubPanel::from_query(None), DiscoverSubPanel::ForYou);
        assert_eq!(
            DiscoverSubPanel::from_query(Some("taste")),
            DiscoverSubPanel::ForYou
        );
        for panel in DiscoverSubPanel::ALL {
            assert_eq!(DiscoverSubPanel::from_query(panel.query_value()), *panel);
        }
    }

    #[test]
    fn format_days_handles_common_patterns() {
        assert_eq!(format_days_of_week(&[]), "Every day");
        assert_eq!(format_days_of_week(&[1, 2, 3, 4, 5]), "Weekdays");
        assert_eq!(format_days_of_week(&[6, 7]), "Weekends");
        assert_eq!(format_days_of_week(&[1, 3, 5]), "Mon, Wed, Fri");
    }

    #[test]
    fn slugify_mix_title_produces_safe_slugs() {
        assert_eq!(slugify_mix_title("Rainy Midnight Study!"), "custom_rainy_midnight_study");
        assert_eq!(slugify_mix_title("   "), "custom_mix");
    }
}
