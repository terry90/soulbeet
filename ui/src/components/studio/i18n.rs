//! Client-side localization & formatting for Discovery 2.0 `i18n_key`s, `CandidateReason`s,
//! and OpenSubsonic media URLs derived from [`NavidromeSessionInfo`].

use shared::client::NavidromeSessionInfo;
use shared::navidrome::{DiscoveryProgress, ProfilePhase};
use shared::recommendation::{
    humanize_mix_slug, CandidateReason, ContextualMixKind, ContextualMixSummary,
    MixPreparationState, TasteIslandSpecialty,
};
use soulbeet_i18n::{format as i18n_format, Locale, Translator};

/// Label for the subtle Discovery Preview pill shown on the player bar while previewing
/// a staged discovery track.
pub const DISCOVERY_PREVIEW_BADGE_LABEL: &str = "Preview";

/// Used when the player has not confirmed this preview's history setting.
pub const DISCOVERY_PREVIEW_BADGE_TOOLTIP: &str = "Waiting for Keep or Drop";

/// Label for the one-click resume pill shown when browser autoplay policy blocks reload resume.
pub const AUTOPLAY_BLOCKED_RESUME_LABEL: &str = "Resume playback";

/// Tooltip for the one-click autoplay resume button on the player bar.
pub const AUTOPLAY_BLOCKED_RESUME_TOOLTIP: &str =
    "Browser paused autoplay after reload. Click to resume from your saved position.";

/// Safely resolves the active Dioxus [`Translator`] if called inside a Dioxus runtime,
/// falling back to English (`Locale::En`) in unit tests or non-UI contexts.
pub(crate) fn active_translator() -> Translator {
    dioxus::core::Runtime::try_current()
        .and_then(|_| dioxus::prelude::try_consume_context::<dioxus::prelude::Signal<Locale>>())
        .map(|sig| Translator(sig()))
        .unwrap_or(Translator(Locale::En))
}

/// Localized label for the Discovery Preview pill on the player bar.
pub fn discovery_preview_badge_label(t: Translator) -> &'static str {
    t.discover_preview_badge()
}

/// Localized tooltip for the Discovery Preview pill on the player bar.
pub fn discovery_preview_badge_tooltip(t: Translator, can_count: Option<bool>) -> &'static str {
    match can_count {
        Some(true) => t.player_preview_can_count(),
        Some(false) => t.player_preview_wont_count(),
        None => t.discover_preview_tooltip(),
    }
}

/// Localized label for the autoplay resume button on the player bar.
pub fn autoplay_blocked_resume_label(t: Translator) -> &'static str {
    t.discover_autoplay_resume_label()
}

/// Localized tooltip for the autoplay resume button on the player bar.
pub fn autoplay_blocked_resume_tooltip(t: Translator) -> &'static str {
    t.discover_autoplay_resume_tooltip()
}

/// Formats a localized human-readable title from a mix slug, optional `i18n_key`, and optional `custom_name`.
pub fn format_mix_title_by_key_localized(
    slug: &str,
    i18n_key: Option<&str>,
    custom_name: Option<&str>,
    t: Translator,
) -> String {
    if let Some(custom) = custom_name.map(str::trim).filter(|s| !s.is_empty()) {
        return custom.to_string();
    }

    let lookup = |raw: &str| -> Option<&'static str> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mix.seasonal.winter_holiday" | "winter_holiday" | "noel" | "christmas" => {
                Some(t.mix_title_winter_holiday())
            }
            "mix.seasonal.new_years_eve" | "new_years_eve" | "nye" => {
                Some(t.mix_title_new_years_eve())
            }
            "mix.seasonal.cozy_winter" | "cozy_winter" => Some(t.mix_title_cozy_winter()),
            "mix.seasonal.lunar_new_year" | "lunar_new_year" => Some(t.mix_title_lunar_new_year()),
            "mix.seasonal.valentines" | "valentines" => Some(t.mix_title_valentines()),
            "mix.seasonal.carnival" | "carnival" => Some(t.mix_title_carnival()),
            "mix.seasonal.celtic_spring" | "celtic_spring" => Some(t.mix_title_celtic_spring()),
            "mix.seasonal.spring" | "spring" => Some(t.mix_title_spring()),
            "mix.seasonal.summer" | "summer" => Some(t.mix_title_summer()),
            "mix.seasonal.summer_solstice" | "summer_solstice" => {
                Some(t.mix_title_summer_solstice())
            }
            "mix.seasonal.late_summer_reset" | "late_summer_reset" => {
                Some(t.mix_title_late_summer_reset())
            }
            "mix.seasonal.autumn" | "autumn" => Some(t.mix_title_autumn()),
            "mix.seasonal.halloween" | "halloween" => Some(t.mix_title_halloween()),
            "mix.moment.drive" | "drive" => Some(t.mix_title_drive()),
            "mix.moment.morning" | "morning" => Some(t.mix_title_morning()),
            "mix.moment.focus" | "focus" => Some(t.mix_title_focus()),
            "mix.moment.evening_unwind" | "evening_unwind" => Some(t.mix_title_evening_unwind()),
            "mix.moment.dinner_groove" | "dinner_groove" => Some(t.mix_title_dinner_groove()),
            "mix.moment.late_night" | "late_night" => Some(t.mix_title_late_night()),
            "mix.moment.rainy_day" | "rainy_day" => Some(t.mix_title_rainy_day()),
            "mix.moment.snow_day" | "snow_day" => Some(t.mix_title_snow_day()),
            "mix.moment.storm_night" | "storm_night" => Some(t.mix_title_storm_night()),
            "mix.moment.sunny_day" | "sunny_day" => Some(t.mix_title_sunny_day()),
            "mix.moment.friday_night" | "friday_night" => Some(t.mix_title_friday_night()),
            "mix.moment.sunday_morning" | "sunday_morning" => Some(t.mix_title_sunday_morning()),
            "mix.moment.forgotten_gems" | "forgotten_gems" => Some(t.mix_title_forgotten_gems()),
            "mix.moment.fresh_arrivals" | "fresh_arrivals" => Some(t.mix_title_fresh_arrivals()),
            "mix.moment.decade_80s" | "decade_80s" => Some(t.mix_title_decade_80s()),
            "mix.moment.decade_90s" | "decade_90s" => Some(t.mix_title_decade_90s()),
            "mix.moment.decade_2000s" | "decade_2000s" => Some(t.mix_title_decade_2000s()),
            "mix.rolling.conservative" | "mix.rolling.comfort" | "conservative" | "comfort" => {
                Some(t.mix_title_rolling_comfort())
            }
            "mix.rolling.balanced" | "mix.rolling.weekly_radar" | "balanced" | "weekly_radar" => {
                Some(t.mix_title_rolling_balanced())
            }
            "mix.rolling.adventurous" | "mix.rolling.deep_cuts" | "adventurous" | "deep_cuts" => {
                Some(t.mix_title_rolling_adventurous())
            }
            "mix.taste_island.specialty.musical" | "taste_island_specialty_musical" => {
                Some(t.mix_title_specialty_musical())
            }
            "mix.taste_island.specialty.holiday" | "taste_island_specialty_holiday" => {
                Some(t.mix_title_specialty_holiday())
            }
            "mix.taste_island.specialty.kids" | "taste_island_specialty_kids" => {
                Some(t.mix_title_specialty_kids())
            }
            _ => None,
        }
    };

    let parse_core_island = |raw: &str| -> Option<String> {
        let lower = raw.trim().to_ascii_lowercase();
        let suffix = lower
            .strip_prefix("taste_island_core_")
            .or_else(|| lower.strip_prefix("mix.taste_island.core."))?;
        let ordinal: u8 = suffix.parse().ok()?;
        (ordinal >= 1).then(|| t.mix_title_daily_mix_numbered(ordinal))
    };

    if let Some(key) = i18n_key.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(title) = lookup(key) {
            return title.to_string();
        }
        if let Some(title) = parse_core_island(key) {
            return title;
        }
    }
    if let Some(title) = lookup(slug) {
        return title.to_string();
    }
    if let Some(title) = parse_core_island(slug) {
        return title;
    }
    if i18n_key
        .map(str::trim)
        .is_some_and(|k| k.eq_ignore_ascii_case("mix.taste_island.core"))
    {
        return t.mix_title_daily_mix().to_string();
    }

    let fallback = i18n_key
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|k| k.rsplit('.').next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(slug);
    let humanized = humanize_mix_slug(fallback);
    if humanized.is_empty() {
        t.mix_title_curated_fallback().to_string()
    } else {
        humanized
    }
}

