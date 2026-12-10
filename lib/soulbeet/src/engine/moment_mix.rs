//! Universal Adaptive Moment & Smart Mix Engine.
//!
//! Pure, zero-I/O adaptive `LibraryShapeProfile` and 7-stage Moment mix builder:
//! 1. Eligibility + context-scoped specialty-domain multipliers (`>= 45%` specialist escape)
//! 2. Continuous adaptive affinity + tri-state recency + pool-scaled `H(M, K)` & `tau(M, K)`
//! 3. Multi-signal context fit + few-shot multimodal 1280-dim prototypes + Empirical Quantile Mapping
//! 4. Deterministic UTC daily Gumbel-Top-k shortlist (`P <= 300`)
//! 5. Work-key near-duplicate collapse + cosine duplicate guard + incremental `O(K * P)` MMR
//!    + water-filling `adaptive_artist_cap` + per-album cap
//! 6. Bounded deterministic 2-opt sequencing (`<= 10` sweeps)
//! 7. Moment-aware Fresh Discovery splicing (never slot 0 when owned tracks exist)

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use shared::recommendation::canonical_album_name;

use super::content_class::{
    canonical_work_key, count_domains, fuse_sonic_domains, whole_word_tag_match, DomainCounts,
    DomainScores,
};
use crate::sonic::{
    bpm_compatibility, dot_product_f32, l2_normalize, CamelotKey, SonicSemanticMeta, SonicSnapshot,
};

const SHORTLIST_LIMIT: usize = 300;
const MAX_PROTOTYPE_ANCHORS: usize = 512;
const SPHERICAL_KMEANS_MAX_ITERS: usize = 20;
const QUANTILE_MIN_INDEXED: usize = 20;
const COSINE_DUP_THRESHOLD: f32 = 0.94;
const MAX_PER_ALBUM: usize = 2;
const TWO_OPT_MAX_SWEEPS: usize = 10;
const FRESH_GUMBEL_TAU: f64 = 0.18;

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0100_0000_01b3;

/// Minimal per-track view for computing [`LibraryShapeProfile`] without coupling to API types.
#[derive(Debug, Clone, Copy)]
pub struct ShapeTrackInput {
    pub rating: u8,
    pub starred: bool,
    pub play_count: u64,
    pub play_date: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
    pub has_genres: bool,
    pub domains: DomainScores,
}

/// Self-calibrating summary of a user's owned library shape (rating habits, play distribution,
/// genre coverage, bulk-import day, and specialty-domain composition).
#[derive(Debug, Clone)]
pub struct LibraryShapeProfile {
    pub total_tracks: usize,
    pub d_r: f64,
    pub f_pos: f64,
    pub f_5: f64,
    pub r_mean: f64,
    pub t_rating: f64,
    pub c_infl: f64,
    pub delta_5: f64,
    pub unplayed_share: f64,
    pub t_play: f64,
    pub alpha_r: f64,
    pub plays_sorted: Vec<u64>,
    pub play_dates: Vec<DateTime<Utc>>,
    pub play_p50_pos: f64,
    pub play_p95_all: f64,
    pub fg_p_min: u32,
    pub bulk_import_day: Option<i64>,
    pub genre_coverage: f64,
    pub domain_counts: DomainCounts,
}

impl LibraryShapeProfile {
    /// Builds a calibrated shape profile from all owned tracks without baking wall-clock time.
    pub fn from_tracks(tracks: &[ShapeTrackInput]) -> Self {
        let total_tracks = tracks.len();
        if total_tracks == 0 {
            return Self {
                total_tracks: 0,
                d_r: 0.0,
                f_pos: 0.0,
                f_5: 0.0,
                r_mean: 0.0,
                t_rating: 0.0,
                c_infl: 1.0,
                delta_5: 0.0,
                unplayed_share: 1.0,
                t_play: 0.0,
                alpha_r: 0.25,
                plays_sorted: Vec::new(),
                play_dates: Vec::new(),
                play_p50_pos: 0.0,
                play_p95_all: 0.0,
                fg_p_min: 2,
                bulk_import_day: None,
                genre_coverage: 0.0,
                domain_counts: DomainCounts::default(),
            };
        }

        let n_f = total_tracks as f64;
        let mut n_signaled = 0usize;
        let mut n_numeric_rated = 0usize;
        let mut rating_sum = 0.0f64;
        let mut n_pos = 0usize;
        let mut n_5 = 0usize;
        let mut unplayed = 0usize;
        let mut total_plays = 0.0f64;
        let mut with_genres = 0usize;
        let mut domain_counts = DomainCounts::default();

        let mut plays_sorted = Vec::with_capacity(total_tracks);
        let mut pos_plays = Vec::new();
        let mut play_dates = Vec::new();
        let mut import_day_counts: HashMap<i64, usize> = HashMap::new();

        for t in tracks {
            if t.rating > 0 {
                n_numeric_rated += 1;
                rating_sum += f64::from(t.rating);
            }
            if t.rating > 0 || t.starred {
                n_signaled += 1;
            }
            if t.rating >= 4 || t.starred {
                n_pos += 1;
            }
            if t.rating == 5 {
                n_5 += 1;
            }

            plays_sorted.push(t.play_count);
            if t.play_count == 0 {
                unplayed += 1;
            } else {
                pos_plays.push(t.play_count);
                total_plays += t.play_count as f64;
            }

            if let Some(dt) = t.play_date {
                play_dates.push(dt);
            }

            if let Some(created) = t.created_at {
                let day = created.timestamp().div_euclid(86_400);
                *import_day_counts.entry(day).or_default() += 1;
            }

            if t.has_genres {
                with_genres += 1;
            }

            if t.domains.kids >= 0.55 {
                domain_counts.kids += 1;
            }
            if t.domains.musical >= 0.55 {
                domain_counts.musical += 1;
            }
            if t.domains.ost >= 0.55 {
                domain_counts.ost += 1;
            }
            if t.domains.holiday >= 0.55 {
                domain_counts.holiday += 1;
            }
            if t.domains.spoken >= 0.45 {
                domain_counts.spoken += 1;
            }
        }

        plays_sorted.sort_unstable();
        pos_plays.sort_unstable();
        play_dates.sort_unstable();

        let n_r = n_signaled as f64;
        let d_r = n_r / n_f;
        let f_pos = (n_pos as f64) / n_f;
        let f_5 = (n_5 as f64) / n_f;
        let r_mean = if n_numeric_rated > 0 {
            rating_sum / (n_numeric_rated as f64)
        } else {
            0.0
        };

        let t_rating = ((n_r / (n_r + 12.0))
            * (1.0 - ((f_pos - 0.35) / 0.65).max(0.0).powf(1.5)))
        .clamp(0.0, 1.0);
        let c_infl = 1.0 - 0.35 * ((f_pos - 0.35) / 0.55).clamp(0.0, 1.0);
        let n_5_f = n_5 as f64;
        let delta_5 =
            0.14 * (n_5_f / (n_5_f + 3.0)) * (1.0 - ((f_5 - 0.20) / 0.60).clamp(0.0, 0.85));

        let unplayed_share = (unplayed as f64) / n_f;
        let played_share = (1.0 - unplayed_share).clamp(0.0, 1.0);
        let t_play = ((played_share / (played_share + 0.15))
            * (total_plays / (total_plays + 40.0_f64.max(0.4 * n_f))))
        .clamp(0.0, 1.0);

        let alpha_r = if t_play > 0.10 {
            0.25 + 0.45 * t_rating
        } else {
            0.25 + 0.75 * t_rating
        };

        let play_p50_pos = if pos_plays.is_empty() {
            0.0
        } else {
            percentile_sorted_u64(&pos_plays, 0.50)
        };
        let play_p95_all = percentile_sorted_u64(&plays_sorted, 0.95);
        let fg_p_min = (0.60 * play_p50_pos).round().max(2.0) as u32;

        let bulk_threshold = 40usize.max((0.25 * n_f) as usize);
        let bulk_import_day = import_day_counts
            .into_iter()
            .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .and_then(|(day, count)| (count > bulk_threshold).then_some(day));

        let genre_coverage = (with_genres as f64) / n_f;

        Self {
            total_tracks,
            d_r,
            f_pos,
            f_5,
            r_mean,
            t_rating,
            c_infl,
            delta_5,
            unplayed_share,
            t_play,
            alpha_r,
            plays_sorted,
            play_dates,
            play_p50_pos,
            play_p95_all,
            fg_p_min,
            bulk_import_day,
            genre_coverage,
            domain_counts,
        }
    }

    /// Adaptive `not_played_days` threshold for Forgotten Gems evaluated at `now`.
    ///
    /// Computes the 75th percentile of `(now - play_date)` in days clamped to `[30, 180]`,
    /// defaulting to `120` when the library has no recorded play dates.
    pub fn fg_d_min_at(&self, now: DateTime<Utc>) -> u32 {
        let n = self.play_dates.len();
        if n == 0 {
            return 120;
        }
        // `play_dates` is sorted ascending, so clamped ages `(now - dt).max(0)` are sorted
        // descending; reversing yields ascending ages in O(1) without allocating or re-sorting.
        let age_days_at = |asc_idx: usize| -> f64 {
            let dt = self.play_dates[n - 1 - asc_idx];
            ((now - dt).num_seconds().max(0) as f64) / 86_400.0
        };
        let dp_p75_days = if n == 1 {
            age_days_at(0)
        } else {
            let pos = 0.75 * ((n - 1) as f64);
            let lo = pos.floor() as usize;
            let hi = pos.ceil() as usize;
            let frac = pos - (lo as f64);
            age_days_at(lo) * (1.0 - frac) + age_days_at(hi) * frac
        };
        (dp_p75_days.round() as u32).clamp(30, 180)
    }

    /// Mid-rank empirical percentile of `play_count` across the owned library in `[0.0, 1.0]`.
    pub fn play_rank(&self, play_count: u64) -> f64 {
        if self.plays_sorted.is_empty() {
            return 0.5;
        }
        let lo = self.plays_sorted.partition_point(|&p| p < play_count);
        let hi = self.plays_sorted.partition_point(|&p| p <= play_count);
        0.5 * (lo + hi) as f64 / self.plays_sorted.len() as f64
    }
}

/// Target audio envelope, energy arc, diversity lambda, and instrumental-OST policy for a Moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MomentAudioProfile {
    pub ep_lo: f64,
    pub ep_hi: f64,
    pub ep_sigma: f64,
    pub bpm_lo: f64,
    pub bpm_hi: f64,
    pub bpm_sigma: f64,
    pub arc_start: f64,
    pub arc_mid: f64,
    pub arc_end: f64,
    pub mmr_lambda: f64,
    pub allow_ost_inst: bool,
}

impl MomentAudioProfile {
    /// Returns the audio target profile for any built-in Moment slug or the generic custom default.
    pub fn for_slug(slug: &str) -> Self {
        match slug {
            "drive" => Self {
                ep_lo: 0.50,
                ep_hi: 0.95,
                ep_sigma: 0.22,
                bpm_lo: 102.0,
                bpm_hi: 145.0,
                bpm_sigma: 22.0,
                arc_start: 0.52,
                arc_mid: 0.85,
                arc_end: 0.70,
                mmr_lambda: 0.62,
                allow_ost_inst: false,
            },
            "morning" => Self {
                ep_lo: 0.35,
                ep_hi: 0.80,
                ep_sigma: 0.22,
                bpm_lo: 95.0,
                bpm_hi: 132.0,
                bpm_sigma: 20.0,
                arc_start: 0.38,
                arc_mid: 0.65,
                arc_end: 0.75,
                mmr_lambda: 0.65,
                allow_ost_inst: false,
            },
            "focus" => Self {
                ep_lo: 0.00,
                ep_hi: 0.42,
                ep_sigma: 0.20,
                bpm_lo: 65.0,
                bpm_hi: 115.0,
                bpm_sigma: 20.0,
                arc_start: 0.35,
                arc_mid: 0.22,
                arc_end: 0.18,
                mmr_lambda: 0.76,
                allow_ost_inst: true,
            },
            "evening_unwind" => Self {
                ep_lo: 0.10,
                ep_hi: 0.55,
                ep_sigma: 0.22,
                bpm_lo: 72.0,
                bpm_hi: 115.0,
                bpm_sigma: 20.0,
                arc_start: 0.48,
                arc_mid: 0.36,
                arc_end: 0.25,
                mmr_lambda: 0.70,
                allow_ost_inst: true,
            },
            "dinner_groove" => Self {
                ep_lo: 0.25,
                ep_hi: 0.68,
                ep_sigma: 0.20,
                bpm_lo: 88.0,
                bpm_hi: 122.0,
                bpm_sigma: 18.0,
                arc_start: 0.38,
                arc_mid: 0.55,
                arc_end: 0.45,
                mmr_lambda: 0.70,
                allow_ost_inst: false,
            },
            "late_night" => Self {
                ep_lo: 0.00,
                ep_hi: 0.45,
                ep_sigma: 0.20,
                bpm_lo: 60.0,
                bpm_hi: 108.0,
                bpm_sigma: 20.0,
                arc_start: 0.40,
                arc_mid: 0.25,
                arc_end: 0.14,
                mmr_lambda: 0.78,
                allow_ost_inst: true,
            },
            "friday_night" => Self {
                ep_lo: 0.60,
                ep_hi: 1.00,
                ep_sigma: 0.20,
                bpm_lo: 108.0,
                bpm_hi: 145.0,
                bpm_sigma: 20.0,
                arc_start: 0.62,
                arc_mid: 0.88,
                arc_end: 0.92,
                mmr_lambda: 0.60,
                allow_ost_inst: false,
            },
            "rainy_day" => Self {
                ep_lo: 0.00,
                ep_hi: 0.48,
                ep_sigma: 0.20,
                bpm_lo: 65.0,
                bpm_hi: 112.0,
                bpm_sigma: 20.0,
                arc_start: 0.34,
                arc_mid: 0.42,
                arc_end: 0.24,
                mmr_lambda: 0.74,
                allow_ost_inst: true,
            },
            "snow_day" => Self {
                ep_lo: 0.00,
                ep_hi: 0.44,
                ep_sigma: 0.20,
                bpm_lo: 62.0,
                bpm_hi: 110.0,
                bpm_sigma: 20.0,
                arc_start: 0.30,
                arc_mid: 0.38,
                arc_end: 0.22,
                mmr_lambda: 0.75,
                allow_ost_inst: true,
            },
            "storm_night" => Self {
                ep_lo: 0.25,
                ep_hi: 0.72,
                ep_sigma: 0.22,
                bpm_lo: 75.0,
                bpm_hi: 125.0,
                bpm_sigma: 22.0,
                arc_start: 0.42,
                arc_mid: 0.64,
                arc_end: 0.38,
                mmr_lambda: 0.72,
                allow_ost_inst: true,
            },
            "sunny_day" => Self {
                ep_lo: 0.42,
                ep_hi: 0.88,
                ep_sigma: 0.22,
                bpm_lo: 96.0,
                bpm_hi: 134.0,
                bpm_sigma: 20.0,
                arc_start: 0.48,
                arc_mid: 0.76,
                arc_end: 0.72,
                mmr_lambda: 0.64,
                allow_ost_inst: false,
            },
            "sunday_morning" => Self {
                ep_lo: 0.05,
                ep_hi: 0.50,
                ep_sigma: 0.22,
                bpm_lo: 68.0,
                bpm_hi: 112.0,
                bpm_sigma: 20.0,
                arc_start: 0.24,
                arc_mid: 0.42,
                arc_end: 0.36,
                mmr_lambda: 0.72,
                allow_ost_inst: true,
            },
            _ => Self {
                ep_lo: 0.20,
                ep_hi: 0.80,
                ep_sigma: 0.28,
                bpm_lo: 80.0,
                bpm_hi: 130.0,
                bpm_sigma: 25.0,
                arc_start: 0.42,
                arc_mid: 0.62,
                arc_end: 0.50,
                mmr_lambda: 0.68,
                allow_ost_inst: false,
            },
        }
    }

    fn arc_target(&self, pos: usize, len: usize) -> f64 {
        if len <= 1 {
            return self.arc_mid;
        }
        let t = (pos as f64) / ((len - 1) as f64);
        if t <= 0.5 {
            self.arc_start + (self.arc_mid - self.arc_start) * (t * 2.0)
        } else {
            self.arc_mid + (self.arc_end - self.arc_mid) * ((t - 0.5) * 2.0)
        }
    }
}

/// Borrowed view of an owned catalog track passed to [`build_moment_mix`].
#[derive(Debug, Clone, Copy)]
pub struct MomentTrack<'a> {
    pub song_id: &'a str,
    pub artist: &'a str,
    pub artist_key: &'a str,
    pub title: &'a str,
    pub album: &'a str,
    pub rating: u8,
    pub starred: bool,
    pub play_count: u64,
    pub play_date: Option<DateTime<Utc>>,
    pub genres: &'a [String],
    pub moods: &'a [String],
    pub groupings: &'a [String],
    pub rg_track_gain: Option<f32>,
    pub bpm: Option<f32>,
    pub camelot_key: Option<CamelotKey>,
    pub domains: DomainScores,
}

