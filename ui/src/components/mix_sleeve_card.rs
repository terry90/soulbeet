//! Procedural Midnight Studio mix sleeve cards and split-shelf layout.
//!
//! Renders atmospheric dark-studio gradients, subtle tinted borders, and restrained
//! inline SVG vector artwork for every built-in contextual, seasonal, rolling, and
//! smart library mix. Weather-reactive mixes omit raw temperature/forecast readouts
//! so their appearance feels ambient rather than like a weather widget.

use std::sync::atomic::{AtomicU64, Ordering};

use dioxus::prelude::*;
use shared::navidrome::{DiscoveryProgress, GenerationStatus, ProfilePhase};
use shared::recommendation::{ContextualMixKind, ContextualMixSummary, MixPreparationState};
use soulbeet_i18n::{use_i18n, Translator};

use crate::i18n::{
    active_translator, format_mix_compact_prep_pill_localized, format_mix_prep_status_localized,
    format_mix_subtitle_localized, format_mix_title, format_mix_title_localized,
};

fn matches_progress_profile(mix: &ContextualMixSummary, profile: &str) -> bool {
    let p = profile.trim();
    if p.is_empty() {
        return false;
    }
    match mix.kind {
        ContextualMixKind::Rolling => {
            mix.slug.eq_ignore_ascii_case(p)
                || normalize_mix_slug(&mix.slug) == normalize_mix_slug(p)
        }
        ContextualMixKind::Seasonal => {
            let title_label = format!("Seasonal: {}", format_mix_title(mix));
            let canonical_label = format!(
                "Seasonal: {}",
                shared::recommendation::canonical_mix_title(
                    &mix.slug,
                    Some(&mix.i18n_key),
                    mix.custom_name.as_deref(),
                )
            );
            p.eq_ignore_ascii_case(&title_label)
                || p.eq_ignore_ascii_case(&canonical_label)
                || mix.slug.eq_ignore_ascii_case(p)
                || p.strip_prefix("Seasonal:")
                    .or_else(|| p.strip_prefix("seasonal:"))
                    .map(str::trim)
                    .is_some_and(|rest| {
                        rest.eq_ignore_ascii_case(&mix.slug)
                            || normalize_mix_slug(rest) == normalize_mix_slug(&mix.slug)
                    })
        }
        ContextualMixKind::Moment => false,
    }
}

/// Overlays live `DiscoveryProgress` onto a single `ContextualMixSummary` so Rolling and Seasonal
/// mixes show live preparation state without waiting for a fresh HTTP fetch.
pub fn overlay_single_mix_preparation(
    mix: &ContextualMixSummary,
    progress: Option<&DiscoveryProgress>,
) -> ContextualMixSummary {
    let mut out = mix.clone();
    let Some(progress) = progress else {
        return out;
    };

    let clear_or_keep_pending = |m: &mut ContextualMixSummary| {
        if m.track_count == 0 && m.kind == ContextualMixKind::Rolling {
            m.preparation_state = Some(MixPreparationState::Pending);
            m.preparation_phase = None;
            m.preparation_current = None;
            m.preparation_total = None;
        } else {
            m.preparation_state = None;
            m.preparation_phase = None;
            m.preparation_current = None;
            m.preparation_total = None;
        }
    };

    if progress.status == GenerationStatus::Running {
        if let Some(pp) = progress
            .profiles
            .iter()
            .find(|pp| matches_progress_profile(&out, &pp.profile))
        {
            if pp.phase == ProfilePhase::Waiting {
                out.preparation_state = Some(MixPreparationState::Pending);
                out.preparation_phase = Some(ProfilePhase::Waiting);
                out.preparation_current = None;
                out.preparation_total = None;
            } else if pp.phase.is_active() {
                out.preparation_state = Some(MixPreparationState::Preparing);
                out.preparation_phase = Some(pp.phase);
                out.preparation_current = Some(pp.current);
                out.preparation_total = Some(pp.total);
            } else {
                clear_or_keep_pending(&mut out);
            }
        }
    } else if progress.is_terminal() {
        clear_or_keep_pending(&mut out);
    }

    out
}

/// Overlays live `DiscoveryProgress` onto a slice of `ContextualMixSummary` items.
pub fn overlay_mix_preparation(
    mixes: &[ContextualMixSummary],
    progress: Option<&DiscoveryProgress>,
) -> Vec<ContextualMixSummary> {
    mixes
        .iter()
        .map(|mix| overlay_single_mix_preparation(mix, progress))
        .collect()
}

/// Formats a localized compact status badge label for narrow sidebars (e.g. `"3/15"`,
/// `"Queued"`, `"Pending"`, `"Filling"`).
pub fn sidebar_preparation_label_localized(
    mix: &ContextualMixSummary,
    t: Translator,
) -> Option<String> {
    let state = mix.preparation_state?;
    match mix.preparation_phase {
        Some(ProfilePhase::Waiting) => Some(t.nav_prep_queued().to_string()),
        Some(phase) if phase.is_active() => match (mix.preparation_current, mix.preparation_total) {
            (Some(cur), Some(tot)) if tot > 0 => Some(format!("{cur}/{tot}")),
            _ => Some(t.mix_prep_filling().to_string()),
        },
        _ => match state {
            MixPreparationState::Pending => Some(t.nav_prep_pending().to_string()),
            MixPreparationState::Preparing => Some(t.nav_prep_preparing().to_string()),
        },
    }
}

/// Formats a compact status badge label for narrow sidebars (e.g. `"3/15"`, `"Queued"`,
/// `"Pending"`, `"Filling"`).
pub fn sidebar_preparation_label(mix: &ContextualMixSummary) -> Option<String> {
    sidebar_preparation_label_localized(mix, active_translator())
}

static NEXT_SVG_INSTANCE_ID: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_svg_instance_id() -> u64 {
    NEXT_SVG_INSTANCE_ID.fetch_add(1, Ordering::Relaxed)
}

/// Minimum library track count required for a decade sleeve to appear inside Time Capsules.
pub const MIN_DECADE_CAPSULE_TRACKS: u32 = 10;

/// Returns `true` when `slug` identifies a decade time-capsule mix (e.g. `decade_80s`, `decade_2000s`).
pub fn is_decade_slug(slug: &str) -> bool {
    normalize_slug(slug).starts_with("decade_")
}

/// Returns `true` when `slug` identifies a vault smart-library mix (`forgotten_gems` or `fresh_arrivals`).
pub fn is_vault_slug(slug: &str) -> bool {
    matches!(
        normalize_slug(slug).as_str(),
        "forgotten_gems" | "fresh_arrivals"
    )
}

/// Returns `true` when `slug` identifies a weather-reactive moment mix.
pub fn is_weather_moment_slug(slug: &str) -> bool {
    matches!(
        normalize_slug(slug).as_str(),
        "rainy_day" | "snow_day" | "storm_night" | "sunny_day"
    )
}

fn is_time_of_day_moment_slug(slug: &str) -> bool {
    matches!(
        normalize_slug(slug).as_str(),
        "morning"
            | "focus"
            | "evening_unwind"
            | "dinner_groove"
            | "late_night"
            | "friday_night"
            | "sunday_morning"
    )
}

fn decade_sort_year(slug: &str) -> u16 {
    let norm = normalize_slug(slug);
    let suffix = norm.strip_prefix("decade_").unwrap_or("");
    match suffix {
        "50s" | "1950s" => 1950,
        "60s" | "1960s" => 1960,
        "70s" | "1970s" => 1970,
        "80s" | "1980s" => 1980,
        "90s" | "1990s" => 1990,
        "00s" | "2000s" => 2000,
        "10s" | "2010s" => 2010,
        "20s" | "2020s" => 2020,
        other => other
            .trim_end_matches('s')
            .parse::<u16>()
            .unwrap_or(9999),
    }
}

fn rolling_sort_rank(slug: &str) -> u8 {
    match normalize_slug(slug).as_str() {
        "balanced" | "weekly_radar" => 0,
        "conservative" | "comfort" => 1,
        "adventurous" | "deep_cuts" => 2,
        _ => 3,
    }
}

/// Selects up to `limit` primary active Moment mixes in priority order:
/// 1. Drive Mix (or offline-priority moment)
/// 2. Active Weather mix (if present)
/// 3. Primary Time-of-Day / Day-of-Week mix
/// 4. Backfill remaining slots from other active moments in their original order.
pub fn select_primary_moments(
    moments: &[ContextualMixSummary],
    limit: usize,
) -> Vec<ContextualMixSummary> {
    if limit == 0 || moments.is_empty() {
        return Vec::new();
    }
    let mut picked: Vec<ContextualMixSummary> = Vec::with_capacity(limit.min(moments.len()));
    let push_if_new = |out: &mut Vec<ContextualMixSummary>, candidate: &ContextualMixSummary| {
        if out.len() < limit && !out.iter().any(|m| m.slug == candidate.slug) {
            out.push(candidate.clone());
        }
    };

    if let Some(drive) = moments
        .iter()
        .find(|m| normalize_slug(&m.slug) == "drive" || m.offline_priority)
    {
        push_if_new(&mut picked, drive);
    }
    if let Some(weather) = moments
        .iter()
        .find(|m| is_weather_moment_slug(&m.slug) || m.weather_badge.is_some())
    {
        push_if_new(&mut picked, weather);
    }
    if let Some(tod) = moments
        .iter()
        .find(|m| is_time_of_day_moment_slug(&m.slug))
    {
        push_if_new(&mut picked, tod);
    }
    for m in moments {
        if picked.len() >= limit {
            break;
        }
        push_if_new(&mut picked, m);
    }
    picked
}

/// Partitioned mix collections driving the uncluttered Discover & Home layouts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiscoverMixGroups {
    pub seasonal: Option<ContextualMixSummary>,
    pub primary_moments: Vec<ContextualMixSummary>,
    pub all_moments: Vec<ContextualMixSummary>,
    pub core_daily_mixes: Vec<ContextualMixSummary>,
    pub specialty_daily_mixes: Vec<ContextualMixSummary>,
    pub rolling_mixes: Vec<ContextualMixSummary>,
    pub forgotten_gems: Option<ContextualMixSummary>,
    pub fresh_arrivals: Option<ContextualMixSummary>,
    pub qualifying_decades: Vec<ContextualMixSummary>,
}

/// Partitions active contextual mixes into the 3 calm Discover zones:
/// Right Now (seasonal + prioritized moments), Your Sound (core/specialty daily mixes + rolling),
/// and From Your Vault (Forgotten Gems, Fresh Arrivals, and qualifying decade capsules).
pub fn partition_discover_mixes(mixes: &[ContextualMixSummary]) -> DiscoverMixGroups {
    let mut groups = DiscoverMixGroups::default();
    let mut raw_moments: Vec<ContextualMixSummary> = Vec::new();

    for mix in mixes {
        if mix.kind == ContextualMixKind::Seasonal {
            if groups.seasonal.is_none() && (mix.track_count > 0 || mix.is_preparing()) {
                groups.seasonal = Some(mix.clone());
            }
            continue;
        }
        if mix.kind == ContextualMixKind::Rolling {
            groups.rolling_mixes.push(mix.clone());
            continue;
        }
        if mix.is_taste_island() {
            let is_specialty = mix
                .taste_island
                .as_ref()
                .and_then(|meta| meta.specialty)
                .is_some()
                || normalize_slug(&mix.slug).starts_with("taste_island_specialty_");
            if is_specialty {
                groups.specialty_daily_mixes.push(mix.clone());
            } else {
                groups.core_daily_mixes.push(mix.clone());
            }
            continue;
        }
        let norm = normalize_slug(&mix.slug);
        match norm.as_str() {
            "forgotten_gems" => {
                if groups.forgotten_gems.is_none() {
                    groups.forgotten_gems = Some(mix.clone());
                }
            }
            "fresh_arrivals" => {
                if groups.fresh_arrivals.is_none() {
                    groups.fresh_arrivals = Some(mix.clone());
                }
            }
            _ if is_decade_slug(&norm) => {
                if mix.track_count >= MIN_DECADE_CAPSULE_TRACKS {
                    groups.qualifying_decades.push(mix.clone());
                }
            }
            _ => {
                raw_moments.push(mix.clone());
            }
        }
    }

    groups.primary_moments = select_primary_moments(&raw_moments, 3);
    groups.all_moments = groups.primary_moments.clone();
    for m in raw_moments {
        if !groups.all_moments.iter().any(|existing| existing.slug == m.slug) {
            groups.all_moments.push(m);
        }
    }

    groups.core_daily_mixes.sort_by_key(|m| {
        m.taste_island
            .as_ref()
            .map(|meta| meta.island_index)
            .unwrap_or(u8::MAX)
    });
    groups
        .rolling_mixes
        .sort_by_key(|m| rolling_sort_rank(&m.slug));
    groups
        .qualifying_decades
        .sort_by_key(|m| decade_sort_year(&m.slug));

    groups
}

/// Localized compact pill tag displayed in the top-left of a mix sleeve card.
///
/// Intentionally never renders temperature readouts or weather telemetry.
pub fn format_mix_sleeve_tag_localized(
    summary: &ContextualMixSummary,
    t: Translator,
) -> &'static str {
    if summary.is_taste_island() {
        let is_specialty = summary
            .taste_island
            .as_ref()
            .and_then(|meta| meta.specialty)
            .is_some()
            || normalize_slug(&summary.slug).starts_with("taste_island_specialty_");
        return if is_specialty {
            t.mix_badge_specialty()
        } else {
            t.mix_badge_daily_mix()
        };
    }
    match normalize_slug(&summary.slug).as_str() {
        "decade_80s" => t.mix_tag_1980s(),
        "decade_90s" => t.mix_tag_1990s(),
        "decade_2000s" => t.mix_tag_2000s(),
        "time_capsules" => t.mix_tag_time_capsules(),
        "forgotten_gems" => t.mix_tag_vault(),
        "fresh_arrivals" => t.mix_tag_new(),
        "friday_night" => t.mix_tag_weekend(),
        "sunday_morning" => t.mix_tag_sunday(),
        _ if summary.offline_priority => t.mix_badge_offline_priority(),
        _ => match summary.kind {
            ContextualMixKind::Seasonal => t.mix_tag_seasonal(),
            ContextualMixKind::Rolling => t.mix_tag_rolling(),
            ContextualMixKind::Moment => t.mix_tag_moment(),
        },
    }
}

/// Compact pill tag displayed in the top-left of a mix sleeve card.
///
/// Intentionally never renders temperature readouts or weather telemetry.
pub fn format_mix_sleeve_tag(summary: &ContextualMixSummary) -> &'static str {
    format_mix_sleeve_tag_localized(summary, active_translator())
}

/// Color tokens for a procedural Midnight Studio mix sleeve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixSleeveTheme {
    pub background: &'static str,
    pub border: &'static str,
    pub pill_bg: &'static str,
    pub pill_fg: &'static str,
}

/// Card geometry for [`MixSleeveCard`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixSleeveLayout {
    Wide,
    Square,
}

fn normalize_slug(slug: &str) -> String {
    normalize_mix_slug(slug)
}

/// Normalizes a mix slug for equality comparison across prefixes and known aliases,
/// while preserving distinct custom/unknown slugs.
pub fn normalize_mix_slug(slug: &str) -> String {
    let lower = slug.trim().to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix("mix.taste_island.core.") {
        let rest = rest.replace('-', "_");
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return format!("taste_island_core_{rest}");
        }
    }
    if let Some(rest) = lower.strip_prefix("mix.taste_island.specialty.") {
        let rest = rest.replace('-', "_");
        if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return format!("taste_island_specialty_{rest}");
        }
    }
    let stripped = lower
        .strip_prefix("mix.seasonal.")
        .or_else(|| lower.strip_prefix("mix.moment."))
        .or_else(|| lower.strip_prefix("mix.rolling."))
        .or_else(|| lower.strip_prefix("mix.custom."))
        .unwrap_or(&lower);
    let underscored = stripped.replace('-', "_");
    let stripped = underscored
        .strip_prefix("ctx_")
        .or_else(|| underscored.strip_prefix("mix_"))
        .or_else(|| underscored.strip_prefix("playlist_"))
        .unwrap_or(&underscored);
    match stripped {
        "drive_mix" => "drive".to_string(),
        "comfort" => "conservative".to_string(),
        "weekly_radar" => "balanced".to_string(),
        "deep_cuts" => "adventurous".to_string(),
        "noel" | "christmas" => "winter_holiday".to_string(),
        "nye" => "new_years_eve".to_string(),
        other => other.to_string(),
    }
}

/// Maps any mix slug or alias to one of the 34 canonical Mix Sleeve animation keys.
pub fn canonical_mix_sleeve_slug(slug: &str) -> &'static str {
    match normalize_mix_slug(slug).as_str() {
        "rainy_day" => "rainy_day",
        "snow_day" => "snow_day",
        "storm_night" => "storm_night",
        "sunny_day" => "sunny_day",
        "drive" => "drive",
        "late_night" => "late_night",
        "forgotten_gems" => "forgotten_gems",
        "decade_80s" => "decade_80s",
        "morning" => "morning",
        "focus" => "focus",
        "evening_unwind" => "evening_unwind",
        "dinner_groove" => "dinner_groove",
        "friday_night" => "friday_night",
        "sunday_morning" => "sunday_morning",
        "fresh_arrivals" => "fresh_arrivals",
        "decade_90s" => "decade_90s",
        "decade_2000s" => "decade_2000s",
        "conservative" => "conservative",
        "balanced" => "balanced",
        "adventurous" => "adventurous",
        "winter_holiday" => "winter_holiday",
        "new_years_eve" => "new_years_eve",
        "cozy_winter" => "cozy_winter",
        "lunar_new_year" => "lunar_new_year",
        "valentines" => "valentines",
        "carnival" => "carnival",
        "celtic_spring" => "celtic_spring",
        "spring" => "spring",
        "summer" => "summer",
        "summer_solstice" => "summer_solstice",
        "late_summer_reset" => "late_summer_reset",
        "autumn" => "autumn",
        "halloween" => "halloween",
        _ => "curated_mix",
    }
}

fn willow_point(cx: f64, cy: f64, ang: f64, radius: f64, gravity: f64, f: f64) -> (f64, f64) {
    let r = radius * f.powf(0.78);
    (cx + ang.cos() * r, cy + ang.sin() * r + gravity * f * f)
}

struct StaticWillowRay {
    full_path: String,
    tip_path: String,
    tip_x: String,
    tip_y: String,
    stroke_w: &'static str,
    tip_r: &'static str,
}

fn build_static_willow_rays(
    cx: f64,
    cy: f64,
    ray_count: usize,
    max_r: f64,
    grav: f64,
) -> Vec<StaticWillowRay> {
    let grow = 0.92_f64;
    let tail_f = 0.14_f64;
    let ray_grav = grav * 0.85;
    let segs = 6_usize;
    let mut rays = Vec::with_capacity(ray_count);

    for i in 0..ray_count {
        let ang = (i as f64 / ray_count as f64) * std::f64::consts::TAU
            + if i % 2 == 1 { 0.09 } else { 0.0 };
        let r_scale = if i % 2 == 0 { 1.0 } else { 0.72 };
        let ray_max_r = max_r * r_scale * (0.28 + 0.72 * grow);

        let mut full_path = String::new();
        let mut tip_path = String::new();
        let mut ex = cx;
        let mut ey = cy;

        for s in 0..=segs {
            let f = tail_f + (1.0 - tail_f) * (s as f64 / segs as f64);
            let (px, py) = willow_point(cx, cy, ang, ray_max_r, ray_grav, f);
            if s == 0 {
                full_path.push_str(&format!("M{px:.1} {py:.1}"));
            } else {
                full_path.push_str(&format!(" L{px:.1} {py:.1}"));
            }
            if s >= 3 {
                if tip_path.is_empty() {
                    tip_path.push_str(&format!("M{px:.1} {py:.1}"));
                } else {
                    tip_path.push_str(&format!(" L{px:.1} {py:.1}"));
                }
            }
            if s == segs {
                ex = px;
                ey = py;
            }
        }

        rays.push(StaticWillowRay {
            full_path,
            tip_path,
            tip_x: format!("{ex:.1}"),
            tip_y: format!("{ey:.1}"),
            stroke_w: if i % 2 == 0 { "1.25" } else { "0.95" },
            tip_r: if i % 2 == 0 { "1.45" } else { "1.05" },
        });
    }
    rays
}