/// Formats a localized human-readable title for a [`ContextualMixSummary`].
pub fn format_mix_title_localized(summary: &ContextualMixSummary, t: Translator) -> String {
    format_mix_title_by_key_localized(
        &summary.slug,
        Some(&summary.i18n_key),
        summary.custom_name.as_deref(),
        t,
    )
}

/// Formats a human-readable title for a [`ContextualMixSummary`].
/// Uses the active Dioxus locale when called inside a component, falling back to English otherwise.
pub fn format_mix_title(summary: &ContextualMixSummary) -> String {
    format_mix_title_localized(summary, active_translator())
}

/// Formats a localized descriptive subtitle for a [`ContextualMixSummary`].
pub fn format_mix_subtitle_localized(summary: &ContextualMixSummary, t: Translator) -> String {
    if let Some(custom) = summary
        .custom_description
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return custom.to_string();
    }

    if let Some(meta) = summary.taste_island.as_ref() {
        let artists: Vec<&str> = meta
            .anchor_artists
            .iter()
            .map(|a| a.trim())
            .filter(|a| !a.is_empty())
            .take(3)
            .collect();
        if !artists.is_empty() {
            return artists.join(" · ");
        }
        let tags: Vec<&str> = meta
            .top_tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .take(3)
            .collect();
        if !tags.is_empty() {
            return tags.join(" · ");
        }
        return match meta.specialty {
            Some(TasteIslandSpecialty::Musical) => t.mix_subtitle_specialty_musical().to_string(),
            Some(TasteIslandSpecialty::Holiday) => t.mix_subtitle_specialty_holiday().to_string(),
            Some(TasteIslandSpecialty::Kids) => t.mix_subtitle_specialty_kids().to_string(),
            None => t.mix_subtitle_taste_island_core().to_string(),
        };
    }

    match summary.i18n_key.as_str() {
        "mix.taste_island.specialty.musical" => t.mix_subtitle_specialty_musical().to_string(),
        "mix.taste_island.specialty.holiday" => t.mix_subtitle_specialty_holiday().to_string(),
        "mix.taste_island.specialty.kids" => t.mix_subtitle_specialty_kids().to_string(),
        key if key.starts_with("mix.taste_island.core") => {
            t.mix_subtitle_taste_island_core().to_string()
        }
        "mix.seasonal.winter_holiday" => t.mix_subtitle_winter_holiday().to_string(),
        "mix.seasonal.new_years_eve" => t.mix_subtitle_new_years_eve().to_string(),
        "mix.seasonal.cozy_winter" => t.mix_subtitle_cozy_winter().to_string(),
        "mix.seasonal.lunar_new_year" => t.mix_subtitle_lunar_new_year().to_string(),
        "mix.seasonal.valentines" => t.mix_subtitle_valentines().to_string(),
        "mix.seasonal.carnival" => t.mix_subtitle_carnival().to_string(),
        "mix.seasonal.celtic_spring" => t.mix_subtitle_celtic_spring().to_string(),
        "mix.seasonal.spring" => t.mix_subtitle_spring().to_string(),
        "mix.seasonal.summer" => t.mix_subtitle_summer().to_string(),
        "mix.seasonal.summer_solstice" => t.mix_subtitle_summer_solstice().to_string(),
        "mix.seasonal.late_summer_reset" => t.mix_subtitle_late_summer_reset().to_string(),
        "mix.seasonal.autumn" => t.mix_subtitle_autumn().to_string(),
        "mix.seasonal.halloween" => t.mix_subtitle_halloween().to_string(),
        "mix.moment.drive" => t.mix_subtitle_drive().to_string(),
        "mix.moment.morning" => t.mix_subtitle_morning().to_string(),
        "mix.moment.focus" => t.mix_subtitle_focus().to_string(),
        "mix.moment.evening_unwind" => t.mix_subtitle_evening_unwind().to_string(),
        "mix.moment.dinner_groove" => t.mix_subtitle_dinner_groove().to_string(),
        "mix.moment.late_night" => t.mix_subtitle_late_night().to_string(),
        "mix.moment.rainy_day" => t.mix_subtitle_rainy_day().to_string(),
        "mix.moment.snow_day" => t.mix_subtitle_snow_day().to_string(),
        "mix.moment.storm_night" => t.mix_subtitle_storm_night().to_string(),
        "mix.moment.sunny_day" => t.mix_subtitle_sunny_day().to_string(),
        "mix.moment.friday_night" => t.mix_subtitle_friday_night().to_string(),
        "mix.moment.sunday_morning" => t.mix_subtitle_sunday_morning().to_string(),
        "mix.moment.forgotten_gems" => t.mix_subtitle_forgotten_gems().to_string(),
        "mix.moment.fresh_arrivals" => t.mix_subtitle_fresh_arrivals().to_string(),
        "mix.moment.decade_80s" => t.mix_subtitle_decade_80s().to_string(),
        "mix.moment.decade_90s" => t.mix_subtitle_decade_90s().to_string(),
        "mix.moment.decade_2000s" => t.mix_subtitle_decade_2000s().to_string(),
        "mix.rolling.conservative" | "mix.rolling.comfort" => {
            t.mix_subtitle_rolling_comfort().to_string()
        }
        "mix.rolling.balanced" | "mix.rolling.weekly_radar" => {
            t.mix_subtitle_rolling_balanced().to_string()
        }
        "mix.rolling.adventurous" | "mix.rolling.deep_cuts" => {
            t.mix_subtitle_rolling_adventurous().to_string()
        }
        _ => match summary.kind {
            ContextualMixKind::Seasonal => t.mix_subtitle_fallback_seasonal().to_string(),
            ContextualMixKind::Moment => t.mix_subtitle_fallback_moment(summary.owned_pct),
            ContextualMixKind::Rolling => t.mix_subtitle_fallback_rolling().to_string(),
        },
    }
}