/// Borrowed view of a pending fresh discovery track eligible for splicing.
#[derive(Debug, Clone, Copy)]
pub struct PendingFreshInput<'a> {
    pub index: usize,
    pub song_id: Option<&'a str>,
    pub artist: &'a str,
    pub artist_key: &'a str,
    pub title: &'a str,
    pub genres: &'a [String],
    pub moods: &'a [String],
    pub groupings: &'a [String],
    pub rg_track_gain: Option<f32>,
    pub bpm: Option<f32>,
    pub camelot_key: Option<CamelotKey>,
    pub domains: DomainScores,
}

/// Request parameters for building a Moment mix.
#[derive(Debug, Clone, Copy)]
pub struct MomentMixRequest<'a> {
    pub user_id: &'a str,
    pub slug: &'a str,
    pub date_key: &'a str,
    pub theme_tags: &'a [String],
    pub target_tracks: usize,
    pub owned_ratio: f32,
    pub now: DateTime<Utc>,
}

/// Transparent per-track scoring breakdown for diagnostics and testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MixScoreBreakdown {
    pub affinity: f64,
    pub recency: f64,
    pub context_fit: f64,
    pub domain_mult: f64,
    pub sonic_proto: Option<f64>,
    pub quantile_calibrated: bool,
    pub final_score: f64,
}

/// One sequenced slot in the returned Moment mix.
#[derive(Debug, Clone, PartialEq)]
pub enum SelectedMomentEntry {
    Owned {
        track_index: usize,
        matched_genre: Option<String>,
        breakdown: MixScoreBreakdown,
    },
    Fresh {
        pending_index: usize,
        fit_score: f64,
    },
}

/// Result of [`build_moment_mix`] including diagnostic calibration telemetry.
#[derive(Debug, Clone)]
pub struct MomentMixOutput {
    pub entries: Vec<SelectedMomentEntry>,
    pub pool_size: usize,
    pub tau: f64,
    pub half_life_h: f64,
    pub artist_cap: usize,
    pub energy_spread_weight: f64,
    pub quantile_mapped_count: usize,
}

struct SonicEnergyCalibration {
    energy_sorted: Vec<f64>,
    s_e: f64,
}

impl SonicEnergyCalibration {
    fn from_energies(mut energies: Vec<f64>) -> Self {
        energies.retain(|e| e.is_finite());
        energies.sort_by(f64::total_cmp);
        if energies.len() < 2 {
            return Self {
                energy_sorted: energies,
                s_e: 0.0,
            };
        }
        let p25 = percentile_sorted_f64(&energies, 0.25);
        let p75 = percentile_sorted_f64(&energies, 0.75);
        let iqr = (p75 - p25).max(0.0);
        let s_e = (iqr / 0.08).clamp(0.0, 1.0);
        Self {
            energy_sorted: energies,
            s_e,
        }
    }

    fn ep_cal(&self, energy: f32) -> f64 {
        if !energy.is_finite() {
            return 0.5;
        }
        let e = f64::from(energy);
        let abs_norm = ((e - 0.30) / 0.65).clamp(0.0, 1.0);
        if self.energy_sorted.is_empty() || self.s_e <= 0.0 {
            return abs_norm;
        }
        let lo = self.energy_sorted.partition_point(|&x| x < e);
        let hi = self.energy_sorted.partition_point(|&x| x <= e);
        let ecdf = 0.5 * (lo + hi) as f64 / (self.energy_sorted.len() as f64);
        (self.s_e * ecdf + (1.0 - self.s_e) * abs_norm).clamp(0.0, 1.0)
    }
}

struct PrototypeModel {
    centroids: Vec<Vec<f32>>,
    p10: f64,
    p95: f64,
}

impl PrototypeModel {
    fn score(&self, vec: &[f32]) -> f64 {
        let raw = self
            .centroids
            .iter()
            .map(|c| f64::from(dot_product_f32(vec, c)))
            .fold(f64::NEG_INFINITY, f64::max);
        if !raw.is_finite() {
            return 0.5;
        }
        ((raw - self.p10) / (self.p95 - self.p10).max(1e-5)).clamp(0.0, 1.0)
    }
}

struct DomainIntent {
    wants_kids: bool,
    wants_musical: bool,
    wants_ost: bool,
    wants_holiday: bool,
    wants_spoken: bool,
}

impl DomainIntent {
    fn from_request(slug: &str, theme_tags: &[String]) -> Self {
        let slug_lower = slug.to_ascii_lowercase();
        let has_tag = |needles: &[&str]| {
            theme_tags
                .iter()
                .any(|t| needles.iter().any(|n| whole_word_tag_match(t, n)))
        };
        Self {
            wants_kids: slug_lower.contains("kids")
                || slug_lower.contains("children")
                || has_tag(&["kids", "children", "lullaby", "nursery"]),
            wants_musical: slug_lower.contains("musical")
                || slug_lower.contains("disney")
                || slug_lower.contains("broadway")
                || has_tag(&["musical", "disney", "broadway", "showtunes"]),
            wants_ost: slug_lower.contains("soundtrack")
                || slug_lower.contains("ost")
                || has_tag(&["soundtrack", "ost", "film score", "video game"]),
            wants_holiday: slug_lower.contains("holiday")
                || slug_lower.contains("christmas")
                || slug_lower.contains("xmas")
                || has_tag(&["christmas", "holiday", "noel", "xmas"]),
            wants_spoken: slug_lower.contains("spoken")
                || slug_lower.contains("comedy")
                || slug_lower.contains("podcast")
                || has_tag(&["spoken word", "comedy", "podcast", "audiobook"]),
        }
    }
}

const MT_BACKGROUND: u8 = 3;
const MT_CALM: u8 = 5;
const MT_COOL: u8 = 9;
const MT_DARK: u8 = 11;
const MT_DEEP: u8 = 12;
const MT_DRAMATIC: u8 = 15;
const MT_DREAM: u8 = 16;
const MT_ENERGETIC: u8 = 18;
const MT_GROOVY: u8 = 25;
const MT_HOPEFUL: u8 = 29;
const MT_MEDITATIVE: u8 = 32;
const MT_MELANCHOLIC: u8 = 33;
const MT_PARTY: u8 = 38;
const MT_POSITIVE: u8 = 39;
const MT_RELAXING: u8 = 41;
const MT_ROMANTIC: u8 = 43;
const MT_SLOW: u8 = 46;
const MT_SOFT: u8 = 47;
const MT_SUMMER: u8 = 51;
const MT_UPBEAT: u8 = 54;
const MT_UPLIFTING: u8 = 55;

const NOISY_PRIOR_MAX_SHARE: f64 = 0.15;

struct PriorBuilder {
    high_sum: f64,
    high_w: f64,
    noisy_sum: f64,
    noisy_w: f64,
}

impl PriorBuilder {
    fn new() -> Self {
        Self {
            high_sum: 0.0,
            high_w: 0.0,
            noisy_sum: 0.0,
            noisy_w: 0.0,
        }
    }

    fn high(&mut self, value: Option<f32>, weight: f64) {
        if let Some(v) = value {
            self.high_sum += f64::from(v).clamp(0.0, 1.0) * weight;
            self.high_w += weight;
        }
    }

    fn high_inv(&mut self, value: Option<f32>, weight: f64) {
        if let Some(v) = value {
            self.high_sum += (1.0 - f64::from(v).clamp(0.0, 1.0)) * weight;
            self.high_w += weight;
        }
    }

    fn high_target(&mut self, value: Option<f32>, target: f64, weight: f64) {
        if let Some(v) = value {
            let x = f64::from(v).clamp(0.0, 1.0);
            let fit = (1.0 - (x - target).abs() * 1.5).clamp(0.0, 1.0);
            self.high_sum += fit * weight;
            self.high_w += weight;
        }
    }

    fn noisy(&mut self, value: Option<f32>, weight: f64) {
        if let Some(v) = value {
            self.noisy_sum += f64::from(v).clamp(0.0, 1.0) * weight;
            self.noisy_w += weight;
        }
    }

    fn noisy_inv(&mut self, value: Option<f32>, weight: f64) {
        if let Some(v) = value {
            self.noisy_sum += (1.0 - f64::from(v).clamp(0.0, 1.0)) * weight;
            self.noisy_w += weight;
        }
    }

    fn moodtheme_max(&mut self, sem: &SonicSemanticMeta, indices: &[u8], weight: f64) {
        if !sem.has_moodtheme() || indices.is_empty() {
            return;
        }
        let max_p = indices
            .iter()
            .map(|&idx| f64::from(sem.moodtheme_prob(idx)))
            .fold(0.0f64, f64::max);
        self.noisy_sum += max_p.clamp(0.0, 1.0) * weight;
        self.noisy_w += weight;
    }

    fn finish(self) -> Option<f64> {
        if self.high_w <= 0.0 {
            return None;
        }
        let high_avg = self.high_sum / self.high_w;
        if self.noisy_w > 0.0 {
            let noisy_avg = self.noisy_sum / self.noisy_w;
            let noisy_share =
                (self.noisy_w / (self.high_w + self.noisy_w)).min(NOISY_PRIOR_MAX_SHARE);
            Some(((1.0 - noisy_share) * high_avg + noisy_share * noisy_avg).clamp(0.0, 1.0))
        } else {
            Some(high_avg.clamp(0.0, 1.0))
        }
    }
}

/// Computes a zero-shot Sonic v2 semantic fit prior in `[0.0, 1.0]` for the 12 built-in Moment
/// slugs, returning `None` for custom/unknown slugs or when no relevant head values exist.
///
/// At least 85% of effective weight always rests on high-accuracy heads (`p_instrumental`,
/// `p_aggressive`, `p_danceable`, `p_acoustic`, `p_relaxed`, `p_engagement`, `p_approachability`),
/// with at most 15% reserved for noisier tie-breakers (`p_happy`, `p_sad`, `p_party`, MoodTheme).
fn semantic_moment_prior(slug: &str, sem: &SonicSemanticMeta) -> Option<f64> {
    let mut b = PriorBuilder::new();
    match slug {
        "focus" => {
            b.high(sem.p_instrumental(), 0.34);
            b.high(sem.p_relaxed(), 0.26);
            b.high_inv(sem.p_aggressive(), 0.20);
            b.high_inv(sem.p_danceable(), 0.08);
            b.noisy_inv(sem.p_party(), 0.06);
            b.moodtheme_max(sem, &[MT_BACKGROUND, MT_CALM, MT_MEDITATIVE], 0.06);
        }
        "drive" => {
            b.high(sem.p_engagement(), 0.30);
            b.high(sem.p_danceable(), 0.25);
            b.high(sem.p_approachability(), 0.20);
            b.high_inv(sem.p_relaxed(), 0.15);
            b.moodtheme_max(sem, &[MT_ENERGETIC, MT_UPBEAT], 0.10);
        }
        "friday_night" => {
            b.high(sem.p_danceable(), 0.34);
            b.high(sem.p_engagement(), 0.26);
            b.high(sem.p_approachability(), 0.18);
            b.high_inv(sem.p_relaxed(), 0.08);
            b.noisy(sem.p_party(), 0.08);
            b.moodtheme_max(sem, &[MT_PARTY, MT_GROOVY], 0.06);
        }
        "late_night" => {
            let ac_or_inst = match (sem.p_acoustic(), sem.p_instrumental()) {
                (Some(a), Some(i)) => Some(a.max(i)),
                (Some(a), None) => Some(a),
                (None, Some(i)) => Some(i),
                (None, None) => None,
            };
            b.high(sem.p_relaxed(), 0.30);
            b.high_inv(sem.p_aggressive(), 0.26);
            b.high(ac_or_inst, 0.22);
            b.high_inv(sem.p_danceable(), 0.10);
            b.noisy_inv(sem.p_party(), 0.06);
            b.moodtheme_max(sem, &[MT_DARK, MT_DEEP, MT_DREAM, MT_SLOW], 0.06);
        }
        "evening_unwind" => {
            b.high(sem.p_relaxed(), 0.34);
            b.high(sem.p_acoustic(), 0.24);
            b.high_inv(sem.p_aggressive(), 0.22);
            b.high(sem.p_approachability(), 0.08);
            b.noisy_inv(sem.p_party(), 0.05);
            b.moodtheme_max(sem, &[MT_RELAXING, MT_SOFT], 0.07);
        }
        "rainy_day" => {
            b.high(sem.p_relaxed(), 0.30);
            b.high(sem.p_acoustic(), 0.26);
            b.high_inv(sem.p_aggressive(), 0.22);
            b.high(sem.p_instrumental(), 0.10);
            b.noisy(sem.p_sad(), 0.05);
            b.moodtheme_max(sem, &[MT_MELANCHOLIC, MT_SOFT, MT_RELAXING], 0.07);
        }
        "snow_day" => {
            b.high(sem.p_relaxed(), 0.30);
            b.high(sem.p_acoustic(), 0.24);
            b.high_inv(sem.p_aggressive(), 0.22);
            b.high(sem.p_instrumental(), 0.12);
            b.noisy(sem.p_sad(), 0.04);
            b.moodtheme_max(sem, &[MT_SOFT, MT_CALM, MT_MELANCHOLIC], 0.08);
        }
        "sunday_morning" => {
            b.high(sem.p_relaxed(), 0.28);
            b.high(sem.p_acoustic(), 0.26);
            b.high_inv(sem.p_aggressive(), 0.22);
            b.high(sem.p_approachability(), 0.12);
            b.noisy(sem.p_happy(), 0.05);
            b.moodtheme_max(sem, &[MT_HOPEFUL, MT_RELAXING, MT_SOFT], 0.07);
        }
        "morning" => {
            b.high(sem.p_approachability(), 0.26);
            b.high(sem.p_engagement(), 0.22);
            b.high(sem.p_danceable(), 0.20);
            b.high_inv(sem.p_aggressive(), 0.20);
            b.noisy(sem.p_happy(), 0.06);
            b.moodtheme_max(sem, &[MT_UPLIFTING, MT_POSITIVE, MT_HOPEFUL], 0.06);
        }
        "sunny_day" => {
            b.high(sem.p_approachability(), 0.24);
            b.high(sem.p_danceable(), 0.23);
            b.high(sem.p_engagement(), 0.20);
            b.high_inv(sem.p_aggressive(), 0.20);
            b.noisy(sem.p_happy(), 0.05);
            b.noisy_inv(sem.p_sad(), 0.03);
            b.moodtheme_max(sem, &[MT_SUMMER, MT_UPLIFTING, MT_POSITIVE], 0.05);
        }
        "dinner_groove" => {
            b.high(sem.p_approachability(), 0.26);
            b.high(sem.p_danceable(), 0.22);
            b.high(sem.p_relaxed(), 0.20);
            b.high_inv(sem.p_aggressive(), 0.20);
            b.moodtheme_max(sem, &[MT_COOL, MT_GROOVY, MT_ROMANTIC], 0.12);
        }
        "storm_night" => {
            b.high(sem.p_engagement(), 0.32);
            b.high_target(sem.p_aggressive(), 0.55, 0.24);
            b.high_inv(sem.p_relaxed(), 0.18);
            b.high_inv(sem.p_approachability(), 0.14);
            b.noisy_inv(sem.p_party(), 0.05);
            b.moodtheme_max(sem, &[MT_DARK, MT_DRAMATIC], 0.07);
        }
        _ => return None,
    }
    b.finish()
}

fn blend_sonic_core(
    proto: Option<f64>,
    sem_prior: Option<f64>,
    ep_fit: f64,
    bpm_fit: f64,
) -> f64 {
    match (proto, sem_prior) {
        (Some(p), Some(sp)) => 0.40 * p + 0.30 * sp + 0.20 * ep_fit + 0.10 * bpm_fit,
        (None, Some(sp)) => 0.45 * sp + 0.35 * ep_fit + 0.20 * bpm_fit,
        (Some(p), None) => 0.50 * p + 0.35 * ep_fit + 0.15 * bpm_fit,
        (None, None) => 0.70 * ep_fit + 0.30 * bpm_fit,
    }
}

