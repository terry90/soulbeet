//! Static MTG-Jamendo MoodTheme 56-class lookup table derived from the official
//! Essentia UPF `mtg_jamendo_moodtheme-discogs-effnet-1.json` taxonomy.

/// Canonical 56-class MTG-Jamendo MoodTheme label list (indices `0..=55`).
const MOODTHEME_56_RAW: [&str; 56] = [
    "action",       // 0
    "adventure",    // 1
    "advertising",  // 2
    "background",   // 3
    "ballad",       // 4
    "calm",         // 5
    "children",     // 6
    "christmas",    // 7
    "commercial",   // 8
    "cool",         // 9
    "corporate",    // 10
    "dark",         // 11
    "deep",         // 12
    "documentary",  // 13
    "drama",        // 14
    "dramatic",     // 15
    "dream",        // 16
    "emotional",    // 17
    "energetic",    // 18
    "epic",         // 19
    "fast",         // 20
    "film",         // 21
    "fun",          // 22
    "funny",        // 23
    "game",         // 24
    "groovy",       // 25
    "happy",        // 26
    "heavy",        // 27
    "holiday",      // 28
    "hopeful",      // 29
    "inspiring",    // 30
    "love",         // 31
    "meditative",   // 32
    "melancholic",  // 33
    "melodic",      // 34
    "motivational", // 35
    "movie",        // 36
    "nature",       // 37
    "party",        // 38
    "positive",     // 39
    "powerful",     // 40
    "relaxing",     // 41
    "retro",        // 42
    "romantic",     // 43
    "sad",          // 44
    "sexy",         // 45
    "slow",         // 46
    "soft",         // 47
    "soundscape",   // 48
    "space",        // 49
    "sport",        // 50
    "summer",       // 51
    "trailer",      // 52
    "travel",       // 53
    "upbeat",       // 54
    "uplifting",    // 55
];

/// Returns the raw taxonomy class name for MTG-Jamendo MoodTheme index `idx`.
pub fn moodtheme_raw_label(idx: u8) -> Option<&'static str> {
    MOODTHEME_56_RAW.get(usize::from(idx)).copied()
}

/// Returns a curated, warm listener-facing mood label for class `idx`, or `None` for
/// stock-music/production-only labels (e.g. `corporate`, `advertising`, `trailer`).
pub fn moodtheme_display_label(idx: u8) -> Option<&'static str> {
    match idx {
        4 => Some("Ballad"),
        5 => Some("Calm"),
        9 => Some("Cool"),
        11 => Some("Dark"),
        12 => Some("Deep"),
        15 => Some("Dramatic"),
        16 => Some("Dreamy"),
        17 => Some("Emotional"),
        18 => Some("Energetic"),
        19 => Some("Cinematic"),
        20 => Some("Fast"),
        22 => Some("Playful"),
        25 => Some("Groovy"),
        26 => Some("Bright"),
        27 => Some("Heavy"),
        29 => Some("Hopeful"),
        30 => Some("Inspiring"),
        31 => Some("Warm"),
        32 => Some("Meditative"),
        33 => Some("Melancholic"),
        34 => Some("Melodic"),
        35 => Some("Driving"),
        37 => Some("Organic"),
        38 => Some("Party"),
        39 => Some("Sunny"),
        40 => Some("Powerful"),
        41 => Some("Relaxing"),
        42 => Some("Nostalgic"),
        43 => Some("Romantic"),
        44 => Some("Wistful"),
        45 => Some("Sultry"),
        46 => Some("Unhurried"),
        47 => Some("Gentle"),
        48 => Some("Atmospheric"),
        49 => Some("Spacious"),
        51 => Some("Summer"),
        53 => Some("Road Trip"),
        54 => Some("Upbeat"),
        55 => Some("Uplifting"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moodtheme_table_has_56_entries_and_matches_known_indices() {
        assert_eq!(MOODTHEME_56_RAW.len(), 56);
        assert_eq!(moodtheme_raw_label(3), Some("background"));
        assert_eq!(moodtheme_raw_label(5), Some("calm"));
        assert_eq!(moodtheme_raw_label(6), Some("children"));
        assert_eq!(moodtheme_raw_label(7), Some("christmas"));
        assert_eq!(moodtheme_raw_label(9), Some("cool"));
        assert_eq!(moodtheme_raw_label(11), Some("dark"));
        assert_eq!(moodtheme_raw_label(12), Some("deep"));
        assert_eq!(moodtheme_raw_label(15), Some("dramatic"));
        assert_eq!(moodtheme_raw_label(16), Some("dream"));
        assert_eq!(moodtheme_raw_label(18), Some("energetic"));
        assert_eq!(moodtheme_raw_label(21), Some("film"));
        assert_eq!(moodtheme_raw_label(24), Some("game"));
        assert_eq!(moodtheme_raw_label(25), Some("groovy"));
        assert_eq!(moodtheme_raw_label(28), Some("holiday"));
        assert_eq!(moodtheme_raw_label(29), Some("hopeful"));
        assert_eq!(moodtheme_raw_label(32), Some("meditative"));
        assert_eq!(moodtheme_raw_label(33), Some("melancholic"));
        assert_eq!(moodtheme_raw_label(36), Some("movie"));
        assert_eq!(moodtheme_raw_label(38), Some("party"));
        assert_eq!(moodtheme_raw_label(39), Some("positive"));
        assert_eq!(moodtheme_raw_label(41), Some("relaxing"));
        assert_eq!(moodtheme_raw_label(43), Some("romantic"));
        assert_eq!(moodtheme_raw_label(46), Some("slow"));
        assert_eq!(moodtheme_raw_label(47), Some("soft"));
        assert_eq!(moodtheme_raw_label(51), Some("summer"));
        assert_eq!(moodtheme_raw_label(52), Some("trailer"));
        assert_eq!(moodtheme_raw_label(54), Some("upbeat"));
        assert_eq!(moodtheme_raw_label(55), Some("uplifting"));
        assert_eq!(moodtheme_raw_label(56), None);

        // Curated display table filters out stock/production tags cleanly.
        assert_eq!(moodtheme_display_label(2), None); // advertising
        assert_eq!(moodtheme_display_label(3), None); // background
        assert_eq!(moodtheme_display_label(8), None); // commercial
        assert_eq!(moodtheme_display_label(10), None); // corporate
        assert_eq!(moodtheme_display_label(13), None); // documentary
        assert_eq!(moodtheme_display_label(52), None); // trailer

        // Listener-friendly moods map to warm human labels.
        assert_eq!(moodtheme_display_label(5), Some("Calm"));
        assert_eq!(moodtheme_display_label(16), Some("Dreamy"));
        assert_eq!(moodtheme_display_label(25), Some("Groovy"));
        assert_eq!(moodtheme_display_label(33), Some("Melancholic"));
        assert_eq!(moodtheme_display_label(41), Some("Relaxing"));
        assert_eq!(moodtheme_display_label(48), Some("Atmospheric"));
        assert_eq!(moodtheme_display_label(54), Some("Upbeat"));
    }
}