/// Formats a descriptive subtitle for a [`ContextualMixSummary`].
pub fn format_mix_subtitle(summary: &ContextualMixSummary) -> String {
    format_mix_subtitle_localized(summary, active_translator())
}

/// Formats up to 3 clean genre/mood tags for a Daily Mix card footer.
pub fn format_daily_mix_tags(summary: &ContextualMixSummary) -> Option<String> {
    let meta = summary.taste_island.as_ref()?;
    let tags: Vec<&str> = meta
        .top_tags
        .iter()
        .map(|t| t.trim())
        .filter(|t| !t.is_empty())
        .take(3)
        .collect();
    if tags.is_empty() {
        None
    } else {
        Some(tags.join(" · "))
    }
}

/// Maps a decade mix slug (e.g. `"decade_80s"`, `"decade_2000s"`) to a localized era label.
pub fn format_decade_label_localized(slug: &str, t: Translator) -> Option<String> {
    let lower = slug.trim().to_ascii_lowercase().replace('-', "_");
    let rest = lower
        .strip_prefix("mix.moment.")
        .or_else(|| lower.strip_prefix("ctx_"))
        .unwrap_or(&lower);
    let suffix = rest.strip_prefix("decade_")?;
    match suffix {
        "50s" | "1950s" => Some(t.mix_decade_1950s().to_string()),
        "60s" | "1960s" => Some(t.mix_decade_1960s().to_string()),
        "70s" | "1970s" => Some(t.mix_decade_1970s().to_string()),
        "80s" | "1980s" => Some(t.mix_decade_1980s().to_string()),
        "90s" | "1990s" => Some(t.mix_decade_1990s().to_string()),
        "00s" | "2000s" => Some(t.mix_decade_2000s().to_string()),
        "10s" | "2010s" => Some(t.mix_decade_2010s().to_string()),
        "20s" | "2020s" => Some(t.mix_decade_2020s().to_string()),
        other
            if other.ends_with('s')
                && other.len() == 5
                && other[..4].chars().all(|c| c.is_ascii_digit()) =>
        {
            Some(other.to_string())
        }
        _ => None,
    }
}

/// Maps a decade mix slug (e.g. `"decade_80s"`, `"decade_2000s"`) to a clean era label (`"1980s"`, `"2000s"`).
pub fn format_decade_label(slug: &str) -> Option<String> {
    format_decade_label_localized(slug, active_translator())
}

pub fn discovery_progress_summary_localized(
    progress: &DiscoveryProgress,
    mixes: &[ContextualMixSummary],
    t: Translator,
) -> (String, u8) {
    if progress.profiles.is_empty() {
        return (t.discover_preparing_recs().to_string(), 8);
    }
    let total_profiles = progress.profiles.len() as f64;
    let mut completed_units = 0.0f64;
    let mut active_label: Option<String> = None;

    for pp in &progress.profiles {
        match pp.phase {
            ProfilePhase::Done | ProfilePhase::Skipped => {
                completed_units += 1.0;
            }
            ProfilePhase::Waiting => {}
            _ => {
                let frac = if pp.total > 0 {
                    (pp.current as f64 / pp.total as f64).clamp(0.0, 1.0)
                } else {
                    0.25
                };
                completed_units += frac;
                if active_label.is_none() {
                    let display_profile = rolling_mix_label(&pp.profile, mixes, t);
                    let phase_label = format_profile_phase_short_localized(pp.phase, t);
                    if pp.total > 0 {
                        active_label = Some(format!(
                            "{}: {} ({}/{})",
                            display_profile, phase_label, pp.current, pp.total
                        ));
                    } else {
                        active_label = Some(format!("{}: {}", display_profile, phase_label));
                    }
                }
            }
        }
    }

    let pct = ((completed_units / total_profiles) * 100.0)
        .round()
        .clamp(6.0, 98.0) as u8;
    let label = active_label.unwrap_or_else(|| t.discover_generating_fresh().to_string());
    (label, pct)
}

pub fn rolling_mix_label<'a>(
    profile: &'a str,
    mixes: &'a [ContextualMixSummary],
    t: Translator,
) -> &'a str {
    if profile.starts_with("Seasonal:") {
        return profile;
    }
    mixes
        .iter()
        .find(|mix| mix.kind == ContextualMixKind::Rolling && mix.slug.eq_ignore_ascii_case(profile))
        .and_then(|mix| mix.custom_name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| format_rolling_profile_label_localized(profile, t))
}

pub fn waiting_for_picks(mixes: &[ContextualMixSummary]) -> bool {
    let mut rolling = mixes
        .iter()
        .filter(|mix| mix.kind == ContextualMixKind::Rolling)
        .peekable();
    rolling.peek().is_some()
        && rolling.all(|mix| {
            mix.track_count == 0
                && mix.preparation_state == Some(MixPreparationState::Pending)
                && mix.preparation_phase.is_none()
        })
}

/// Maps a rolling discovery profile name to localized listener-facing copy.
pub fn format_rolling_profile_label_localized(profile: &str, t: Translator) -> &'static str {
    match profile.trim().to_ascii_lowercase().as_str() {
        "conservative" | "comfort" | "comfort zone" => t.mix_title_rolling_comfort(),
        "balanced" | "weekly_radar" | "fresh picks" => t.mix_title_rolling_balanced(),
        "adventurous" | "deep_cuts" | "deep cuts" => t.mix_title_rolling_adventurous(),
        _ => t.mix_title_rolling_fallback(),
    }
}