fn domain_multiplier(
    domains: &DomainScores,
    p_instrumental: Option<f32>,
    profile: &MomentAudioProfile,
    intent: &DomainIntent,
    total_tracks: usize,
    counts: &DomainCounts,
) -> f64 {
    let total = total_tracks;
    let mut dm = 1.0f64;

    if domains.spoken >= 0.45 && !intent.wants_spoken {
        let factor = if counts.has_specialist_escape(total, counts.spoken) {
            0.50
        } else {
            0.0
        };
        dm = dm.min(factor);
    }
    if domains.holiday >= 0.55 && !intent.wants_holiday {
        let factor = if counts.has_specialist_escape(total, counts.holiday) {
            0.50
        } else {
            0.0
        };
        dm = dm.min(factor);
    }
    if domains.kids >= 0.55 && !intent.wants_kids {
        let factor = if counts.has_specialist_escape(total, counts.kids) {
            0.50
        } else {
            0.0
        };
        dm = dm.min(factor);
    }
    if domains.musical >= 0.55 && !intent.wants_musical {
        let factor = if counts.has_specialist_escape(total, counts.musical) {
            0.50
        } else {
            0.0
        };
        dm = dm.min(factor);
    }
    if domains.ost >= 0.55 && !intent.wants_ost {
        let escape_ost = counts.has_specialist_escape(total, counts.ost);
        let factor = if profile.allow_ost_inst {
            match p_instrumental {
                Some(p) if p >= 0.60 => 0.95,
                Some(p) if p < 0.40 => {
                    if escape_ost {
                        0.55
                    } else {
                        0.35
                    }
                }
                _ => 0.75,
            }
        } else if escape_ost {
            0.55
        } else {
            0.25
        };
        dm = dm.min(factor);
    }

    dm
}

fn band_fit(x: f64, lo: f64, hi: f64, sigma: f64) -> f64 {
    if !x.is_finite() {
        return 0.5;
    }
    let dist = if x < lo {
        lo - x
    } else if x > hi {
        x - hi
    } else {
        0.0
    };
    let s = sigma.max(1e-6);
    (-0.5 * (dist / s).powi(2)).exp()
}

fn octave_bpm_fit(bpm: Option<f32>, profile: &MomentAudioProfile) -> f64 {
    let Some(b) = bpm.filter(|v| v.is_finite() && *v > 0.0) else {
        return 0.5;
    };
    let b = f64::from(b);
    let direct = band_fit(b, profile.bpm_lo, profile.bpm_hi, profile.bpm_sigma);
    let double = 0.85 * band_fit(b * 2.0, profile.bpm_lo, profile.bpm_hi, profile.bpm_sigma);
    let half = 0.85 * band_fit(b * 0.5, profile.bpm_lo, profile.bpm_hi, profile.bpm_sigma);
    direct.max(double).max(half)
}

fn rg_energy_proxy(rg_db: f32) -> f64 {
    ((-f64::from(rg_db) + 4.0) / 14.0).clamp(0.0, 1.0)
}

fn percentile_sorted_u64(sorted: &[u64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0] as f64;
    }
    let pos = p.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    (sorted[lo] as f64) * (1.0 - frac) + (sorted[hi] as f64) * frac
}

fn percentile_sorted_f64(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn fnv_mix(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= u64::from(b);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
    *hash ^= 0xff;
    *hash = hash.wrapping_mul(FNV_PRIME);
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

pub(crate) fn deterministic_gumbel(user_id: &str, slug: &str, date_key: &str, item_id: &str) -> f64 {
    let mut h = FNV_OFFSET_BASIS;
    fnv_mix(&mut h, user_id.as_bytes());
    fnv_mix(&mut h, slug.as_bytes());
    fnv_mix(&mut h, b":adp2");
    fnv_mix(&mut h, date_key.as_bytes());
    fnv_mix(&mut h, item_id.as_bytes());
    let mixed = splitmix64(h);
    let u = ((mixed >> 11) as f64 + 0.5) / ((1u64 << 53) as f64);
    let u = u.clamp(1e-12, 1.0 - 1e-12);
    -(-u.ln()).ln()
}

pub(crate) fn compute_affinity(
    rating: u8,
    starred: bool,
    play_count: u64,
    shape: &LibraryShapeProfile,
) -> f64 {
    let r_score = if rating == 5 {
        (0.50 + 0.36 * shape.c_infl + shape.delta_5).clamp(0.0, 1.0)
    } else if rating == 4 && starred {
        (0.50 + 0.38 * shape.c_infl).clamp(0.0, 1.0)
    } else if rating == 4 || starred {
        (0.50 + 0.36 * shape.c_infl).clamp(0.0, 1.0)
    } else if rating == 3 {
        0.55
    } else {
        0.50
    };

    let p_rank = shape.play_rank(play_count);
    let p_score = (0.50 + shape.t_play * (p_rank - 0.50)).clamp(0.0, 1.0);
    (shape.alpha_r * r_score + (1.0 - shape.alpha_r) * p_score).clamp(0.0, 1.0)
}

fn match_theme_tags<'a>(
    genres: &'a [String],
    moods: &'a [String],
    groupings: &'a [String],
    theme_tags: &[String],
    cache: &mut HashMap<&'a str, Option<usize>>,
) -> (bool, Option<String>, bool) {
    let has_any = !genres.is_empty() || !moods.is_empty() || !groupings.is_empty();
    if theme_tags.is_empty() {
        return (false, None, has_any);
    }
    for raw in genres.iter().chain(moods.iter()).chain(groupings.iter()) {
        let hit = *cache.entry(raw.as_str()).or_insert_with(|| {
            theme_tags
                .iter()
                .position(|theme| whole_word_tag_match(raw, theme))
        });
        if let Some(idx) = hit {
            return (true, Some(theme_tags[idx].clone()), true);
        }
    }
    (false, None, has_any)
}

fn fit_spherical_kmeans(snap: &SonicSnapshot, anchor_sonic_indices: &[usize]) -> Vec<Vec<f32>> {
    let dim = snap.dim();
    let n = anchor_sonic_indices.len();
    if dim == 0 || n < 3 {
        return Vec::new();
    }

    let k = (n / 15).clamp(1, 3).min(n);

    // Deterministic furthest-first initialization starting from anchor 0.
    let mut centroids: Vec<Vec<f32>> = Vec::with_capacity(k);
    let mut first = snap.vector_at(anchor_sonic_indices[0]).to_vec();
    if !l2_normalize(&mut first) {
        return Vec::new();
    }
    centroids.push(first);

    while centroids.len() < k {
        let mut best_anchor = 0usize;
        let mut lowest_max_sim = f32::INFINITY;
        for (a_pos, &sidx) in anchor_sonic_indices.iter().enumerate() {
            let v = snap.vector_at(sidx);
            let max_sim = centroids
                .iter()
                .map(|c| dot_product_f32(v, c))
                .fold(f32::NEG_INFINITY, f32::max);
            if max_sim < lowest_max_sim {
                lowest_max_sim = max_sim;
                best_anchor = a_pos;
            }
        }
        let mut next = snap.vector_at(anchor_sonic_indices[best_anchor]).to_vec();
        if !l2_normalize(&mut next) {
            break;
        }
        centroids.push(next);
    }

    let k_actual = centroids.len();
    if k_actual == 1 {
        let mut mean = vec![0.0f32; dim];
        for &sidx in anchor_sonic_indices {
            let v = snap.vector_at(sidx);
            for (acc, &x) in mean.iter_mut().zip(v.iter()) {
                *acc += x;
            }
        }
        if l2_normalize(&mut mean) {
            centroids[0] = mean;
        }
        return centroids;
    }

    let mut assignments = vec![usize::MAX; n];
    let mut sums = vec![vec![0.0f32; dim]; k_actual];
    let mut counts = vec![0usize; k_actual];

    for _ in 0..SPHERICAL_KMEANS_MAX_ITERS {
        let mut changed = false;
        for (a_pos, &sidx) in anchor_sonic_indices.iter().enumerate() {
            let v = snap.vector_at(sidx);
            let mut best_c = 0usize;
            let mut best_sim = f32::NEG_INFINITY;
            for (c_idx, c) in centroids.iter().enumerate() {
                let sim = dot_product_f32(v, c);
                if sim > best_sim {
                    best_sim = sim;
                    best_c = c_idx;
                }
            }
            if assignments[a_pos] != best_c {
                assignments[a_pos] = best_c;
                changed = true;
            }
        }
        if !changed {
            break;
        }

        for s in &mut sums {
            s.fill(0.0);
        }
        counts.fill(0);

        for (a_pos, &c_idx) in assignments.iter().enumerate() {
            let v = snap.vector_at(anchor_sonic_indices[a_pos]);
            counts[c_idx] += 1;
            for (acc, &x) in sums[c_idx].iter_mut().zip(v.iter()) {
                *acc += x;
            }
        }
        for c_idx in 0..k_actual {
            if counts[c_idx] > 0 && l2_normalize(&mut sums[c_idx]) {
                centroids[c_idx].copy_from_slice(&sums[c_idx]);
            }
        }
    }

    centroids
}

fn mean_and_std(values: &[f64]) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    let n = values.len() as f64;
    let mean = values.iter().sum::<f64>() / n;
    let var = values.iter().map(|&x| (x - mean).powi(2)).sum::<f64>() / n;
    (mean, var.sqrt())
}

pub(crate) fn pool_half_life_days(pool_size: usize, target: usize) -> f64 {
    let ratio = (pool_size as f64) / (target.max(1) as f64);
    ((24.0 * (1.0 + ratio).ln()).clamp(12.0, 336.0) / 24.0).max(1e-3)
}

pub(crate) fn pool_tau(pool_size: usize, target: usize) -> f64 {
    let ratio = (pool_size as f64) / (target.max(1) as f64);
    (0.07 + 0.015 * (1.0 + ratio).ln()).clamp(0.06, 0.18)
}

pub(crate) fn adaptive_artist_cap(artist_counts: &HashMap<&str, usize>, target: usize) -> usize {
    if target == 0 || artist_counts.is_empty() {
        return 2;
    }
    let max_count = artist_counts.values().copied().max().unwrap_or(1);
    let total: usize = artist_counts.values().sum();
    let effective_target = target.min(total);
    let mut cap = 2usize;
    while cap < max_count {
        let capacity: usize = artist_counts.values().map(|&c| c.min(cap)).sum();
        if capacity >= effective_target {
            break;
        }
        cap += 1;
    }
    cap
}

/// Computes the exact average pairwise dot product `||mean(v)||^2` over indexed shortlist vectors
/// in `O(m * d)` time so anisotropic embedding spaces do not unfairly penalize indexed tracks
/// relative to unindexed tracks during MMR diversity selection.
pub(crate) fn shortlist_cosine_baseline(snap: &SonicSnapshot, sonic_indices: &[Option<usize>]) -> f64 {
    let dim = snap.dim();
    if dim == 0 {
        return 0.0;
    }
    let mut mean = vec![0.0f64; dim];
    let mut count = 0usize;
    for &sidx in sonic_indices {
        if let Some(idx) = sidx {
            let v = snap.vector_at(idx);
            for (acc, &x) in mean.iter_mut().zip(v.iter()) {
                *acc += f64::from(x);
            }
            count += 1;
        }
    }
    if count < 2 {
        return 0.0;
    }
    let inv = 1.0 / (count as f64);
    let norm_sq: f64 = mean.iter().map(|&x| (x * inv).powi(2)).sum();
    norm_sq.clamp(0.0, 0.90)
}

#[derive(Clone, Copy)]
pub(crate) struct SeqNode<'a> {
    pub(crate) artist_key: &'a str,
    pub(crate) ep: f64,
    pub(crate) bpm: Option<f32>,
    pub(crate) camelot: Option<CamelotKey>,
    pub(crate) sonic_idx: Option<usize>,
}

fn transition_cost(a: &SeqNode<'_>, b: &SeqNode<'_>, sonic: Option<&SonicSnapshot>) -> f64 {
    let cos_term = match (sonic, a.sonic_idx, b.sonic_idx) {
        (Some(snap), Some(ia), Some(ib)) => {
            let cos = f64::from(dot_product_f32(snap.vector_at(ia), snap.vector_at(ib)));
            1.0 - cos.clamp(0.0, 1.0)
        }
        _ => 0.5,
    };
    let ep_diff = (a.ep - b.ep).abs();
    let bpm_term = match (a.bpm, b.bpm) {
        (Some(ba), Some(bb)) => 1.0 - f64::from(bpm_compatibility(ba, bb)),
        _ => 0.5,
    };
    let camelot_term = match (a.camelot, b.camelot) {
        (Some(ka), Some(kb)) => 1.0 - f64::from(ka.compatibility(kb)),
        _ => 0.5,
    };
    let artist_penalty = if a.artist_key == b.artist_key {
        3.0
    } else {
        0.0
    };
    0.85 * cos_term + 1.15 * ep_diff + 0.35 * bpm_term + 0.25 * camelot_term + artist_penalty
}

fn sequence_cost(order: &[usize], ep: &[f64], target_ep: &[f64], trans: &[Vec<f64>]) -> f64 {
    let mut cost = 0.0;
    for (pos, &idx) in order.iter().enumerate() {
        cost += 1.4 * (ep[idx] - target_ep[pos]).abs();
        if pos > 0 {
            cost += trans[order[pos - 1]][idx];
        }
    }
    cost
}

