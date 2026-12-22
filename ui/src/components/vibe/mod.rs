//! Shared Play a Mood, Living Mixes Studio, Track Sound Profile, and Your Sound UI components.
//!
//! Designed for both Web and Desktop with Refined Midnight Studio styling, warm human
//! music language, honest 3-tier adaptation, and strict narrow-width ergonomics.

pub mod living_mixes_studio;
mod mood_controls;
mod mood_errors;
mod mood_filters;
pub mod mood_preview;
mod mood_result;
pub mod play_a_mood;
pub mod track_sound_profile;
pub mod your_sound_portrait;

pub use living_mixes_studio::LivingMixesStudio;
pub use mood_errors::NotSaved;
pub use mood_preview::{
    use_mood_mixer, MoodMixer, MoodSource, MoodStage, MoodStart, MoodStartEnd, NoAnswer,
    StartedWith, MOOD_PLAY_LIMIT,
};
pub use play_a_mood::{PlayAMoodPanel, SaveLivingMixModal};
pub use track_sound_profile::TrackSoundProfileSection;
pub use your_sound_portrait::YourSoundPortraitPanel;

use shared::recommendation::{HourWindow, WeatherCondition};
use shared::vibe::{VibeFeel, VibeRotation};
use soulbeet_i18n::Translator;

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

    pub fn label_localized(self, t: Translator) -> &'static str {
        match self {
            Self::ForYou => t.vibe_panel_for_you(),
            Self::PlayAMood => t.vibe_panel_play_a_mood(),
            Self::LivingMixes => t.vibe_panel_living_mixes(),
            Self::YourSound => t.vibe_panel_your_sound(),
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

/// Localized accent label for a custom Living Mix sleeve color token.
pub fn living_mix_accent_label(token: &str, t: Translator) -> &'static str {
    match token {
        "leaf" | "mint" => t.vibe_accent_mint(),
        "accent" | "magenta" => t.vibe_accent_magenta(),
        "gold" | "amber" => t.vibe_accent_amber(),
        "sky" => t.vibe_accent_sky(),
        "coral" => t.vibe_accent_coral(),
        _ => t.vibe_accent_mint(),
    }
}

/// Maps an integer energy percentage (`0..=100`) to localized warm human music copy.
pub fn energy_word_localized(pct: u8, t: Translator) -> &'static str {
    match pct {
        0..=20 => t.vibe_energy_quiet(),
        21..=40 => t.vibe_energy_mellow(),
        41..=62 => t.vibe_energy_warm(),
        63..=82 => t.vibe_energy_lively(),
        _ => t.vibe_energy_electric(),
    }
}

/// Maps an integer energy percentage (`0..=100`) to warm human music copy.
pub fn energy_word(pct: u8) -> &'static str {
    energy_word_localized(pct, crate::i18n::active_translator())
}

/// Formats an `HourWindow` into a localized 24-hour range label.
pub fn format_hour_window_localized(win: &HourWindow, t: Translator) -> String {
    let start = format!("{:02}:00", win.start_hour);
    let end = format!("{:02}:00", win.end_hour);
    t.vibe_hours_range(&start, &end)
}

/// Formats an `HourWindow` into a readable 24-hour range label.
pub fn format_hour_window(win: &HourWindow) -> String {
    format_hour_window_localized(win, crate::i18n::active_translator())
}

/// Localized short weekday label for ISO weekday (`1` = Mon .. `7` = Sun).
pub fn format_day_short_localized(day: u8, t: Translator) -> &'static str {
    match day {
        1 => t.vibe_day_mon(),
        2 => t.vibe_day_tue(),
        3 => t.vibe_day_wed(),
        4 => t.vibe_day_thu(),
        5 => t.vibe_day_fri(),
        6 => t.vibe_day_sat(),
        7 => t.vibe_day_sun(),
        _ => "",
    }
}

/// Formats ISO weekdays (`1` = Mon .. `7` = Sun) into a localized concise human phrase.
pub fn format_days_of_week_localized(days: &[u8], t: Translator) -> String {
    if days.is_empty() || days.len() >= 7 {
        return t.vibe_days_every_day().to_string();
    }
    let mut sorted: Vec<u8> = days.iter().copied().filter(|d| (1..=7).contains(d)).collect();
    sorted.sort_unstable();
    sorted.dedup();
    if sorted == [1, 2, 3, 4, 5] {
        return t.vibe_days_weekdays().to_string();
    }
    if sorted == [6, 7] {
        return t.vibe_days_weekends().to_string();
    }
    if sorted == [5, 6] {
        return t.vibe_days_fri_sat().to_string();
    }
    let labels: Vec<&'static str> = sorted
        .into_iter()
        .map(|d| format_day_short_localized(d, t))
        .filter(|s| !s.is_empty())
        .collect();
    if labels.is_empty() {
        t.vibe_days_every_day().to_string()
    } else {
        labels.join(", ")
    }
}

/// Formats ISO weekdays (`1` = Mon .. `7` = Sun) into a concise human phrase.
pub fn format_days_of_week(days: &[u8]) -> String {
    format_days_of_week_localized(days, crate::i18n::active_translator())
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

/// Localized display label for a weather trigger.
pub fn format_weather_label_localized(cond: WeatherCondition, t: Translator) -> &'static str {
    match cond {
        WeatherCondition::Rainy => t.vibe_weather_rainy(),
        WeatherCondition::Snowy => t.vibe_weather_snowy(),
        WeatherCondition::Stormy => t.vibe_weather_stormy(),
        WeatherCondition::Sunny => t.vibe_weather_sunny(),
    }
}

/// Localized display label for a `VibeFeel` mood chip.
pub fn format_vibe_feel_localized(feel: VibeFeel, t: Translator) -> &'static str {
    match feel {
        VibeFeel::Acoustic => t.vibe_feel_acoustic(),
        VibeFeel::Instrumental => t.vibe_feel_instrumental(),
        VibeFeel::Vocals => t.vibe_feel_vocals(),
        VibeFeel::Danceable => t.vibe_feel_danceable(),
        VibeFeel::Chill => t.vibe_feel_chill(),
        VibeFeel::Warm => t.vibe_feel_warm(),
        VibeFeel::Upbeat => t.vibe_feel_upbeat(),
        VibeFeel::Melancholic => t.vibe_feel_melancholic(),
        VibeFeel::Moody => t.vibe_feel_moody(),
        VibeFeel::LateNight => t.vibe_feel_late_night(),
        VibeFeel::Party => t.vibe_feel_party(),
        VibeFeel::Intimate => t.vibe_feel_intimate(),
        VibeFeel::HighEnergy => t.vibe_feel_high_energy(),
    }
}

/// Localized display label for a `VibeRotation` selector chip.
pub fn format_vibe_rotation_localized(rot: VibeRotation, t: Translator) -> &'static str {
    match rot {
        VibeRotation::AllLibrary => t.vibe_rotation_everything(),
        VibeRotation::FavoritesOnly => t.vibe_rotation_favorites(),
        VibeRotation::Unheard => t.vibe_rotation_unheard(),
        VibeRotation::Rediscover => t.vibe_rotation_rediscover(),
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