/// Maps a rolling discovery profile name to warm listener-facing copy.
pub fn format_rolling_profile_label(profile: &str) -> &'static str {
    format_rolling_profile_label_localized(profile, active_translator())
}

/// Formats the localized compact schedule/window badge shown atop [`crate::SeasonalHeroCard`]
/// and curated mix cards.
pub fn format_mix_window_badge_localized(
    summary: &ContextualMixSummary,
    t: Translator,
) -> Option<String> {
    if summary.is_taste_island() {
        let is_specialty = summary
            .taste_island
            .as_ref()
            .and_then(|m| m.specialty)
            .is_some()
            || summary.slug.starts_with("taste_island_specialty_");
        return Some(if is_specialty {
            t.mix_badge_specialty().to_string()
        } else {
            t.mix_badge_daily_mix().to_string()
        });
    }
    match (&summary.active_from, &summary.active_until) {
        (Some(from), Some(until)) => {
            let from_lbl = format_short_badge_iso_date(t.0, from);
            let until_lbl = format_short_badge_iso_date(t.0, until);
            Some(format!("{from_lbl} - {until_lbl}"))
        }
        _ if summary.offline_priority => Some(t.mix_badge_offline_priority().to_string()),
        _ => match summary.kind {
            ContextualMixKind::Seasonal => Some(t.mix_badge_seasonal_pack().to_string()),
            ContextualMixKind::Moment => Some(t.mix_badge_moment_mix().to_string()),
            ContextualMixKind::Rolling => Some(t.mix_badge_rolling_mix().to_string()),
        },
    }
}

/// Formats the compact schedule/window badge shown atop [`crate::SeasonalHeroCard`]
/// and curated mix cards. Weather-reactive mixes intentionally omit raw temperature
/// or forecast readouts so their appearance feels ambient rather than like a weather widget.
pub fn format_mix_window_badge(summary: &ContextualMixSummary) -> Option<String> {
    format_mix_window_badge_localized(summary, active_translator())
}

fn localize_reason_mix_slug(mix_slug: &str, t: Translator) -> String {
    if t.0 == Locale::En {
        return humanize_mix_slug(mix_slug);
    }
    let localized = format_mix_title_by_key_localized(mix_slug, None, None, t);
    if localized.is_empty() {
        humanize_mix_slug(mix_slug)
    } else {
        localized
    }
}

/// Formats a structured [`CandidateReason`] into localized client-side provenance copy.
pub fn format_candidate_reason_localized(reason: &CandidateReason, t: Translator) -> String {
    match reason {
        CandidateReason::RegionalContextual {
            mix_slug,
            country_code,
        } => {
            let mix = localize_reason_mix_slug(mix_slug, t);
            match country_code
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(cc) => t.discover_reason_regional_cc(cc.to_ascii_uppercase(), &mix),
                None => t.discover_reason_regional_local(&mix),
            }
        }
        CandidateReason::InternationalContextual { mix_slug } => {
            let mix = localize_reason_mix_slug(mix_slug, t);
            t.discover_reason_international(&mix)
        }
        CandidateReason::TasteWildcard { mix_slug, genre } => {
            let mix = localize_reason_mix_slug(mix_slug, t);
            t.discover_reason_wildcard(genre, &mix)
        }
        CandidateReason::MomentMatch {
            mix_slug,
            mood_tag,
            genre,
        } => match (mood_tag.as_deref(), genre.as_deref()) {
            (Some(mood), Some(g)) if !mood.is_empty() && !g.is_empty() => {
                format!("{mood} · {g}")
            }
            (Some(mood), _) if !mood.is_empty() => {
                format!("{mood} · {}", localize_reason_mix_slug(mix_slug, t))
            }
            (_, Some(g)) if !g.is_empty() => {
                format!("{g} · {}", localize_reason_mix_slug(mix_slug, t))
            }
            _ => t.discover_reason_moment_matched(localize_reason_mix_slug(mix_slug, t)),
        },
        CandidateReason::LibraryMatch {
            mix_slug,
            matched_genre,
        } => match matched_genre.as_deref().filter(|g| !g.is_empty()) {
            Some(g) => t.discover_reason_library_match(g),
            None => t.discover_reason_library_match(localize_reason_mix_slug(mix_slug, t)),
        },
        CandidateReason::RadioSeed { seed_artist } => t.discover_reason_radio_seed(seed_artist),
        CandidateReason::MoreFromArtist { artist } => t.discover_reason_more_from(artist),
        CandidateReason::SimilarArtist { seed_artist, .. } => {
            t.discover_reason_similar_to(seed_artist)
        }
    }
}

/// Formats a structured [`CandidateReason`] into concise client-side provenance copy.
pub fn format_candidate_reason(reason: &CandidateReason) -> String {
    format_candidate_reason_localized(reason, active_translator())
}

/// Formats a `ProfilePhase` into its localized compact short label (matching `nav.prep_*`).
pub fn format_profile_phase_short_localized(phase: ProfilePhase, t: Translator) -> &'static str {
    match phase {
        ProfilePhase::Waiting => t.nav_prep_queued(),
        ProfilePhase::PullingCandidates => t.nav_prep_scanning(),
        ProfilePhase::GeneratingRecommendations => t.nav_prep_curating(),
        ProfilePhase::SearchingSoulseek => t.nav_prep_searching(),
        ProfilePhase::Downloading => t.nav_prep_downloading(),
        ProfilePhase::Importing => t.nav_prep_importing(),
        ProfilePhase::Done | ProfilePhase::Skipped => t.nav_prep_ready(),
    }
}

/// Formats a `ProfilePhase` into its localized full status phrase.
pub fn format_profile_phase_full_localized(phase: ProfilePhase, t: Translator) -> &'static str {
    match phase {
        ProfilePhase::Waiting => t.discover_phase_waiting(),
        ProfilePhase::PullingCandidates => t.discover_phase_pulling_candidates(),
        ProfilePhase::GeneratingRecommendations => t.discover_phase_generating_recommendations(),
        ProfilePhase::SearchingSoulseek => t.discover_phase_searching_soulseek(),
        ProfilePhase::Downloading => t.discover_phase_downloading(),
        ProfilePhase::Importing => t.discover_phase_importing(),
        ProfilePhase::Done => t.discover_phase_done(),
        ProfilePhase::Skipped => t.discover_phase_skipped(),
    }
}