pub(crate) fn sequence_owned_two_opt(
    nodes: &[SeqNode<'_>],
    target_ep: &[f64],
    sonic: Option<&SonicSnapshot>,
) -> Vec<usize> {
    let n = nodes.len();
    if n <= 1 {
        return (0..n).collect();
    }

    let ep: Vec<f64> = nodes.iter().map(|node| node.ep).collect();
    let owned_targets: Vec<f64>;
    let target_ep = if target_ep.len() == n {
        target_ep
    } else {
        owned_targets = (0..n)
            .map(|pos| target_ep.get(pos).copied().unwrap_or(0.5))
            .collect();
        &owned_targets
    };
    let mut trans = vec![vec![0.0f64; n]; n];
    for i in 0..n {
        for j in (i + 1)..n {
            let c = transition_cost(&nodes[i], &nodes[j], sonic);
            trans[i][j] = c;
            trans[j][i] = c;
        }
    }

    // Greedy arc + transition seed.
    let mut used = vec![false; n];
    let mut order = Vec::with_capacity(n);

    let first = (0..n)
        .min_by(|&a, &b| {
            let ca = 1.4 * (ep[a] - target_ep[0]).abs();
            let cb = 1.4 * (ep[b] - target_ep[0]).abs();
            ca.total_cmp(&cb).then_with(|| a.cmp(&b))
        })
        .unwrap_or(0);
    used[first] = true;
    order.push(first);

    for &target in &target_ep[1..] {
        let prev = *order.last().unwrap();
        let next = (0..n)
            .filter(|&i| !used[i])
            .min_by(|&a, &b| {
                let ca = 1.4 * (ep[a] - target).abs() + trans[prev][a];
                let cb = 1.4 * (ep[b] - target).abs() + trans[prev][b];
                ca.total_cmp(&cb).then_with(|| a.cmp(&b))
            })
            .unwrap();
        used[next] = true;
        order.push(next);
    }

    // Bounded deterministic 2-opt refinement (<= 10 sweeps).
    let mut best_cost = sequence_cost(&order, &ep, target_ep, &trans);
    for _ in 0..TWO_OPT_MAX_SWEEPS {
        let mut improved = false;
        for i in 0..n {
            for j in (i + 1)..n {
                order[i..=j].reverse();
                let cand_cost = sequence_cost(&order, &ep, target_ep, &trans);
                if cand_cost + 1e-9 < best_cost {
                    best_cost = cand_cost;
                    improved = true;
                } else {
                    order[i..=j].reverse();
                }
            }
        }
        if !improved {
            break;
        }
    }

    order
}

struct EligibleOwned {
    track_index: usize,
    dm: f64,
    aff: f64,
    rec_m: f64,
    tag_hit: bool,
    matched_genre: Option<String>,
    base_score: f64,
    sonic_idx: Option<usize>,
    ep_cal: Option<f64>,
    eff_bpm: Option<f32>,
    eff_camelot: Option<CamelotKey>,
    sem_prior: Option<f64>,
    sonic_proto: Option<f64>,
    context_fit: f64,
    quantile_calibrated: bool,
    final_score: f64,
    g_key: f64,
}

/// Runs the full 7-stage adaptive Moment mix pipeline.
pub fn build_moment_mix(
    req: &MomentMixRequest<'_>,
    owned: &[MomentTrack<'_>],
    pending_fresh: &[PendingFreshInput<'_>],
    shape: &LibraryShapeProfile,
    sonic: Option<&SonicSnapshot>,
) -> MomentMixOutput {
    if req.target_tracks == 0 || (owned.is_empty() && pending_fresh.is_empty()) {
        return MomentMixOutput {
            entries: Vec::new(),
            pool_size: 0,
            tau: 0.08,
            half_life_h: 24.0,
            artist_cap: 2,
            energy_spread_weight: 0.0,
            quantile_mapped_count: 0,
        };
    }

    let profile = MomentAudioProfile::for_slug(req.slug);
    let intent = DomainIntent::from_request(req.slug, req.theme_tags);
    let snap = sonic.filter(|s| !s.is_empty() && s.dim() > 0);
    let track_semantic = |song_id: &str| -> Option<&SonicSemanticMeta> {
        snap.and_then(|s| s.get_meta(song_id))
            .and_then(|m| m.semantic.as_deref())
    };

    // Fuse metadata domains with Sonic v2 acoustic domains for owned tracks so specialist escape
    // (>= 45%) reflects acoustically detected domains as well.
    let fused_owned_domains: Vec<DomainScores> = owned
        .iter()
        .map(|t| fuse_sonic_domains(t.domains, track_semantic(t.song_id)))
        .collect();
    let effective_total = if owned.is_empty() {
        shape.total_tracks
    } else {
        owned.len()
    };
    let effective_domain_counts = if owned.is_empty() {
        shape.domain_counts
    } else {
        count_domains(&fused_owned_domains)
    };

    // Pre-screen pending fresh tracks so owned_target can absorb unused fresh slots.
    let eligible_fresh_preview: Vec<(usize, f64)> = pending_fresh
        .iter()
        .enumerate()
        .filter_map(|(pos, f)| {
            let sem = f.song_id.and_then(track_semantic);
            let domains = fuse_sonic_domains(f.domains, sem);
            let p_inst = sem.and_then(SonicSemanticMeta::p_instrumental);
            let dm = domain_multiplier(
                &domains,
                p_inst,
                &profile,
                &intent,
                effective_total,
                &effective_domain_counts,
            );
            (dm > 0.05).then_some((pos, dm))
        })
        .collect();

    let owned_ratio = if req.owned_ratio.is_finite() {
        f64::from(req.owned_ratio).clamp(0.0, 1.0)
    } else {
        0.75
    };
    let desired_fresh_raw = if owned.is_empty() {
        req.target_tracks
    } else if eligible_fresh_preview.is_empty() {
        0
    } else {
        let base_owned = ((req.target_tracks as f64) * owned_ratio).round() as usize;
        req.target_tracks
            .saturating_sub(base_owned.min(req.target_tracks))
    };
    let fresh_budget = desired_fresh_raw.min(eligible_fresh_preview.len());
    let owned_target = if owned.is_empty() {
        0
    } else {
        req.target_tracks.saturating_sub(fresh_budget)
    };

    // Stage 1: Eligibility + context-scoped domain_mult (fused metadata + Sonic v2 domains).
    let mut non_disliked: Vec<(usize, f64)> = Vec::with_capacity(owned.len());
    let mut kept: Vec<(usize, f64)> = Vec::with_capacity(owned.len());
    for (idx, t) in owned.iter().enumerate() {
        if matches!(t.rating, 1 | 2) {
            continue;
        }
        let p_inst = track_semantic(t.song_id).and_then(SonicSemanticMeta::p_instrumental);
        let dm = domain_multiplier(
            &fused_owned_domains[idx],
            p_inst,
            &profile,
            &intent,
            effective_total,
            &effective_domain_counts,
        );
        non_disliked.push((idx, dm));
        if dm > 0.01 {
            kept.push((idx, dm));
        }
    }
    if kept.is_empty() && !non_disliked.is_empty() {
        kept = non_disliked.into_iter().map(|(idx, _)| (idx, 0.05)).collect();
    }

    let pool_size = kept.len();
    let h_days = pool_half_life_days(pool_size, owned_target);
    let half_life_h = h_days * 24.0;
    let tau = pool_tau(pool_size, owned_target);

    // Stage 2 & Stage 3 (non-Sonic base score B(i) + Sonic metadata lookup).
    let tag_mult = (shape.genre_coverage / 0.75).clamp(0.25, 1.0);
    let w_tag = 0.45 * tag_mult;
    let mut tag_cache: HashMap<&str, Option<usize>> = HashMap::new();

    let mut items: Vec<EligibleOwned> = Vec::with_capacity(pool_size);
    let mut raw_energies: Vec<f64> = Vec::new();

    for (track_index, dm) in kept {
        let t = &owned[track_index];
        let aff = compute_affinity(t.rating, t.starred, t.play_count, shape);
        let rec_m = match t.play_date {
            None => 1.0,
            Some(dt) => {
                let days = ((req.now - dt).num_seconds().max(0) as f64) / 86_400.0;
                1.0 - 0.85 * 2.0_f64.powf(-days / h_days)
            }
        };

        let (tag_hit, matched_genre, has_any_tags) = match_theme_tags(
            t.genres,
            t.moods,
            t.groupings,
            req.theme_tags,
            &mut tag_cache,
        );
        let tag_score = if req.theme_tags.is_empty() {
            0.70
        } else if tag_hit {
            1.0
        } else if has_any_tags {
            0.25
        } else {
            0.40
        };

        let context_base = if let Some(rg_db) = t.rg_track_gain.filter(|v| v.is_finite()) {
            let rg_ep = rg_energy_proxy(rg_db);
            let rg_fit = band_fit(rg_ep, profile.ep_lo, profile.ep_hi, profile.ep_sigma);
            0.85 * tag_score + 0.15 * rg_fit
        } else {
            tag_score
        };

        let base_score = ((1.0 - w_tag) * aff + w_tag * context_base) * rec_m * dm;

        let sonic_idx = snap.and_then(|s| s.index_of(t.song_id));
        let (eff_bpm, eff_camelot) = if let (Some(s), Some(sidx)) = (snap, sonic_idx) {
            let meta = s.meta_at(sidx);
            if let Some(e) = meta.energy.filter(|v| v.is_finite()) {
                raw_energies.push(f64::from(e));
            }
            let bpm = t
                .bpm
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| meta.bpm.filter(|v| v.is_finite() && *v > 0.0));
            let camelot = t
                .camelot_key
                .or_else(|| meta.camelot_key.as_deref().and_then(CamelotKey::parse));
            (bpm, camelot)
        } else {
            (t.bpm.filter(|v| v.is_finite() && *v > 0.0), t.camelot_key)
        };

        items.push(EligibleOwned {
            track_index,
            dm,
            aff,
            rec_m,
            tag_hit,
            matched_genre,
            base_score,
            sonic_idx,
            ep_cal: None,
            eff_bpm,
            eff_camelot,
            sem_prior: None,
            sonic_proto: None,
            context_fit: context_base,
            quantile_calibrated: false,
            final_score: base_score,
            g_key: 0.0,
        });
    }

    let cal = SonicEnergyCalibration::from_energies(raw_energies);

    // Populate calibrated sonic energy and Sonic v2 semantic priors for indexed tracks.
    let mut indexed_positions: Vec<usize> = Vec::new();
    if let Some(s) = snap {
        for (pos, item) in items.iter_mut().enumerate() {
            if let Some(sidx) = item.sonic_idx {
                indexed_positions.push(pos);
                let meta = s.meta_at(sidx);
                item.ep_cal = meta
                    .energy
                    .filter(|v| v.is_finite())
                    .map(|e| cal.ep_cal(e));
                item.sem_prior = meta
                    .semantic
                    .as_deref()
                    .and_then(|sem| semantic_moment_prior(req.slug, sem));
            }
        }
    }

    // Stage 3b: 3-tier anchor selection (Tier 1 metadata tags -> Tier 2 zero-shot v2 priors
    // -> Tier 3 fallback) for few-shot multimodal 1280-dim prototypes.
    let proto_model: Option<PrototypeModel> = if let Some(s) = snap {
        let mut strict_anchors: Vec<(&str, usize)> = Vec::new();
        let mut relaxed_anchors: Vec<(&str, usize)> = Vec::new();
        for &pos in &indexed_positions {
            let item = &items[pos];
            let t = &owned[item.track_index];
            if item.dm >= 0.50 && item.tag_hit {
                let sidx = item.sonic_idx.unwrap();
                relaxed_anchors.push((t.song_id, sidx));
                if let Some(ep) = item.ep_cal {
                    if ep >= profile.ep_lo - 0.10 && ep <= profile.ep_hi + 0.10 {
                        strict_anchors.push((t.song_id, sidx));
                    }
                }
            }
        }
        let tier1_anchors = if strict_anchors.len() >= 6 {
            strict_anchors
        } else {
            relaxed_anchors
        };

        let mut chosen_anchors = if tier1_anchors.len() >= 6 {
            tier1_anchors
        } else {
            let mut v2_eligible_count = 0usize;
            let mut v2_scored: Vec<(f64, &str, usize)> = Vec::new();
            for &pos in &indexed_positions {
                let item = &items[pos];
                if item.dm < 0.50 {
                    continue;
                }
                let Some(sp) = item.sem_prior else {
                    continue;
                };
                v2_eligible_count += 1;
                let ep_fit = item.ep_cal.map_or(0.5, |ep| {
                    band_fit(ep, profile.ep_lo, profile.ep_hi, profile.ep_sigma)
                });
                let score = 0.70 * sp + 0.30 * ep_fit;
                if score >= 0.55 {
                    let sidx = item.sonic_idx.unwrap();
                    let song_id = owned[item.track_index].song_id;
                    v2_scored.push((score, song_id, sidx));
                }
            }

            if v2_eligible_count > 0 && !v2_scored.is_empty() {
                v2_scored.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
                let k_top = ((v2_eligible_count as f64 * 0.15).round() as usize).clamp(6, 32);
                let mut seen_sidx: HashSet<usize> = HashSet::with_capacity(k_top + tier1_anchors.len());
                let mut union: Vec<(&str, usize)> = Vec::with_capacity(k_top + tier1_anchors.len());
                for (song_id, sidx) in tier1_anchors {
                    if seen_sidx.insert(sidx) {
                        union.push((song_id, sidx));
                    }
                }
                for (_, song_id, sidx) in v2_scored.into_iter().take(k_top) {
                    if seen_sidx.insert(sidx) {
                        union.push((song_id, sidx));
                    }
                }
                union
            } else {
                tier1_anchors
            }
        };

        if chosen_anchors.len() >= 3 {
            chosen_anchors.sort_by(|a, b| a.0.cmp(b.0));
            let anchor_sidxs: Vec<usize> = if chosen_anchors.len() > MAX_PROTOTYPE_ANCHORS {
                let len = chosen_anchors.len();
                (0..MAX_PROTOTYPE_ANCHORS)
                    .map(|j| chosen_anchors[(j * len) / MAX_PROTOTYPE_ANCHORS].1)
                    .collect()
            } else {
                chosen_anchors.into_iter().map(|(_, sidx)| sidx).collect()
            };
            let centroids = fit_spherical_kmeans(s, &anchor_sidxs);
            if !centroids.is_empty() {
                let mut raw_scores: Vec<f64> = Vec::with_capacity(indexed_positions.len());
                for &pos in &indexed_positions {
                    let sidx = items[pos].sonic_idx.unwrap();
                    let v = s.vector_at(sidx);
                    let raw = centroids
                        .iter()
                        .map(|c| f64::from(dot_product_f32(v, c)))
                        .fold(f64::NEG_INFINITY, f64::max);
                    if raw.is_finite() {
                        raw_scores.push(raw);
                    }
                }
                raw_scores.sort_by(f64::total_cmp);
                let p10 = percentile_sorted_f64(&raw_scores, 0.10);
                let p95 = percentile_sorted_f64(&raw_scores, 0.95);
                Some(PrototypeModel { centroids, p10, p95 })
            } else {
                None
            }
        } else {
            None
        }
    } else {
        None
    };

    // Stage 3c: Compute S_raw(i) and apply Empirical Quantile Mapping when |I| >= 20.
    let mut quantile_mapped_count = 0usize;
    if let Some(s) = snap {
        let mut s_raw_vals: Vec<f64> = Vec::with_capacity(indexed_positions.len());
        let mut b_vals: Vec<f64> = Vec::with_capacity(indexed_positions.len());
        for &pos in &indexed_positions {
            let item = &mut items[pos];
            let sidx = item.sonic_idx.unwrap();
            let ep_fit = item
                .ep_cal
                .map_or(0.5, |ep| band_fit(ep, profile.ep_lo, profile.ep_hi, profile.ep_sigma));
            let bpm_fit = octave_bpm_fit(item.eff_bpm, &profile);
            let proto = proto_model.as_ref().map(|m| m.score(s.vector_at(sidx)));
            item.sonic_proto = proto;
            let sonic_core = blend_sonic_core(proto, item.sem_prior, ep_fit, bpm_fit);
            let s_raw = sonic_core * item.dm;
            item.context_fit = sonic_core;
            s_raw_vals.push(s_raw);
            b_vals.push(item.base_score);
        }

        if indexed_positions.len() >= QUANTILE_MIN_INDEXED {
            let w_sonic = if shape.genre_coverage < 0.40 {
                0.78
            } else {
                0.72
            };
            let (mean_b, std_b) = mean_and_std(&b_vals);
            let (mean_s, std_s) = mean_and_std(&s_raw_vals);

            let mut ranked: Vec<(usize, f64, &str)> = Vec::with_capacity(indexed_positions.len());
            for (k, &pos) in indexed_positions.iter().enumerate() {
                let z_b = if std_b > 1e-9 {
                    (b_vals[k] - mean_b) / std_b
                } else {
                    0.0
                };
                let z_s = if std_s > 1e-9 {
                    (s_raw_vals[k] - mean_s) / std_s
                } else {
                    0.0
                };
                let h = (1.0 - w_sonic) * z_b + w_sonic * z_s;
                ranked.push((pos, h, owned[items[pos].track_index].song_id));
            }
            ranked.sort_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.2.cmp(b.2)));

            let mut b_sorted = b_vals;
            b_sorted.sort_by(f64::total_cmp);
            let b_p50 = percentile_sorted_f64(&b_sorted, 0.50);
            let b_p90 = percentile_sorted_f64(&b_sorted, 0.90);
            let b_upper_span = (b_p90 - b_p50).max(0.0);

            let all_indexed = indexed_positions.len() == items.len();
            let n_idx = ranked.len();
            let cold_blend = if all_indexed {
                (1.0 - b_upper_span / 0.10).clamp(0.0, 1.0)
            } else {
                0.0
            };
            for (rank, &(pos, _, _)) in ranked.iter().enumerate() {
                let frac = if n_idx > 1 {
                    (rank as f64) / ((n_idx - 1) as f64)
                } else {
                    0.5
                };
                let mapped = if all_indexed && cold_blend > 0.0 {
                    // Pure or near-cold-start (flat upper B plateau across 100% indexed tracks,
                    // e.g. untagged library with OST discounts in the lower tail): preserve true
                    // sonic separation while keeping affinity, recency cooldown, and domain weight.
                    let sonic_direct = ((1.0 - w_sonic) * items[pos].aff
                        + w_sonic * items[pos].context_fit)
                        * items[pos].rec_m
                        * items[pos].dm;
                    (b_sorted[rank] * (1.0 - cold_blend) + sonic_direct * cold_blend)
                        .clamp(0.0, 1.0)
                } else if b_upper_span > 1e-6 {
                    b_sorted[rank]
                } else {
                    // Partially indexed flat B plateau: keep mean anchored at B_sorted for fairness.
                    (b_sorted[rank] + 0.04 * (frac - 0.5)).clamp(0.0, 1.0)
                };
                items[pos].final_score = mapped;
                items[pos].quantile_calibrated = true;
            }
            quantile_mapped_count = n_idx;
        }
    }

    // Stage 4: Deterministic UTC daily Gumbel-Top-k shortlist (P <= 300).
    for item in &mut items {
        let song_id = owned[item.track_index].song_id;
        let gumbel = deterministic_gumbel(req.user_id, req.slug, req.date_key, song_id);
        item.g_key = item.final_score / tau + gumbel;
    }

    let cmp_desc = |a: &EligibleOwned, b: &EligibleOwned| {
        b.g_key
            .total_cmp(&a.g_key)
            .then_with(|| owned[a.track_index].song_id.cmp(owned[b.track_index].song_id))
    };

    if items.len() > SHORTLIST_LIMIT {
        items.select_nth_unstable_by(SHORTLIST_LIMIT, cmp_desc);
        items.truncate(SHORTLIST_LIMIT);
    }
    items.sort_by(cmp_desc);

    // Stage 5: Work-key near-duplicate collapse + cosine duplicate guard + incremental MMR
    // + water-filling adaptive_artist_cap + max_per_album = 2.
    let mut seen_works: HashSet<String> = HashSet::with_capacity(items.len());
    let mut shortlist: Vec<(EligibleOwned, String, Option<String>)> =
        Vec::with_capacity(items.len());
    for item in items {
        let t = &owned[item.track_index];
        let mut work_key = canonical_work_key(t.artist, t.title);
        if work_key
            .split_once(':')
            .is_none_or(|(_, title)| title.is_empty())
        {
            work_key = t.song_id.to_string();
        }
        if seen_works.insert(work_key.clone()) {
            let album_key = canonical_album_name(t.album);
            shortlist.push((item, work_key, album_key));
        }
    }

    let mut shortlist_artist_counts: HashMap<&str, usize> = HashMap::new();
    for (item, _, _) in &shortlist {
        *shortlist_artist_counts
            .entry(owned[item.track_index].artist_key)
            .or_default() += 1;
    }
    let artist_cap = adaptive_artist_cap(&shortlist_artist_counts, owned_target);

    let p_len = shortlist.len();
    let mut selected_shortlist_indices: Vec<usize> = Vec::with_capacity(owned_target.min(p_len));
    let mut selected_work_keys: HashSet<String> = HashSet::with_capacity(req.target_tracks);
    let mut selected_artist_counts: HashMap<&str, usize> = HashMap::new();

    if owned_target > 0 && p_len > 0 {
        let g_max = shortlist[0].0.g_key;
        let g_min = shortlist[p_len - 1].0.g_key;
        let g_span = g_max - g_min;
        let rel: Vec<f64> = shortlist
            .iter()
            .map(|(item, _, _)| {
                if g_span > 1e-9 {
                    ((item.g_key - g_min) / g_span).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            })
            .collect();

        let shortlist_sidxs: Vec<Option<usize>> =
            shortlist.iter().map(|(item, _, _)| item.sonic_idx).collect();
        let cos_base = snap.map_or(0.0, |s| shortlist_cosine_baseline(s, &shortlist_sidxs));

        let mut picked = vec![false; p_len];
        let mut eliminated = vec![false; p_len];
        let mut max_sim = vec![0.0f64; p_len];
        let mut album_counts: HashMap<(&str, String), usize> = HashMap::new();

        // First selection: highest-ranked track in shortlist.
        {
            picked[0] = true;
            selected_shortlist_indices.push(0);
            let t = &owned[shortlist[0].0.track_index];
            *selected_artist_counts.entry(t.artist_key).or_default() += 1;
            if let Some(ref alb) = shortlist[0].2 {
                *album_counts.entry((t.artist_key, alb.clone())).or_default() += 1;
            }
            selected_work_keys.insert(shortlist[0].1.clone());
        }

        let lambda = profile.mmr_lambda;
        let mut enforce_album_cap = true;
        while selected_shortlist_indices.len() < owned_target {
            let last = *selected_shortlist_indices.last().unwrap();
            let last_track = &owned[shortlist[last].0.track_index];
            let last_sidx = shortlist[last].0.sonic_idx;

            // Incremental O(P) update of max_sim and cosine duplicate guard against `last`.
            for i in 0..p_len {
                if picked[i] || eliminated[i] {
                    continue;
                }
                let cand_track = &owned[shortlist[i].0.track_index];
                let same_artist = cand_track.artist_key == last_track.artist_key;
                let pair_sim = match (snap, shortlist[i].0.sonic_idx, last_sidx) {
                    (Some(s), Some(ia), Some(ib)) => {
                        let raw_cos = dot_product_f32(s.vector_at(ia), s.vector_at(ib));
                        if same_artist && raw_cos > COSINE_DUP_THRESHOLD {
                            eliminated[i] = true;
                            continue;
                        }
                        let excess = (f64::from(raw_cos) - cos_base) / (1.0 - cos_base).max(0.15);
                        excess.clamp(0.0, 1.0)
                    }
                    _ => {
                        if same_artist {
                            0.65
                        } else {
                            0.0
                        }
                    }
                };
                if pair_sim > max_sim[i] {
                    max_sim[i] = pair_sim;
                }
            }

            // Unbiased missing-similarity imputation for unindexed candidates: compute the mean
            // observed `max_sim` across the top competing unselected indexed candidates (shortlist
            // is already ordered by `rel` descending) so partial Sonic coverage never penalizes
            // indexed tracks relative to unindexed tracks with unobserved cosine similarity.
            let mut imputed_sum = 0.0f64;
            let mut imputed_count = 0usize;
            if snap.is_some() {
                for i in 0..p_len {
                    if picked[i] || eliminated[i] || shortlist[i].0.sonic_idx.is_none() {
                        continue;
                    }
                    imputed_sum += max_sim[i];
                    imputed_count += 1;
                    if imputed_count >= owned_target {
                        break;
                    }
                }
            }
            let imputed_unindexed_sim = if imputed_count > 0 {
                imputed_sum / (imputed_count as f64)
            } else {
                0.0
            };

            let pick_best = |apply_album_cap: bool| -> Option<usize> {
                let mut best_idx: Option<usize> = None;
                let mut best_mmr = f64::NEG_INFINITY;
                for i in 0..p_len {
                    if picked[i] || eliminated[i] {
                        continue;
                    }
                    let t = &owned[shortlist[i].0.track_index];
                    if selected_artist_counts
                        .get(t.artist_key)
                        .copied()
                        .unwrap_or(0)
                        >= artist_cap
                    {
                        continue;
                    }
                    if apply_album_cap {
                        if let Some(ref alb) = shortlist[i].2 {
                            if album_counts
                                .get(&(t.artist_key, alb.clone()))
                                .copied()
                                .unwrap_or(0)
                                >= MAX_PER_ALBUM
                            {
                                continue;
                            }
                        }
                    }
                    let eff_sim = if shortlist[i].0.sonic_idx.is_some() {
                        max_sim[i]
                    } else {
                        max_sim[i].max(imputed_unindexed_sim)
                    };
                    let mmr = lambda * rel[i] - (1.0 - lambda) * eff_sim;
                    let better = match best_idx {
                        None => true,
                        Some(prev) => {
                            let cmp = mmr
                                .total_cmp(&best_mmr)
                                .then_with(|| {
                                    shortlist[i].0.g_key.total_cmp(&shortlist[prev].0.g_key)
                                })
                                .then_with(|| {
                                    owned[shortlist[prev].0.track_index]
                                        .song_id
                                        .cmp(t.song_id)
                                });
                            cmp.is_gt()
                        }
                    };
                    if better {
                        best_idx = Some(i);
                        best_mmr = mmr;
                    }
                }
                best_idx
            };

            let mut best_idx = pick_best(enforce_album_cap);
            if best_idx.is_none() && enforce_album_cap && pool_size >= 10 {
                enforce_album_cap = false;
                best_idx = pick_best(false);
            }

            let Some(chosen) = best_idx else {
                break;
            };
            picked[chosen] = true;
            selected_shortlist_indices.push(chosen);
            let t = &owned[shortlist[chosen].0.track_index];
            *selected_artist_counts.entry(t.artist_key).or_default() += 1;
            if let Some(ref alb) = shortlist[chosen].2 {
                *album_counts.entry((t.artist_key, alb.clone())).or_default() += 1;
            }
            selected_work_keys.insert(shortlist[chosen].1.clone());
        }
    }

    // Stage 6: Bounded deterministic 2-opt sequencing on selected owned tracks.
    let owned_nodes: Vec<SeqNode<'_>> = selected_shortlist_indices
        .iter()
        .map(|&s_idx| {
            let item = &shortlist[s_idx].0;
            let t = &owned[item.track_index];
            let ep = item
                .ep_cal
                .or_else(|| t.rg_track_gain.filter(|v| v.is_finite()).map(rg_energy_proxy))
                .unwrap_or(0.5);
            SeqNode {
                artist_key: t.artist_key,
                ep,
                bpm: item.eff_bpm,
                camelot: item.eff_camelot,
                sonic_idx: item.sonic_idx,
            }
        })
        .collect();

    let target_ep: Vec<f64> = (0..owned_nodes.len())
        .map(|pos| profile.arc_target(pos, owned_nodes.len()))
        .collect();
    let owned_order = sequence_owned_two_opt(&owned_nodes, &target_ep, snap);

    enum SpliceSlot<'a> {
        Owned {
            entry: SelectedMomentEntry,
            node: SeqNode<'a>,
        },
        Fresh {
            entry: SelectedMomentEntry,
            node: SeqNode<'a>,
        },
    }

    impl<'a> SpliceSlot<'a> {
        fn node(&self) -> &SeqNode<'a> {
            match self {
                Self::Owned { node, .. } | Self::Fresh { node, .. } => node,
            }
        }

        fn is_fresh(&self) -> bool {
            matches!(self, Self::Fresh { .. })
        }

        fn into_entry(self) -> SelectedMomentEntry {
            match self {
                Self::Owned { entry, .. } | Self::Fresh { entry, .. } => entry,
            }
        }
    }

    let mut timeline: Vec<SpliceSlot<'_>> = Vec::with_capacity(req.target_tracks);
    for pos in owned_order {
        let s_idx = selected_shortlist_indices[pos];
        let item = &shortlist[s_idx].0;
        let breakdown = MixScoreBreakdown {
            affinity: item.aff,
            recency: item.rec_m,
            context_fit: item.context_fit,
            domain_mult: item.dm,
            sonic_proto: item.sonic_proto,
            quantile_calibrated: item.quantile_calibrated,
            final_score: item.final_score,
        };
        timeline.push(SpliceSlot::Owned {
            entry: SelectedMomentEntry::Owned {
                track_index: item.track_index,
                matched_genre: item.matched_genre.clone(),
                breakdown,
            },
            node: owned_nodes[pos],
        });
    }

    // Stage 7: Moment-aware Fresh Discovery splicing.
    let remaining_slots = req.target_tracks.saturating_sub(timeline.len());
    let fresh_cap = if timeline.is_empty() {
        remaining_slots
    } else {
        fresh_budget.min(remaining_slots)
    };

    if fresh_cap > 0 && !eligible_fresh_preview.is_empty() {
        struct ScoredFresh<'a> {
            pending_index: usize,
            artist_key: &'a str,
            work_key: String,
            fit_score: f64,
            rank_key: f64,
            node: SeqNode<'a>,
        }

        let mut scored_fresh: Vec<ScoredFresh<'_>> =
            Vec::with_capacity(eligible_fresh_preview.len());
        for (pos, dm) in eligible_fresh_preview {
            let f = &pending_fresh[pos];
            let mut work_key = canonical_work_key(f.artist, f.title);
            if work_key
                .split_once(':')
                .is_none_or(|(_, title)| title.is_empty())
            {
                work_key = format!("fresh:{}", f.index);
            }
            if selected_work_keys.contains(&work_key) {
                continue;
            }

            let sonic_idx = snap.and_then(|s| f.song_id.and_then(|id| s.index_of(id)));
            let (fit_score, ep, eff_bpm, eff_camelot) = if let (Some(s), Some(sidx)) =
                (snap, sonic_idx)
            {
                let meta = s.meta_at(sidx);
                let ep_cal = meta
                    .energy
                    .filter(|v| v.is_finite())
                    .map(|e| cal.ep_cal(e));
                let ep_fit = ep_cal.map_or(0.5, |ep| {
                    band_fit(ep, profile.ep_lo, profile.ep_hi, profile.ep_sigma)
                });
                let bpm = f
                    .bpm
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .or_else(|| meta.bpm.filter(|v| v.is_finite() && *v > 0.0));
                let bpm_fit = octave_bpm_fit(bpm, &profile);
                let proto = proto_model.as_ref().map(|m| m.score(s.vector_at(sidx)));
                let sem_prior = meta
                    .semantic
                    .as_deref()
                    .and_then(|sem| semantic_moment_prior(req.slug, sem));
                let raw_fit = blend_sonic_core(proto, sem_prior, ep_fit, bpm_fit);
                let camelot = f
                    .camelot_key
                    .or_else(|| meta.camelot_key.as_deref().and_then(CamelotKey::parse));
                (
                    (raw_fit * dm).clamp(0.0, 1.0),
                    ep_cal
                        .or_else(|| f.rg_track_gain.filter(|v| v.is_finite()).map(rg_energy_proxy))
                        .unwrap_or(0.5),
                    bpm,
                    camelot,
                )
            } else {
                let (tag_hit, _, has_any) = match_theme_tags(
                    f.genres,
                    f.moods,
                    f.groupings,
                    req.theme_tags,
                    &mut tag_cache,
                );
                let tag_score = if req.theme_tags.is_empty() {
                    0.70
                } else if tag_hit {
                    1.0
                } else if has_any {
                    0.25
                } else {
                    0.40
                };
                let (context_base, ep) =
                    if let Some(rg_db) = f.rg_track_gain.filter(|v| v.is_finite()) {
                        let rg_ep = rg_energy_proxy(rg_db);
                        let rg_fit =
                            band_fit(rg_ep, profile.ep_lo, profile.ep_hi, profile.ep_sigma);
                        (0.85 * tag_score + 0.15 * rg_fit, rg_ep)
                    } else {
                        (tag_score, 0.5)
                    };
                (
                    (context_base * dm).clamp(0.0, 1.0),
                    ep,
                    f.bpm.filter(|v| v.is_finite() && *v > 0.0),
                    f.camelot_key,
                )
            };

            let item_id = f.song_id.unwrap_or(work_key.as_str());
            let gumbel = deterministic_gumbel(req.user_id, req.slug, req.date_key, item_id);
            let rank_key = fit_score / FRESH_GUMBEL_TAU + gumbel;

            scored_fresh.push(ScoredFresh {
                pending_index: f.index,
                artist_key: f.artist_key,
                work_key,
                fit_score,
                rank_key,
                node: SeqNode {
                    artist_key: f.artist_key,
                    ep,
                    bpm: eff_bpm,
                    camelot: eff_camelot,
                    sonic_idx,
                },
            });
        }

        scored_fresh.sort_by(|a, b| {
            b.rank_key
                .total_cmp(&a.rank_key)
                .then_with(|| a.pending_index.cmp(&b.pending_index))
        });

        let mut chosen_fresh: Vec<ScoredFresh<'_>> = Vec::with_capacity(fresh_cap);
        for cand in scored_fresh {
            if chosen_fresh.len() >= fresh_cap {
                break;
            }
            if selected_artist_counts
                .get(cand.artist_key)
                .copied()
                .unwrap_or(0)
                >= artist_cap
            {
                continue;
            }
            if !selected_work_keys.insert(cand.work_key.clone()) {
                continue;
            }
            *selected_artist_counts.entry(cand.artist_key).or_default() += 1;
            chosen_fresh.push(cand);
        }

        let had_owned = !timeline.is_empty();
        for (m, fresh) in chosen_fresh.into_iter().enumerate() {
            let slot = SpliceSlot::Fresh {
                entry: SelectedMomentEntry::Fresh {
                    pending_index: fresh.pending_index,
                    fit_score: fresh.fit_score,
                },
                node: fresh.node,
            };
            if !had_owned {
                timeline.push(slot);
                continue;
            }

            let target = 3 * (m + 1) + m;
            let len = timeline.len();
            // Never allow slot 0 when owned tracks exist.
            let min_idx = target.saturating_sub(2).max(1).min(len);
            let max_idx = (target + 2).min(len).max(min_idx);

            let mut best_pos = min_idx;
            let mut best_cost = f64::INFINITY;
            for pos in min_idx..=max_idx {
                let prev = &timeline[pos - 1];
                let mut delta = transition_cost(prev.node(), slot.node(), snap);
                if let Some(next) = timeline.get(pos) {
                    delta += transition_cost(slot.node(), next.node(), snap)
                        - transition_cost(prev.node(), next.node(), snap);
                    if next.is_fresh() {
                        delta += 2.0;
                    }
                }
                if prev.is_fresh() {
                    delta += 2.0;
                }
                let arc_pen =
                    1.4 * (slot.node().ep - profile.arc_target(pos, len + 1)).abs();
                let cost = delta + arc_pen;
                let better = cost.total_cmp(&best_cost).is_lt()
                    || ((cost - best_cost).abs() <= 1e-12
                        && pos.abs_diff(target) < best_pos.abs_diff(target));
                if better {
                    best_cost = cost;
                    best_pos = pos;
                }
            }
            timeline.insert(best_pos, slot);
        }
    }

    MomentMixOutput {
        entries: timeline.into_iter().map(SpliceSlot::into_entry).collect(),
        pool_size,
        tau,
        half_life_h,
        artist_cap,
        energy_spread_weight: cal.s_e,
        quantile_mapped_count,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::time::Instant;

    use chrono::Duration;

    use super::*;
    use crate::engine::content_class::{score_catalog_domains_with_album_propagation, DomainTrackRef};
    use crate::sonic::{SonicIndex, SonicTrackEntry};

    struct OwnedTrackStorage {
        song_id: String,
        artist: String,
        artist_key: String,
        title: String,
        album: String,
        rating: u8,
        starred: bool,
        play_count: u64,
        play_date: Option<DateTime<Utc>>,
        created_at: Option<DateTime<Utc>>,
        genres: Vec<String>,
        moods: Vec<String>,
        groupings: Vec<String>,
        rg_track_gain: Option<f32>,
        bpm: Option<f32>,
        camelot_key: Option<CamelotKey>,
        domains: DomainScores,
    }

    impl OwnedTrackStorage {
        fn as_shape(&self) -> ShapeTrackInput {
            ShapeTrackInput {
                rating: self.rating,
                starred: self.starred,
                play_count: self.play_count,
                play_date: self.play_date,
                created_at: self.created_at,
                has_genres: !self.genres.is_empty(),
                domains: self.domains,
            }
        }

        fn as_moment(&self) -> MomentTrack<'_> {
            MomentTrack {
                song_id: &self.song_id,
                artist: &self.artist,
                artist_key: &self.artist_key,
                title: &self.title,
                album: &self.album,
                rating: self.rating,
                starred: self.starred,
                play_count: self.play_count,
                play_date: self.play_date,
                genres: &self.genres,
                moods: &self.moods,
                groupings: &self.groupings,
                rg_track_gain: self.rg_track_gain,
                bpm: self.bpm,
                camelot_key: self.camelot_key,
                domains: self.domains,
            }
        }
    }

    fn test_now() -> DateTime<Utc> {
        "2026-06-15T18:00:00Z".parse().unwrap()
    }

    fn make_track(idx: usize, artist_idx: usize, album_idx: usize, genre: Option<&str>) -> OwnedTrackStorage {
        let artist = format!("Artist {artist_idx}");
        let artist_key = format!("artist {artist_idx}");
        OwnedTrackStorage {
            song_id: format!("s-{idx:06}"),
            artist,
            artist_key,
            title: format!("Track {idx}"),
            album: format!("Album {album_idx}"),
            rating: 0,
            starred: false,
            play_count: 0,
            play_date: None,
            created_at: Some(test_now() - Duration::days((idx % 365) as i64)),
            genres: genre.map(|g| vec![g.to_string()]).unwrap_or_default(),
            moods: Vec::new(),
            groupings: Vec::new(),
            rg_track_gain: Some(-6.0 - ((idx % 10) as f32) * 0.4),
            bpm: Some(90.0 + ((idx % 55) as f32)),
            camelot_key: CamelotKey::parse("8A"),
            domains: DomainScores::default(),
        }
    }

    fn assert_valid_output(out: &MomentMixOutput, expected_min: usize) {
        assert!(
            out.entries.len() >= expected_min,
            "expected at least {expected_min} entries, got {}",
            out.entries.len()
        );
        assert!(out.tau.is_finite() && out.tau > 0.0);
        assert!(out.half_life_h.is_finite() && out.half_life_h > 0.0);
        assert!(out.energy_spread_weight.is_finite());
        for entry in &out.entries {
            match entry {
                SelectedMomentEntry::Owned { breakdown, .. } => {
                    assert!(breakdown.affinity.is_finite());
                    assert!(breakdown.recency.is_finite());
                    assert!(breakdown.context_fit.is_finite());
                    assert!(breakdown.domain_mult.is_finite());
                    assert!(breakdown.final_score.is_finite());
                    if let Some(p) = breakdown.sonic_proto {
                        assert!(p.is_finite() && (0.0..=1.0).contains(&p));
                    }
                }
                SelectedMomentEntry::Fresh { fit_score, .. } => {
                    assert!(fit_score.is_finite());
                }
            }
        }
    }

    fn run_mix(
        tracks: &[OwnedTrackStorage],
        slug: &str,
        theme_tags: &[String],
        date_key: &str,
        sonic: Option<&SonicSnapshot>,
    ) -> MomentMixOutput {
        let now = test_now();
        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();
        let req = MomentMixRequest {
            user_id: "alice",
            slug,
            date_key,
            theme_tags,
            target_tracks: 25,
            owned_ratio: 1.0,
            now,
        };
        build_moment_mix(&req, &moment_tracks, &[], &shape, sonic)
    }

    #[test]
    fn eight_archetype_regression_matrix_and_determinism() {
        let now = test_now();
        let drive_tags = vec![
            "indie rock".to_string(),
            "electronic".to_string(),
            "synthpop".to_string(),
        ];

        // 1. Cold-Start (N=60, zero plays, zero ratings).
        let cold: Vec<OwnedTrackStorage> = (0..60)
            .map(|i| make_track(i, i % 15, i % 20, Some(if i % 2 == 0 { "Indie Rock" } else { "Jazz" })))
            .collect();
        let out_cold = run_mix(&cold, "drive", &drive_tags, "2026-06-15", None);
        let out_cold_repeat = run_mix(&cold, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_cold, 25);
        assert_eq!(out_cold.entries, out_cold_repeat.entries);

        // 2. Selective Rater (N=791, 1x5-star, varied plays).
        let mut selective: Vec<OwnedTrackStorage> = (0..791)
            .map(|i| {
                let mut t = make_track(i, i % 120, i % 200, Some("Electronic"));
                t.play_count = (i % 18) as u64;
                if t.play_count > 0 {
                    t.play_date = Some(now - Duration::days((i % 90 + 1) as i64));
                }
                t
            })
            .collect();
        selective[0].rating = 5;
        let sel_shapes: Vec<ShapeTrackInput> = selective.iter().map(OwnedTrackStorage::as_shape).collect();
        let sel_shape = LibraryShapeProfile::from_tracks(&sel_shapes);
        assert!(sel_shape.t_rating < 0.25);
        assert!(sel_shape.c_infl >= 0.99);
        let out_sel = run_mix(&selective, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_sel, 25);

        // 3. Multi-Domain (N=1,129 with Kids / Disney / Holiday / OST) -> zero kids/musical/holiday leaks.
        let mut multi: Vec<OwnedTrackStorage> = (0..1129)
            .map(|i| {
                let mut t = make_track(i, i % 180, i % 250, Some("Indie Rock"));
                t.play_count = (i % 20 + 1) as u64;
                t.play_date = Some(now - Duration::days((i % 120 + 2) as i64));
                if i < 100 {
                    t.title = format!("Comptine {i}");
                    t.artist = "La Fabrique à Comptines".into();
                    t.artist_key = "la fabrique a comptines".into();
                    t.album = "365 jours pour être sage".into();
                    t.play_count = 200; // heavy plays should NOT leak kids tracks into Drive
                    t.rating = 5;
                } else if i < 200 {
                    t.title = format!("Disney Song {i}");
                    t.album = "Frozen (Original Motion Picture Soundtrack)".into();
                    t.play_count = 180;
                    t.rating = 5;
                } else if i < 300 {
                    t.title = format!("Silent Night {i}");
                    t.album = "White Christmas".into();
                    t.play_count = 160;
                    t.rating = 5;
                } else if i < 380 {
                    t.title = format!("Boss Theme {i}");
                    t.artist = "Lorien Testard".into();
                    t.artist_key = "lorien testard".into();
                    t.album = "Clair Obscur: Expedition 33 (Original Soundtrack)".into();
                }
                t
            })
            .collect();
        let domain_refs: Vec<DomainTrackRef<'_>> = multi
            .iter()
            .map(|t| DomainTrackRef {
                title: &t.title,
                artist: &t.artist,
                album: &t.album,
                album_id: None,
                genres: &t.genres,
                moods: &t.moods,
                groupings: &t.groupings,
                path: "",
                pack_slug: None,
            })
            .collect();
        let scored_domains = score_catalog_domains_with_album_propagation(&domain_refs);
        for (t, d) in multi.iter_mut().zip(scored_domains) {
            t.domains = d;
        }
        let out_multi = run_mix(&multi, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_multi, 25);
        for entry in &out_multi.entries {
            if let SelectedMomentEntry::Owned { track_index, .. } = entry {
                let d = multi[*track_index].domains;
                assert!(d.kids < 0.55, "kids track leaked into drive mix");
                assert!(d.musical < 0.55, "musical track leaked into drive mix");
                assert!(d.holiday < 0.55, "holiday track leaked into drive mix");
            }
        }

        // 4. Strict 5-star Binary (N=1,500, 500x5-star, r_std=0).
        let binary: Vec<OwnedTrackStorage> = (0..1500)
            .map(|i| {
                let mut t = make_track(i, i % 200, i % 300, Some("Synthpop"));
                if i < 500 {
                    t.rating = 5;
                }
                t.play_count = (i % 30) as u64;
                t.play_date = Some(now - Duration::days((i % 150 + 1) as i64));
                t
            })
            .collect();
        let out_binary = run_mix(&binary, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_binary, 25);

        // 5. Plays-Only (N=2,500, 0% rated).
        let plays_only: Vec<OwnedTrackStorage> = (0..2500)
            .map(|i| {
                let mut t = make_track(i, i % 300, i % 500, Some("Electronic"));
                t.play_count = ((i * 7) % 80) as u64;
                if t.play_count > 0 {
                    t.play_date = Some(now - Duration::days((i % 200 + 1) as i64));
                }
                t
            })
            .collect();
        let out_plays = run_mix(&plays_only, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_plays, 25);

        // 6. 85%-Untagged (N=1,200).
        let untagged: Vec<OwnedTrackStorage> = (0..1200)
            .map(|i| {
                let genre = if i % 20 < 3 { Some("Indie Rock") } else { None };
                let mut t = make_track(i, i % 150, i % 300, genre);
                t.play_count = (i % 15) as u64;
                t
            })
            .collect();
        let out_untagged = run_mix(&untagged, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_untagged, 25);

        // 7. 100% Metal (N=400, narrow energy IQR=0.03 -> s_E < 0.5).
        let metal: Vec<OwnedTrackStorage> = (0..400)
            .map(|i| make_track(i, i % 80, i % 100, Some("Metal")))
            .collect();
        let mut metal_idx = SonicIndex::new(4);
        let mut metal_ids = HashSet::new();
        for (i, t) in metal.iter().enumerate() {
            // Uniformly spaced in [0.85, 0.91] -> IQR = 0.03 -> s_E = 0.03/0.08 = 0.375 < 0.5.
            let energy = 0.85 + 0.06 * ((i as f32) / 399.0);
            metal_idx.upsert(SonicTrackEntry {
                song_id: t.song_id.clone(),
                bpm: Some(150.0 + (i % 30) as f32),
                camelot_key: Some("8A".into()),
                energy: Some(energy),
                embedding: vec![1.0, 0.2, 0.1 * ((i % 5) as f32), 0.1],
                semantic: None,
            });
            metal_ids.insert(t.song_id.clone());
        }
        let metal_snap = metal_idx.snapshot_for_songs(&metal_ids);
        let out_metal = run_mix(&metal, "late_night", &["ambient".into()], "2026-06-15", Some(&metal_snap));
        assert_valid_output(&out_metal, 25);
        assert!(
            out_metal.energy_spread_weight < 0.5,
            "expected s_E < 0.5 on 100% metal library, got {}",
            out_metal.energy_spread_weight
        );

        // 8. Mega-Archivist (N=35,000 + N=50,000 latency check).
        let mega_35k: Vec<OwnedTrackStorage> = (0..35_000)
            .map(|i| {
                let mut t = make_track(i, i % 2_000, i % 4_000, Some(if i % 3 == 0 { "Electronic" } else { "Rock" }));
                t.play_count = (i % 25) as u64;
                t
            })
            .collect();
        let out_35k = run_mix(&mega_35k, "drive", &drive_tags, "2026-06-15", None);
        assert_valid_output(&out_35k, 25);

        let mega_50k: Vec<OwnedTrackStorage> = (0..50_000)
            .map(|i| {
                let mut t = make_track(i, i % 2_500, i % 5_000, Some(if i % 4 == 0 { "Indie Rock" } else { "Jazz" }));
                t.play_count = (i % 40) as u64;
                t
            })
            .collect();
        let shapes_50k: Vec<ShapeTrackInput> = mega_50k.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape_50k = LibraryShapeProfile::from_tracks(&shapes_50k);
        let moment_50k: Vec<MomentTrack<'_>> = mega_50k.iter().map(OwnedTrackStorage::as_moment).collect();
        let req_50k = MomentMixRequest {
            user_id: "archivist",
            slug: "drive",
            date_key: "2026-06-15",
            theme_tags: &drive_tags,
            target_tracks: 25,
            owned_ratio: 1.0,
            now,
        };
        let started = Instant::now();
        let out_50k = build_moment_mix(&req_50k, &moment_50k, &[], &shape_50k, None);
        let elapsed = started.elapsed();
        assert_valid_output(&out_50k, 25);
        assert!(
            elapsed.as_millis() < 500,
            "50k-track build_moment_mix took {} ms (expected < 500 ms)",
            elapsed.as_millis()
        );
    }

    #[test]
    fn partial_sonic_fairness_preserves_indexed_share_and_improves_vibe_cosine() {
        let now = test_now();
        let n = 250usize;
        let dim = 16usize;

        // Shared anisotropic base direction so average pairwise cosine across all indexed tracks
        // sits around ~0.55, plus two orthogonal vibe directions (vibe A = target, vibe B = off-vibe).
        let mut base = vec![0.0f32; dim];
        base[0] = 0.75;
        let mut vibe_a = vec![0.0f32; dim];
        vibe_a[1] = 1.0;
        let mut vibe_b = vec![0.0f32; dim];
        vibe_b[2] = 1.0;

        let mut tracks = Vec::with_capacity(n);
        let mut index = SonicIndex::new(dim);
        let mut indexed_ids = HashSet::new();

        for i in 0..n {
            // Indexing status (40% = 100 tracks) uses pairwise-coprime strides (5, 2, 7, 11)
            // so it is strictly independent of genre, vibe, rating, and play count.
            let is_indexed = i % 5 < 2;
            let is_vibe_a = i % 2 == 0;
            // Give some vibe_a tracks matching genre tags so prototypes lock onto vibe_a,
            // while leaving most tracks untagged so Sonic carries real discriminative power.
            let genre = if is_vibe_a && i % 7 == 0 {
                Some("Electronic")
            } else if !is_vibe_a && i % 7 == 3 {
                Some("Folk")
            } else {
                None
            };
            let mut t = make_track(i, i, i, genre);
            t.play_count = ((i * 13) % 30) as u64;
            t.play_date = Some(now - Duration::days(((i * 7) % 120 + 5) as i64));
            t.rating = if i % 11 == 0 { 5 } else if i % 11 == 1 { 4 } else { 0 };

            if is_indexed {
                let mut emb = vec![0.0f32; dim];
                emb[0] = base[0];
                if is_vibe_a {
                    emb[1] = 0.60;
                } else {
                    emb[2] = 0.60;
                }
                // Deterministic small per-track perturbation across remaining dims.
                let slot = 3 + (i % (dim - 3));
                emb[slot] = 0.25;
                let energy = if is_vibe_a { 0.72 } else { 0.22 };
                index.upsert(SonicTrackEntry {
                    song_id: t.song_id.clone(),
                    bpm: Some(if is_vibe_a { 124.0 } else { 72.0 }),
                    camelot_key: Some("8A".into()),
                    energy: Some(energy),
                    embedding: emb,
                    semantic: None,
                });
                indexed_ids.insert(t.song_id.clone());
            }
            tracks.push(t);
        }

        let snap = index.snapshot_for_songs(&indexed_ids);
        let mut target_dir = vec![0.0f32; dim];
        target_dir[0] = 0.75;
        target_dir[1] = 0.60;
        assert!(l2_normalize(&mut target_dir));

        let overall_indexed_mean_cos: f64 = indexed_ids
            .iter()
            .map(|id| f64::from(dot_product_f32(snap.get_vector(id).unwrap(), &target_dir)))
            .sum::<f64>()
            / (indexed_ids.len() as f64);

        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();
        let theme_tags = vec!["electronic".to_string()];

        let mut total_indexed_selected = 0usize;
        let mut total_selected = 0usize;
        let mut selected_cos_sum = 0.0f64;

        for day in 1..=20 {
            let date_key = format!("2026-06-{day:02}");
            let req = MomentMixRequest {
                user_id: "fairness-user",
                slug: "drive",
                date_key: &date_key,
                theme_tags: &theme_tags,
                target_tracks: 25,
                owned_ratio: 1.0,
                now,
            };
            let out = build_moment_mix(&req, &moment_tracks, &[], &shape, Some(&snap));
            assert_eq!(out.entries.len(), 25);
            assert_eq!(out.quantile_mapped_count, 100);

            for entry in &out.entries {
                if let SelectedMomentEntry::Owned { track_index, .. } = entry {
                    total_selected += 1;
                    let sid = &tracks[*track_index].song_id;
                    if let Some(vec) = snap.get_vector(sid) {
                        total_indexed_selected += 1;
                        selected_cos_sum += f64::from(dot_product_f32(vec, &target_dir));
                    }
                }
            }
        }

        let mean_indexed_share = (total_indexed_selected as f64) / (total_selected as f64);
        let mean_selected_cos = selected_cos_sum / (total_indexed_selected as f64);

        assert!(
            (0.30..=0.50).contains(&mean_indexed_share),
            "expected mean indexed share in [0.30, 0.50], got {mean_indexed_share:.3}"
        );
        assert!(
            mean_selected_cos > overall_indexed_mean_cos + 0.05,
            "expected selected indexed cosine ({mean_selected_cos:.3}) to strictly beat overall indexed mean ({overall_indexed_mean_cos:.3})"
        );
    }

    #[test]
    fn work_key_collapse_two_opt_sequencing_and_fresh_splicing_never_slot_zero() {
        let now = test_now();
        // 3 variants of the same work + 9 distinct tracks.
        let mut tracks = vec![
            make_track(0, 1, 1, Some("Indie Rock")),
            make_track(1, 1, 2, Some("Indie Rock")),
            make_track(2, 1, 3, Some("Indie Rock")),
        ];
        tracks[0].title = "Wish You Were Here".into();
        tracks[1].title = "Wish You Were Here (2011 Remaster)".into();
        tracks[2].title = "Wish You Were Here (Live at Wembley)".into();
        for i in 3..12 {
            let mut t = make_track(i, i, i, Some("Indie Rock"));
            t.rating = 4;
            t.play_count = 5;
            tracks.push(t);
        }

        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();

        let fresh_genres = vec!["Indie Rock".to_string()];
        let pending = vec![
            PendingFreshInput {
                index: 0,
                song_id: Some("fresh-0"),
                artist: "Fresh Act 0",
                artist_key: "fresh act 0",
                title: "New Discovery 0",
                genres: &fresh_genres,
                moods: &[],
                groupings: &[],
                rg_track_gain: Some(-7.0),
                bpm: Some(120.0),
                camelot_key: CamelotKey::parse("8A"),
                domains: DomainScores::default(),
            },
            PendingFreshInput {
                index: 1,
                song_id: Some("fresh-1"),
                artist: "Fresh Act 1",
                artist_key: "fresh act 1",
                title: "New Discovery 1",
                genres: &fresh_genres,
                moods: &[],
                groupings: &[],
                rg_track_gain: Some(-6.5),
                bpm: Some(122.0),
                camelot_key: CamelotKey::parse("8A"),
                domains: DomainScores::default(),
            },
            // Duplicate of owned work: must be skipped.
            PendingFreshInput {
                index: 2,
                song_id: Some("fresh-dup"),
                artist: "Artist 1",
                artist_key: "artist 1",
                title: "Wish You Were Here (Acoustic)",
                genres: &fresh_genres,
                moods: &[],
                groupings: &[],
                rg_track_gain: Some(-7.0),
                bpm: Some(120.0),
                camelot_key: CamelotKey::parse("8A"),
                domains: DomainScores::default(),
            },
        ];

        let req = MomentMixRequest {
            user_id: "alice",
            slug: "drive",
            date_key: "2026-06-15",
            theme_tags: &fresh_genres,
            target_tracks: 12,
            owned_ratio: 0.80,
            now,
        };
        let out = build_moment_mix(&req, &moment_tracks, &pending, &shape, None);

        // Slot 0 must NEVER be Fresh when owned tracks exist.
        assert!(
            matches!(out.entries.first(), Some(SelectedMomentEntry::Owned { .. })),
            "slot 0 must be Owned, got {:?}",
            out.entries.first()
        );

        // At most one recording of "Wish You Were Here" across owned + fresh.
        let wywh_count = out
            .entries
            .iter()
            .filter(|e| match e {
                SelectedMomentEntry::Owned { track_index, .. } => *track_index < 3,
                SelectedMomentEntry::Fresh { pending_index, .. } => *pending_index == 2,
            })
            .count();
        assert_eq!(wywh_count, 1, "near-duplicate work variants must collapse");

        // Fresh duplicate (index 2) must not be spliced.
        assert!(!out.entries.iter().any(|e| matches!(
            e,
            SelectedMomentEntry::Fresh {
                pending_index: 2,
                ..
            }
        )));

        // Verify 2-opt lowers or equals greedy cost deterministically.
        let profile = MomentAudioProfile::for_slug("drive");
        let nodes = vec![
            SeqNode {
                artist_key: "a",
                ep: 0.90,
                bpm: Some(140.0),
                camelot: CamelotKey::parse("1A"),
                sonic_idx: None,
            },
            SeqNode {
                artist_key: "b",
                ep: 0.50,
                bpm: Some(105.0),
                camelot: CamelotKey::parse("8A"),
                sonic_idx: None,
            },
            SeqNode {
                artist_key: "c",
                ep: 0.82,
                bpm: Some(135.0),
                camelot: CamelotKey::parse("2A"),
                sonic_idx: None,
            },
            SeqNode {
                artist_key: "d",
                ep: 0.68,
                bpm: Some(120.0),
                camelot: CamelotKey::parse("7A"),
                sonic_idx: None,
            },
            SeqNode {
                artist_key: "a",
                ep: 0.72,
                bpm: Some(122.0),
                camelot: CamelotKey::parse("8A"),
                sonic_idx: None,
            },
        ];
        let target_ep: Vec<f64> = (0..nodes.len())
            .map(|p| profile.arc_target(p, nodes.len()))
            .collect();
        let order1 = sequence_owned_two_opt(&nodes, &target_ep, None);
        let order2 = sequence_owned_two_opt(&nodes, &target_ep, None);
        assert_eq!(order1, order2);

        let ep: Vec<f64> = nodes.iter().map(|n| n.ep).collect();
        let mut trans = vec![vec![0.0; nodes.len()]; nodes.len()];
        for i in 0..nodes.len() {
            for j in (i + 1)..nodes.len() {
                let c = transition_cost(&nodes[i], &nodes[j], None);
                trans[i][j] = c;
                trans[j][i] = c;
            }
        }
        let naive_order: Vec<usize> = (0..nodes.len()).collect();
        assert!(
            sequence_cost(&order1, &ep, &target_ep, &trans)
                <= sequence_cost(&naive_order, &ep, &target_ep, &trans) + 1e-9
        );
    }

    #[test]
    fn fg_d_min_at_evaluates_against_explicit_now_without_wall_clock_drift() {
        let empty = LibraryShapeProfile::from_tracks(&[]);
        assert_eq!(empty.fg_d_min_at(test_now()), 120);

        let custom_now: DateTime<Utc> = "2020-01-15T00:00:00Z".parse().unwrap();
        // Play ages relative to custom_now: 20, 40, 60, 80, 100 days -> p75 = 80 days.
        let inputs: Vec<ShapeTrackInput> = [20i64, 40, 60, 80, 100]
            .into_iter()
            .map(|days| ShapeTrackInput {
                rating: 0,
                starred: false,
                play_count: 3,
                play_date: Some(custom_now - Duration::days(days)),
                created_at: None,
                has_genres: true,
                domains: DomainScores::default(),
            })
            .collect();
        let shape = LibraryShapeProfile::from_tracks(&inputs);
        assert_eq!(shape.fg_d_min_at(custom_now), 80);

        // Evaluating 40 days later shifts every age by +40 days -> p75 = 120 days.
        assert_eq!(shape.fg_d_min_at(custom_now + Duration::days(40)), 120);
        // Far in the future clamps at 180; 60 days earlier (p75 = 20d) clamps at 30.
        assert_eq!(shape.fg_d_min_at(custom_now + Duration::days(500)), 180);
        assert_eq!(shape.fg_d_min_at(custom_now - Duration::days(60)), 30);
    }

    #[test]
    fn sonic_prototype_anchors_respect_domain_intent_and_exclude_spoken() {
        let dim = 4usize;

        // 1. Custom Holiday mix builds Sonic prototypes from holiday tracks matching theme tags.
        let mut holiday_tracks: Vec<OwnedTrackStorage> = (0..12)
            .map(|i| {
                let mut t = make_track(i, i, i, Some(if i < 6 { "Holiday" } else { "Jazz" }));
                if i < 6 {
                    t.domains.holiday = 0.90;
                }
                t
            })
            .collect();
        let mut h_idx = SonicIndex::new(dim);
        let mut h_ids = HashSet::new();
        for (i, t) in holiday_tracks.iter().enumerate() {
            let emb = if i < 6 {
                vec![1.0, 0.0, 0.0, 0.0]
            } else {
                vec![0.0, 1.0, 0.0, 0.0]
            };
            h_idx.upsert(SonicTrackEntry {
                song_id: t.song_id.clone(),
                bpm: Some(110.0),
                camelot_key: Some("8A".into()),
                energy: Some(0.55),
                embedding: emb,
                semantic: None,
            });
            h_ids.insert(t.song_id.clone());
        }
        let h_snap = h_idx.snapshot_for_songs(&h_ids);
        let h_tags = vec!["holiday".to_string()];
        let h_out = run_mix(&holiday_tracks, "winter_holiday", &h_tags, "2026-12-20", Some(&h_snap));
        let any_proto = h_out.entries.iter().any(|e| {
            matches!(
                e,
                SelectedMomentEntry::Owned { breakdown, .. } if breakdown.sonic_proto.is_some()
            )
        });
        assert!(any_proto, "custom holiday mix must build Sonic prototypes from holiday anchors");

        // 2. Normal mix must NOT use spoken-word tracks as Sonic prototype anchors.
        for (i, t) in holiday_tracks.iter_mut().enumerate() {
            t.domains = DomainScores::default();
            if i < 4 {
                t.domains.spoken = 0.90;
                t.genres = vec!["Electronic".to_string()];
            } else {
                t.genres = vec!["Jazz".to_string()];
            }
        }
        let drive_tags = vec!["electronic".to_string()];
        let drive_out = run_mix(&holiday_tracks, "drive", &drive_tags, "2026-06-15", Some(&h_snap));
        let spoken_proto = drive_out.entries.iter().any(|e| {
            matches!(
                e,
                SelectedMomentEntry::Owned { breakdown, .. } if breakdown.sonic_proto.is_some()
            )
        });
        assert!(
            !spoken_proto,
            "spoken-word tracks must never seed Sonic prototypes in a normal mix"
        );
    }

    #[test]
    fn few_album_cold_start_library_relaxes_album_cap_to_fill_target() {
        // 5 artists x 1 album x 12 tracks = 60 tracks total, target = 25.
        // Without second-pass album-cap relaxation, MAX_PER_ALBUM=2 would starve this to 10 tracks.
        let tracks: Vec<OwnedTrackStorage> = (0..60)
            .map(|i| {
                let artist_idx = i / 12;
                make_track(i, artist_idx, artist_idx, Some("Indie Rock"))
            })
            .collect();
        let tags = vec!["indie rock".to_string()];
        let out = run_mix(&tracks, "drive", &tags, "2026-06-15", None);
        assert_eq!(out.entries.len(), 25);
        assert_eq!(out.artist_cap, 5);
    }

    #[test]
    fn empty_or_punctuation_titles_do_not_collapse_and_nan_owned_ratio_defaults() {
        let now = test_now();
        let mut tracks = [
            make_track(0, 1, 1, Some("Indie Rock")),
            make_track(1, 1, 2, Some("Indie Rock")),
            make_track(2, 2, 3, Some("Indie Rock")),
            make_track(3, 3, 4, Some("Indie Rock")),
        ];
        // Two distinct tracks by the same artist with punctuation-only titles ("artist:").
        tracks[0].title = "???".into();
        tracks[1].title = "---".into();

        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();

        let fresh_genres = vec!["Indie Rock".to_string()];
        let pending = [
            PendingFreshInput {
                index: 0,
                song_id: Some("f-0"),
                artist: "Fresh Act",
                artist_key: "fresh act",
                title: "!!!",
                genres: &fresh_genres,
                moods: &[],
                groupings: &[],
                rg_track_gain: None,
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            },
            PendingFreshInput {
                index: 1,
                song_id: Some("f-1"),
                artist: "Fresh Act",
                artist_key: "fresh act",
                title: "...",
                genres: &fresh_genres,
                moods: &[],
                groupings: &[],
                rg_track_gain: None,
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            },
        ];

        // Non-finite owned_ratio must fall back to 0.75 (3 owned + 1 fresh for target=4,
        // or 4 owned + 2 fresh for target=8).
        let req_nan = MomentMixRequest {
            user_id: "alice",
            slug: "drive",
            date_key: "2026-06-15",
            theme_tags: &fresh_genres,
            target_tracks: 8,
            owned_ratio: f32::NAN,
            now,
        };
        let req_default = MomentMixRequest {
            owned_ratio: 0.75,
            ..req_nan
        };
        let out_nan = build_moment_mix(&req_nan, &moment_tracks, &pending, &shape, None);
        let out_default = build_moment_mix(&req_default, &moment_tracks, &pending, &shape, None);
        assert_eq!(out_nan.entries, out_default.entries);

        // Both punctuation-only owned tracks (0 and 1) and both punctuation-only fresh tracks
        // (0 and 1) must survive without collapsing onto "artist:".
        let owned_ids: HashSet<usize> = out_nan
            .entries
            .iter()
            .filter_map(|e| match e {
                SelectedMomentEntry::Owned { track_index, .. } => Some(*track_index),
                SelectedMomentEntry::Fresh { .. } => None,
            })
            .collect();
        assert!(owned_ids.contains(&0));
        assert!(owned_ids.contains(&1));

        let fresh_ids: HashSet<usize> = out_nan
            .entries
            .iter()
            .filter_map(|e| match e {
                SelectedMomentEntry::Fresh { pending_index, .. } => Some(*pending_index),
                SelectedMomentEntry::Owned { .. } => None,
            })
            .collect();
        assert!(fresh_ids.contains(&0));
        assert!(fresh_ids.contains(&1));
    }

    #[test]
    fn semantic_moment_prior_covers_all_builtin_slugs_and_respects_accuracy_cap() {
        let calm_inst = SonicSemanticMeta::from_raw(
            &[],
            &[(MT_CALM, 0.85), (MT_MEDITATIVE, 0.70)],
            [
                Some(0.92), // instrumental
                Some(0.15), // danceable
                Some(0.80), // acoustic
                Some(0.04), // aggressive
                Some(0.90), // relaxed
                Some(0.45), // happy
                Some(0.30), // sad
                Some(0.05), // party
                Some(0.35), // engagement
                Some(0.65), // approachability
            ],
        )
        .unwrap();
        let upbeat_drive = SonicSemanticMeta::from_raw(
            &[],
            &[(MT_ENERGETIC, 0.80), (MT_PARTY, 0.75), (MT_SUMMER, 0.70)],
            [
                Some(0.08),
                Some(0.88),
                Some(0.12),
                Some(0.18),
                Some(0.15),
                Some(0.82),
                Some(0.05),
                Some(0.85),
                Some(0.90),
                Some(0.86),
            ],
        )
        .unwrap();

        let builtins = [
            "drive",
            "morning",
            "focus",
            "evening_unwind",
            "dinner_groove",
            "late_night",
            "friday_night",
            "rainy_day",
            "snow_day",
            "storm_night",
            "sunny_day",
            "sunday_morning",
        ];
        for slug in builtins {
            let p1 = semantic_moment_prior(slug, &calm_inst).expect("builtin slug must have prior");
            let p2 =
                semantic_moment_prior(slug, &upbeat_drive).expect("builtin slug must have prior");
            assert!((0.0..=1.0).contains(&p1), "{slug} p1 out of bounds: {p1}");
            assert!((0.0..=1.0).contains(&p2), "{slug} p2 out of bounds: {p2}");
        }
        assert_eq!(semantic_moment_prior("custom_user_slug", &calm_inst), None);

        assert!(
            semantic_moment_prior("focus", &calm_inst).unwrap()
                > semantic_moment_prior("focus", &upbeat_drive).unwrap() + 0.40
        );
        assert!(
            semantic_moment_prior("drive", &upbeat_drive).unwrap()
                > semantic_moment_prior("drive", &calm_inst).unwrap() + 0.35
        );
        assert!(
            semantic_moment_prior("friday_night", &upbeat_drive).unwrap()
                > semantic_moment_prior("friday_night", &calm_inst).unwrap() + 0.40
        );

        // Partial heads work gracefully without NaN; no relevant heads returns None.
        let partial = SonicSemanticMeta::from_raw(
            &[(10, 0.9)],
            &[],
            [Some(0.9), None, None, None, None, None, None, None, None, None],
        )
        .unwrap();
        assert!((semantic_moment_prior("focus", &partial).unwrap() - 0.9).abs() < 1e-3);
        let discogs_only = SonicSemanticMeta::from_raw(&[(10, 0.9)], &[], [None; 10]).unwrap();
        assert_eq!(semantic_moment_prior("focus", &discogs_only), None);

        // Noisy-only heads (no high-accuracy head values) must return None.
        let noisy_only = SonicSemanticMeta::from_raw(
            &[],
            &[(MT_CALM, 0.95)],
            [None, None, None, None, None, Some(0.9), Some(0.1), Some(0.1), None, None],
        )
        .unwrap();
        assert_eq!(semantic_moment_prior("focus", &noisy_only), None);
    }

    #[test]
    fn untagged_library_with_v2_semantics_drives_zero_shot_focus_and_drive_mixes() {
        let dim = 16usize;
        let mut tracks: Vec<OwnedTrackStorage> = Vec::new();
        let mut index = SonicIndex::new(dim);
        let mut ids = HashSet::new();

        let make_emb = |primary_dim: usize, secondary_dim: Option<usize>, i: usize| -> Vec<f32> {
            let mut e = vec![0.0f32; dim];
            e[primary_dim] = 0.72;
            if let Some(sd) = secondary_dim {
                e[sd] = 0.18;
            }
            // Realistic within-vibe diversity across artist/subgenre dimensions so distinct
            // tracks in the same mood are not 0.96 near-duplicates under MMR.
            e[4 + (i % 12)] = 0.65;
            e[4 + ((i * 5 + 3) % 12)] = 0.22;
            e
        };

        // Category ranges (100% untagged: zero genres/moods/groupings, neutral titles):
        // 0..25:  Calm instrumental ambient/piano (focus ideal)
        // 25..35: Calm instrumental OST (Discogs 397 + p_inst=0.90 -> admitted to focus at 0.95)
        // 35..45: Vocal OST (Discogs 397 + p_inst=0.10 -> demoted on focus at 0.35)
        // 45..65: Energetic danceable tracks (drive ideal, zero-shot Tier 2 prototypes)
        // 65..80: Aggressive vocal metal tracks (excluded/demoted on focus)
        // 80..90: Untagged vocal musicals (Discogs 396 -> dm = 0.0 on focus & drive)
        // 90..100: Untagged Christmas tracks (MoodTheme 7 = 0.85 -> dm = 0.0 on focus & drive)
        for i in 0..100 {
            let mut t = make_track(i, i, i, None);
            t.rg_track_gain = None;
            t.bpm = None;
            t.camelot_key = None;

            let (emb, bpm, energy, sem) = if i < 25 {
                (
                    make_emb(0, None, i),
                    82.0,
                    0.22,
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[(MT_CALM, 0.78), (MT_MEDITATIVE, 0.65)],
                        [
                            Some(0.92),
                            Some(0.15),
                            Some(0.82),
                            Some(0.04),
                            Some(0.90),
                            Some(0.40),
                            Some(0.25),
                            Some(0.05),
                            Some(0.35),
                            Some(0.65),
                        ],
                    ),
                )
            } else if i < 35 {
                (
                    make_emb(0, Some(1), i),
                    84.0,
                    0.25,
                    SonicSemanticMeta::from_raw(
                        &[(397, 0.85)],
                        &[(MT_CALM, 0.72)],
                        [
                            Some(0.90),
                            Some(0.12),
                            Some(0.75),
                            Some(0.05),
                            Some(0.88),
                            Some(0.35),
                            Some(0.30),
                            Some(0.04),
                            Some(0.40),
                            Some(0.60),
                        ],
                    ),
                )
            } else if i < 45 {
                (
                    make_emb(1, None, i),
                    96.0,
                    0.48,
                    SonicSemanticMeta::from_raw(
                        &[(397, 0.85)],
                        &[],
                        [
                            Some(0.10),
                            Some(0.35),
                            Some(0.30),
                            Some(0.30),
                            Some(0.40),
                            Some(0.50),
                            Some(0.30),
                            Some(0.20),
                            Some(0.60),
                            Some(0.70),
                        ],
                    ),
                )
            } else if i < 65 {
                (
                    make_emb(2, None, i),
                    124.0,
                    0.78,
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[(MT_ENERGETIC, 0.82), (MT_UPBEAT, 0.76)],
                        [
                            Some(0.12),
                            Some(0.86),
                            Some(0.14),
                            Some(0.18),
                            Some(0.18),
                            Some(0.78),
                            Some(0.08),
                            Some(0.70),
                            Some(0.90),
                            Some(0.85),
                        ],
                    ),
                )
            } else if i < 80 {
                (
                    make_emb(3, None, i),
                    165.0,
                    0.94,
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[],
                        [
                            Some(0.08),
                            Some(0.25),
                            Some(0.05),
                            Some(0.95),
                            Some(0.05),
                            Some(0.10),
                            Some(0.20),
                            Some(0.25),
                            Some(0.75),
                            Some(0.25),
                        ],
                    ),
                )
            } else if i < 90 {
                (
                    make_emb(0, None, i),
                    84.0,
                    0.22,
                    SonicSemanticMeta::from_raw(
                        &[(396, 0.88)],
                        &[],
                        [
                            Some(0.90),
                            Some(0.15),
                            Some(0.80),
                            Some(0.05),
                            Some(0.90),
                            Some(0.50),
                            Some(0.20),
                            Some(0.05),
                            Some(0.40),
                            Some(0.80),
                        ],
                    ),
                )
            } else {
                (
                    make_emb(0, None, i),
                    84.0,
                    0.22,
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[(7, 0.85)],
                        [
                            Some(0.90),
                            Some(0.15),
                            Some(0.80),
                            Some(0.05),
                            Some(0.90),
                            Some(0.60),
                            Some(0.15),
                            Some(0.05),
                            Some(0.40),
                            Some(0.80),
                        ],
                    ),
                )
            };

            index.upsert(SonicTrackEntry {
                song_id: t.song_id.clone(),
                bpm: Some(bpm),
                camelot_key: Some("8A".into()),
                energy: Some(energy),
                embedding: emb,
                semantic: sem.map(Box::new),
            });
            ids.insert(t.song_id.clone());
            tracks.push(t);
        }

        let snap = index.snapshot_for_songs(&ids);

        // 1. Focus mix on 100%-untagged library: calm instrumental + calm instrumental OST win;
        // zero musicals, zero Christmas, zero aggressive metal, and calm inst OST beats vocal OST.
        let focus_tags = vec!["ambient".to_string(), "instrumental".to_string()];
        let focus_out = run_mix(&tracks, "focus", &focus_tags, "2026-06-15", Some(&snap));
        assert_valid_output(&focus_out, 25);

        let mut calm_or_inst_ost = 0usize;
        let mut inst_ost_count = 0usize;
        let mut vocal_ost_count = 0usize;
        let mut focus_has_proto = false;
        for entry in &focus_out.entries {
            if let SelectedMomentEntry::Owned {
                track_index,
                breakdown,
                ..
            } = entry
            {
                if breakdown.sonic_proto.is_some() {
                    focus_has_proto = true;
                }
                assert!(*track_index < 80, "vocal musical or Christmas leaked into focus: {track_index}");
                assert!(
                    !(65..80).contains(track_index),
                    "aggressive vocal track leaked into focus: {track_index}"
                );
                if *track_index < 35 {
                    calm_or_inst_ost += 1;
                }
                if (25..35).contains(track_index) {
                    inst_ost_count += 1;
                    assert!(
                        (breakdown.domain_mult - 0.95).abs() < 1e-6,
                        "calm instrumental OST should get 0.95 multiplier on focus, got {}",
                        breakdown.domain_mult
                    );
                }
                if (35..45).contains(track_index) {
                    vocal_ost_count += 1;
                }
            }
        }
        assert!(focus_has_proto, "focus must build zero-shot Tier 2 prototypes on untagged v2 library");
        assert!(
            calm_or_inst_ost >= 22,
            "expected >= 22/25 calm instrumental / inst-OST tracks on focus, got {calm_or_inst_ost}"
        );
        assert!(
            inst_ost_count > vocal_ost_count,
            "instrumental OST ({inst_ost_count}) must beat vocal OST ({vocal_ost_count}) on focus"
        );

        // 2. Drive mix on 100%-untagged library: zero-shot Tier 2 prototypes lock onto energetic
        // danceable tracks (45..65) with zero genre tags and zero musical/Christmas leaks.
        let drive_tags = vec!["electronic".to_string(), "synthpop".to_string()];
        let drive_out = run_mix(&tracks, "drive", &drive_tags, "2026-06-15", Some(&snap));
        assert_valid_output(&drive_out, 25);

        let mut drive_ideal = 0usize;
        let mut drive_has_proto = false;
        for entry in &drive_out.entries {
            if let SelectedMomentEntry::Owned {
                track_index,
                breakdown,
                ..
            } = entry
            {
                if breakdown.sonic_proto.is_some() {
                    drive_has_proto = true;
                }
                assert!(*track_index < 80, "vocal musical or Christmas leaked into drive: {track_index}");
                if (45..65).contains(track_index) {
                    drive_ideal += 1;
                }
            }
        }
        assert!(drive_has_proto, "drive must build zero-shot Tier 2 prototypes with zero metadata tags");
        assert!(
            drive_ideal >= 15,
            "expected >= 15/20 energetic danceable tracks selected on drive, got {drive_ideal}"
        );
    }

    #[test]
    fn partial_v2_sonic_fairness_preserves_indexed_share_and_improves_semantic_fit() {
        let now = test_now();
        let n = 250usize;
        let dim = 16usize;

        let mut tracks = Vec::with_capacity(n);
        let mut index = SonicIndex::new(dim);
        let mut indexed_ids = HashSet::new();

        for i in 0..n {
            // 40% (100 tracks) indexed with v2 semantics, independent of vibe/rating/plays.
            let is_indexed = i % 5 < 2;
            let is_drive_vibe = i % 2 == 0;
            let mut t = make_track(i, i, i, None);
            t.play_count = ((i * 13) % 30) as u64;
            t.play_date = Some(now - Duration::days(((i * 7) % 120 + 5) as i64));
            t.rating = if i % 11 == 0 {
                5
            } else if i % 11 == 1 {
                4
            } else {
                0
            };

            if is_indexed {
                let mut emb = vec![0.0f32; dim];
                emb[0] = 0.70;
                if is_drive_vibe {
                    emb[1] = 0.65;
                } else {
                    emb[2] = 0.65;
                }
                emb[3 + (i % (dim - 3))] = 0.25;
                let sem = if is_drive_vibe {
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[(MT_ENERGETIC, 0.80)],
                        [
                            Some(0.10),
                            Some(0.85),
                            Some(0.15),
                            Some(0.15),
                            Some(0.18),
                            Some(0.75),
                            Some(0.10),
                            Some(0.65),
                            Some(0.88),
                            Some(0.84),
                        ],
                    )
                } else {
                    SonicSemanticMeta::from_raw(
                        &[],
                        &[(MT_CALM, 0.80)],
                        [
                            Some(0.90),
                            Some(0.15),
                            Some(0.85),
                            Some(0.05),
                            Some(0.90),
                            Some(0.35),
                            Some(0.35),
                            Some(0.05),
                            Some(0.25),
                            Some(0.55),
                        ],
                    )
                };
                index.upsert(SonicTrackEntry {
                    song_id: t.song_id.clone(),
                    bpm: Some(if is_drive_vibe { 126.0 } else { 70.0 }),
                    camelot_key: Some("8A".into()),
                    energy: Some(if is_drive_vibe { 0.76 } else { 0.20 }),
                    embedding: emb,
                    semantic: sem.map(Box::new),
                });
                indexed_ids.insert(t.song_id.clone());
            }
            tracks.push(t);
        }

        let snap = index.snapshot_for_songs(&indexed_ids);
        let overall_indexed_prior: f64 = indexed_ids
            .iter()
            .map(|id| {
                semantic_moment_prior("drive", snap.get_meta(id).unwrap().semantic.as_deref().unwrap())
                    .unwrap()
            })
            .sum::<f64>()
            / (indexed_ids.len() as f64);

        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();
        let theme_tags = vec!["electronic".to_string()];

        let mut total_indexed_selected = 0usize;
        let mut total_selected = 0usize;
        let mut selected_prior_sum = 0.0f64;

        for day in 1..=20 {
            let date_key = format!("2026-07-{day:02}");
            let req = MomentMixRequest {
                user_id: "fairness-v2-user",
                slug: "drive",
                date_key: &date_key,
                theme_tags: &theme_tags,
                target_tracks: 25,
                owned_ratio: 1.0,
                now,
            };
            let out = build_moment_mix(&req, &moment_tracks, &[], &shape, Some(&snap));
            assert_eq!(out.entries.len(), 25);
            assert_eq!(out.quantile_mapped_count, 100);

            for entry in &out.entries {
                if let SelectedMomentEntry::Owned { track_index, .. } = entry {
                    total_selected += 1;
                    let sid = &tracks[*track_index].song_id;
                    if let Some(sem) = snap.get_meta(sid).and_then(|m| m.semantic.as_deref()) {
                        total_indexed_selected += 1;
                        selected_prior_sum += semantic_moment_prior("drive", sem).unwrap();
                    }
                }
            }
        }

        let mean_indexed_share = (total_indexed_selected as f64) / (total_selected as f64);
        let mean_selected_prior = selected_prior_sum / (total_indexed_selected as f64);

        assert!(
            (0.30..=0.50).contains(&mean_indexed_share),
            "expected mean v2 indexed share in [0.30, 0.50], got {mean_indexed_share:.3}"
        );
        assert!(
            mean_selected_prior > overall_indexed_prior + 0.10,
            "expected selected v2 semantic prior ({mean_selected_prior:.3}) to strictly beat overall indexed mean ({overall_indexed_prior:.3})"
        );
    }

    #[test]
    fn cold_start_full_indexed_preserves_recency_cooldown_against_similar_unplayed_tracks() {
        let now = test_now();
        let dim = 16usize;
        let mut tracks: Vec<OwnedTrackStorage> = Vec::new();
        let mut index = SonicIndex::new(dim);
        let mut ids = HashSet::new();

        // 30 untagged, 100%-indexed tracks: 20 high-fit calm focus tracks + 10 noisy filler tracks.
        // Track 0 has high sonic fit identical to tracks 1..20, but was played 5 minutes ago
        // (rec_m ~= 0.15) so it must NEVER outrank unplayed high-fit peers.
        for i in 0..30 {
            let mut t = make_track(i, i, i, None);
            if i == 0 {
                t.play_count = 1;
                t.play_date = Some(now - Duration::minutes(5));
            }
            let is_focus = i < 20;
            let mut emb = vec![0.0f32; dim];
            if is_focus {
                emb[0] = 0.95;
                emb[1 + (i % 6)] = 0.12;
            } else {
                emb[8] = 0.95;
                emb[9 + (i % 6)] = 0.12;
            }
            let sem = if is_focus {
                SonicSemanticMeta::from_raw(
                    &[],
                    &[(MT_CALM, 0.85)],
                    [
                        Some(0.92),
                        Some(0.12),
                        Some(0.82),
                        Some(0.05),
                        Some(0.90),
                        Some(0.40),
                        Some(0.25),
                        Some(0.05),
                        Some(0.30),
                        Some(0.65),
                    ],
                )
            } else {
                SonicSemanticMeta::from_raw(
                    &[],
                    &[(MT_ENERGETIC, 0.85)],
                    [
                        Some(0.05),
                        Some(0.90),
                        Some(0.05),
                        Some(0.85),
                        Some(0.08),
                        Some(0.75),
                        Some(0.10),
                        Some(0.90),
                        Some(0.92),
                        Some(0.80),
                    ],
                )
            };
            index.upsert(SonicTrackEntry {
                song_id: t.song_id.clone(),
                bpm: Some(if is_focus { 74.0 } else { 142.0 }),
                camelot_key: Some("8A".into()),
                energy: Some(if is_focus { 0.18 } else { 0.92 }),
                embedding: emb,
                semantic: sem.map(Box::new),
            });
            ids.insert(t.song_id.clone());
            tracks.push(t);
        }

        let snap = index.snapshot_for_songs(&ids);
        let shapes: Vec<ShapeTrackInput> = tracks.iter().map(OwnedTrackStorage::as_shape).collect();
        let shape = LibraryShapeProfile::from_tracks(&shapes);
        let moment_tracks: Vec<MomentTrack<'_>> =
            tracks.iter().map(OwnedTrackStorage::as_moment).collect();
        let focus_tags = vec!["ambient".to_string(), "instrumental".to_string()];

        let req = MomentMixRequest {
            user_id: "cold-recency-user",
            slug: "focus",
            date_key: "2026-06-15",
            theme_tags: &focus_tags,
            target_tracks: 25,
            owned_ratio: 1.0,
            now,
        };
        let out = build_moment_mix(&req, &moment_tracks, &[], &shape, Some(&snap));

        let mut recent_score = None;
        let mut min_unplayed_focus_score = f64::INFINITY;
        let mut unplayed_focus_seen = 0usize;
        for entry in &out.entries {
            if let SelectedMomentEntry::Owned {
                track_index,
                breakdown,
                ..
            } = entry
            {
                if *track_index == 0 {
                    recent_score = Some(breakdown.final_score);
                } else if (1..20).contains(track_index) {
                    unplayed_focus_seen += 1;
                    min_unplayed_focus_score = min_unplayed_focus_score.min(breakdown.final_score);
                }
            }
        }
        assert!(
            unplayed_focus_seen >= 18,
            "expected >= 18 unplayed focus tracks selected, got {unplayed_focus_seen}"
        );
        if let Some(rs) = recent_score {
            assert!(
                rs < min_unplayed_focus_score * 0.40,
                "track played 5 minutes ago (score={rs:.4}) must stay far below unplayed peers (min={min_unplayed_focus_score:.4})"
            );
        }
        // Even across 15 deterministic daily seeds, track 0 must never rank above unplayed focus
        // peers when requesting top 15 tracks (all 19 unplayed focus peers must win).
        for day in 1..=15 {
            let dk = format!("2026-08-{day:02}");
            let r = MomentMixRequest {
                user_id: "cold-recency-user",
                slug: "focus",
                date_key: &dk,
                theme_tags: &focus_tags,
                target_tracks: 15,
                owned_ratio: 1.0,
                now,
            };
            let o = build_moment_mix(&r, &moment_tracks, &[], &shape, Some(&snap));
            let picked_recent = o.entries.iter().any(|e| {
                matches!(e, SelectedMomentEntry::Owned { track_index: 0, .. })
            });
            assert!(
                !picked_recent,
                "track played 5 minutes ago outranked unplayed focus peers on {dk}"
            );
        }
    }
}