fn render_sakura_bloom_svg(
    cx: f64,
    cy: f64,
    scale: f64,
    rot_deg: f64,
    halo_url: &str,
    petal_url: &str,
) -> Element {
    let group_transform = format!("translate({cx:.1} {cy:.1}) rotate({rot_deg:.1}) scale({scale:.2})");
    let stamen_pts: Vec<(String, String)> = (0..5)
        .map(|i| {
            let a = (i as f64 / 5.0) * std::f64::consts::TAU + 0.3;
            (format!("{:.2}", a.cos() * 4.4), format!("{:.2}", a.sin() * 4.4))
        })
        .collect();
    rsx! {
        g { transform: "{group_transform}",
            circle { cx: "0", cy: "0", r: "26", fill: "{halo_url}" }
            for deg in [0, 72, 144, 216, 288] {
                path {
                    d: "M0 -2.5 C-8.5 -8 -9.5 -18 -2.2 -20.5 L0 -18.2 L2.2 -20.5 C9.5 -18 8.5 -8 0 -2.5 Z",
                    transform: "rotate({deg})",
                    fill: "{petal_url}",
                    stroke: "#fbcfe8",
                    stroke_opacity: "0.30",
                    stroke_width: "0.85",
                    stroke_linejoin: "round",
                }
            }
            circle { cx: "0", cy: "0", r: "2.3", fill: "#fef08a", opacity: "0.62" }
            for (sx, sy) in stamen_pts {
                circle { cx: "{sx}", cy: "{sy}", r: "0.85", fill: "#fef9c3", opacity: "0.48" }
            }
        }
    }
}

/// Resolves a curated Mix Sleeve slug from a stable `i18n_key` (for example `mix.moment.drive`,
/// `mix.seasonal.winter_holiday`, `mix.rolling.balanced`, `mix.taste_island.core.1`, or
/// `mix.taste_island.specialty.musical`), a `soulbeet:contextual:` / `soulbeet:i18n:` comment
/// marker, or a canonical slug / prefix (`ctx_*`, `taste_island_*`, or known built-in slug).
///
/// Returns `None` for arbitrary display titles or unrecognized playlist names so callers can
/// safely fall back to legacy English title matching or real cover art.
pub fn resolve_mix_sleeve_slug_by_key(key: &str) -> Option<String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();

    for marker in ["soulbeet:contextual:", "soulbeet:i18n:"] {
        if let Some(idx) = lower.find(marker) {
            let after = &lower[idx + marker.len()..];
            let token: String = after
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || *c == '.')
                .collect();
            if !token.is_empty() {
                return Some(normalize_slug(&token));
            }
        }
    }

    if lower.starts_with("mix.seasonal.")
        || lower.starts_with("mix.moment.")
        || lower.starts_with("mix.rolling.")
        || lower.starts_with("mix.custom.")
        || lower.starts_with("mix.taste_island.core.")
        || lower.starts_with("mix.taste_island.specialty.")
    {
        let normalized = normalize_slug(&lower);
        return (!normalized.is_empty()).then_some(normalized);
    }

    let normalized = normalize_slug(&lower);
    if normalized.is_empty() {
        return None;
    }

    let underscored = lower.replace('-', "_");
    let has_canonical_prefix = underscored.starts_with("ctx_")
        || underscored.starts_with("taste_island_core_")
        || underscored.starts_with("taste_island_specialty_");
    let is_known_builtin = canonical_mix_sleeve_slug(&normalized) != "curated_mix"
        || normalized.starts_with("taste_island_core_")
        || normalized.starts_with("taste_island_specialty_")
        || normalized == "time_capsules";

    if has_canonical_prefix || is_known_builtin {
        Some(normalized)
    } else {
        None
    }
}

/// Resolves a curated Soulbeet Mix Sleeve slug from an explicit slug / `i18n_key`, playlist comment
/// (`soulbeet:contextual:<slug>`, `soulbeet:i18n:<key>`, or `soulbeet discovery`), or canonical
/// Soulbeet playlist name (legacy English fallback).
///
/// Returns `None` for normal user playlists and non-Soulbeet smart playlists (such as
/// `[T] 3+ Stars - Random`) so those playlists render their real Navidrome cover art.
pub fn resolve_playlist_mix_sleeve_slug(
    explicit_slug: Option<&str>,
    name: &str,
    comment: Option<&str>,
) -> Option<String> {
    if let Some(slug) = explicit_slug.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(
            resolve_mix_sleeve_slug_by_key(slug).unwrap_or_else(|| normalize_slug(slug)),
        );
    }

    if let Some(comment_raw) = comment.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(slug) = resolve_mix_sleeve_slug_by_key(comment_raw) {
            return Some(slug);
        }
        let lower = comment_raw.to_ascii_lowercase();
        if lower.contains("soulbeet discovery") {
            let combined = format!("{lower} {}", name.to_ascii_lowercase());
            if combined.contains("comfort") || combined.contains("conservative") {
                return Some("comfort".to_string());
            }
            if combined.contains("deep cuts") || combined.contains("adventurous") {
                return Some("deep_cuts".to_string());
            }
            return Some("weekly_radar".to_string());
        }
    }

    if let Some(slug) = resolve_mix_sleeve_slug_by_key(name) {
        return Some(slug);
    }

    let name_lower = name.trim().to_lowercase();
    let stripped_name = name_lower
        .strip_prefix("soulbeet - ")
        .or_else(|| name_lower.strip_prefix("soulbeet: "))
        .or_else(|| name_lower.strip_prefix("soulbeet "))
        .unwrap_or(&name_lower)
        .trim();

    let matched = match stripped_name {
        "fresh picks" | "weekly radar" | "balanced" | "discovery - balanced"
        | "discovery (balanced)" => Some("weekly_radar"),
        "comfort zone" | "conservative" | "discovery - conservative"
        | "discovery (conservative)" => Some("comfort"),
        "deep cuts" | "adventurous" | "discovery - adventurous" | "discovery (adventurous)" => {
            Some("deep_cuts")
        }
        "fresh arrivals" => Some("fresh_arrivals"),
        "forgotten gems" => Some("forgotten_gems"),
        "drive mix" | "drive" => Some("drive"),
        "morning" | "morning mix" | "morning boost" => Some("morning"),
        "focus" | "deep focus" | "focus flow" => Some("focus"),
        "evening unwind" => Some("evening_unwind"),
        "dinner groove" => Some("dinner_groove"),
        "late night" | "late night session" => Some("late_night"),
        "rainy day" => Some("rainy_day"),
        "snow day" => Some("snow_day"),
        "storm & thunder" | "storm night" => Some("storm_night"),
        "sunny vibes" | "sunny day" => Some("sunny_day"),
        "weekend warmup" | "friday night warmup" | "friday night" => Some("friday_night"),
        "sunday morning coffee" | "sunday morning" => Some("sunday_morning"),
        "80s wave" | "80s mix" => Some("decade_80s"),
        "90s mix" => Some("decade_90s"),
        "2000s mix" => Some("decade_2000s"),
        "christmas mix" | "christmas" | "noël" | "noel" | "winter holiday" | "holiday mix" => {
            Some("winter_holiday")
        }
        "new year's eve" | "new years eve" | "nye" => Some("new_years_eve"),
        "cozy winter" => Some("cozy_winter"),
        "lunar new year" => Some("lunar_new_year"),
        "date night" | "valentine's" | "valentines" => Some("valentines"),
        "carnival" => Some("carnival"),
        "celtic folk" | "celtic spring" => Some("celtic_spring"),
        "spring" | "spring mix" | "spring refresh" => Some("spring"),
        "summer anthems" | "summer mix" | "summer" => Some("summer"),
        "midsummer solstice" | "summer solstice" => Some("summer_solstice"),
        "late summer reset" => Some("late_summer_reset"),
        "autumn" | "autumn mix" | "autumn acoustics" => Some("autumn"),
        "halloween" | "halloween mix" => Some("halloween"),
        "daily mix 1" => Some("taste_island_core_1"),
        "daily mix 2" => Some("taste_island_core_2"),
        "daily mix 3" => Some("taste_island_core_3"),
        "daily mix 4" => Some("taste_island_core_4"),
        "daily mix 5" => Some("taste_island_core_5"),
        "daily mix 6" => Some("taste_island_core_6"),
        "musicals & showtunes" => Some("taste_island_specialty_musical"),
        "holiday & christmas" => Some("taste_island_specialty_holiday"),
        "kids & family" => Some("taste_island_specialty_kids"),
        _ => None,
    };

    matched.map(str::to_string)
}

/// Sanitizes an SVG `<defs>` ID prefix to ASCII alphanumeric characters and hyphens.
fn sanitize_svg_id_prefix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut last_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "mix".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Returns the bespoke Midnight Studio surface theme for a mix slug.
pub fn mix_sleeve_theme(slug: &str) -> MixSleeveTheme {
    match normalize_slug(slug).as_str() {
        // --- Weather-reactive moments ---
        "rainy_day" => MixSleeveTheme {
            background: "linear-gradient(135deg, #0e213d 0%, #161836 52%, #110921 100%)",
            border: "rgba(125, 185, 255, 0.26)",
            pill_bg: "rgba(125, 185, 255, 0.14)",
            pill_fg: "#93c5fd",
        },
        "snow_day" => MixSleeveTheme {
            background: "linear-gradient(135deg, #15263a 0%, #1c1a38 56%, #130b24 100%)",
            border: "rgba(186, 230, 253, 0.28)",
            pill_bg: "rgba(224, 242, 254, 0.14)",
            pill_fg: "#bae6fd",
        },
        "storm_night" => MixSleeveTheme {
            background: "linear-gradient(150deg, #0d0a1f 0%, #19133a 48%, #0e172e 100%)",
            border: "rgba(167, 139, 250, 0.30)",
            pill_bg: "rgba(167, 139, 250, 0.16)",
            pill_fg: "#c4b5fd",
        },
        "sunny_day" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3c1e14 0%, #2a1328 56%, #160922 100%)",
            border: "rgba(251, 191, 36, 0.30)",
            pill_bg: "rgba(251, 191, 36, 0.15)",
            pill_fg: "#fcd34d",
        },

        // --- Time-of-day, activity & weekday moments ---
        "drive" => MixSleeveTheme {
            background: "linear-gradient(135deg, #121c2e 0%, #1b0e30 58%, #120720 100%)",
            border: "rgba(51, 255, 176, 0.22)",
            pill_bg: "rgba(0, 255, 157, 0.12)",
            pill_fg: "#33ffb0",
        },
        "morning" => MixSleeveTheme {
            background: "linear-gradient(135deg, #341926 0%, #221030 56%, #120820 100%)",
            border: "rgba(253, 164, 175, 0.26)",
            pill_bg: "rgba(251, 146, 120, 0.14)",
            pill_fg: "#fda4af",
        },
        "focus" => MixSleeveTheme {
            background: "linear-gradient(135deg, #0f2034 0%, #151434 55%, #100820 100%)",
            border: "rgba(45, 212, 191, 0.24)",
            pill_bg: "rgba(45, 212, 191, 0.13)",
            pill_fg: "#5eead4",
        },
        "evening_unwind" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2d1426 0%, #1d0d2d 55%, #120720 100%)",
            border: "rgba(251, 146, 60, 0.24)",
            pill_bg: "rgba(251, 146, 60, 0.14)",
            pill_fg: "#fdba74",
        },
        "dinner_groove" => MixSleeveTheme {
            background: "linear-gradient(135deg, #341322 0%, #220e2e 56%, #130820 100%)",
            border: "rgba(245, 158, 11, 0.26)",
            pill_bg: "rgba(245, 158, 11, 0.14)",
            pill_fg: "#fbbf24",
        },
        "late_night" => MixSleeveTheme {
            background: "linear-gradient(145deg, #230d38 0%, #160a2c 52%, #0c051a 100%)",
            border: "rgba(192, 132, 252, 0.26)",
            pill_bg: "rgba(192, 132, 252, 0.14)",
            pill_fg: "#d8b4fe",
        },
        "friday_night" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2d0d3d 0%, #1d0c35 55%, #110722 100%)",
            border: "rgba(244, 114, 244, 0.28)",
            pill_bg: "rgba(255, 0, 255, 0.14)",
            pill_fg: "#f472f4",
        },
        "sunday_morning" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2e1b16 0%, #1e1129 58%, #120820 100%)",
            border: "rgba(251, 191, 120, 0.25)",
            pill_bg: "rgba(251, 191, 120, 0.14)",
            pill_fg: "#fed7aa",
        },

        // --- Smart library & decade sleeves ---
        "forgotten_gems" => MixSleeveTheme {
            background: "linear-gradient(145deg, #2d1e17 0%, #1c1028 64%, #140920 100%)",
            border: "rgba(255, 209, 102, 0.26)",
            pill_bg: "rgba(255, 209, 102, 0.14)",
            pill_fg: "#ffd166",
        },
        "fresh_arrivals" => MixSleeveTheme {
            background: "linear-gradient(145deg, #0d2825 0%, #15102b 64%, #110820 100%)",
            border: "rgba(51, 255, 176, 0.26)",
            pill_bg: "rgba(0, 255, 157, 0.14)",
            pill_fg: "#33ffb0",
        },
        "decade_80s" => MixSleeveTheme {
            background: "linear-gradient(145deg, #32103d 0%, #1a1038 56%, #0f162e 100%)",
            border: "rgba(244, 114, 244, 0.26)",
            pill_bg: "rgba(244, 114, 244, 0.14)",
            pill_fg: "#f472f4",
        },
        "decade_90s" => MixSleeveTheme {
            background: "linear-gradient(145deg, #2a181e 0%, #1d1228 62%, #13091f 100%)",
            border: "rgba(251, 113, 133, 0.26)",
            pill_bg: "rgba(251, 113, 133, 0.14)",
            pill_fg: "#fda4af",
        },
        "decade_2000s" => MixSleeveTheme {
            background: "linear-gradient(145deg, #13233e 0%, #1a1236 58%, #130922 100%)",
            border: "rgba(125, 211, 252, 0.26)",
            pill_bg: "rgba(56, 189, 248, 0.14)",
            pill_fg: "#7dd3fc",
        },

        // --- Rolling discovery profiles ---
        "conservative" | "comfort" => MixSleeveTheme {
            background: "linear-gradient(145deg, #122826 0%, #16112d 62%, #110820 100%)",
            border: "rgba(51, 255, 176, 0.25)",
            pill_bg: "rgba(0, 255, 157, 0.13)",
            pill_fg: "#33ffb0",
        },
        "balanced" | "weekly_radar" => MixSleeveTheme {
            background: "linear-gradient(145deg, #271238 0%, #190f32 58%, #101628 100%)",
            border: "rgba(244, 114, 244, 0.25)",
            pill_bg: "rgba(244, 114, 244, 0.14)",
            pill_fg: "#f472f4",
        },
        "adventurous" | "deep_cuts" => MixSleeveTheme {
            background: "linear-gradient(145deg, #2f1038 0%, #1c0c34 58%, #110722 100%)",
            border: "rgba(232, 121, 249, 0.28)",
            pill_bg: "rgba(232, 121, 249, 0.15)",
            pill_fg: "#f0abfc",
        },

        // --- Seasonal packs ---
        "winter_holiday" | "noel" | "christmas" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2c1220 0%, #181a2e 55%, #0f1920 100%)",
            border: "rgba(255, 209, 102, 0.28)",
            pill_bg: "rgba(255, 209, 102, 0.14)",
            pill_fg: "#ffd166",
        },
        "new_years_eve" | "nye" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2a1834 0%, #1a0f32 56%, #110720 100%)",
            border: "rgba(253, 224, 71, 0.28)",
            pill_bg: "rgba(253, 224, 71, 0.14)",
            pill_fg: "#fde047",
        },
        "cozy_winter" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2a191a 0%, #1a1530 56%, #110922 100%)",
            border: "rgba(251, 191, 146, 0.26)",
            pill_bg: "rgba(251, 191, 146, 0.14)",
            pill_fg: "#fdba74",
        },
        "lunar_new_year" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3a111c 0%, #240e2a 58%, #13071e 100%)",
            border: "rgba(251, 191, 36, 0.30)",
            pill_bg: "rgba(251, 113, 133, 0.16)",
            pill_fg: "#fda4af",
        },
        "valentines" => MixSleeveTheme {
            background: "linear-gradient(135deg, #381028 0%, #230d2f 56%, #130720 100%)",
            border: "rgba(244, 114, 182, 0.28)",
            pill_bg: "rgba(244, 114, 182, 0.14)",
            pill_fg: "#f9a8d4",
        },
        "carnival" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2d1438 0%, #1b1838 52%, #0f2128 100%)",
            border: "rgba(250, 204, 21, 0.28)",
            pill_bg: "rgba(250, 204, 21, 0.14)",
            pill_fg: "#fde047",
        },
        "celtic_spring" => MixSleeveTheme {
            background: "linear-gradient(135deg, #0d2b22 0%, #131b30 56%, #100920 100%)",
            border: "rgba(52, 211, 153, 0.28)",
            pill_bg: "rgba(52, 211, 153, 0.14)",
            pill_fg: "#6ee7b7",
        },
        "spring" => MixSleeveTheme {
            background: "linear-gradient(135deg, #172a28 0%, #211433 56%, #130822 100%)",
            border: "rgba(110, 231, 183, 0.26)",
            pill_bg: "rgba(110, 231, 183, 0.14)",
            pill_fg: "#6ee7b7",
        },
        "summer" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3a1d16 0%, #26122c 56%, #130922 100%)",
            border: "rgba(251, 146, 60, 0.28)",
            pill_bg: "rgba(251, 146, 60, 0.15)",
            pill_fg: "#fdba74",
        },
        "summer_solstice" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3a2114 0%, #281332 54%, #140822 100%)",
            border: "rgba(253, 224, 71, 0.28)",
            pill_bg: "rgba(253, 224, 71, 0.14)",
            pill_fg: "#fde047",
        },
        "late_summer_reset" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2f1728 0%, #1d1234 56%, #120820 100%)",
            border: "rgba(244, 114, 182, 0.25)",
            pill_bg: "rgba(232, 121, 249, 0.14)",
            pill_fg: "#f0abfc",
        },
        "autumn" => MixSleeveTheme {
            background: "linear-gradient(135deg, #331914 0%, #221128 56%, #130820 100%)",
            border: "rgba(245, 158, 11, 0.28)",
            pill_bg: "rgba(245, 158, 11, 0.14)",
            pill_fg: "#fbbf24",
        },
        "halloween" => MixSleeveTheme {
            background: "linear-gradient(135deg, #250e33 0%, #1a0b28 54%, #170d16 100%)",
            border: "rgba(249, 115, 22, 0.28)",
            pill_bg: "rgba(249, 115, 22, 0.15)",
            pill_fg: "#fb923c",
        },

        // --- Adaptive Daily Mixes & Specialty Worlds ---
        "taste_island_core_1" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3b124a 0%, #241038 56%, #130824 100%)",
            border: "rgba(244, 114, 244, 0.30)",
            pill_bg: "rgba(244, 114, 244, 0.15)",
            pill_fg: "#f472f4",
        },
        "taste_island_core_2" => MixSleeveTheme {
            background: "linear-gradient(135deg, #0f2f34 0%, #161c38 56%, #110924 100%)",
            border: "rgba(51, 255, 176, 0.28)",
            pill_bg: "rgba(0, 255, 157, 0.14)",
            pill_fg: "#33ffb0",
        },
        "taste_island_core_3" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3b1e16 0%, #271232 56%, #130822 100%)",
            border: "rgba(255, 209, 102, 0.30)",
            pill_bg: "rgba(255, 209, 102, 0.15)",
            pill_fg: "#ffd166",
        },
        "taste_island_core_4" => MixSleeveTheme {
            background: "linear-gradient(135deg, #132844 0%, #1b143b 56%, #110824 100%)",
            border: "rgba(96, 165, 250, 0.30)",
            pill_bg: "rgba(96, 165, 250, 0.15)",
            pill_fg: "#93c5fd",
        },
        "taste_island_core_5" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2a124a 0%, #1d143c 56%, #120824 100%)",
            border: "rgba(192, 132, 252, 0.30)",
            pill_bg: "rgba(192, 132, 252, 0.15)",
            pill_fg: "#d8b4fe",
        },
        "taste_island_core_6" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3b1228 0%, #241034 56%, #130822 100%)",
            border: "rgba(251, 113, 133, 0.30)",
            pill_bg: "rgba(251, 113, 133, 0.15)",
            pill_fg: "#fda4af",
        },
        "taste_island_specialty_musical" => MixSleeveTheme {
            background: "linear-gradient(135deg, #3f1329 0%, #2a1036 54%, #180b24 100%)",
            border: "rgba(255, 209, 102, 0.32)",
            pill_bg: "rgba(255, 209, 102, 0.16)",
            pill_fg: "#ffd166",
        },
        "taste_island_specialty_holiday" => MixSleeveTheme {
            background: "linear-gradient(135deg, #163029 0%, #2a1428 56%, #140920 100%)",
            border: "rgba(255, 209, 102, 0.30)",
            pill_bg: "rgba(255, 209, 102, 0.15)",
            pill_fg: "#ffd166",
        },
        "taste_island_specialty_kids" => MixSleeveTheme {
            background: "linear-gradient(135deg, #11303d 0%, #1e1c42 56%, #130a24 100%)",
            border: "rgba(56, 189, 248, 0.30)",
            pill_bg: "rgba(56, 189, 248, 0.15)",
            pill_fg: "#7dd3fc",
        },
        "time_capsules" => MixSleeveTheme {
            background: "linear-gradient(135deg, #2a1242 0%, #3a174c 48%, #1a2140 100%)",
            border: "rgba(244, 114, 244, 0.28)",
            pill_bg: "rgba(244, 114, 244, 0.15)",
            pill_fg: "#f472f4",
        },

        // --- Custom / fallback Midnight Studio radial wash ---
        _ => MixSleeveTheme {
            background: "linear-gradient(135deg, #24103a 0%, #190c2e 56%, #110720 100%)",
            border: "rgba(216, 194, 245, 0.22)",
            pill_bg: "rgba(244, 114, 244, 0.14)",
            pill_fg: "#f472f4",
        },
    }
}