/// Localized equivalent of [`ContextualMixSummary::preparation_status_label`].
pub fn format_mix_prep_status_localized(
    mix: &ContextualMixSummary,
    t: Translator,
) -> Option<String> {
    let state = mix.preparation_state?;
    match mix.preparation_phase {
        Some(phase) if phase.is_active() => {
            let label = format_profile_phase_short_localized(phase, t);
            if matches!(phase, ProfilePhase::Waiting) {
                return Some(label.to_string());
            }
            match (mix.preparation_current, mix.preparation_total) {
                (Some(cur), Some(tot)) if tot > 0 => Some(format!("{label} {cur}/{tot}")),
                _ => Some(label.to_string()),
            }
        }
        _ => match state {
            MixPreparationState::Preparing => Some(t.nav_prep_preparing().to_string()),
            MixPreparationState::Pending => Some(t.nav_prep_pending().to_string()),
        },
    }
}

/// Localized equivalent of [`ContextualMixSummary::compact_preparation_pill_label`].
pub fn format_mix_compact_prep_pill_localized(
    mix: &ContextualMixSummary,
    t: Translator,
) -> Option<String> {
    let state = mix.preparation_state?;
    match mix.preparation_phase {
        Some(phase) if phase.is_active() => {
            Some(format_profile_phase_short_localized(phase, t).to_string())
        }
        _ => match state {
            MixPreparationState::Preparing => Some(t.nav_prep_preparing().to_string()),
            MixPreparationState::Pending => Some(t.nav_prep_pending().to_string()),
        },
    }
}

/// Formats an RFC 3339 or SQLite UTC timestamp into a locale-aware relative duration string
/// using `soulbeet_i18n::format::*`.
pub fn format_relative_timestamp_localized(ts: &str, t: Translator) -> String {
    let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(ts).or_else(|_| {
        chrono::NaiveDateTime::parse_from_str(ts, "%Y-%m-%d %H:%M:%S")
            .map(|naive| naive.and_utc().fixed_offset())
    }) else {
        return ts.to_string();
    };
    let delta = chrono::Utc::now().signed_duration_since(parsed);
    let mins = delta.num_minutes().max(0) as u64;
    if mins < 60 {
        return i18n_format::format_relative_minutes(t.0, mins);
    }
    let hours = delta.num_hours().max(0) as u64;
    if hours < 24 {
        return i18n_format::format_relative_hours(t.0, hours);
    }
    let days = delta.num_days().max(0) as u64;
    i18n_format::format_relative_days(t.0, days)
}

/// Computes remaining days from a Discovery track's `created_at` and configured lifetime.
pub fn discovery_days_remaining(created_at: &str, lifetime_days: u32) -> Option<u32> {
    let parsed = chrono::DateTime::parse_from_rfc3339(created_at)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .or_else(|_| {
            chrono::NaiveDateTime::parse_from_str(created_at, "%Y-%m-%d %H:%M:%S")
                .map(|naive| naive.and_utc())
        })
        .ok()?;
    let elapsed_days = chrono::Utc::now()
        .signed_duration_since(parsed)
        .num_days()
        .max(0) as u32;
    Some(lifetime_days.saturating_sub(elapsed_days))
}

fn format_short_badge_iso_date(locale: Locale, iso: &str) -> String {
    let trimmed = iso.trim();
    let date_prefix = trimmed.get(..10).unwrap_or(trimmed);
    let mut parts = date_prefix.split('-');
    if let (Some(_year), Some(m_str), Some(d_str), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    {
        if let (Ok(month), Ok(day)) = (m_str.parse::<u8>(), d_str.parse::<u8>()) {
            let month_name = i18n_format::format_short_month(locale, month);
            if !month_name.is_empty() && (1..=31).contains(&day) {
                let month_upper = month_name.to_uppercase();
                return match locale {
                    Locale::De => format!("{day}. {month_upper}"),
                    Locale::Fr | Locale::Es | Locale::Ru => format!("{day} {month_upper}"),
                    _ => format!("{month_upper} {day}"),
                };
            }
        }
    }
    i18n_format::format_short_iso_date(locale, trimmed).to_uppercase()
}

/// Percent-encodes a query parameter component per RFC 3986 unreserved set.
pub fn percent_encode_param(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        let is_unreserved = byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            out.push(byte as char);
        } else {
            use std::fmt::Write;
            let _ = write!(&mut out, "%{byte:02X}");
        }
    }
    out
}

/// Builds an authenticated OpenSubsonic REST URL (JSON response) from [`NavidromeSessionInfo`].
pub fn subsonic_rest_url(
    info: &NavidromeSessionInfo,
    endpoint: &str,
    extra: &[(&str, &str)],
) -> String {
    let base = info.base_url.trim_end_matches('/');
    let mut url = format!(
        "{base}/rest/{endpoint}?u={}&t={}&s={}&v={}&c={}&f=json",
        percent_encode_param(&info.username),
        percent_encode_param(&info.subsonic_token),
        percent_encode_param(&info.subsonic_salt),
        percent_encode_param(&info.api_version),
        percent_encode_param(&info.client_name),
    );
    for (k, v) in extra {
        url.push('&');
        url.push_str(k);
        url.push('=');
        url.push_str(&percent_encode_param(v));
    }
    url
}

/// Builds a direct OpenSubsonic media stream URL (`rest/stream.view`) for `<audio>` playback.
pub fn subsonic_stream_url(info: &NavidromeSessionInfo, song_id: &str) -> String {
    let base = info.base_url.trim_end_matches('/');
    format!(
        "{base}/rest/stream.view?id={}&u={}&t={}&s={}&v={}&c={}",
        percent_encode_param(song_id),
        percent_encode_param(&info.username),
        percent_encode_param(&info.subsonic_token),
        percent_encode_param(&info.subsonic_salt),
        percent_encode_param(&info.api_version),
        percent_encode_param(&info.client_name),
    )
}

/// Builds a transcoded OpenSubsonic media stream URL (`rest/stream.view`) with `format`
/// and optional `maxBitRate` (omitted when `max_bit_rate == 0`).
/// Never appends `estimateContentLength`, which Navidrome overestimates and causes truncation.
pub fn subsonic_stream_url_transcode(
    info: &NavidromeSessionInfo,
    song_id: &str,
    format: &str,
    max_bit_rate: u32,
) -> String {
    let mut url = subsonic_stream_url(info, song_id);
    let fmt = format.trim();
    if !fmt.is_empty() {
        url.push_str("&format=");
        url.push_str(&percent_encode_param(fmt));
    }
    if max_bit_rate > 0 {
        use std::fmt::Write;
        let _ = write!(&mut url, "&maxBitRate={max_bit_rate}");
    }
    url
}

/// Builds a direct OpenSubsonic cover art URL (`rest/getCoverArt.view`).
pub fn subsonic_cover_art_url(info: &NavidromeSessionInfo, cover_id: &str, size: u32) -> String {
    let base = info.base_url.trim_end_matches('/');
    format!(
        "{base}/rest/getCoverArt.view?id={}&size={size}&u={}&t={}&s={}&v={}&c={}",
        percent_encode_param(cover_id),
        percent_encode_param(&info.username),
        percent_encode_param(&info.subsonic_token),
        percent_encode_param(&info.subsonic_salt),
        percent_encode_param(&info.api_version),
        percent_encode_param(&info.client_name),
    )
}

/// Builds a same-origin authenticated Web cover art proxy URL (`/api/cover-art/{id}?size={size}`).
pub fn web_cover_art_url(cover_art_id: &str, size: u32) -> String {
    format!(
        "/api/cover-art/{}?size={size}",
        percent_encode_param(cover_art_id.trim())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_summary(
        slug: &str,
        kind: ContextualMixKind,
        i18n_key: &str,
        country: Option<&str>,
    ) -> ContextualMixSummary {
        ContextualMixSummary {
            slug: slug.into(),
            kind,
            i18n_key: i18n_key.into(),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: country.map(str::to_string),
            local_pct: Some(45),
            owned_pct: 0,
            offline_priority: false,
            exclude_from_core_taste: true,
            steering: None,
            active_from: Some("2026-11-20".into()),
            active_until: Some("2026-12-27".into()),
            expires_at: Some("2027-01-05".into()),
            navidrome_playlist_id: None,
            weather_badge: None,
            track_count: 25,
            target_tracks: 25,
            valid_until_unix_ms: None,
            preparation_state: None,
            preparation_phase: None,
            preparation_current: None,
            preparation_total: None,
            taste_island: None,
        }
    }

    #[test]
    fn formats_mix_titles_for_builtin_and_custom_mixes() {
        let fr_noel = sample_summary(
            "winter_holiday",
            ContextualMixKind::Seasonal,
            "mix.seasonal.winter_holiday",
            Some("FR"),
        );
        assert_eq!(format_mix_title(&fr_noel), "Christmas Mix");

        let jp_summer = sample_summary(
            "summer",
            ContextualMixKind::Seasonal,
            "mix.seasonal.summer",
            Some("jp"),
        );
        assert_eq!(format_mix_title(&jp_summer), "Summer Anthems");

        let mut custom = sample_summary(
            "late_coding",
            ContextualMixKind::Moment,
            "mix.custom.late_coding",
            None,
        );
        assert_eq!(format_mix_title(&custom), "Late Coding");
        custom.custom_name = Some("Midnight Synth Lab".into());
        assert_eq!(format_mix_title(&custom), "Midnight Synth Lab");

        assert_eq!(
            format_mix_window_badge(&fr_noel).as_deref(),
            Some("NOV 20 - DEC 27")
        );
    }

    #[test]
    fn weather_mixes_omit_temperature_readout_from_badge() {
        use shared::recommendation::{WeatherCondition, WeatherSnapshot};

        for (condition, temperature_c) in [
            (WeatherCondition::Rainy, 11.4),
            (WeatherCondition::Snowy, -1.8),
            (WeatherCondition::Stormy, 16.0),
            (WeatherCondition::Sunny, 24.6),
        ] {
            let mut summary = sample_summary(
                "rainy_day",
                ContextualMixKind::Moment,
                "mix.moment.rainy_day",
                None,
            );
            summary.active_from = None;
            summary.active_until = None;
            summary.expires_at = None;
            summary.weather_badge = Some(WeatherSnapshot {
                condition,
                temperature_c,
                weather_code: 61,
                is_day: true,
                location_label: Some("Lyon, FR".into()),
            });
            assert_eq!(
                format_mix_window_badge(&summary).as_deref(),
                Some("MOMENT MIX")
            );
        }
    }

    #[test]
    fn idle_mixes_use_saved_names_without_implying_a_download_is_running() {
        let t = Translator(Locale::En);
        let mut mix = sample_summary(
            "balanced",
            ContextualMixKind::Rolling,
            "mix.rolling.balanced",
            None,
        );
        mix.custom_name = Some("On the road".into());
        mix.track_count = 0;
        mix.preparation_state = Some(MixPreparationState::Pending);
        let mixes = std::slice::from_ref(&mix);
        assert!(waiting_for_picks(mixes));
        assert_eq!(rolling_mix_label("Balanced", mixes, t), "On the road");
        assert_eq!(rolling_mix_label("Adventurous", mixes, t), "Deep Cuts");
        assert_eq!(format_mix_title_localized(&mix, t), "On the road");
        assert!(!waiting_for_picks(&[]));
        mix.preparation_phase = Some(ProfilePhase::Waiting);
        assert!(!waiting_for_picks(&[mix]));
    }

    #[test]
    fn formats_rolling_mix_titles_for_backend_and_legacy_keys() {
        for (key, expected) in [
            ("mix.rolling.conservative", "Comfort Zone"),
            ("mix.rolling.balanced", "Fresh Picks"),
            ("mix.rolling.adventurous", "Deep Cuts"),
            ("mix.rolling.comfort", "Comfort Zone"),
            ("mix.rolling.weekly_radar", "Fresh Picks"),
            ("mix.rolling.deep_cuts", "Deep Cuts"),
        ] {
            let summary = sample_summary("rolling", ContextualMixKind::Rolling, key, None);
            assert_eq!(format_mix_title(&summary), expected, "key={key}");
        }
    }

    #[test]
    fn formats_expanded_seasonal_moment_and_smart_mix_titles_and_subtitles() {
        let cases = [
            (
                "cozy_winter",
                ContextualMixKind::Seasonal,
                "mix.seasonal.cozy_winter",
                "Cozy Winter",
                "Fireside folk, gentle ambient, and acoustic warmth for cold winter days.",
            ),
            (
                "valentines",
                ContextualMixKind::Seasonal,
                "mix.seasonal.valentines",
                "Date Night",
                "Smooth soul, jazz, R&B, and romantic classics set for an intimate evening.",
            ),
            (
                "celtic_spring",
                ContextualMixKind::Seasonal,
                "mix.seasonal.celtic_spring",
                "Celtic Folk",
                "Spirited Irish trad, Celtic folk, and lively acoustic pub anthems.",
            ),
            (
                "summer_solstice",
                ContextualMixKind::Seasonal,
                "mix.seasonal.summer_solstice",
                "Midsummer Solstice",
                "Golden-hour indie, festival electro, and long-evening summer sounds.",
            ),
            (
                "late_summer_reset",
                ContextualMixKind::Seasonal,
                "mix.seasonal.late_summer_reset",
                "Late Summer Reset",
                "Hazy dream pop, indie grooves, and bittersweet September transitions.",
            ),
            (
                "evening_unwind",
                ContextualMixKind::Moment,
                "mix.moment.evening_unwind",
                "Evening Unwind",
                "Warm soul, acoustic folk, and mellow cuts to ease out of the day.",
            ),
            (
                "dinner_groove",
                ContextualMixKind::Moment,
                "mix.moment.dinner_groove",
                "Dinner Groove",
                "Feel-good funk, bossa nova, and nu-disco grooves for cooking and company.",
            ),
            (
                "rainy_day",
                ContextualMixKind::Moment,
                "mix.moment.rainy_day",
                "Rainy Day",
                "Soft acoustic folk, piano, and warm reflective melodies for rainy weather.",
            ),
            (
                "snow_day",
                ContextualMixKind::Moment,
                "mix.moment.snow_day",
                "Snow Day",
                "Hushed Nordic folk, gentle piano, and ambient warmth for snowy skies.",
            ),
            (
                "storm_night",
                ContextualMixKind::Moment,
                "mix.moment.storm_night",
                "Storm & Thunder",
                "Brooding post-rock, shoegaze, and moody trip hop built for stormy weather.",
            ),
            (
                "sunny_day",
                ContextualMixKind::Moment,
                "mix.moment.sunny_day",
                "Sunny Vibes",
                "Bright funk, soul, indie pop, and sun-drenched grooves for clear skies.",
            ),
            (
                "friday_night",
                ContextualMixKind::Moment,
                "mix.moment.friday_night",
                "Weekend Warmup",
                "Upbeat electro, disco, and indie energy for Friday and Saturday nights.",
            ),
            (
                "sunday_morning",
                ContextualMixKind::Moment,
                "mix.moment.sunday_morning",
                "Sunday Morning Coffee",
                "Unrushed jazz, warm soul, and acoustic favorites for a slow start.",
            ),
            (
                "forgotten_gems",
                ContextualMixKind::Moment,
                "mix.moment.forgotten_gems",
                "Forgotten Gems",
                "Top-rated favorites from your library that you have not spun in months.",
            ),
            (
                "fresh_arrivals",
                ContextualMixKind::Moment,
                "mix.moment.fresh_arrivals",
                "Fresh Arrivals",
                "Recently added tracks in your library waiting for their first proper listen.",
            ),
            (
                "decade_80s",
                ContextualMixKind::Moment,
                "mix.moment.decade_80s",
                "80s Wave",
                "Your library's finest 1980s synth, new wave, and classic cuts.",
            ),
            (
                "decade_90s",
                ContextualMixKind::Moment,
                "mix.moment.decade_90s",
                "90s Mix",
                "Standout 1990s records and golden-era favorites from your collection.",
            ),
            (
                "decade_2000s",
                ContextualMixKind::Moment,
                "mix.moment.decade_2000s",
                "2000s Mix",
                "Essential 2000s indie, electronic, and throwback tracks from your library.",
            ),
        ];

        for (slug, kind, key, expected_title, expected_subtitle) in cases {
            let summary = sample_summary(slug, kind, key, None);
            assert_eq!(format_mix_title(&summary), expected_title, "slug={slug}");
            assert_eq!(
                format_mix_subtitle(&summary),
                expected_subtitle,
                "slug={slug}"
            );
        }

        // Removed diwali built-in now falls back to generic seasonal subtitle.
        let removed_diwali = sample_summary(
            "diwali",
            ContextualMixKind::Seasonal,
            "mix.seasonal.diwali",
            None,
        );
        assert_eq!(format_mix_title(&removed_diwali), "Diwali");
        assert_eq!(
            format_mix_subtitle(&removed_diwali),
            "Seasonal discovery blend tuned to your taste without shifting your usual recommendations."
        );
    }

    #[test]
    fn formats_all_candidate_reason_variants_cleanly() {
        assert_eq!(
            format_candidate_reason(&CandidateReason::RegionalContextual {
                mix_slug: "winter_holiday".into(),
                country_code: Some("fr".into()),
            }),
            "FR local pick · Winter Holiday"
        );
        assert_eq!(
            format_candidate_reason(&CandidateReason::InternationalContextual {
                mix_slug: "summer".into(),
            }),
            "International pick · Summer"
        );
        assert_eq!(
            format_candidate_reason(&CandidateReason::TasteWildcard {
                mix_slug: "halloween".into(),
                genre: "Synthwave".into(),
            }),
            "Synthwave crossover · Halloween"
        );
        assert_eq!(
            format_candidate_reason(&CandidateReason::MomentMatch {
                mix_slug: "late_night".into(),
                mood_tag: Some("dream pop".into()),
                genre: Some("shoegaze".into()),
            }),
            "dream pop · shoegaze"
        );
        assert_eq!(
            format_candidate_reason(&CandidateReason::LibraryMatch {
                mix_slug: "drive".into(),
                matched_genre: Some("Funk".into()),
            }),
            "In your library · Funk"
        );
        assert_eq!(
            format_candidate_reason(&CandidateReason::SimilarArtist {
                seed_artist: "Daft Punk".into(),
                artist: "Justice".into(),
            }),
            "Similar to Daft Punk"
        );
    }

    #[test]
    fn builds_percent_encoded_subsonic_urls() {
        let info = NavidromeSessionInfo {
            base_url: "https://music.example.com/".into(),
            username: "alice+dev".into(),
            subsonic_salt: "salt123".into(),
            subsonic_token: "deadbeef".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
            server_version: None,
        };
        let stream = subsonic_stream_url(&info, "song/1 2");
        assert!(stream.starts_with("https://music.example.com/rest/stream.view?id=song%2F1%202&"));
        assert!(stream.contains("u=alice%2Bdev"));
        assert!(stream.contains("t=deadbeef"));
        assert!(stream.contains("s=salt123"));

        let art = subsonic_cover_art_url(&info, "al-42", 300);
        assert!(art.starts_with("https://music.example.com/rest/getCoverArt.view?id=al-42&size=300&"));

        assert_eq!(web_cover_art_url("al-42", 300), "/api/cover-art/al-42?size=300");
        assert_eq!(
            web_cover_art_url("pl-abc/1 2", 256),
            "/api/cover-art/pl-abc%2F1%202?size=256"
        );

        let proxied = NavidromeSessionInfo {
            base_url: "/api/navidrome-proxy".into(),
            ..info
        };
        assert!(subsonic_rest_url(&proxied, "getPlaylists", &[])
            .starts_with("/api/navidrome-proxy/rest/getPlaylists?u=alice%2Bdev&"));
        assert!(subsonic_stream_url(&proxied, "song-9")
            .starts_with("/api/navidrome-proxy/rest/stream.view?id=song-9&"));
        assert!(subsonic_cover_art_url(&proxied, "al-9", 300)
            .starts_with("/api/navidrome-proxy/rest/getCoverArt.view?id=al-9&size=300&"));
    }

    #[test]
    fn builds_transcoded_subsonic_stream_urls_without_estimate_content_length() {
        let info = NavidromeSessionInfo {
            base_url: "/api/navidrome-proxy/".into(),
            username: "alice+dev".into(),
            subsonic_salt: "salt123".into(),
            subsonic_token: "deadbeef".into(),
            api_version: "1.16.1".into(),
            client_name: "Soulbeet".into(),
            server_version: None,
        };

        let raw = subsonic_stream_url(&info, "song/1 2");
        let transcoded = subsonic_stream_url_transcode(&info, "song/1 2", "mp3", 320);
        assert_eq!(transcoded, format!("{raw}&format=mp3&maxBitRate=320"));
        assert!(!transcoded.contains("estimateContentLength"));

        let unlimited = subsonic_stream_url_transcode(&info, "song-9", "mp3", 0);
        assert!(unlimited.starts_with("/api/navidrome-proxy/rest/stream.view?id=song-9&"));
        assert!(unlimited.ends_with("&format=mp3"));
        assert!(!unlimited.contains("maxBitRate"));
        assert!(!unlimited.contains("estimateContentLength"));

        let encoded_fmt = subsonic_stream_url_transcode(&info, "song-9", "mp3 / hi", 192);
        assert!(encoded_fmt.ends_with("&format=mp3%20%2F%20hi&maxBitRate=192"));
        assert!(!encoded_fmt.contains("estimateContentLength"));
    }

    #[test]
    fn formats_daily_mix_subtitles_without_technical_metrics() {
        use shared::recommendation::TasteIslandMeta;

        let mut core = sample_summary(
            "taste_island_core_1",
            ContextualMixKind::Moment,
            "mix.taste_island.core",
            None,
        );
        core.active_from = None;
        core.active_until = None;
        core.taste_island = Some(TasteIslandMeta {
            island_index: 1,
            specialty: None,
            anchor_artists: vec![
                "Kishi Bashi".into(),
                "Hermanos Gutiérrez".into(),
                "Serj Tankian".into(),
                "Bon Iver".into(),
            ],
            top_tags: vec!["Rock".into(), "Pop".into(), "Indie Folk".into()],
            pool_size: 181,
            avg_bpm: Some(112),
            avg_energy_pct: Some(74),
        });
        assert_eq!(format_mix_title(&core), "Daily Mix 1");
        let sub = format_mix_subtitle(&core);
        assert_eq!(sub, "Kishi Bashi · Hermanos Gutiérrez · Serj Tankian");
        assert!(!sub.contains("112"));
        assert!(!sub.contains("BPM"));
        assert!(!sub.contains("74"));
        assert_eq!(
            format_daily_mix_tags(&core).as_deref(),
            Some("Rock · Pop · Indie Folk")
        );
        assert_eq!(format_mix_window_badge(&core).as_deref(), Some("DAILY MIX"));

        let mut musical = sample_summary(
            "taste_island_specialty_musical",
            ContextualMixKind::Moment,
            "mix.taste_island.specialty.musical",
            None,
        );
        musical.active_from = None;
        musical.active_until = None;
        musical.taste_island = Some(TasteIslandMeta {
            island_index: 0,
            specialty: Some(TasteIslandSpecialty::Musical),
            anchor_artists: vec![],
            top_tags: vec![],
            pool_size: 40,
            avg_bpm: Some(104),
            avg_energy_pct: Some(65),
        });
        assert_eq!(format_mix_title(&musical), "Musicals & Showtunes");
        assert_eq!(
            format_mix_subtitle(&musical),
            "Stage favorites, soundtracks, and showtunes from your library."
        );
        assert_eq!(
            format_mix_window_badge(&musical).as_deref(),
            Some("SPECIALTY")
        );
        assert_eq!(format_decade_label("decade_80s").as_deref(), Some("1980s"));
        assert_eq!(format_decade_label("decade_90s").as_deref(), Some("1990s"));
        assert_eq!(
            format_decade_label("decade_2000s").as_deref(),
            Some("2000s")
        );
        assert_eq!(format_decade_label("drive"), None);
        assert_eq!(format_rolling_profile_label("Balanced"), "Fresh Picks");
        assert_eq!(format_rolling_profile_label("Conservative"), "Comfort Zone");
        assert_eq!(format_rolling_profile_label("Adventurous"), "Deep Cuts");
    }

    #[test]
    fn active_translator_conditional_calls_do_not_corrupt_hook_order() {
        use dioxus::prelude::*;
        use std::cell::RefCell;
        use std::rc::Rc;

        #[component]
        fn ConditionalI18nChild(
            calls: Signal<usize>,
            observed: Rc<RefCell<Vec<(usize, String)>>>,
        ) -> Element {
            let count = calls();
            let sample = sample_summary("drive", ContextualMixKind::Moment, "mix.moment.drive", None);
            let mut last_title = String::new();
            for _ in 0..count {
                last_title = format_mix_title(&sample);
            }
            // Hook after conditional active_translator() calls would panic if active_translator used a hook.
            let sentinel = use_signal(|| "stable-hook-slot".to_string());
            observed
                .borrow_mut()
                .push((count, format!("{last_title}|{}", sentinel())));
            rsx! { span { "{last_title}" } }
        }

        let observed = Rc::new(RefCell::new(Vec::<(usize, String)>::new()));
        let mut dom = VirtualDom::new(|| {
            let calls = use_context::<Signal<usize>>();
            let observed = use_context::<Rc<RefCell<Vec<(usize, String)>>>>();
            rsx! {
                ConditionalI18nChild { calls, observed }
            }
        });
        let mut calls = dom.in_scope(ScopeId::ROOT, || Signal::new(0usize));
        let locale = dom.in_scope(ScopeId::ROOT, || Signal::new(Locale::Fr));
        dom.provide_root_context(calls);
        dom.provide_root_context(locale);
        dom.provide_root_context(observed.clone());

        dom.rebuild_in_place();
        for next_calls in [2usize, 0, 1, 0] {
            dom.in_scope(ScopeId::ROOT, || calls.set(next_calls));
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }

        let expected_fr = Translator(Locale::Fr).mix_title_drive();
        let records = observed.borrow();
        assert_eq!(records.len(), 5);
        assert_eq!(records[0], (0, "|stable-hook-slot".to_string()));
        assert_eq!(records[1], (2, format!("{expected_fr}|stable-hook-slot")));
        assert_eq!(records[2], (0, "|stable-hook-slot".to_string()));
        assert_eq!(records[3], (1, format!("{expected_fr}|stable-hook-slot")));
        assert_eq!(records[4], (0, "|stable-hook-slot".to_string()));
    }
}