/// Renders minimal Midnight Studio inline SVG artwork for a mix slug in wide layout.
///
/// Every `<defs>` gradient/pattern/clipPath ID is scoped with `id_prefix` (sanitized to
/// ASCII alphanumeric + `-`) so multiple cards or hero+card on the same page never
/// collide on duplicate DOM SVG IDs.
pub fn render_mix_sleeve_art(slug: &str, id_prefix: &str) -> Element {
    render_mix_sleeve_art_for_layout(slug, id_prefix, MixSleeveLayout::Wide)
}

/// Renders minimal Midnight Studio inline SVG artwork tailored to the given card layout.
///
/// Wide sleeves anchor geometric motifs along the right edge to leave clean space for
/// left-aligned editorial copy. Square sleeves center both the background glow and the
/// geometric motif inside a 1:1 composition.
pub fn render_mix_sleeve_art_for_layout(
    slug: &str,
    id_prefix: &str,
    layout: MixSleeveLayout,
) -> Element {
    let p = sanitize_svg_id_prefix(id_prefix);
    let key = normalize_slug(slug);
    let is_square = layout == MixSleeveLayout::Square;
    let motif_par = if is_square {
        "xMidYMid meet"
    } else {
        "xMaxYMid meet"
    };

    match key.as_str() {
        "rainy_day" => {
            let rg = format!("ms-{p}-rain-rg");
            let fade = format!("ms-{p}-rain-fade");
            let rg_url = format!("url(#{rg})");
            let fade_url = format!("url(#{fade})");
            let vb = if is_square {
                "200 0 200 200"
            } else {
                "0 0 400 200"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "76%" };
            let bg_cy = if is_square { "50%" } else { "22%" };
            let bg_x = if is_square { "200" } else { "0" };
            let bg_w = if is_square { "200" } else { "400" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{rg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#60a5fa", stop_opacity: "0.24" }
                            stop { offset: "60%", stop_color: "#38bdf8", stop_opacity: "0.06" }
                            stop { offset: "100%", stop_color: "#60a5fa", stop_opacity: "0" }
                        }
                        linearGradient { id: "{fade}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#bae6fd", stop_opacity: "0" }
                            stop { offset: "55%", stop_color: "#93c5fd", stop_opacity: "0.52" }
                            stop { offset: "100%", stop_color: "#e0f2fe", stop_opacity: "0.85" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "200", fill: "{rg_url}" }
                    ellipse { cx: "322", cy: "178", rx: "44", ry: "7", fill: "none", stroke: "#93c5fd", stroke_opacity: "0.16", stroke_width: "1" }
                    ellipse { cx: "322", cy: "178", rx: "22", ry: "3.5", fill: "none", stroke: "#bae6fd", stroke_opacity: "0.22", stroke_width: "1" }
                    g { stroke: "{fade_url}", stroke_linecap: "round",
                        line { x1: "252", y1: "8", x2: "228", y2: "74", stroke_width: "1.4", opacity: "0.55" }
                        line { x1: "286", y1: "22", x2: "256", y2: "108", stroke_width: "1.2", opacity: "0.48" }
                        line { x1: "316", y1: "-4", x2: "292", y2: "68", stroke_width: "1.6", opacity: "0.62" }
                        line { x1: "348", y1: "30", x2: "318", y2: "120", stroke_width: "1.3", opacity: "0.55" }
                        line { x1: "378", y1: "10", x2: "352", y2: "86", stroke_width: "1.5", opacity: "0.52" }
                        line { x1: "226", y1: "88", x2: "206", y2: "148", stroke_width: "1.0", opacity: "0.35" }
                        line { x1: "298", y1: "98", x2: "274", y2: "168", stroke_width: "1.2", opacity: "0.45" }
                        line { x1: "364", y1: "92", x2: "338", y2: "168", stroke_width: "1.3", opacity: "0.42" }
                    }
                }
            }
        }

        "snow_day" => {
            let sg = format!("ms-{p}-snow-rg");
            let sg_url = format!("url(#{sg})");
            let vb = if is_square {
                "154 0 180 180"
            } else {
                "0 0 320 180"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "76%" };
            let bg_cy = if is_square { "50%" } else { "24%" };
            let bg_x = if is_square { "154" } else { "0" };
            let bg_w = if is_square { "180" } else { "320" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{sg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "62%",
                            stop { offset: "0%", stop_color: "#e0f2fe", stop_opacity: "0.24" }
                            stop { offset: "55%", stop_color: "#7dd3fc", stop_opacity: "0.08" }
                            stop { offset: "100%", stop_color: "#7dd3fc", stop_opacity: "0" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "180", fill: "{sg_url}" }
                    g { stroke: "#e0f2fe", stroke_linecap: "round", fill: "none",
                        g { transform: "translate(238,54) scale(0.95)", opacity: "0.42", stroke_width: "1.2",
                            line { x1: "0", y1: "-14", x2: "0", y2: "14" }
                            line { x1: "-12.1", y1: "-7", x2: "12.1", y2: "7" }
                            line { x1: "-12.1", y1: "7", x2: "12.1", y2: "-7" }
                            path { d: "M-3 -10 L0 -7 L3 -10 M-3 10 L0 7 L3 10", stroke_width: "1" }
                        }
                        g { transform: "translate(278,108) scale(0.68)", opacity: "0.34", stroke_width: "1.3",
                            line { x1: "0", y1: "-13", x2: "0", y2: "13" }
                            line { x1: "-11.3", y1: "-6.5", x2: "11.3", y2: "6.5" }
                            line { x1: "-11.3", y1: "6.5", x2: "11.3", y2: "-6.5" }
                        }
                        g { transform: "translate(206,118) scale(0.45)", opacity: "0.26", stroke_width: "1.4",
                            line { x1: "0", y1: "-12", x2: "0", y2: "12" }
                            line { x1: "-10.4", y1: "-6", x2: "10.4", y2: "6" }
                            line { x1: "-10.4", y1: "6", x2: "10.4", y2: "-6" }
                        }
                    }
                    g { fill: "#f0f9ff",
                        circle { cx: "212", cy: "30", r: "2.2", opacity: "0.42" }
                        circle { cx: "268", cy: "28", r: "1.6", opacity: "0.35" }
                        circle { cx: "294", cy: "68", r: "2.8", opacity: "0.28" }
                        circle { cx: "246", cy: "96", r: "1.8", opacity: "0.32" }
                        circle { cx: "256", cy: "144", r: "2.4", opacity: "0.22" }
                        circle { cx: "192", cy: "76", r: "1.5", opacity: "0.24" }
                    }
                }
            }
        }

        "storm_night" => {
            let st1 = format!("ms-{p}-storm-g1");
            let st2 = format!("ms-{p}-storm-g2");
            let bolt = format!("ms-{p}-storm-bolt");
            let st1_url = format!("url(#{st1})");
            let st2_url = format!("url(#{st2})");
            let bolt_url = format!("url(#{bolt})");
            let vb = if is_square {
                "136 0 180 180"
            } else {
                "0 0 320 180"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "72%" };
            let bg_cy = if is_square { "50%" } else { "38%" };
            let bg_x = if is_square { "136" } else { "0" };
            let bg_w = if is_square { "180" } else { "320" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{st1}", cx: "{bg_cx}", cy: "{bg_cy}", r: "54%",
                            stop { offset: "0%", stop_color: "#8b5cf6", stop_opacity: "0.34" }
                            stop { offset: "50%", stop_color: "#38bdf8", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                        radialGradient { id: "{st2}", cx: "88%", cy: "8%", r: "48%",
                            stop { offset: "0%", stop_color: "#090514", stop_opacity: "0.72" }
                            stop { offset: "100%", stop_color: "#090514", stop_opacity: "0" }
                        }
                        linearGradient { id: "{bolt}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#e0e7ff", stop_opacity: "0.12" }
                            stop { offset: "22%", stop_color: "#f5f3ff", stop_opacity: "0.78" }
                            stop { offset: "72%", stop_color: "#a78bfa", stop_opacity: "0.48" }
                            stop { offset: "100%", stop_color: "#38bdf8", stop_opacity: "0" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "180", fill: "{st1_url}" }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "180", fill: "{st2_url}" }
                    path {
                        d: "M242 20 L220 74 L240 74 L210 154",
                        fill: "none",
                        stroke: "#a78bfa",
                        stroke_width: "11",
                        stroke_linejoin: "round",
                        stroke_linecap: "round",
                        opacity: "0.11",
                    }
                    path {
                        d: "M242 20 L220 74 L240 74 L210 154",
                        fill: "none",
                        stroke: "#c4b5fd",
                        stroke_width: "4.5",
                        stroke_linejoin: "round",
                        stroke_linecap: "round",
                        opacity: "0.20",
                    }
                    path {
                        d: "M242 20 L220 74 L240 74 L210 154",
                        fill: "none",
                        stroke: "{bolt_url}",
                        stroke_width: "1.8",
                        stroke_linejoin: "round",
                        stroke_linecap: "round",
                    }
                }
            }
        }

        "sunny_day" => {
            let core = format!("ms-{p}-sun-core");
            let rays = format!("ms-{p}-sun-rays");
            let core_url = format!("url(#{core})");
            let rays_url = format!("url(#{rays})");
            let vb = if is_square {
                "148 0 180 180"
            } else {
                "0 0 320 180"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "76%" };
            let bg_cy = if is_square { "50%" } else { "38%" };
            let bg_x = if is_square { "148" } else { "0" };
            let bg_w = if is_square { "180" } else { "320" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{core}", cx: "{bg_cx}", cy: "{bg_cy}", r: "64%",
                            stop { offset: "0%", stop_color: "#fde68a", stop_opacity: "0.40" }
                            stop { offset: "30%", stop_color: "#fbbf24", stop_opacity: "0.22" }
                            stop { offset: "65%", stop_color: "#fb923c", stop_opacity: "0.09" }
                            stop { offset: "100%", stop_color: "#fb923c", stop_opacity: "0" }
                        }
                        linearGradient { id: "{rays}", x1: "1", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#fef08a", stop_opacity: "0.46" }
                            stop { offset: "100%", stop_color: "#fb923c", stop_opacity: "0" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "180", fill: "{core_url}" }
                    g { fill: "{rays_url}",
                        polygon { points: "236,64 128,18 144,4 238,60", opacity: "0.26" }
                        polygon { points: "236,66 112,72 116,54 236,63", opacity: "0.34" }
                        polygon { points: "236,68 134,126 124,108 235,66", opacity: "0.36" }
                        polygon { points: "238,70 176,176 158,164 236,68", opacity: "0.32" }
                        polygon { points: "240,70 232,180 212,180 238,69", opacity: "0.24" }
                        polygon { points: "242,68 286,180 266,180 240,68", opacity: "0.20" }
                    }
                    circle { cx: "238", cy: "66", r: "18", fill: "#fef08a", opacity: "0.20" }
                    circle { cx: "238", cy: "66", r: "10", fill: "#fde68a", opacity: "0.34" }
                }
            }
        }

        "drive" => {
            let drg = format!("ms-{p}-drive-rg");
            let drg_url = format!("url(#{drg})");
            let vb = if is_square {
                "190 10 210 210"
            } else {
                "0 0 400 220"
            };
            let par = if is_square { "xMidYMid slice" } else { "none" };
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let bg_x = if is_square { "190" } else { "0" };
            let bg_y = if is_square { "10" } else { "0" };
            let bg_w = if is_square { "210" } else { "400" };
            let bg_h = if is_square { "210" } else { "220" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{drg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "55%",
                            stop { offset: "0%", stop_color: "#00ff9d", stop_opacity: "0.14" }
                            stop { offset: "50%", stop_color: "#ff00ff", stop_opacity: "0.08" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { x: "{bg_x}", y: "{bg_y}", width: "{bg_w}", height: "{bg_h}", fill: "{drg_url}" }
                    g { stroke: "#33ffb0", stroke_opacity: "0.18", stroke_width: "1",
                        line { x1: "180", y1: "125", x2: "400", y2: "125" }
                        line { x1: "295", y1: "125", x2: "195", y2: "220" }
                        line { x1: "295", y1: "125", x2: "265", y2: "220" }
                        line { x1: "295", y1: "125", x2: "345", y2: "220" }
                        line { x1: "295", y1: "125", x2: "420", y2: "220" }
                        line { x1: "230", y1: "152", x2: "400", y2: "152", opacity: "0.55" }
                        line { x1: "205", y1: "184", x2: "400", y2: "184", opacity: "0.4" }
                    }
                }
            }
        }

        "evening_unwind" => {
            let evg = format!("ms-{p}-ev-rg");
            let band = format!("ms-{p}-ev-band");
            let evg_url = format!("url(#{evg})");
            let band_url = format!("url(#{band})");
            let vb = if is_square {
                "210 0 200 200"
            } else {
                "0 0 400 200"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "46%" };
            let bg_x = if is_square { "210" } else { "0" };
            let bg_w = if is_square { "200" } else { "400" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{evg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#f97316", stop_opacity: "0.24" }
                            stop { offset: "48%", stop_color: "#e879f9", stop_opacity: "0.09" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                        linearGradient { id: "{band}", x1: "0", y1: "0", x2: "1", y2: "0",
                            stop { offset: "0%", stop_color: "#fdba74", stop_opacity: "0" }
                            stop { offset: "55%", stop_color: "#fdba74", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#f472b6", stop_opacity: "0.06" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "200", fill: "{evg_url}" }
                    path { d: "M312 62 A24 24 0 1 0 338 94 A19 19 0 1 1 312 62 Z", fill: "#fed7aa", opacity: "0.28" }
                    g { fill: "#fde68a",
                        circle { cx: "268", cy: "54", r: "1.4", opacity: "0.45" }
                        circle { cx: "352", cy: "118", r: "1.2", opacity: "0.35" }
                        circle { cx: "284", cy: "126", r: "1.1", opacity: "0.30" }
                        path { d: "M250 86 l1.4 3.4 3.4 1.4-3.4 1.4-1.4 3.4-1.4-3.4-3.4-1.4 3.4-1.4Z", opacity: "0.38" }
                    }
                    rect { x: "210", y: "150", width: "170", height: "1.2", rx: "1", fill: "{band_url}" }
                    rect { x: "242", y: "164", width: "138", height: "1.2", rx: "1", fill: "{band_url}", opacity: "0.72" }
                    rect { x: "276", y: "178", width: "104", height: "1.2", rx: "1", fill: "{band_url}", opacity: "0.48" }
                }
            }
        }

        // A3-2: Pure 4-Point Starlight Glints (no squares, no disco ball)
        "friday_night" => {
            let sbase = format!("ms-{p}-fri-base");
            let sbase_url = format!("url(#{sbase})");
            let vb = if is_square {
                "216 0 184 184"
            } else {
                "0 0 400 184"
            };
            let par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid slice"
            };
            let bg_cx = if is_square { "50%" } else { "84%" };
            let bg_cy = if is_square { "50%" } else { "32%" };
            let bg_x = if is_square { "216" } else { "0" };
            let bg_w = if is_square { "184" } else { "400" };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{sbase}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#f472f4", stop_opacity: "0.30" }
                            stop { offset: "52%", stop_color: "#38bdf8", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { x: "{bg_x}", y: "0", width: "{bg_w}", height: "184", fill: "{sbase_url}" }
                    path { d: "M318 76 l2.8 8.2 8.2 2.8-8.2 2.8-2.8 8.2-2.8-8.2-8.2-2.8 8.2-2.8Z", fill: "#f5d0fe", opacity: "0.62" }
                    path { d: "M276 112 l1.8 5.2 5.2 1.8-5.2 1.8-1.8 5.2-1.8-5.2-5.2-1.8 5.2-1.8Z", fill: "#33ffb0", opacity: "0.46" }
                    path { d: "M352 124 l1.6 4.4 4.4 1.6-4.4 1.6-1.6 4.4-1.6-4.4-4.4-1.6 4.4-1.6Z", fill: "#f472f4", opacity: "0.52" }
                    path { d: "M286 58 l1.1 3.0 3.0 1.1-3.0 1.1-1.1 3.0-1.1-3.0-3.0-1.1 3.0-1.1Z", fill: "#7dd3fc", opacity: "0.44" }
                    circle { cx: "338", cy: "60", r: "1.4", fill: "#ffffff", opacity: "0.45" }
                    circle { cx: "308", cy: "142", r: "1.3", fill: "#f5d0fe", opacity: "0.38" }
                    circle { cx: "252", cy: "86", r: "1.2", fill: "#f472f4", opacity: "0.34" }
                }
            }
        }

        "forgotten_gems" => {
            let fgg = format!("ms-{p}-fg-rg");
            let fgg_url = format!("url(#{fgg})");
            let bg_cx = if is_square { "50%" } else { "84%" };
            let bg_cy = if is_square { "50%" } else { "32%" };
            let motif_vb = if is_square {
                "126 -10 192 192"
            } else {
                "0 0 260 260"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{fgg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "64%",
                            stop { offset: "0%", stop_color: "#ffd166", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#ffd166", stop_opacity: "0" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{fgg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "none", stroke: "#ffd166",
                        circle { cx: "222", cy: "86", r: "24", stroke_opacity: "0.26", stroke_width: "1.2" }
                        circle { cx: "222", cy: "86", r: "40", stroke_opacity: "0.20", stroke_width: "1" }
                        circle { cx: "222", cy: "86", r: "56", stroke_opacity: "0.16", stroke_width: "1" }
                        circle { cx: "222", cy: "86", r: "72", stroke_opacity: "0.12", stroke_width: "0.9" }
                        circle { cx: "222", cy: "86", r: "88", stroke_opacity: "0.08", stroke_width: "0.9" }
                        circle { cx: "222", cy: "86", r: "10", fill: "#ffd166", fill_opacity: "0.22", stroke_opacity: "0.35" }
                        circle { cx: "222", cy: "86", r: "2.8", fill: "#1c1028", stroke: "none" }
                    }
                }
            }
        }

        "fresh_arrivals" => {
            let fag = format!("ms-{p}-fa-rg");
            let fag_url = format!("url(#{fag})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "32%" };
            let motif_vb = if is_square {
                "107 17 144 144"
            } else {
                "0 0 260 260"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{fag}", cx: "{bg_cx}", cy: "{bg_cy}", r: "64%",
                            stop { offset: "0%", stop_color: "#00ff9d", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#00ff9d", stop_opacity: "0" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{fag_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "#33ffb0", opacity: "0.28",
                        rect { x: "132", y: "78", width: "4", height: "22", rx: "2" }
                        rect { x: "142", y: "66", width: "4", height: "46", rx: "2" }
                        rect { x: "152", y: "82", width: "4", height: "14", rx: "2" }
                        rect { x: "162", y: "56", width: "4", height: "66", rx: "2" }
                        rect { x: "172", y: "70", width: "4", height: "38", rx: "2" }
                        rect { x: "182", y: "52", width: "4", height: "74", rx: "2" }
                        rect { x: "192", y: "68", width: "4", height: "42", rx: "2" }
                        rect { x: "202", y: "60", width: "4", height: "58", rx: "2" }
                        rect { x: "212", y: "74", width: "4", height: "30", rx: "2" }
                        rect { x: "222", y: "80", width: "4", height: "18", rx: "2" }
                    }
                }
            }
        }

        "decade_80s" => {
            let g80 = format!("ms-{p}-d80-lg");
            let g80_url = format!("url(#{g80})");
            let scan_par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid meet"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{g80}", x1: "0", y1: "0", x2: "1", y2: "1",
                            stop { offset: "0%", stop_color: "#ff00ff", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#22d3ee", stop_opacity: "0.16" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{g80_url}" }
                }
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "{scan_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { stroke: "#22d3ee", stroke_opacity: "0.22", stroke_width: "1",
                        line { x1: "0", y1: "196", x2: "260", y2: "196" }
                        line { x1: "0", y1: "216", x2: "260", y2: "216" }
                        line { x1: "0", y1: "238", x2: "260", y2: "238" }
                    }
                }
                if is_square {
                    svg {
                        view_box: "0 0 260 260",
                        preserve_aspect_ratio: "xMidYMid meet",
                        class: "absolute inset-0 w-full h-full pointer-events-none select-none",
                        "aria-hidden": "true",
                        text {
                            x: "130",
                            y: "130",
                            text_anchor: "middle",
                            dominant_baseline: "central",
                            fill: "rgba(244,114,244,0.22)",
                            font_size: "92",
                            font_weight: "700",
                            letter_spacing: "-4",
                            style: "font-family:var(--beet-font-display);font-variant-numeric:lining-nums tabular-nums;",
                            "80s"
                        }
                    }
                } else {
                    div {
                        "aria-hidden": "true",
                        style: "position:absolute;right:12px;top:56px;font-family:var(--beet-font-display);font-weight:700;font-size:68px;line-height:1;letter-spacing:-0.045em;font-variant-numeric:lining-nums tabular-nums;pointer-events:none;user-select:none;color:rgba(244,114,244,0.20);",
                        "80s"
                    }
                }
            }
        }

        "decade_90s" => {
            let dots = format!("ms-{p}-d90-dots");
            let dots_url = format!("url(#{dots})");
            let (rx, ry, rw, rh) = if is_square {
                ("30", "30", "200", "200")
            } else {
                ("96", "0", "164", "156")
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        pattern { id: "{dots}", width: "11", height: "11", pattern_units: "userSpaceOnUse",
                            circle { cx: "4", cy: "4", r: "1.15", fill: "#fda4af", fill_opacity: "0.16" }
                        }
                    }
                    rect { x: "{rx}", y: "{ry}", width: "{rw}", height: "{rh}", fill: "{dots_url}" }
                    if is_square {
                        text {
                            x: "130",
                            y: "130",
                            text_anchor: "middle",
                            dominant_baseline: "central",
                            fill: "rgba(253,164,175,0.22)",
                            font_size: "92",
                            font_weight: "700",
                            letter_spacing: "-4",
                            style: "font-family:var(--beet-font-display);font-variant-numeric:lining-nums tabular-nums;",
                            "90s"
                        }
                    }
                }
                if !is_square {
                    div {
                        "aria-hidden": "true",
                        style: "position:absolute;right:12px;top:56px;font-family:var(--beet-font-display);font-weight:700;font-size:68px;line-height:1;letter-spacing:-0.045em;font-variant-numeric:lining-nums tabular-nums;pointer-events:none;user-select:none;color:rgba(253,164,175,0.20);",
                        "90s"
                    }
                }
            }
        }

        "decade_2000s" => {
            let g00 = format!("ms-{p}-d00-lg");
            let g00_url = format!("url(#{g00})");
            let prism_par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid meet"
            };
            let prism_points = if is_square {
                "0,0 260,0 260,260"
            } else {
                "88,0 260,0 260,172"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "{prism_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{g00}", x1: "0", y1: "0", x2: "1", y2: "1",
                            stop { offset: "0%", stop_color: "#38bdf8", stop_opacity: "0.24" }
                            stop { offset: "52%", stop_color: "#c084fc", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    polygon { points: "{prism_points}", fill: "{g00_url}" }
                }
                if is_square {
                    svg {
                        view_box: "0 0 260 260",
                        preserve_aspect_ratio: "xMidYMid meet",
                        class: "absolute inset-0 w-full h-full pointer-events-none select-none",
                        "aria-hidden": "true",
                        text {
                            x: "130",
                            y: "130",
                            text_anchor: "middle",
                            dominant_baseline: "central",
                            fill: "rgba(125,211,252,0.22)",
                            font_size: "92",
                            font_weight: "700",
                            letter_spacing: "-4",
                            style: "font-family:var(--beet-font-display);font-variant-numeric:lining-nums tabular-nums;",
                            "00s"
                        }
                    }
                } else {
                    div {
                        "aria-hidden": "true",
                        style: "position:absolute;right:12px;top:56px;font-family:var(--beet-font-display);font-weight:700;font-size:68px;line-height:1;letter-spacing:-0.045em;font-variant-numeric:lining-nums tabular-nums;pointer-events:none;user-select:none;color:rgba(125,211,252,0.20);",
                        "00s"
                    }
                }
            }
        }

        // --- Additional Time-of-Day & Activity Moments ---
        "morning" => {
            let mg = format!("ms-{p}-morn-rg");
            let sun = format!("ms-{p}-morn-sun");
            let bar = format!("ms-{p}-morn-bar");
            let mg_url = format!("url(#{mg})");
            let sun_url = format!("url(#{sun})");
            let bar_url = format!("url(#{bar})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "62%" };
            let motif_vb = if is_square {
                "52 14 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{mg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#fb923c", stop_opacity: "0.28" }
                            stop { offset: "48%", stop_color: "#fda4af", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{mg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{sun}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#fde68a", stop_opacity: "0.38" }
                            stop { offset: "100%", stop_color: "#fda4af", stop_opacity: "0.08" }
                        }
                        linearGradient { id: "{bar}", x1: "0", y1: "0", x2: "1", y2: "0",
                            stop { offset: "0%", stop_color: "#fda4af", stop_opacity: "0" }
                            stop { offset: "50%", stop_color: "#fed7aa", stop_opacity: "0.46" }
                            stop { offset: "100%", stop_color: "#fda4af", stop_opacity: "0.08" }
                        }
                    }
                    path { d: "M110 114 A42 42 0 0 1 194 114 Z", fill: "{sun_url}" }
                    path {
                        d: "M96 114 A56 56 0 0 1 208 114",
                        fill: "none",
                        stroke: "#fda4af",
                        stroke_opacity: "0.24",
                        stroke_width: "1",
                    }
                    rect { x: "42", y: "114", width: "178", height: "1.2", rx: "0.6", fill: "{bar_url}" }
                    rect { x: "86", y: "128", width: "130", height: "1.1", rx: "0.5", fill: "{bar_url}", opacity: "0.78" }
                    rect { x: "112", y: "142", width: "92", height: "1.0", rx: "0.5", fill: "{bar_url}", opacity: "0.52" }
                    rect { x: "134", y: "156", width: "54", height: "0.9", rx: "0.5", fill: "{bar_url}", opacity: "0.32" }
                }
            }
        }

        "focus" => {
            let fg = format!("ms-{p}-focus-rg");
            let fg_url = format!("url(#{fg})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = "50%";
            let motif_vb = if is_square {
                "50 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{fg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "56%",
                            stop { offset: "0%", stop_color: "#2dd4bf", stop_opacity: "0.24" }
                            stop { offset: "55%", stop_color: "#38bdf8", stop_opacity: "0.08" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{fg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "#5eead4", opacity: "0.18",
                        circle { cx: "102", cy: "52", r: "1.1" }
                        circle { cx: "126", cy: "52", r: "1.1" }
                        circle { cx: "174", cy: "52", r: "1.1" }
                        circle { cx: "198", cy: "52", r: "1.1" }
                        circle { cx: "102", cy: "76", r: "1.1" }
                        circle { cx: "198", cy: "76", r: "1.1" }
                        circle { cx: "102", cy: "124", r: "1.1" }
                        circle { cx: "198", cy: "124", r: "1.1" }
                        circle { cx: "102", cy: "148", r: "1.1" }
                        circle { cx: "126", cy: "148", r: "1.1" }
                        circle { cx: "174", cy: "148", r: "1.1" }
                        circle { cx: "198", cy: "148", r: "1.1" }
                    }
                    g { fill: "none", stroke: "#5eead4",
                        circle { cx: "150", cy: "100", r: "48", stroke_opacity: "0.22", stroke_width: "1" }
                        circle { cx: "150", cy: "100", r: "26", stroke_opacity: "0.36", stroke_width: "1.1" }
                        line { x1: "150", y1: "38", x2: "150", y2: "46", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "150", y1: "154", x2: "150", y2: "162", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "88", y1: "100", x2: "96", y2: "100", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "204", y1: "100", x2: "212", y2: "100", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                    }
                    circle { cx: "150", cy: "100", r: "4.2", fill: "#5eead4", opacity: "0.74" }
                }
            }
        }

        // Warm candlelight vertical glow pillars & subtle table reflection hairline
        "dinner_groove" => {
            let dg = format!("ms-{p}-din-rg");
            let col = format!("ms-{p}-din-col");
            let col_warm = format!("ms-{p}-din-colw");
            let dg_url = format!("url(#{dg})");
            let col_url = format!("url(#{col})");
            let col_warm_url = format!("url(#{col_warm})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "58%" };
            let motif_vb = if is_square {
                "54 2 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{dg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#f59e0b", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#fb7185", stop_opacity: "0.11" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{dg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{col}", x1: "0", y1: "1", x2: "0", y2: "0",
                            stop { offset: "0%", stop_color: "#f59e0b", stop_opacity: "0.02" }
                            stop { offset: "26%", stop_color: "#fbbf24", stop_opacity: "0.28" }
                            stop { offset: "72%", stop_color: "#fda4af", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#fda4af", stop_opacity: "0" }
                        }
                        linearGradient { id: "{col_warm}", x1: "0", y1: "1", x2: "0", y2: "0",
                            stop { offset: "0%", stop_color: "#fb923c", stop_opacity: "0.04" }
                            stop { offset: "30%", stop_color: "#fde68a", stop_opacity: "0.36" }
                            stop { offset: "75%", stop_color: "#fbbf24", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#fbbf24", stop_opacity: "0" }
                        }
                    }
                    rect { x: "108", y: "88", width: "10", height: "66", rx: "5", fill: "{col_url}" }
                    rect { x: "128", y: "62", width: "12", height: "92", rx: "6", fill: "{col_warm_url}" }
                    rect { x: "150", y: "48", width: "14", height: "106", rx: "7", fill: "{col_warm_url}" }
                    rect { x: "174", y: "72", width: "11", height: "82", rx: "5.5", fill: "{col_url}" }
                    rect { x: "194", y: "98", width: "9", height: "56", rx: "4.5", fill: "{col_url}", opacity: "0.75" }
                    circle { cx: "134", cy: "78", r: "2.0", fill: "#fef3c7", opacity: "0.62" }
                    circle { cx: "157", cy: "64", r: "2.4", fill: "#fef3c7", opacity: "0.76" }
                    circle { cx: "179.5", cy: "86", r: "1.6", fill: "#fde68a", opacity: "0.55" }
                    line { x1: "86", y1: "156", x2: "218", y2: "156", stroke: "#fbbf24", stroke_opacity: "0.22", stroke_width: "1", stroke_linecap: "round" }
                }
            }
        }

        // Nocturnal frequency: sleek after-hours sine ribbon and sparse starlight pinpoints
        "late_night" => {
            let sky = format!("ms-{p}-ln-sky");
            let wave = format!("ms-{p}-ln-wave");
            let sky_url = format!("url(#{sky})");
            let wave_url = format!("url(#{wave})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let motif_vb = if is_square {
                "36 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{sky}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#a855f7", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#38bdf8", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{sky_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{wave}", x1: "0", y1: "0", x2: "1", y2: "0",
                            stop { offset: "0%", stop_color: "#c084fc", stop_opacity: "0" }
                            stop { offset: "30%", stop_color: "#d8b4fe", stop_opacity: "0.68" }
                            stop { offset: "76%", stop_color: "#7dd3fc", stop_opacity: "0.58" }
                            stop { offset: "100%", stop_color: "#38bdf8", stop_opacity: "0.14" }
                        }
                    }
                    line { x1: "48", y1: "106", x2: "226", y2: "106", stroke: "#d8b4fe", stroke_opacity: "0.12", stroke_width: "0.9" }
                    path {
                        d: "M24 106 C64 62, 108 148, 152 94 C182 58, 208 82, 232 98",
                        fill: "none",
                        stroke: "#c084fc",
                        stroke_width: "8",
                        stroke_linecap: "round",
                        opacity: "0.12",
                    }
                    path {
                        d: "M24 106 C64 62, 108 148, 152 94 C182 58, 208 82, 232 98",
                        fill: "none",
                        stroke: "{wave_url}",
                        stroke_width: "1.6",
                        stroke_linecap: "round",
                    }
                    path {
                        d: "M38 118 C80 86, 122 152, 168 112 C196 86, 214 96, 232 108",
                        fill: "none",
                        stroke: "{wave_url}",
                        stroke_width: "1.0",
                        stroke_linecap: "round",
                        opacity: "0.42",
                    }
                    circle { cx: "116", cy: "56", r: "1.4", fill: "#e9d5ff", opacity: "0.48" }
                    circle { cx: "176", cy: "46", r: "1.8", fill: "#bae6fd", opacity: "0.54" }
                    circle { cx: "204", cy: "138", r: "1.3", fill: "#d8b4fe", opacity: "0.38" }
                }
            }
        }

        // Slow sunlit slats pouring diagonally across a warm studio room
        "sunday_morning" => {
            let smg = format!("ms-{p}-sunm-rg");
            let slat = format!("ms-{p}-sunm-slat");
            let smg_url = format!("url(#{smg})");
            let slat_url = format!("url(#{slat})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "38%" };
            let motif_vb = if is_square {
                "56 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{smg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#f59e0b", stop_opacity: "0.26" }
                            stop { offset: "55%", stop_color: "#fed7aa", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{smg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{slat}", x1: "1", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#fef3c7", stop_opacity: "0.34" }
                            stop { offset: "55%", stop_color: "#fdba74", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#fdba74", stop_opacity: "0" }
                        }
                    }
                    g { fill: "{slat_url}",
                        polygon { points: "152,0 178,0 82,200 56,200", opacity: "0.42" }
                        polygon { points: "186,0 208,0 112,200 90,200", opacity: "0.68" }
                        polygon { points: "216,0 232,0 140,200 124,200", opacity: "0.52" }
                        polygon { points: "252,0 270,0 174,200 156,200", opacity: "0.34" }
                    }
                    circle { cx: "142", cy: "72", r: "1.8", fill: "#fef3c7", opacity: "0.56" }
                    circle { cx: "174", cy: "108", r: "1.4", fill: "#fed7aa", opacity: "0.46" }
                    circle { cx: "122", cy: "132", r: "1.2", fill: "#fde68a", opacity: "0.38" }
                }
            }
        }

        // --- Rolling Discovery Mixes ---
        "conservative" | "comfort" => {
            let cg = format!("ms-{p}-cons-rg");
            let cg_url = format!("url(#{cg})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "34%" };
            let motif_vb = if is_square {
                "104 4 180 180"
            } else {
                "0 0 260 260"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{cg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "62%",
                            stop { offset: "0%", stop_color: "#33ffb0", stop_opacity: "0.24" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{cg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    circle { cx: "194", cy: "94", r: "26", fill: "none", stroke: "#33ffb0", stroke_opacity: "0.18", stroke_width: "1" }
                    g { fill: "none", stroke: "#33ffb0", stroke_linecap: "round",
                        path { d: "M96 86 Q146 60 196 86 T296 86", stroke_opacity: "0.34", stroke_width: "1.3" }
                        path { d: "M84 102 Q140 76 196 102 T308 102", stroke_opacity: "0.24", stroke_width: "1.1" }
                        path { d: "M108 118 Q158 94 208 118 T308 118", stroke_opacity: "0.15", stroke_width: "1" }
                    }
                    circle { cx: "194", cy: "94", r: "3.5", fill: "#33ffb0", opacity: "0.68" }
                }
            }
        }

        "balanced" | "weekly_radar" => {
            let bg = format!("ms-{p}-bal-rg");
            let bg_url = format!("url(#{bg})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "34%" };
            let motif_vb = if is_square {
                "124 14 160 160"
            } else {
                "0 0 260 260"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{bg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "62%",
                            stop { offset: "0%", stop_color: "#f472f4", stop_opacity: "0.24" }
                            stop { offset: "55%", stop_color: "#33ffb0", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{bg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    path { d: "M204 94 L242 68 A46 46 0 0 1 248 106 Z", fill: "#33ffb0", opacity: "0.08" }
                    g { fill: "none", stroke: "#f472f4",
                        circle { cx: "204", cy: "94", r: "22", stroke_opacity: "0.30", stroke_width: "1.1" }
                        circle { cx: "204", cy: "94", r: "42", stroke_opacity: "0.20", stroke_width: "1", stroke_dasharray: "18 10" }
                        circle { cx: "204", cy: "94", r: "64", stroke_opacity: "0.13", stroke_width: "0.9" }
                    }
                    line { x1: "204", y1: "94", x2: "242", y2: "68", stroke: "#33ffb0", stroke_opacity: "0.46", stroke_width: "1.2", stroke_linecap: "round" }
                    circle { cx: "204", cy: "94", r: "3.2", fill: "#33ffb0", opacity: "0.70" }
                    circle { cx: "234", cy: "74", r: "2.0", fill: "#f472f4", opacity: "0.58" }
                }
            }
        }

        "adventurous" | "deep_cuts" => {
            let ag = format!("ms-{p}-adv-rg");
            let ag_url = format!("url(#{ag})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "34%" };
            let motif_vb = if is_square {
                "122 14 160 160"
            } else {
                "0 0 260 260"
            };
            rsx! {
                svg {
                    view_box: "0 0 260 260",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{ag}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#e879f9", stop_opacity: "0.26" }
                            stop { offset: "55%", stop_color: "#6366f1", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "260", height: "260", fill: "{ag_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "none", stroke: "#f0abfc",
                        circle { cx: "202", cy: "94", r: "48", stroke_opacity: "0.20", stroke_width: "1", stroke_dasharray: "6 6" }
                        circle { cx: "202", cy: "94", r: "28", stroke_opacity: "0.28", stroke_width: "1" }
                        line { x1: "202", y1: "38", x2: "202", y2: "44", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "202", y1: "144", x2: "202", y2: "150", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "146", y1: "94", x2: "152", y2: "94", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                        line { x1: "252", y1: "94", x2: "258", y2: "94", stroke_opacity: "0.34", stroke_width: "1", stroke_linecap: "round" }
                    }
                    path {
                        d: "M202 64 Q204 92 232 94 Q204 96 202 124 Q200 96 172 94 Q200 92 202 64 Z",
                        fill: "#f0abfc",
                        opacity: "0.42",
                    }
                }
            }
        }

        // --- Seasonal Mixes ---
        // Minimalist anamorphic winter starlight & soft warm holiday bokeh spheres
        "winter_holiday" | "noel" | "christmas" => {
            let wh = format!("ms-{p}-wh-rg");
            let bokeh = format!("ms-{p}-wh-bk");
            let vbeam = format!("ms-{p}-wh-vb");
            let hbeam = format!("ms-{p}-wh-hb");
            let wh_url = format!("url(#{wh})");
            let bokeh_url = format!("url(#{bokeh})");
            let vbeam_url = format!("url(#{vbeam})");
            let hbeam_url = format!("url(#{hbeam})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "44%" };
            let motif_vb = if is_square {
                "56 -18 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{wh}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#ffd166", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#34d399", stop_opacity: "0.11" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{wh_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{bokeh}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#fef08a", stop_opacity: "0.34" }
                            stop { offset: "60%", stop_color: "#ffd166", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#ffd166", stop_opacity: "0" }
                        }
                        linearGradient { id: "{vbeam}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#fef08a", stop_opacity: "0" }
                            stop { offset: "50%", stop_color: "#fffbeb", stop_opacity: "0.85" }
                            stop { offset: "100%", stop_color: "#fef08a", stop_opacity: "0" }
                        }
                        linearGradient { id: "{hbeam}", x1: "0", y1: "0", x2: "1", y2: "0",
                            stop { offset: "0%", stop_color: "#fef08a", stop_opacity: "0" }
                            stop { offset: "50%", stop_color: "#fffbeb", stop_opacity: "0.85" }
                            stop { offset: "100%", stop_color: "#fef08a", stop_opacity: "0" }
                        }
                    }
                    circle { cx: "110", cy: "126", r: "22", fill: "{bokeh_url}", opacity: "0.62" }
                    circle { cx: "194", cy: "118", r: "15", fill: "{bokeh_url}", opacity: "0.52" }
                    circle { cx: "156", cy: "82", r: "34", fill: "{bokeh_url}", opacity: "0.85" }
                    rect { x: "155.3", y: "26", width: "1.4", height: "112", rx: "0.7", fill: "{vbeam_url}" }
                    rect { x: "106", y: "81.3", width: "100", height: "1.4", rx: "0.7", fill: "{hbeam_url}" }
                    line { x1: "136", y1: "62", x2: "176", y2: "102", stroke: "#fef08a", stroke_opacity: "0.24", stroke_width: "0.9", stroke_linecap: "round" }
                    line { x1: "176", y1: "62", x2: "136", y2: "102", stroke: "#fef08a", stroke_opacity: "0.24", stroke_width: "0.9", stroke_linecap: "round" }
                    circle { cx: "156", cy: "82", r: "3.2", fill: "#fffbeb", opacity: "0.94" }
                    circle { cx: "102", cy: "54", r: "1.5", fill: "#6ee7b7", opacity: "0.52" }
                    circle { cx: "204", cy: "140", r: "1.6", fill: "#ffd166", opacity: "0.54" }
                }
            }
        }

        // Cascading weeping-willow fireworks & festive midnight shimmer
        "new_years_eve" | "nye" => {
            let nye = format!("ms-{p}-nye-rg");
            let hg = format!("ms-{p}-nye-hg");
            let c1 = format!("ms-{p}-nye-c1");
            let c2 = format!("ms-{p}-nye-c2");
            let nye_url = format!("url(#{nye})");
            let hg_url = format!("url(#{hg})");
            let c1_url = format!("url(#{c1})");
            let c2_url = format!("url(#{c2})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "48%" } else { "46%" };
            let motif_vb = if is_square {
                "48 0 200 200"
            } else {
                "0 0 240 200"
            };
            let gold_rays = build_static_willow_rays(168.0, 76.0, 14, 48.0, 16.0);
            let magenta_rays = build_static_willow_rays(114.0, 122.0, 10, 30.0, 11.0);
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{nye}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#fde047", stop_opacity: "0.28" }
                            stop { offset: "48%", stop_color: "#f472f4", stop_opacity: "0.13" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                        linearGradient { id: "{hg}", x1: "0", y1: "145", x2: "0", y2: "200", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#f472f4", stop_opacity: "0" }
                            stop { offset: "100%", stop_color: "#fde047", stop_opacity: "0.10" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{nye_url}" }
                    rect { x: "0", y: "145", width: "400", height: "55", fill: "{hg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{c1}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#fffbeb", stop_opacity: "0.26" }
                            stop { offset: "45%", stop_color: "#fde047", stop_opacity: "0.16" }
                            stop { offset: "100%", stop_color: "#fde047", stop_opacity: "0" }
                        }
                        radialGradient { id: "{c2}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#fffbeb", stop_opacity: "0.26" }
                            stop { offset: "45%", stop_color: "#f472f4", stop_opacity: "0.16" }
                            stop { offset: "100%", stop_color: "#f472f4", stop_opacity: "0" }
                        }
                    }
                    circle { cx: "168", cy: "76", r: "37", fill: "{c1_url}" }
                    g { fill: "none", stroke_linecap: "round",
                        for ray in &gold_rays {
                            path { d: "{ray.full_path}", stroke: "#fde047", stroke_opacity: "0.42", stroke_width: "{ray.stroke_w}" }
                            path { d: "{ray.tip_path}", stroke: "#fffbeb", stroke_opacity: "0.74", stroke_width: "{ray.stroke_w}" }
                        }
                    }
                    g { fill: "#fffbeb", opacity: "0.78",
                        for ray in &gold_rays {
                            circle { cx: "{ray.tip_x}", cy: "{ray.tip_y}", r: "{ray.tip_r}" }
                        }
                    }
                    circle { cx: "114", cy: "122", r: "23", fill: "{c2_url}" }
                    g { fill: "none", stroke_linecap: "round",
                        for ray in &magenta_rays {
                            path { d: "{ray.full_path}", stroke: "#f472f4", stroke_opacity: "0.42", stroke_width: "{ray.stroke_w}" }
                            path { d: "{ray.tip_path}", stroke: "#fef08a", stroke_opacity: "0.74", stroke_width: "{ray.stroke_w}" }
                        }
                    }
                    g { fill: "#fffbeb", opacity: "0.78",
                        for ray in &magenta_rays {
                            circle { cx: "{ray.tip_x}", cy: "{ray.tip_y}", r: "{ray.tip_r}" }
                        }
                    }
                }
            }
        }

        // Nordic alpine dusk ridges & warm hearth lantern (left-fading ridges, zero vertical seam)
        "cozy_winter" => {
            let cw = format!("ms-{p}-cw-rg");
            let orb = format!("ms-{p}-cw-orb");
            let r1f = format!("ms-{p}-cw-r1f");
            let r1s = format!("ms-{p}-cw-r1s");
            let r2f = format!("ms-{p}-cw-r2f");
            let r2s = format!("ms-{p}-cw-r2s");
            let cw_url = format!("url(#{cw})");
            let orb_url = format!("url(#{orb})");
            let r1f_url = format!("url(#{r1f})");
            let r1s_url = format!("url(#{r1s})");
            let r2f_url = format!("url(#{r2f})");
            let r2s_url = format!("url(#{r2s})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "54%" } else { "62%" };
            let motif_vb = if is_square {
                "46 0 200 200"
            } else {
                "0 0 240 200"
            };
            let cw_par = if is_square {
                "xMidYMid slice"
            } else {
                "xMaxYMid meet"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{cw}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#fb923c", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#93c5fd", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{cw_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{cw_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{orb}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#feebc8", stop_opacity: "0.46" }
                            stop { offset: "45%", stop_color: "#fb923c", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#fb923c", stop_opacity: "0" }
                        }
                        linearGradient { id: "{r1f}", x1: "36", y1: "140", x2: "186", y2: "120", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#fdba74", stop_opacity: "0" }
                            stop { offset: "42%", stop_color: "#fdba74", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#fdba74", stop_opacity: "0.16" }
                        }
                        linearGradient { id: "{r1s}", x1: "36", y1: "0", x2: "150", y2: "0", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#fed7aa", stop_opacity: "0" }
                            stop { offset: "55%", stop_color: "#fed7aa", stop_opacity: "0.34" }
                            stop { offset: "100%", stop_color: "#fed7aa", stop_opacity: "0.36" }
                        }
                        linearGradient { id: "{r2f}", x1: "30", y1: "0", x2: "132", y2: "0", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#140c24", stop_opacity: "0" }
                            stop { offset: "55%", stop_color: "#160e28", stop_opacity: "0.62" }
                            stop { offset: "100%", stop_color: "#120a22", stop_opacity: "0.82" }
                        }
                        linearGradient { id: "{r2s}", x1: "30", y1: "0", x2: "136", y2: "0", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#bae6fd", stop_opacity: "0" }
                            stop { offset: "60%", stop_color: "#bae6fd", stop_opacity: "0.28" }
                            stop { offset: "100%", stop_color: "#bae6fd", stop_opacity: "0.30" }
                        }
                    }
                    circle { cx: "158", cy: "116", r: "38", fill: "{orb_url}" }
                    path {
                        d: "M36 200 L36 142 C88 118 132 142 178 116 C204 102 222 112 246 126 L246 200 Z",
                        fill: "{r1f_url}",
                    }
                    path {
                        d: "M36 142 C88 118 132 142 178 116 C204 102 222 112 246 126",
                        fill: "none",
                        stroke: "{r1s_url}",
                        stroke_width: "1.1",
                    }
                    path {
                        d: "M30 200 L30 164 C92 144 140 134 184 152 C210 162 228 154 246 148 L246 200 Z",
                        fill: "{r2f_url}",
                    }
                    path {
                        d: "M30 164 C92 144 140 134 184 152 C210 162 228 154 246 148",
                        fill: "none",
                        stroke: "{r2s_url}",
                        stroke_width: "1.0",
                    }
                    g { fill: "#e0f2fe", opacity: "0.42",
                        circle { cx: "108", cy: "46", r: "1.4" }
                        circle { cx: "156", cy: "34", r: "1.7" }
                        circle { cx: "198", cy: "54", r: "1.3" }
                        circle { cx: "132", cy: "74", r: "1.1" }
                    }
                }
            }
        }

        // Imperial moon-gate & burnished gold disc
        "lunar_new_year" => {
            let lny = format!("ms-{p}-lny-rg");
            let disc = format!("ms-{p}-lny-disc");
            let lny_url = format!("url(#{lny})");
            let disc_url = format!("url(#{disc})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = "50%";
            let motif_vb = if is_square {
                "54 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{lny}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#fb7185", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#fbbf24", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{lny_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{disc}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#fde68a", stop_opacity: "0.42" }
                            stop { offset: "72%", stop_color: "#fbbf24", stop_opacity: "0.16" }
                            stop { offset: "100%", stop_color: "#fb7185", stop_opacity: "0.04" }
                        }
                    }
                    circle { cx: "154", cy: "100", r: "34", fill: "{disc_url}" }
                    circle { cx: "154", cy: "100", r: "48", fill: "none", stroke: "#fbbf24", stroke_opacity: "0.38", stroke_width: "1.2" }
                    path { d: "M108 56 A64 64 0 0 0 108 144", fill: "none", stroke: "#fbbf24", stroke_opacity: "0.22", stroke_width: "1", stroke_linecap: "round" }
                    path { d: "M200 56 A64 64 0 0 1 200 144", fill: "none", stroke: "#fbbf24", stroke_opacity: "0.22", stroke_width: "1", stroke_linecap: "round" }
                    line { x1: "154", y1: "22", x2: "154", y2: "42", stroke: "#fbbf24", stroke_opacity: "0.38", stroke_width: "1.1", stroke_linecap: "round" }
                    line { x1: "154", y1: "158", x2: "154", y2: "178", stroke: "#fda4af", stroke_opacity: "0.42", stroke_width: "1.1", stroke_linecap: "round" }
                    circle { cx: "154", cy: "178", r: "2.0", fill: "#fda4af", opacity: "0.68" }
                }
            }
        }

        // Interlocking rose-gold & lavender twin orbits with luminous central vesica lens
        "valentines" => {
            let val = format!("ms-{p}-val-rg");
            let lens = format!("ms-{p}-val-lens");
            let val_url = format!("url(#{val})");
            let lens_url = format!("url(#{lens})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = "50%";
            let motif_vb = if is_square {
                "54 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{val}", cx: "{bg_cx}", cy: "{bg_cy}", r: "56%",
                            stop { offset: "0%", stop_color: "#f472b6", stop_opacity: "0.26" }
                            stop { offset: "54%", stop_color: "#c084fc", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{val_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{lens}", cx: "50%", cy: "50%", r: "54%",
                            stop { offset: "0%", stop_color: "#fbcfe8", stop_opacity: "0.34" }
                            stop { offset: "55%", stop_color: "#f472b6", stop_opacity: "0.18" }
                            stop { offset: "100%", stop_color: "#c084fc", stop_opacity: "0.04" }
                        }
                    }
                    path {
                        d: "M154 66.53 A38 38 0 0 1 154 133.47 A38 38 0 0 1 154 66.53 Z",
                        fill: "{lens_url}",
                    }
                    circle { cx: "136", cy: "100", r: "38", fill: "none", stroke: "#f472b6", stroke_opacity: "0.42", stroke_width: "1.15" }
                    circle { cx: "172", cy: "100", r: "38", fill: "none", stroke: "#d8b4fe", stroke_opacity: "0.38", stroke_width: "1.15" }
                    circle { cx: "154", cy: "100", r: "58", fill: "none", stroke: "#fde68a", stroke_opacity: "0.14", stroke_width: "0.85" }
                    circle { cx: "159.62", cy: "70.23", r: "2.4", fill: "#fbcfe8", opacity: "0.88" }
                    circle { cx: "148.38", cy: "129.77", r: "2.2", fill: "#e9d5ff", opacity: "0.84" }
                }
            }
        }

        // Syncopated prism cadence ribbons & crisp geometric diamonds
        "carnival" => {
            let crn = format!("ms-{p}-crn-rg");
            let crn_url = format!("url(#{crn})");
            let bg_cx = if is_square { "50%" } else { "80%" };
            let bg_cy = if is_square { "50%" } else { "46%" };
            let motif_vb = if is_square {
                "46 10 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{crn}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#fde047", stop_opacity: "0.24" }
                            stop { offset: "48%", stop_color: "#33ffb0", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{crn_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "none", stroke_linecap: "round",
                        path { d: "M48 154 C98 102, 152 128, 226 48", stroke: "#fde047", stroke_opacity: "0.44", stroke_width: "1.5" }
                        path { d: "M62 168 C112 118, 166 142, 232 68", stroke: "#33ffb0", stroke_opacity: "0.36", stroke_width: "1.3" }
                        path { d: "M78 180 C126 134, 178 156, 234 90", stroke: "#f472f4", stroke_opacity: "0.28", stroke_width: "1.1" }
                    }
                    polygon { points: "142,56 149,64 142,72 135,64", fill: "#fde047", opacity: "0.56" }
                    polygon { points: "106,96 111,102 106,108 101,102", fill: "#f472f4", opacity: "0.52" }
                    polygon { points: "192,126 198,133 192,140 186,133", fill: "#33ffb0", opacity: "0.50" }
                }
            }
        }

        // Minimalist symmetric geometric triquetra
        "celtic_spring" => {
            let cs = format!("ms-{p}-celt-rg");
            let cs_url = format!("url(#{cs})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = "50%";
            let motif_vb = if is_square {
                "54 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{cs}", cx: "{bg_cx}", cy: "{bg_cy}", r: "56%",
                            stop { offset: "0%", stop_color: "#34d399", stop_opacity: "0.26" }
                            stop { offset: "55%", stop_color: "#10b981", stop_opacity: "0.08" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{cs_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    circle { cx: "154", cy: "100", r: "56", fill: "none", stroke: "#6ee7b7", stroke_opacity: "0.18", stroke_width: "1" }
                    circle { cx: "154", cy: "100", r: "26", fill: "none", stroke: "#34d399", stroke_opacity: "0.26", stroke_width: "1.1" }
                    g { fill: "#34d399", fill_opacity: "0.06", stroke: "#6ee7b7", stroke_opacity: "0.46", stroke_width: "1.35", stroke_linejoin: "round",
                        path { d: "M154 100 Q130 74 154 48 Q178 74 154 100 Z" }
                        path { d: "M154 100 Q188.5 92.2 199 126 Q164.5 133.8 154 100 Z" }
                        path { d: "M154 100 Q143.5 133.8 109 126 Q119.5 92.2 154 100 Z" }
                    }
                    circle { cx: "154", cy: "100", r: "3.0", fill: "#a7f3d0", opacity: "0.72" }
                }
            }
        }

        // Japanese cherry blossom bough & 3 layered 5-petal notched sakura blooms
        "spring" => {
            let sp = format!("ms-{p}-spr-rg");
            let br = format!("ms-{p}-spr-br");
            let halo = format!("ms-{p}-spr-halo");
            let pet = format!("ms-{p}-spr-pet");
            let sp_url = format!("url(#{sp})");
            let br_url = format!("url(#{br})");
            let halo_url = format!("url(#{halo})");
            let pet_url = format!("url(#{pet})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "48%" } else { "46%" };
            let motif_vb = if is_square {
                "48 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{sp}", cx: "{bg_cx}", cy: "{bg_cy}", r: "60%",
                            stop { offset: "0%", stop_color: "#6ee7b7", stop_opacity: "0.22" }
                            stop { offset: "50%", stop_color: "#f9a8d4", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{sp_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{br}", x1: "242", y1: "16", x2: "106", y2: "132", gradient_units: "userSpaceOnUse",
                            stop { offset: "0%", stop_color: "#6ee7b7", stop_opacity: "0.42" }
                            stop { offset: "75%", stop_color: "#a7f3d0", stop_opacity: "0.28" }
                            stop { offset: "100%", stop_color: "#a7f3d0", stop_opacity: "0" }
                        }
                        radialGradient { id: "{halo}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "0%", stop_color: "#fbcfe8", stop_opacity: "0.18" }
                            stop { offset: "100%", stop_color: "#f9a8d4", stop_opacity: "0" }
                        }
                        radialGradient { id: "{pet}", cx: "50%", cy: "52%", r: "65%",
                            stop { offset: "0%", stop_color: "#fdf2f8", stop_opacity: "0.32" }
                            stop { offset: "65%", stop_color: "#f9a8d4", stop_opacity: "0.18" }
                            stop { offset: "100%", stop_color: "#f9a8d4", stop_opacity: "0.04" }
                        }
                    }
                    path {
                        d: "M244 22 C204 52 174 82 112 126",
                        fill: "none",
                        stroke: "{br_url}",
                        stroke_width: "1.35",
                        stroke_linecap: "round",
                    }
                    path {
                        d: "M194 62 Q202 96 210 122",
                        fill: "none",
                        stroke: "{br_url}",
                        stroke_width: "0.95",
                        stroke_linecap: "round",
                    }
                    g { fill: "#6ee7b7", fill_opacity: "0.14", stroke: "#a7f3d0", stroke_opacity: "0.32", stroke_width: "0.85",
                        path { d: "M0 0 Q8 -10 0 -24 Q-8 -10 0 0 Z", transform: "translate(196 62) rotate(31.5) scale(0.95)" }
                        path { d: "M0 0 Q8 -10 0 -24 Q-8 -10 0 0 Z", transform: "translate(148 102) rotate(-43.0) scale(0.82)", opacity: "0.9" }
                        path { d: "M0 0 Q8 -10 0 -24 Q-8 -10 0 0 Z", transform: "translate(178 86) rotate(128.9) scale(0.72)", opacity: "0.85" }
                    }
                    {render_sakura_bloom_svg(172.0, 78.0, 1.05, 10.3, &halo_url, &pet_url)}
                    {render_sakura_bloom_svg(126.0, 118.0, 0.72, 41.3, &halo_url, &pet_url)}
                    {render_sakura_bloom_svg(206.0, 118.0, 0.58, -20.1, &halo_url, &pet_url)}
                }
            }
        }

        // Golden coast solar disc & tapering shimmer horizon
        "summer" => {
            let sm = format!("ms-{p}-sum-rg");
            let sun = format!("ms-{p}-sum-sun");
            let sm_url = format!("url(#{sm})");
            let sun_url = format!("url(#{sun})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "44%" };
            let motif_vb = if is_square {
                "54 -10 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{sm}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#fb923c", stop_opacity: "0.30" }
                            stop { offset: "50%", stop_color: "#fde047", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{sm_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{sun}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#fef08a", stop_opacity: "0.52" }
                            stop { offset: "65%", stop_color: "#fb923c", stop_opacity: "0.24" }
                            stop { offset: "100%", stop_color: "#f472b6", stop_opacity: "0.06" }
                        }
                    }
                    circle { cx: "154", cy: "82", r: "34", fill: "{sun_url}" }
                    circle { cx: "154", cy: "82", r: "43", fill: "none", stroke: "#fed7aa", stroke_opacity: "0.20", stroke_width: "1" }
                    rect { x: "66", y: "128", width: "156", height: "1.3", rx: "0.6", fill: "#fed7aa", opacity: "0.44" }
                    rect { x: "94", y: "140", width: "120", height: "1.3", rx: "0.6", fill: "#fdba74", opacity: "0.34" }
                    rect { x: "112", y: "151", width: "84", height: "1.2", rx: "0.6", fill: "#fdba74", opacity: "0.26" }
                    rect { x: "128", y: "162", width: "52", height: "1.1", rx: "0.5", fill: "#fde047", opacity: "0.18" }
                    rect { x: "140", y: "173", width: "28", height: "1.0", rx: "0.5", fill: "#fde047", opacity: "0.12" }
                }
            }
        }

        // Celestial zenith corona & tilted ecliptic orbit (no crosshair)
        "summer_solstice" => {
            let ss = format!("ms-{p}-sol-rg");
            let ss_url = format!("url(#{ss})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let motif_vb = if is_square {
                "54 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{ss}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#fde047", stop_opacity: "0.28" }
                            stop { offset: "48%", stop_color: "#f472b6", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{ss_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    circle {
                        cx: "154",
                        cy: "100",
                        r: "48",
                        fill: "none",
                        stroke: "#fde047",
                        stroke_opacity: "0.36",
                        stroke_width: "2.2",
                        stroke_dasharray: "1.8 10.76",
                    }
                    circle { cx: "154", cy: "100", r: "28", fill: "none", stroke: "#fef08a", stroke_opacity: "0.28", stroke_width: "1" }
                    ellipse {
                        cx: "154",
                        cy: "100",
                        rx: "68",
                        ry: "20",
                        transform: "rotate(-22 154 100)",
                        fill: "none",
                        stroke: "#f9a8d4",
                        stroke_opacity: "0.36",
                        stroke_width: "1.1",
                    }
                    circle { cx: "154", cy: "100", r: "13", fill: "#fef08a", opacity: "0.30" }
                    circle { cx: "154", cy: "100", r: "5.2", fill: "#fffbeb", opacity: "0.78" }
                    circle { cx: "217", cy: "75", r: "2.4", fill: "#fde047", opacity: "0.78" }
                }
            }
        }

        // Equinox dusk horizon & mirrored half-arc reflection
        "late_summer_reset" => {
            let lsr = format!("ms-{p}-lsr-rg");
            let dusk = format!("ms-{p}-lsr-dusk");
            let lsr_url = format!("url(#{lsr})");
            let dusk_url = format!("url(#{dusk})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let motif_vb = if is_square {
                "54 6 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{lsr}", cx: "{bg_cx}", cy: "{bg_cy}", r: "56%",
                            stop { offset: "0%", stop_color: "#f0abfc", stop_opacity: "0.26" }
                            stop { offset: "50%", stop_color: "#fb923c", stop_opacity: "0.12" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{lsr_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        linearGradient { id: "{dusk}", x1: "0", y1: "0", x2: "0", y2: "1",
                            stop { offset: "0%", stop_color: "#f0abfc", stop_opacity: "0.38" }
                            stop { offset: "100%", stop_color: "#fb923c", stop_opacity: "0.14" }
                        }
                    }
                    path { d: "M118 106 A36 36 0 0 1 190 106 Z", fill: "{dusk_url}" }
                    path {
                        d: "M118 106 A36 36 0 0 0 190 106",
                        fill: "none",
                        stroke: "#fdba74",
                        stroke_opacity: "0.28",
                        stroke_width: "1.1",
                        stroke_dasharray: "4 5",
                    }
                    line { x1: "58", y1: "106", x2: "222", y2: "106", stroke: "#f0abfc", stroke_opacity: "0.40", stroke_width: "1.1", stroke_linecap: "round" }
                    line { x1: "94", y1: "152", x2: "214", y2: "152", stroke: "#f0abfc", stroke_opacity: "0.18", stroke_width: "1", stroke_linecap: "round" }
                    line { x1: "118", y1: "166", x2: "190", y2: "166", stroke: "#fdba74", stroke_opacity: "0.14", stroke_width: "1", stroke_linecap: "round" }
                }
            }
        }

        // Geometric amber drift facets along a crisp breeze curve
        "autumn" => {
            let aut = format!("ms-{p}-aut-rg");
            let aut_url = format!("url(#{aut})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let motif_vb = if is_square {
                "56 2 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{aut}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#f59e0b", stop_opacity: "0.26" }
                            stop { offset: "52%", stop_color: "#ea580c", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{aut_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    path {
                        d: "M48 156 Q132 126 226 62",
                        fill: "none",
                        stroke: "#fbbf24",
                        stroke_opacity: "0.20",
                        stroke_width: "1",
                        stroke_linecap: "round",
                    }
                    g { transform: "translate(168 78) rotate(-24)",
                        polygon { points: "0,-24 13,0 0,24 -13,0", fill: "#fbbf24", fill_opacity: "0.13", stroke: "#fbbf24", stroke_opacity: "0.46", stroke_width: "1.1" }
                        line { x1: "0", y1: "-24", x2: "0", y2: "24", stroke: "#fde68a", stroke_opacity: "0.34", stroke_width: "0.9" }
                    }
                    g { transform: "translate(122 116) rotate(16) scale(0.76)",
                        polygon { points: "0,-24 13,0 0,24 -13,0", fill: "#fb923c", fill_opacity: "0.11", stroke: "#fdba74", stroke_opacity: "0.36", stroke_width: "1.1" }
                        line { x1: "0", y1: "-24", x2: "0", y2: "24", stroke: "#fed7aa", stroke_opacity: "0.28", stroke_width: "0.9" }
                    }
                    g { transform: "translate(202 128) rotate(-38) scale(0.56)",
                        polygon { points: "0,-24 13,0 0,24 -13,0", fill: "#f59e0b", fill_opacity: "0.10", stroke: "#fbbf24", stroke_opacity: "0.28", stroke_width: "1.1" }
                        line { x1: "0", y1: "-24", x2: "0", y2: "24", stroke: "#fde68a", stroke_opacity: "0.22", stroke_width: "0.9" }
                    }
                }
            }
        }

        // Minimalist blood-moon eclipse (pure corona + occulted dark disc, no orbital ring)
        "halloween" => {
            let hal = format!("ms-{p}-hal-rg");
            let cor = format!("ms-{p}-hal-cor");
            let hal_url = format!("url(#{hal})");
            let cor_url = format!("url(#{cor})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "48%" };
            let motif_vb = if is_square {
                "56 -2 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{hal}", cx: "{bg_cx}", cy: "{bg_cy}", r: "56%",
                            stop { offset: "0%", stop_color: "#f97316", stop_opacity: "0.28" }
                            stop { offset: "52%", stop_color: "#a855f7", stop_opacity: "0.14" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{hal_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{cor}", cx: "50%", cy: "50%", r: "50%",
                            stop { offset: "50%", stop_color: "#fb923c", stop_opacity: "0.52" }
                            stop { offset: "72%", stop_color: "#f97316", stop_opacity: "0.22" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    circle { cx: "156", cy: "98", r: "56", fill: "{cor_url}" }
                    circle { cx: "156", cy: "98", r: "34", fill: "none", stroke: "#f97316", stroke_opacity: "0.24", stroke_width: "4" }
                    circle { cx: "156", cy: "98", r: "32", fill: "none", stroke: "#fb923c", stroke_opacity: "0.72", stroke_width: "1.5" }
                    circle { cx: "161", cy: "95", r: "30", fill: "#160822" }
                    circle { cx: "104", cy: "60", r: "1.5", fill: "#c084fc", opacity: "0.48" }
                    circle { cx: "206", cy: "138", r: "1.4", fill: "#fb923c", opacity: "0.50" }
                }
            }
        }

        // --- Adaptive Daily Mixes & Specialty Worlds (warm dual-radial + vinyl ripple) ---
        s if s.starts_with("taste_island_") => {
            let (c1, c2, c3, base, cx1, cy1, cx2, cy2) = match s {
                "taste_island_core_1" => ("#f472f4", "#a855f7", "#ffd166", "#1a0a2e", 24, 28, 78, 74),
                "taste_island_core_2" => ("#00e58d", "#38bdf8", "#a78bfa", "#0c1b29", 74, 26, 26, 76),
                "taste_island_core_3" => ("#fb923c", "#ffd166", "#f472f4", "#241122", 28, 72, 76, 28),
                "taste_island_core_4" => ("#60a5fa", "#34d399", "#c084fc", "#0e1730", 72, 30, 28, 70),
                "taste_island_core_5" => ("#c084fc", "#f472b6", "#38bdf8", "#1c0d34", 30, 32, 74, 72),
                "taste_island_core_6" => ("#fb7185", "#f59e0b", "#c084fc", "#260d24", 72, 70, 26, 26),
                "taste_island_specialty_musical" => ("#ffd166", "#fb7185", "#c084fc", "#270d26", 76, 28, 24, 72),
                "taste_island_specialty_holiday" => ("#ffd166", "#34d399", "#fb7185", "#152324", 74, 30, 26, 72),
                "taste_island_specialty_kids" => ("#38bdf8", "#33ffb0", "#ffd166", "#0e2232", 28, 30, 76, 70),
                _ => ("#f472f4", "#00e58d", "#ffd166", "#190c2e", 26, 30, 76, 72),
            };
            let rg_a = format!("ms-{p}-dm-a");
            let rg_b = format!("ms-{p}-dm-b");
            let url_a = format!("url(#{rg_a})");
            let url_b = format!("url(#{rg_b})");
            let vb = if is_square { "40 0 200 200" } else { "0 0 280 124" };
            let par = "xMidYMid slice";
            let rx1 = if is_square { 140 } else { (cx1 * 25) / 10 };
            let ry1 = if is_square { 100 } else { (cy1 * 115) / 100 };
            let rx2 = if is_square { 110 } else { (cx2 * 27) / 10 };
            let ry2 = if is_square { 124 } else { (cy2 * 11) / 10 };
            rsx! {
                svg {
                    view_box: "{vb}",
                    preserve_aspect_ratio: "{par}",
                    class: "w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{rg_a}", cx: "{cx1}%", cy: "{cy1}%", r: "64%",
                            stop { offset: "0%", stop_color: "{c1}", stop_opacity: "0.70" }
                            stop { offset: "52%", stop_color: "{c2}", stop_opacity: "0.34" }
                            stop { offset: "100%", stop_color: "{base}", stop_opacity: "0" }
                        }
                        radialGradient { id: "{rg_b}", cx: "{cx2}%", cy: "{cy2}%", r: "58%",
                            stop { offset: "0%", stop_color: "{c3}", stop_opacity: "0.52" }
                            stop { offset: "100%", stop_color: "{base}", stop_opacity: "0" }
                        }
                    }
                    rect { width: "280", height: "200", fill: "{base}" }
                    rect { width: "280", height: "200", fill: "{url_a}" }
                    rect { width: "280", height: "200", fill: "{url_b}" }
                    circle { cx: "{rx1}", cy: "{ry1}", r: "34", fill: "none", stroke: "rgba(255,255,255,0.18)", stroke_width: "1" }
                    circle { cx: "{rx1}", cy: "{ry1}", r: "52", fill: "none", stroke: "rgba(255,255,255,0.10)", stroke_width: "1" }
                    circle { cx: "{rx1}", cy: "{ry1}", r: "70", fill: "none", stroke: "rgba(255,255,255,0.05)", stroke_width: "1" }
                    circle { cx: "{rx2}", cy: "{ry2}", r: "28", fill: "none", stroke: "rgba(255,255,255,0.13)", stroke_width: "1" }
                }
            }
        }

        // --- Time Capsules Hub (layered vinyl archive stack) ---
        "time_capsules" => {
            let rg = format!("ms-{p}-cap-rg");
            let rg_url = format!("url(#{rg})");
            let bg_cx = if is_square { "50%" } else { "76%" };
            let bg_cy = if is_square { "50%" } else { "44%" };
            let motif_vb = if is_square { "60 0 180 180" } else { "0 0 280 160" };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{rg}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#f472f4", stop_opacity: "0.24" }
                            stop { offset: "52%", stop_color: "#ffd166", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{rg_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { opacity: "0.52",
                        rect { x: "162", y: "18", width: "74", height: "74", rx: "10", fill: "rgba(244,114,244,0.16)", stroke: "rgba(244,114,244,0.34)", stroke_width: "1", transform: "rotate(10 199 55)" }
                        rect { x: "178", y: "28", width: "74", height: "74", rx: "10", fill: "rgba(0,229,141,0.14)", stroke: "rgba(51,255,176,0.34)", stroke_width: "1", transform: "rotate(4 215 65)" }
                        rect { x: "194", y: "38", width: "74", height: "74", rx: "10", fill: "rgba(255,209,102,0.16)", stroke: "rgba(255,209,102,0.36)", stroke_width: "1", transform: "rotate(-3 231 75)" }
                        circle { cx: "231", cy: "75", r: "14", fill: "none", stroke: "rgba(255,255,255,0.28)", stroke_width: "1" }
                        circle { cx: "231", cy: "75", r: "4", fill: "rgba(255,209,102,0.45)" }
                    }
                }
            }
        }

        // --- Default fallback: Midnight Studio acoustic pulse & 4-point spark ---
        _ => {
            let def = format!("ms-{p}-def-rg");
            let def_url = format!("url(#{def})");
            let bg_cx = if is_square { "50%" } else { "78%" };
            let bg_cy = if is_square { "50%" } else { "46%" };
            let motif_vb = if is_square {
                "54 0 200 200"
            } else {
                "0 0 240 200"
            };
            rsx! {
                svg {
                    view_box: "0 0 400 200",
                    preserve_aspect_ratio: "none",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    defs {
                        radialGradient { id: "{def}", cx: "{bg_cx}", cy: "{bg_cy}", r: "58%",
                            stop { offset: "0%", stop_color: "#f472f4", stop_opacity: "0.24" }
                            stop { offset: "52%", stop_color: "#a855f7", stop_opacity: "0.10" }
                            stop { offset: "100%", stop_color: "#000000", stop_opacity: "0" }
                        }
                    }
                    rect { width: "400", height: "200", fill: "{def_url}" }
                }
                svg {
                    view_box: "{motif_vb}",
                    preserve_aspect_ratio: "{motif_par}",
                    class: "absolute inset-0 w-full h-full",
                    "aria-hidden": "true",
                    g { fill: "none", stroke: "#f472f4",
                        circle { cx: "154", cy: "100", r: "26", stroke_opacity: "0.28", stroke_width: "1.1" }
                        circle { cx: "154", cy: "100", r: "46", stroke_opacity: "0.18", stroke_width: "1", stroke_dasharray: "8 6" }
                        circle { cx: "154", cy: "100", r: "66", stroke_opacity: "0.11", stroke_width: "0.9" }
                    }
                    path {
                        d: "M154 84 Q155.5 98.5 170 100 Q155.5 101.5 154 116 Q152.5 101.5 138 100 Q152.5 98.5 154 84 Z",
                        fill: "#f5d0fe",
                        opacity: "0.56",
                    }
                    circle { cx: "186", cy: "67", r: "2.2", fill: "#33ffb0", opacity: "0.62" }
                }
            }
        }
    }
}

/// Renders the full Mix Sleeve visual stage: static SVG artwork paired with a HiDPI
/// `<canvas>` overlay managed by `mix_sleeve_animations.js`.
///
/// The canvas stays completely idle (zero `requestAnimationFrame` work) until either
/// `is_active == true` or `enable_hover == true` while the host element is hovered/focused.
pub fn render_mix_sleeve_stage(
    slug: &str,
    id_prefix: &str,
    layout: MixSleeveLayout,
    is_active: bool,
    enable_hover: bool,
) -> Element {
    let normalized = normalize_mix_slug(slug);
    if normalized.starts_with("taste_island_") || normalized == "time_capsules" {
        return rsx! {
            div {
                class: "mix-sleeve-stage absolute inset-0 pointer-events-none",
                "aria-hidden": "true",
                div {
                    class: "mix-sleeve-svg absolute inset-0",
                    {render_mix_sleeve_art_for_layout(slug, id_prefix, layout)}
                }
            }
        };
    }
    let canonical = canonical_mix_sleeve_slug(slug);
    let layout_attr = match layout {
        MixSleeveLayout::Wide => "wide",
        MixSleeveLayout::Square => "square",
    };
    let active_attr = if is_active { "true" } else { "false" };
    let hover_attr = if enable_hover { "true" } else { "false" };
    rsx! {
        div {
            class: "mix-sleeve-stage absolute inset-0 pointer-events-none",
            "aria-hidden": "true",
            div {
                class: "mix-sleeve-svg absolute inset-0",
                {render_mix_sleeve_art_for_layout(slug, id_prefix, layout)}
            }
            canvas {
                class: "mix-sleeve-canvas absolute inset-0 w-full h-full pointer-events-none",
                "aria-hidden": "true",
                "data-mix-sleeve": "{canonical}",
                "data-mix-layout": "{layout_attr}",
                "data-mix-active": "{active_attr}",
                "data-mix-hover": "{hover_attr}",
            }
        }
    }
}

/// Procedural dark-studio sleeve card for contextual, smart library, decade, and rolling mixes.
#[component]
pub fn MixSleeveCard(
    mix: ContextualMixSummary,
    layout: MixSleeveLayout,
    #[props(default)] id_prefix: String,
    #[props(default)] show_owned_pct: bool,
    #[props(default)] is_active: bool,
    on_play: EventHandler<String>,
    #[props(default)] on_open: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let instance_id = use_hook(next_svg_instance_id);
    let theme = mix_sleeve_theme(&mix.slug);
    let tag = format_mix_sleeve_tag_localized(&mix, t);
    let title = format_mix_title_localized(&mix, t);
    let subtitle = format_mix_subtitle_localized(&mix, t);
    let tracks_upper_label = t.mix_card_tracks_upper(u64::from(mix.track_count));
    let base_prefix = if id_prefix.trim().is_empty() {
        "card"
    } else {
        id_prefix.trim()
    };
    let art_prefix = format!("{base_prefix}-{instance_id}-{}", mix.slug);
    let slug_for_open = mix.slug.clone();
    let active_ring = if is_active {
        " ring-1 ring-white/30"
    } else {
        ""
    };
    let is_preparing = mix.is_preparing();
    let is_active_prep = mix.is_actively_preparing();
    let is_queued = mix.is_queued();
    let prep_status = format_mix_prep_status_localized(&mix, t);
    let compact_prep_status = format_mix_compact_prep_pill_localized(&mix, t);
    let card_aria_label = if is_preparing && mix.track_count == 0 {
        let status = prep_status.as_deref().unwrap_or_else(|| t.nav_prep_preparing());
        if on_open.is_some() {
            t.mix_card_open_status_aria(&title, status)
        } else {
            t.mix_card_title_status_aria(&title, status)
        }
    } else if on_open.is_some() {
        t.mix_card_open_aria(&title)
    } else {
        t.mix_card_play_aria(&title)
    };
    let (prep_pill_cls, prep_dot_cls, prep_line_cls) = if is_active_prep {
        (
            "border-beet-accent/40 text-beet-text-primary",
            "bg-beet-accent animate-pulse motion-reduce:animate-none",
            "text-beet-accent-text",
        )
    } else if is_queued {
        (
            "border-beet-accent/30 text-beet-text-primary",
            "bg-beet-accent",
            "text-beet-accent-text",
        )
    } else {
        (
            "border-beet-border-default text-beet-text-secondary",
            "bg-beet-text-tertiary",
            "text-beet-text-secondary",
        )
    };
    let zero_track_prep_line = if is_preparing && mix.track_count == 0 {
        if is_active_prep {
            match (mix.preparation_current, mix.preparation_total) {
                (Some(cur), Some(tot)) if tot > 0 => Some(t.mix_prep_ready_fraction(cur, tot)),
                _ if mix.target_tracks > 0 => Some(t.mix_prep_preparing_zero(mix.target_tracks)),
                _ => Some(t.nav_prep_preparing().to_string()),
            }
        } else if is_queued {
            if mix.target_tracks > 0 {
                Some(t.mix_prep_queued_zero(mix.target_tracks))
            } else {
                Some(t.nav_prep_queued().to_string())
            }
        } else {
            Some(t.mix_prep_awaiting_fill().to_string())
        }
    } else {
        None
    };

    if layout == MixSleeveLayout::Square {
        return rsx! {
            article {
                "data-mix-sleeve-host": "true",
                class: "group relative w-full h-[164px] sm:h-[176px] rounded-[14px] border text-left flex flex-col justify-between transition-[transform,filter,border-color] duration-200 hover:-translate-y-0.5 hover:brightness-110 active:scale-[0.985]{active_ring}",
                style: "background:{theme.background};border-color:{theme.border};",

                // Clipped background artwork & scrim layer so the card button's focus ring is never clipped
                div {
                    class: "absolute inset-0 overflow-hidden rounded-[14px] pointer-events-none",
                    "aria-hidden": "true",
                    {render_mix_sleeve_stage(&mix.slug, &art_prefix, MixSleeveLayout::Square, is_active, true)}
                    div {
                        class: "absolute inset-0",
                        style: "background:linear-gradient(180deg, rgba(11, 4, 20, 0.0) 0%, rgba(11, 4, 20, 0.06) 52%, rgba(11, 4, 20, 0.68) 100%);",
                    }
                }

                button {
                    r#type: "button",
                    aria_label: "{card_aria_label}",
                    class: "absolute inset-0 z-0 rounded-[14px] cursor-pointer",
                    onclick: move |_| {
                        if let Some(open_cb) = &on_open {
                            open_cb.call(slug_for_open.clone());
                        } else {
                            on_play.call(slug_for_open.clone());
                        }
                    },
                }

                if let Some(status_label) = compact_prep_status.as_deref() {
                    div { class: "relative z-10 pointer-events-none px-3 pt-3 flex items-center min-w-0",
                        span { class: "inline-flex items-center gap-1.5 max-w-full px-2 py-0.5 rounded-full bg-black/55 backdrop-blur-sm border {prep_pill_cls} tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.04em]",
                            span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                            span { class: "truncate", "{status_label}" }
                        }
                    }
                }

                // Minimal unified title + Commit Mono track count (or live preparing readout)
                div { class: "mt-auto relative z-10 pointer-events-none px-3.5 pb-3.5 pt-3 min-w-0",
                    h3 { class: "text-[15px] font-bold tracking-[-0.02em] leading-tight text-beet-text-primary truncate",
                        "{title}"
                    }
                    if let Some(prep_line) = zero_track_prep_line.as_deref() {
                        p { class: "mt-1 tabular-nums-mono text-[11px] font-medium tracking-[0.04em] {prep_line_cls} truncate",
                            "{prep_line}"
                        }
                    } else {
                        p {
                            class: "mt-1 tabular-nums-mono text-[11px] tracking-[0.04em] truncate",
                            style: "color:rgba(216,194,245,0.72);",
                            "{tracks_upper_label}"
                        }
                    }
                }
            }
        };
    }

    rsx! {
        article {
            "data-mix-sleeve-host": "true",
            class: "group relative w-full h-full rounded-[14px] border text-left flex flex-col justify-between p-5 transition-[transform,filter,border-color] duration-150 hover:-translate-y-0.5 hover:brightness-110 active:scale-[0.99]{active_ring}",
            style: "background:{theme.background};border-color:{theme.border};min-height:164px;",

            // Clipped procedural vector sleeve & directional scrim layer
            div {
                class: "absolute inset-0 overflow-hidden rounded-[14px] pointer-events-none",
                "aria-hidden": "true",
                {render_mix_sleeve_stage(&mix.slug, &art_prefix, MixSleeveLayout::Wide, is_active, true)}
                div {
                    class: "absolute inset-0",
                    style: "background:linear-gradient(95deg, rgba(11, 4, 20, 0.56) 0%, rgba(11, 4, 20, 0.24) 56%, rgba(11, 4, 20, 0.04) 100%);",
                }
            }

            button {
                r#type: "button",
                aria_label: "{card_aria_label}",
                class: "absolute inset-0 z-0 rounded-[14px] cursor-pointer",
                onclick: move |_| {
                    if let Some(open_cb) = &on_open {
                        open_cb.call(slug_for_open.clone());
                    } else {
                        on_play.call(slug_for_open.clone());
                    }
                },
            }

            // Original balanced typography & Commit Mono telemetry
            div { class: "relative z-10 pointer-events-none flex flex-col justify-between h-full w-full min-w-0",
                div { class: "flex items-center gap-1.5 min-w-0 max-w-full flex-wrap",
                    span {
                        class: "min-w-0 max-w-full tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] px-2.5 py-[3px] rounded-full inline-flex items-center border",
                        style: "background:{theme.pill_bg};color:{theme.pill_fg};border-color:{theme.border};",
                        span { class: "truncate", "{tag}" }
                    }
                    if let Some(status_label) = prep_status.as_deref() {
                        span { class: "inline-flex items-center gap-1.5 min-w-0 max-w-full px-2 py-[3px] rounded-full bg-black/55 backdrop-blur-sm border {prep_pill_cls} tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em]",
                            span { class: "w-1.5 h-1.5 rounded-full {prep_dot_cls} shrink-0" }
                            span { class: "truncate", "{status_label}" }
                        }
                    }
                }

                div { class: "mt-4", style: "max-width:68%;",
                    h3 { class: "text-[20px] sm:text-[21px] font-bold tracking-[-0.02em] leading-[1.2] text-beet-text-primary",
                        "{title}"
                    }
                    p {
                        class: "text-[13px] leading-[1.42] mt-1 line-clamp-2",
                        style: "color:rgba(235,228,246,0.80);min-height:2.84em;",
                        "{subtitle}"
                    }
                }

                if let Some(prep_line) = zero_track_prep_line.as_deref() {
                    div { class: "mt-3.5 flex flex-wrap items-center gap-1.5 tabular-nums-mono text-[11px] font-medium tracking-[0.04em] {prep_line_cls}",
                        span { class: "truncate", "{prep_line}" }
                    }
                } else {
                    div {
                        class: "mt-3.5 flex flex-wrap items-center gap-1.5 tabular-nums-mono text-[11px] tracking-[0.04em]",
                        style: "color:rgba(216,194,245,0.68);",
                        span { class: "whitespace-nowrap", "{tracks_upper_label}" }
                        if show_owned_pct && mix.owned_pct > 0 {
                            span { class: "whitespace-nowrap", "· {t.mix_card_owned_pct_upper(mix.owned_pct)}" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::recommendation::{builtin_contextual_mixes, WeatherCondition, WeatherSnapshot};
    use std::collections::HashSet;

    fn make_summary(
        slug: &str,
        kind: ContextualMixKind,
        offline_priority: bool,
    ) -> ContextualMixSummary {
        ContextualMixSummary {
            slug: slug.to_string(),
            kind,
            i18n_key: format!("mix.{}.{}", kind.as_str(), slug),
            custom_name: None,
            custom_description: None,
            built_in: true,
            country_code: None,
            local_pct: None,
            owned_pct: 75,
            offline_priority,
            exclude_from_core_taste: kind == ContextualMixKind::Seasonal,
            steering: None,
            active_from: None,
            active_until: None,
            expires_at: None,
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

    fn extract_html_ids(html: &str) -> Vec<String> {
        let mut ids = Vec::new();
        let mut rest = html;
        while let Some(pos) = rest.find("id=\"") {
            let after = &rest[pos + 4..];
            if let Some(end) = after.find('"') {
                ids.push(after[..end].to_string());
                rest = &after[end + 1..];
            } else {
                break;
            }
        }
        ids
    }

    #[test]
    fn sleeve_tags_never_include_weather_telemetry() {
        for (slug, cond, temp) in [
            ("rainy_day", WeatherCondition::Rainy, 11.4),
            ("snow_day", WeatherCondition::Snowy, -2.5),
            ("storm_night", WeatherCondition::Stormy, 17.0),
            ("sunny_day", WeatherCondition::Sunny, 27.3),
        ] {
            let mut s = make_summary(slug, ContextualMixKind::Moment, false);
            s.weather_badge = Some(WeatherSnapshot {
                condition: cond,
                temperature_c: temp,
                weather_code: 61,
                is_day: true,
                location_label: Some("Lyon, FR".into()),
            });
            let tag = format_mix_sleeve_tag(&s);
            assert_eq!(tag, "MOMENT");
            assert!(!tag.contains('°'));
            assert!(!tag.contains("RAIN"));
            assert!(!tag.contains("SNOW"));
            assert!(!tag.contains("STORM"));
            assert!(!tag.contains("SUN"));
        }

        assert_eq!(
            format_mix_sleeve_tag(&make_summary("decade_80s", ContextualMixKind::Moment, false)),
            "1980S"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary("decade_90s", ContextualMixKind::Moment, false)),
            "1990S"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "decade_2000s",
                ContextualMixKind::Moment,
                false
            )),
            "2000S"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "forgotten_gems",
                ContextualMixKind::Moment,
                false
            )),
            "VAULT"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "fresh_arrivals",
                ContextualMixKind::Moment,
                false
            )),
            "NEW"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "friday_night",
                ContextualMixKind::Moment,
                false
            )),
            "WEEKEND"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "sunday_morning",
                ContextualMixKind::Moment,
                false
            )),
            "SUNDAY"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary("drive", ContextualMixKind::Moment, true)),
            "OFFLINE PRIORITY"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary(
                "winter_holiday",
                ContextualMixKind::Seasonal,
                false
            )),
            "SEASONAL"
        );
        assert_eq!(
            format_mix_sleeve_tag(&make_summary("balanced", ContextualMixKind::Rolling, false)),
            "ROLLING"
        );
    }

    #[test]
    fn renders_all_builtin_and_rolling_sleeves_with_unique_svg_ids() {
        let mut mixes: Vec<ContextualMixSummary> = builtin_contextual_mixes()
            .into_iter()
            .map(|def| make_summary(&def.slug, def.kind, def.offline_priority))
            .collect();

        for rolling_slug in ["conservative", "balanced", "adventurous"] {
            mixes.push(make_summary(rolling_slug, ContextualMixKind::Rolling, false));
        }

        // Verify all themes resolve to non-empty styling
        for m in &mixes {
            let theme = mix_sleeve_theme(&m.slug);
            assert!(!theme.background.is_empty());
            assert!(!theme.border.is_empty());
            assert!(!theme.pill_bg.is_empty());
            assert!(!theme.pill_fg.is_empty());
        }

        let mut dom = VirtualDom::new_with_props(
            |mixes: Vec<ContextualMixSummary>| {
                rsx! {
                    div {
                        for (idx, mix) in mixes.into_iter().enumerate() {
                            MixSleeveCard {
                                key: "test-{idx}-{mix.slug}",
                                mix,
                                layout: MixSleeveLayout::Wide,
                                id_prefix: format!("test-{idx}"),
                                on_play: |_| {},
                            }
                        }
                    }
                }
            },
            mixes,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        assert!(html.contains("80s"));
        assert!(html.contains("90s"));
        assert!(html.contains("00s"));

        let ids = extract_html_ids(&html);
        assert!(!ids.is_empty(), "expected SVG <defs> IDs in rendered HTML");
        let unique: HashSet<&str> = ids.iter().map(String::as_str).collect();
        assert_eq!(
            ids.len(),
            unique.len(),
            "found duplicate SVG IDs in rendered shelves: {ids:?}"
        );
    }

    #[test]
    fn colliding_slugs_and_repeated_heroes_produce_zero_duplicate_svg_ids() {
        let mix_a = make_summary("my_mix", ContextualMixKind::Moment, false);
        let mix_b = make_summary("my-mix", ContextualMixKind::Moment, false);
        let dup_a = make_summary("rainy_day", ContextualMixKind::Moment, false);
        let dup_b = make_summary("rainy_day", ContextualMixKind::Moment, false);

        let mut dom = VirtualDom::new_with_props(
            |(mix_a, mix_b, dup_a, dup_b): (
                ContextualMixSummary,
                ContextualMixSummary,
                ContextualMixSummary,
                ContextualMixSummary,
            )| {
                rsx! {
                    div {
                        MixSleeveCard {
                            mix: mix_a,
                            layout: MixSleeveLayout::Wide,
                            on_play: |_| {},
                        }
                        MixSleeveCard {
                            mix: mix_b,
                            layout: MixSleeveLayout::Square,
                            on_play: |_| {},
                        }
                        MixSleeveCard {
                            mix: dup_a,
                            layout: MixSleeveLayout::Wide,
                            id_prefix: "same".to_string(),
                            on_play: |_| {},
                        }
                        MixSleeveCard {
                            mix: dup_b,
                            layout: MixSleeveLayout::Wide,
                            id_prefix: "same".to_string(),
                            on_play: |_| {},
                        }
                        crate::SeasonalHeroCard {
                            title: "Christmas Mix A".to_string(),
                            subtitle: "Festive mix".to_string(),
                            mix_slug: Some("winter_holiday".to_string()),
                            track_count: 25,
                            local_ratio: 0.45,
                            local_label: "FR".to_string(),
                            on_play: |_| {},
                        }
                        crate::SeasonalHeroCard {
                            title: "Christmas Mix B".to_string(),
                            subtitle: "Festive mix".to_string(),
                            mix_slug: Some("winter_holiday".to_string()),
                            track_count: 25,
                            local_ratio: 0.45,
                            local_label: "FR".to_string(),
                            on_play: |_| {},
                        }
                    }
                }
            },
            (mix_a, mix_b, dup_a, dup_b),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        let ids = extract_html_ids(&html);
        assert!(
            ids.len() >= 8,
            "expected at least 8 SVG <defs> IDs across 4 cards and 2 heroes, got {ids:?}"
        );
        let unique: HashSet<&str> = ids.iter().map(String::as_str).collect();
        assert_eq!(
            ids.len(),
            unique.len(),
            "found duplicate SVG IDs across colliding slugs / heroes: {ids:?}"
        );

        // Verify directional contrast scrims for both Wide and Square layouts
        assert!(html.contains("rgba(11, 4, 20, 0.56)"), "{html}");
        assert!(html.contains("rgba(11, 4, 20, 0.68)"), "{html}");
    }

    #[test]
    fn collection_and_rolling_260x260_motifs_use_meet_without_vertical_cropping() {
        for slug in [
            "forgotten_gems",
            "fresh_arrivals",
            "decade_80s",
            "decade_90s",
            "decade_2000s",
            "conservative",
            "balanced",
            "adventurous",
        ] {
            let slug_owned = slug.to_string();
            let mut dom = VirtualDom::new_with_props(
                |s: String| render_mix_sleeve_art(&s, "aspect"),
                slug_owned,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);

            assert!(
                html.contains("preserveAspectRatio=\"xMaxYMid meet\""),
                "expected xMaxYMid meet for 260x260 motif `{slug}`: {html}"
            );
            assert!(
                !html.contains("preserveAspectRatio=\"xMaxYMid slice\""),
                "260x260 motif `{slug}` must not use slice: {html}"
            );
        }
    }

    #[test]
    fn seasonal_and_redesigned_wide_motifs_use_meet_to_prevent_hero_cropping() {
        for slug in [
            "morning",
            "focus",
            "dinner_groove",
            "late_night",
            "sunday_morning",
            "winter_holiday",
            "new_years_eve",
            "cozy_winter",
            "lunar_new_year",
            "valentines",
            "carnival",
            "celtic_spring",
            "spring",
            "summer",
            "summer_solstice",
            "late_summer_reset",
            "autumn",
            "halloween",
            "custom_unknown_slug",
        ] {
            let slug_owned = slug.to_string();
            let mut dom = VirtualDom::new_with_props(
                |s: String| render_mix_sleeve_art(&s, "hero-fit"),
                slug_owned,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);

            assert!(
                html.contains("preserveAspectRatio=\"xMaxYMid meet\""),
                "expected xMaxYMid meet for wide/seasonal motif `{slug}`: {html}"
            );
            assert!(
                !html.contains("preserveAspectRatio=\"xMaxYMid slice\""),
                "wide/seasonal motif `{slug}` must not use slice: {html}"
            );
        }
    }

    #[test]
    fn resolves_curated_mix_sleeves_and_leaves_smart_or_user_playlists_unmatched() {
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(Some("drive_mix"), "Anything", None).as_deref(),
            Some("drive")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(
                None,
                "My Custom Name",
                Some("soulbeet:contextual:winter_holiday | managed")
            )
            .as_deref(),
            Some("winter_holiday")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Fresh Picks", None).as_deref(),
            Some("weekly_radar")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Comfort Zone", None).as_deref(),
            Some("comfort")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Deep Cuts", None).as_deref(),
            Some("deep_cuts")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Noël", None).as_deref(),
            Some("winter_holiday")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "NOËL", None).as_deref(),
            Some("winter_holiday")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Drive Mix", None).as_deref(),
            Some("drive")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(
                None,
                "[T] 3+ Stars - Random",
                Some("Smart playlist of 3+ star tracks")
            ),
            None
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "[T] 3+ Stars - Rotation 2 days", None),
            None
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Weekend Warmup", None).as_deref(),
            Some("friday_night")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Friday Night Warmup", None).as_deref(),
            Some("friday_night")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(None, "Weekend Roadtrip", Some("Personal mix")),
            None
        );
    }

    #[test]
    fn resolves_mix_sleeve_slug_from_stable_i18n_keys_and_canonical_prefixes() {
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.moment.drive").as_deref(),
            Some("drive")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.seasonal.winter_holiday").as_deref(),
            Some("winter_holiday")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.rolling.weekly_radar").as_deref(),
            Some("balanced")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.taste_island.core.2").as_deref(),
            Some("taste_island_core_2")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.taste_island.specialty.musical").as_deref(),
            Some("taste_island_specialty_musical")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("mix.custom.rainy_midnight").as_deref(),
            Some("rainy_midnight")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("ctx_late_night").as_deref(),
            Some("late_night")
        );
        assert_eq!(
            resolve_mix_sleeve_slug_by_key("Weekend Roadtrip"),
            None
        );
        // Localized display titles still resolve via explicit key or comment marker.
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(
                Some("mix.moment.drive"),
                "Trajet en voiture",
                None
            )
            .as_deref(),
            Some("drive")
        );
        assert_eq!(
            resolve_playlist_mix_sleeve_slug(
                None,
                "Mix quotidien 1",
                Some("soulbeet:i18n:mix.taste_island.core.1")
            )
            .as_deref(),
            Some("taste_island_core_1")
        );
    }

    #[test]
    fn square_layout_centers_all_sleeve_motifs_and_decade_watermarks() {
        let slugs = [
            // Collection & decades
            "forgotten_gems",
            "fresh_arrivals",
            "decade_80s",
            "decade_90s",
            "decade_2000s",
            // Rolling
            "conservative",
            "balanced",
            "adventurous",
            // Single-SVG wide moments
            "rainy_day",
            "snow_day",
            "storm_night",
            "sunny_day",
            "drive",
            "evening_unwind",
            "friday_night",
            // Dual-SVG moments & seasonal
            "morning",
            "focus",
            "dinner_groove",
            "late_night",
            "sunday_morning",
            "winter_holiday",
            "new_years_eve",
            "cozy_winter",
            "lunar_new_year",
            "valentines",
            "carnival",
            "celtic_spring",
            "spring",
            "summer",
            "summer_solstice",
            "late_summer_reset",
            "autumn",
            "halloween",
            // Fallback
            "custom_unknown_slug",
        ];

        for slug in slugs {
            let slug_owned = slug.to_string();
            let mut dom = VirtualDom::new_with_props(
                |s: String| render_mix_sleeve_art_for_layout(&s, "sq", MixSleeveLayout::Square),
                slug_owned,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);

            assert!(
                html.contains("preserveAspectRatio=\"xMidYMid"),
                "expected centered preserveAspectRatio=\"xMidYMid...\" for square sleeve `{slug}`: {html}"
            );
            assert!(
                !html.contains("xMaxYMid"),
                "square sleeve `{slug}` must not right-anchor with xMaxYMid: {html}"
            );

            if matches!(slug, "decade_80s" | "decade_90s" | "decade_2000s") {
                assert!(
                    !html.contains("right:12px"),
                    "square decade watermark `{slug}` must be centered without right:12px: {html}"
                );
                assert!(
                    html.contains("text-anchor=\"middle\""),
                    "square decade watermark `{slug}` should use proportional centered SVG text: {html}"
                );
            }
        }
    }

    #[test]
    fn canonical_mix_slug_maps_prefixes_aliases_and_fallback() {
        assert_eq!(canonical_mix_sleeve_slug("ctx_rainy_day"), "rainy_day");
        assert_eq!(canonical_mix_sleeve_slug("ctx-rainy-day"), "rainy_day");
        assert_eq!(canonical_mix_sleeve_slug("mix.custom.cozy-winter"), "cozy_winter");
        assert_eq!(canonical_mix_sleeve_slug("mix_snow_day"), "snow_day");
        assert_eq!(canonical_mix_sleeve_slug("playlist_drive_mix"), "drive");
        assert_eq!(canonical_mix_sleeve_slug("comfort"), "conservative");
        assert_eq!(canonical_mix_sleeve_slug("weekly_radar"), "balanced");
        assert_eq!(canonical_mix_sleeve_slug("deep_cuts"), "adventurous");
        assert_eq!(canonical_mix_sleeve_slug("noel"), "winter_holiday");
        assert_eq!(canonical_mix_sleeve_slug("christmas"), "winter_holiday");
        assert_eq!(canonical_mix_sleeve_slug("nye"), "new_years_eve");
        assert_eq!(canonical_mix_sleeve_slug("unknown_custom"), "curated_mix");
        assert_eq!(
            mix_sleeve_theme("ctx_rainy_day"),
            mix_sleeve_theme("rainy_day")
        );
        assert_ne!(
            normalize_mix_slug("custom_alpha"),
            normalize_mix_slug("custom_beta")
        );
    }

    #[test]
    fn mix_sleeve_stage_emits_canvas_overlay_and_active_flag_per_card() {
        let mixes = vec![
            make_summary("rainy_day", ContextualMixKind::Moment, false),
            make_summary("balanced", ContextualMixKind::Rolling, false),
        ];

        let mut dom = VirtualDom::new_with_props(
            |mixes: Vec<ContextualMixSummary>| {
                let active_norm = normalize_mix_slug("weekly_radar");
                rsx! {
                    div {
                        for (idx, mix) in mixes.into_iter().enumerate() {
                            {
                                let is_active = normalize_mix_slug(&mix.slug) == active_norm;
                                rsx! {
                                    MixSleeveCard {
                                        key: "anim-{idx}-{mix.slug}",
                                        mix,
                                        layout: MixSleeveLayout::Wide,
                                        id_prefix: format!("anim-{idx}"),
                                        is_active,
                                        on_play: |_| {},
                                    }
                                }
                            }
                        }
                    }
                }
            },
            mixes,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        assert!(html.contains("mix-sleeve-stage"), "{html}");
        assert!(html.contains("mix-sleeve-canvas"), "{html}");
        assert!(html.contains("data-mix-sleeve-host=\"true\""), "{html}");
        assert!(html.contains("data-mix-sleeve=\"rainy_day\""), "{html}");
        assert!(html.contains("data-mix-sleeve=\"balanced\""), "{html}");
        assert!(html.contains("data-mix-hover=\"true\""), "{html}");
        assert_eq!(
            html.matches("data-mix-active=\"true\"").count(),
            1,
            "only the active mix card should set data-mix-active=true: {html}"
        );
        assert_eq!(
            html.matches("data-mix-active=\"false\"").count(),
            1,
            "inactive mix card should set data-mix-active=false: {html}"
        );
    }

    #[test]
    fn mix_sleeve_stage_omits_canvas_for_taste_islands_and_time_capsules() {
        for slug in [
            "taste_island_core_1",
            "taste_island_specialty_musical",
            "time_capsules",
        ] {
            let slug_owned = slug.to_string();
            let mut dom = VirtualDom::new_with_props(
                |s: String| {
                    render_mix_sleeve_stage(&s, "stage-test", MixSleeveLayout::Wide, true, true)
                },
                slug_owned,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert!(html.contains("mix-sleeve-stage"), "slug={slug}: {html}");
            assert!(html.contains("<svg"), "slug={slug}: {html}");
            assert!(
                !html.contains("mix-sleeve-canvas"),
                "slug={slug} must not mount generic curated_mix canvas overlay: {html}"
            );
        }
    }

    #[test]
    fn redesigned_static_svgs_emit_scoped_ids_and_new_geometry() {
        for (slug, expected_fragment) in [
            ("new_years_eve", "-nye-c1"),
            ("cozy_winter", "-cw-r2f"),
            ("valentines", "-val-lens"),
            ("spring", "-spr-pet"),
        ] {
            let slug_owned = slug.to_string();
            let mut dom = VirtualDom::new_with_props(
                |s: String| render_mix_sleeve_art(&s, "redesign"),
                slug_owned,
            );
            dom.rebuild_in_place();
            let html = dioxus_ssr::render(&dom);
            assert!(
                html.contains(expected_fragment),
                "expected redesigned static SVG fragment `{expected_fragment}` for `{slug}`: {html}"
            );
        }
    }

    #[test]
    fn overlay_mix_preparation_maps_active_waiting_and_terminal_states() {
        use shared::navidrome::ProfileProgress;

        let mut balanced = make_summary("balanced", ContextualMixKind::Rolling, false);
        balanced.track_count = 0;
        let mut conservative = make_summary("conservative", ContextualMixKind::Rolling, false);
        conservative.track_count = 10;
        let mut winter = make_summary("winter_holiday", ContextualMixKind::Seasonal, false);
        winter.track_count = 0;

        let running = DiscoveryProgress {
            status: GenerationStatus::Running,
            profiles: vec![
                ProfileProgress {
                    profile: "Balanced".into(),
                    phase: ProfilePhase::Downloading,
                    current: 4,
                    total: 15,
                },
                ProfileProgress {
                    profile: "Conservative".into(),
                    phase: ProfilePhase::Waiting,
                    current: 0,
                    total: 0,
                },
                ProfileProgress {
                    profile: "Seasonal: Christmas Mix".into(),
                    phase: ProfilePhase::SearchingSoulseek,
                    current: 0,
                    total: 0,
                },
            ],
            started_at: None,
            completed_at: None,
            result: None,
            failure: None,
        };

        let overlaid = overlay_mix_preparation(&[balanced.clone(), conservative.clone(), winter.clone()], Some(&running));
        assert_eq!(overlaid[0].preparation_state, Some(MixPreparationState::Preparing));
        assert_eq!(overlaid[0].preparation_phase, Some(ProfilePhase::Downloading));
        assert_eq!(overlaid[0].preparation_current, Some(4));
        assert_eq!(overlaid[0].preparation_total, Some(15));
        assert_eq!(sidebar_preparation_label(&overlaid[0]).as_deref(), Some("4/15"));

        assert_eq!(overlaid[1].preparation_state, Some(MixPreparationState::Pending));
        assert_eq!(overlaid[1].preparation_phase, Some(ProfilePhase::Waiting));
        assert_eq!(sidebar_preparation_label(&overlaid[1]).as_deref(), Some("Queued"));

        assert_eq!(overlaid[2].preparation_state, Some(MixPreparationState::Preparing));
        assert_eq!(overlaid[2].preparation_phase, Some(ProfilePhase::SearchingSoulseek));
        assert_eq!(sidebar_preparation_label(&overlaid[2]).as_deref(), Some("Filling"));

        let complete = DiscoveryProgress {
            status: GenerationStatus::Complete,
            profiles: vec![],
            started_at: None,
            completed_at: None,
            result: None,
            failure: None,
        };
        let done = overlay_mix_preparation(&overlaid, Some(&complete));
        assert_eq!(done[0].preparation_state, Some(MixPreparationState::Pending));
        assert_eq!(done[0].preparation_phase, None);
        assert_eq!(sidebar_preparation_label(&done[0]).as_deref(), Some("Pending"));
        assert_eq!(done[1].preparation_state, None);
        assert_eq!(done[2].preparation_state, None);
    }

    #[test]
    fn preparing_sleeve_cards_render_three_state_grammar_and_compact_square_pill() {
        let mut sq_active = make_summary("adventurous", ContextualMixKind::Rolling, false);
        sq_active.track_count = 0;
        sq_active.target_tracks = 15;
        sq_active.preparation_state = Some(MixPreparationState::Preparing);
        sq_active.preparation_phase = Some(ProfilePhase::Downloading);
        sq_active.preparation_current = Some(3);
        sq_active.preparation_total = Some(15);

        let mut wide_queued = make_summary("winter_holiday", ContextualMixKind::Seasonal, false);
        wide_queued.track_count = 0;
        wide_queued.target_tracks = 20;
        wide_queued.preparation_state = Some(MixPreparationState::Pending);
        wide_queued.preparation_phase = Some(ProfilePhase::Waiting);

        let mut sq_pending = make_summary("conservative", ContextualMixKind::Rolling, false);
        sq_pending.track_count = 0;
        sq_pending.target_tracks = 15;
        sq_pending.preparation_state = Some(MixPreparationState::Pending);
        sq_pending.preparation_phase = None;

        // 1. Active Square card: compact phase-only pill + live progress on bottom + pulsing dot
        let mut dom_active = VirtualDom::new_with_props(
            |sq: ContextualMixSummary| {
                rsx! {
                    MixSleeveCard {
                        mix: sq,
                        layout: MixSleeveLayout::Square,
                        on_play: |_| {},
                    }
                }
            },
            sq_active,
        );
        dom_active.rebuild_in_place();
        let html_active = dioxus_ssr::render(&dom_active);
        assert!(html_active.contains(">Downloading<"), "{html_active}");
        assert!(!html_active.contains(">Downloading 3/15<"), "{html_active}");
        assert!(html_active.contains("3/15 READY"), "{html_active}");
        assert!(html_active.contains("animate-pulse"), "{html_active}");
        assert!(html_active.contains("tabular-nums-mono"), "{html_active}");
        assert!(
            html_active.contains("aria-label=\"Deep Cuts, Downloading 3/15\""),
            "{html_active}"
        );
        assert!(!html_active.contains("0 TRACKS"), "{html_active}");

        // 2. Queued Wide card: NO animate-pulse, calm accent border, tag wrapped in truncate span
        let mut dom_queued = VirtualDom::new_with_props(
            |wide: ContextualMixSummary| {
                rsx! {
                    MixSleeveCard {
                        mix: wide,
                        layout: MixSleeveLayout::Wide,
                        on_play: |_| {},
                        on_open: |_| {},
                    }
                }
            },
            wide_queued,
        );
        dom_queued.rebuild_in_place();
        let html_queued = dioxus_ssr::render(&dom_queued);
        assert!(html_queued.contains(">Queued<"), "{html_queued}");
        assert!(html_queued.contains("Queued · 0/20"), "{html_queued}");
        assert!(html_queued.contains("border-beet-accent/30"), "{html_queued}");
        assert!(
            !html_queued.contains("animate-pulse"),
            "Queued card must not pulse: {html_queued}"
        );
        assert!(
            html_queued.contains("aria-label=\"Open Christmas Mix, Queued\""),
            "{html_queued}"
        );
        assert!(
            html_queued.contains("<span class=\"truncate\">SEASONAL</span>"),
            "{html_queued}"
        );

        // 3. Idle Pending Square card: neutral muted dot & border, NO animate-pulse, "Waiting for picks"
        let mut dom_pending = VirtualDom::new_with_props(
            |sq: ContextualMixSummary| {
                rsx! {
                    MixSleeveCard {
                        mix: sq,
                        layout: MixSleeveLayout::Square,
                        on_play: |_| {},
                    }
                }
            },
            sq_pending,
        );
        dom_pending.rebuild_in_place();
        let html_pending = dioxus_ssr::render(&dom_pending);
        assert!(html_pending.contains(">Pending<"), "{html_pending}");
        assert!(html_pending.contains("Waiting for picks"), "{html_pending}");
        assert!(html_pending.contains("bg-beet-text-tertiary"), "{html_pending}");
        assert!(
            html_pending.contains("border-beet-border-default"),
            "{html_pending}"
        );
        assert!(
            !html_pending.contains("animate-pulse"),
            "Idle pending card must not pulse: {html_pending}"
        );
    }

    #[test]
    fn partitions_discover_mixes_with_priority_moments_daily_mixes_and_decade_threshold() {
        use shared::recommendation::{TasteIslandMeta, TasteIslandSpecialty};

        let mut seasonal = make_summary("winter_holiday", ContextualMixKind::Seasonal, false);
        seasonal.track_count = 20;

        let morning = make_summary("morning", ContextualMixKind::Moment, false);
        let focus = make_summary("focus", ContextualMixKind::Moment, false);
        let rainy = make_summary("rainy_day", ContextualMixKind::Moment, false);
        let friday = make_summary("friday_night", ContextualMixKind::Moment, false);
        let drive = make_summary("drive", ContextualMixKind::Moment, true);

        let mut dm2 = make_summary("taste_island_core_2", ContextualMixKind::Moment, false);
        dm2.taste_island = Some(TasteIslandMeta {
            island_index: 2,
            specialty: None,
            anchor_artists: vec!["Bon Iver".into()],
            top_tags: vec!["Folk".into()],
            pool_size: 120,
            avg_bpm: None,
            avg_energy_pct: None,
        });
        let mut dm1 = make_summary("taste_island_core_1", ContextualMixKind::Moment, false);
        dm1.taste_island = Some(TasteIslandMeta {
            island_index: 1,
            specialty: None,
            anchor_artists: vec!["Kishi Bashi".into()],
            top_tags: vec!["Indie".into()],
            pool_size: 100,
            avg_bpm: None,
            avg_energy_pct: None,
        });
        let mut spec = make_summary(
            "taste_island_specialty_musical",
            ContextualMixKind::Moment,
            false,
        );
        spec.taste_island = Some(TasteIslandMeta {
            island_index: 0,
            specialty: Some(TasteIslandSpecialty::Musical),
            anchor_artists: vec!["Lin-Manuel Miranda".into()],
            top_tags: vec!["Musical".into()],
            pool_size: 50,
            avg_bpm: None,
            avg_energy_pct: None,
        });

        let fg = make_summary("forgotten_gems", ContextualMixKind::Moment, false);
        let fa = make_summary("fresh_arrivals", ContextualMixKind::Moment, false);
        let mut d80 = make_summary("decade_80s", ContextualMixKind::Moment, false);
        d80.track_count = 9; // below threshold -> must be omitted!
        let mut d2000 = make_summary("decade_2000s", ContextualMixKind::Moment, false);
        d2000.track_count = 47;
        let mut d90 = make_summary("decade_90s", ContextualMixKind::Moment, false);
        d90.track_count = 22;

        let adv = make_summary("adventurous", ContextualMixKind::Rolling, false);
        let cons = make_summary("conservative", ContextualMixKind::Rolling, false);
        let bal = make_summary("balanced", ContextualMixKind::Rolling, false);

        let all = vec![
            seasonal, morning, focus, rainy, friday, drive, dm2, dm1, spec, fg, fa, d80, d2000,
            d90, adv, cons, bal,
        ];
        let groups = partition_discover_mixes(&all);

        assert_eq!(
            groups.seasonal.as_ref().map(|m| m.slug.as_str()),
            Some("winter_holiday")
        );
        // Max 3 primary moments: Drive -> Rainy -> Morning
        let primary_slugs: Vec<&str> = groups
            .primary_moments
            .iter()
            .map(|m| m.slug.as_str())
            .collect();
        assert_eq!(primary_slugs, vec!["drive", "rainy_day", "morning"]);
        assert_eq!(groups.all_moments.len(), 5);
        assert_eq!(
            groups
                .core_daily_mixes
                .iter()
                .map(|m| m.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["taste_island_core_1", "taste_island_core_2"]
        );
        assert_eq!(
            groups
                .specialty_daily_mixes
                .iter()
                .map(|m| m.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["taste_island_specialty_musical"]
        );
        // Rolling canonical order: Fresh Picks (balanced), Comfort Zone (conservative), Deep Cuts (adventurous)
        assert_eq!(
            groups
                .rolling_mixes
                .iter()
                .map(|m| m.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["balanced", "conservative", "adventurous"]
        );
        // Decades filtered by >= 10 tracks and ordered chronologically (90s before 2000s)
        assert_eq!(
            groups
                .qualifying_decades
                .iter()
                .map(|m| m.slug.as_str())
                .collect::<Vec<_>>(),
            vec!["decade_90s", "decade_2000s"]
        );
        assert!(groups.forgotten_gems.is_some());
        assert!(groups.fresh_arrivals.is_some());
    }

    #[test]
    fn daily_mix_and_time_capsules_sleeves_emit_distinct_themes_and_unique_svg_ids() {
        let slugs = [
            "taste_island_core_1",
            "taste_island_core_2",
            "taste_island_core_3",
            "taste_island_core_4",
            "taste_island_core_5",
            "taste_island_core_6",
            "taste_island_specialty_musical",
            "taste_island_specialty_holiday",
            "taste_island_specialty_kids",
            "time_capsules",
        ];
        assert_ne!(
            mix_sleeve_theme("taste_island_core_1"),
            mix_sleeve_theme("taste_island_core_2")
        );
        assert_ne!(
            mix_sleeve_theme("taste_island_specialty_musical"),
            mix_sleeve_theme("taste_island_specialty_kids")
        );

        let mut dom = VirtualDom::new_with_props(
            |items: Vec<String>| {
                rsx! {
                    div {
                        for (idx, s) in items.iter().enumerate() {
                            div {
                                key: "{idx}",
                                {render_mix_sleeve_art_for_layout(s, &format!("dm-{idx}"), MixSleeveLayout::Wide)}
                                {render_mix_sleeve_art_for_layout(s, &format!("dmsq-{idx}"), MixSleeveLayout::Square)}
                            }
                        }
                    }
                }
            },
            slugs.iter().map(|s| (*s).to_string()).collect(),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let ids = extract_html_ids(&html);
        let unique: HashSet<&str> = ids.iter().map(String::as_str).collect();
        assert!(!ids.is_empty());
        assert_eq!(ids.len(), unique.len(), "duplicate SVG IDs: {ids:?}");
    }
}
