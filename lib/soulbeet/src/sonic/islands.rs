//! Adaptive Taste Islands clustering, per-island Daily Mix generation, and audio-guided
//! triage/rolling candidate reranking.
//!
//! Pure, zero-I/O, deterministic math operating over a [`SonicSnapshot`] and
//! [`LibraryShapeProfile`].

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Duration, Utc};
use shared::recommendation::{
    canonical_album_name, discovery_name, TasteIslandMeta, TasteIslandSpecialty,
};

use crate::engine::content_class::{
    canonical_work_key, count_domains, fuse_sonic_domains, DomainScores,
};
use crate::engine::moment_mix::{
    adaptive_artist_cap, compute_affinity, deterministic_gumbel, pool_half_life_days, pool_tau,
    sequence_owned_two_opt, shortlist_cosine_baseline, LibraryShapeProfile, SeqNode,
};
use crate::sonic::discogs400::discogs_display_label;
use crate::sonic::features::{dot_product_f32, l2_normalize, CamelotKey};
use crate::sonic::index::SonicSnapshot;

const MIN_INDEXED_TRACKS: usize = 40;
const MIN_COVERAGE_RATIO: f64 = 0.30;
const MIN_CORE_POOL: usize = 24;
const FIT_SAMPLE_CAP: usize = 512;
const KMEANS_MAX_ITERS: usize = 30;
const MEMBER_ASSIGN_MIN_DOT: f32 = 0.15;
const SHORTLIST_LIMIT: usize = 300;
const COSINE_DUP_THRESHOLD: f32 = 0.94;
const MAX_PER_ALBUM: usize = 2;
const ISLAND_MMR_LAMBDA: f64 = 0.70;
const DISCOGS_MIN_PROB: f32 = 0.12;
const NEG_REPULSION_WEIGHT: f32 = 0.35;
const RERANK_SONIC_WEIGHT: f64 = 0.60;
const RERANK_ENGINE_WEIGHT: f64 = 0.40;

/// Borrowed per-track input for Taste Island clustering and user taste centroid construction.
#[derive(Debug, Clone, Copy)]
pub struct IslandTrackInput<'a> {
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
    pub bpm: Option<f32>,
    pub camelot_key: Option<CamelotKey>,
    pub domains: DomainScores,
}

/// One computed core or specialty Taste Island with its deterministic Daily Mix track indices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComputedIsland {
    pub slug: String,
    pub i18n_key: String,
    pub meta: TasteIslandMeta,
    pub daily_track_indices: Vec<usize>,
}

/// Output of [`build_taste_islands`], including dispersion telemetry (`r_bar`) and `chosen_k`.
#[derive(Debug, Clone, PartialEq)]
pub struct TasteIslandsResult {
    pub islands: Vec<ComputedIsland>,
    pub r_bar: f32,
    pub chosen_k: usize,
}

/// Candidate input for [`rerank_candidates_by_sonic`].
#[derive(Debug, Clone, Copy)]
pub struct RerankCandidate<'a> {
    pub song_id: Option<&'a str>,
    pub engine_score: Option<f64>,
    pub expires_at: Option<DateTime<Utc>>,
}

struct EligibleTrack {
    track_idx: usize,
    sonic_idx: usize,
    domains: DomainScores,
    affinity: f64,
}

struct KMeansFit {
    centroids: Vec<Vec<f32>>,
    min_size: usize,
    max_cc: f32,
    score: f64,
}

struct BackgroundTagStats {
    total_tracks: usize,
    genre_doc_counts: HashMap<String, usize>,
    discogs_prob_mass: HashMap<&'static str, f64>,
}

/// Computes adaptive Taste Islands (core spherical clusters + pre-isolated specialty worlds) and
/// generates a deterministic sequenced Daily Mix for each surviving island.
pub fn build_taste_islands(
    user_id: &str,
    date_key: &str,
    now: DateTime<Utc>,
    tracks: &[IslandTrackInput<'_>],
    shape: &LibraryShapeProfile,
    sonic: &SonicSnapshot,
    target_tracks: usize,
) -> TasteIslandsResult {
    let n_owned = tracks.len();
    if n_owned == 0 || sonic.is_empty() || sonic.dim() == 0 {
        return TasteIslandsResult {
            islands: Vec::new(),
            r_bar: 0.0,
            chosen_k: 0,
        };
    }

    // 1. Eligibility & Coverage Gate.
    let mut eligible: Vec<EligibleTrack> = Vec::with_capacity(n_owned);
    for (track_idx, t) in tracks.iter().enumerate() {
        if matches!(t.rating, 1 | 2) {
            continue;
        }
        let Some(sonic_idx) = sonic.index_of(t.song_id) else {
            continue;
        };
        let sem = sonic.meta_at(sonic_idx).semantic.as_deref();
        let domains = fuse_sonic_domains(t.domains, sem);
        let affinity = compute_affinity(t.rating, t.starred, t.play_count, shape);
        eligible.push(EligibleTrack {
            track_idx,
            sonic_idx,
            domains,
            affinity,
        });
    }

    let n_indexed = eligible.len();
    if n_indexed < MIN_INDEXED_TRACKS
        || (n_indexed as f64 / n_owned.max(1) as f64) < MIN_COVERAGE_RATIO
    {
        return TasteIslandsResult {
            islands: Vec::new(),
            r_bar: 0.0,
            chosen_k: 0,
        };
    }

    // Sort lexicographically by song_id before any math for complete input-order invariance.
    eligible.sort_by(|a, b| {
        tracks[a.track_idx]
            .song_id
            .cmp(tracks[b.track_idx].song_id)
            .then_with(|| a.track_idx.cmp(&b.track_idx))
    });

    let fused_domains: Vec<DomainScores> = eligible.iter().map(|e| e.domains).collect();
    let fused_counts = count_domains(&fused_domains);
    let spoken_escape = shape
        .domain_counts
        .has_specialist_escape(shape.total_tracks, shape.domain_counts.spoken)
        || fused_counts.has_specialist_escape(n_indexed, fused_counts.spoken);

    // 2. Specialty-World Pre-Isolation.
    let min_spec_size = 12usize.max((0.03 * n_indexed as f64) as usize);
    let mut musical_bucket: Vec<usize> = Vec::new();
    let mut holiday_bucket: Vec<usize> = Vec::new();
    let mut kids_bucket: Vec<usize> = Vec::new();
    let mut core_pool: Vec<usize> = Vec::with_capacity(n_indexed);

    for (e_idx, item) in eligible.iter().enumerate() {
        if !spoken_escape && item.domains.spoken >= 0.55 {
            continue;
        }
        if item.domains.musical >= 0.65 {
            musical_bucket.push(e_idx);
        } else if item.domains.holiday >= 0.65 {
            holiday_bucket.push(e_idx);
        } else if item.domains.kids >= 0.65 {
            kids_bucket.push(e_idx);
        } else {
            core_pool.push(e_idx);
        }
    }

    let mut surviving_specialties: Vec<(TasteIslandSpecialty, Vec<usize>)> = Vec::new();
    let mut folded_any = false;
    for (kind, bucket) in [
        (TasteIslandSpecialty::Musical, musical_bucket),
        (TasteIslandSpecialty::Holiday, holiday_bucket),
        (TasteIslandSpecialty::Kids, kids_bucket),
    ] {
        if bucket.len() >= min_spec_size {
            surviving_specialties.push((kind, bucket));
        } else if !bucket.is_empty() {
            core_pool.extend(bucket);
            folded_any = true;
        }
    }
    if folded_any {
        core_pool.sort_unstable();
    }

    let bg_stats = build_background_tag_stats(&eligible, tracks, sonic);

    // 3 & 4. Core Clustering (5-NN Outlier Guard + Stratified S <= 512 + Adaptive-k Spherical k-Means++).
    let (core_clusters, r_bar, chosen_k) = if core_pool.len() >= MIN_CORE_POOL {
        cluster_core_pool(&core_pool, &eligible, tracks, sonic)
    } else {
        (Vec::new(), 0.0, 0)
    };

    // Build final islands: core islands (Daily Mix 1..m) first, then surviving specialty worlds.
    let mut islands: Vec<ComputedIsland> =
        Vec::with_capacity(core_clusters.len() + surviving_specialties.len());

    for (idx, members) in core_clusters.into_iter().enumerate() {
        let ord = idx + 1;
        let slug = format!("taste_island_core_{ord}");
        let island = finalize_island(
            slug,
            "mix.taste_island.core".to_string(),
            ord as u8,
            None,
            &members,
            &eligible,
            tracks,
            shape,
            sonic,
            &bg_stats,
            user_id,
            date_key,
            now,
            target_tracks,
        );
        islands.push(island);
    }

    for (kind, members) in surviving_specialties {
        let (slug, i18n_key) = match kind {
            TasteIslandSpecialty::Musical => (
                "taste_island_specialty_musical".to_string(),
                "mix.taste_island.specialty.musical".to_string(),
            ),
            TasteIslandSpecialty::Holiday => (
                "taste_island_specialty_holiday".to_string(),
                "mix.taste_island.specialty.holiday".to_string(),
            ),
            TasteIslandSpecialty::Kids => (
                "taste_island_specialty_kids".to_string(),
                "mix.taste_island.specialty.kids".to_string(),
            ),
        };
        let island = finalize_island(
            slug,
            i18n_key,
            0,
            Some(kind),
            &members,
            &eligible,
            tracks,
            shape,
            sonic,
            &bg_stats,
            user_id,
            date_key,
            now,
            target_tracks,
        );
        islands.push(island);
    }

    TasteIslandsResult {
        islands,
        r_bar,
        chosen_k,
    }
}

fn cluster_core_pool(
    core_pool: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
) -> (Vec<Vec<usize>>, f32, usize) {
    let dim = sonic.dim();
    let fit_pool: Vec<usize> = if core_pool.len() > FIT_SAMPLE_CAP {
        let len = core_pool.len();
        (0..FIT_SAMPLE_CAP)
            .map(|i| core_pool[(i * len) / FIT_SAMPLE_CAP])
            .collect()
    } else {
        core_pool.to_vec()
    };
    let s_len = fit_pool.len();

    // Exact pairwise cosine on fit_pool to compute 5-NN mean neighbor cosine.
    let mut top5 = vec![[f32::NEG_INFINITY; 5]; s_len];
    for i in 0..s_len {
        let vi = sonic.vector_at(eligible[fit_pool[i]].sonic_idx);
        for j in (i + 1)..s_len {
            let vj = sonic.vector_at(eligible[fit_pool[j]].sonic_idx);
            let sim = dot_product_f32(vi, vj);
            insert_top5(&mut top5[i], sim);
            insert_top5(&mut top5[j], sim);
        }
    }

    let nn5: Vec<f32> = top5
        .iter()
        .map(|arr| {
            let mut sum = 0.0f32;
            let mut cnt = 0usize;
            for &v in arr {
                if v.is_finite() {
                    sum += v;
                    cnt += 1;
                }
            }
            if cnt > 0 {
                sum / (cnt as f32)
            } else {
                0.0
            }
        })
        .collect();

    let nn5_thresh = 0.55f32.max(percentile_f32(&nn5, 0.05) - 0.05);
    let mut inliers: Vec<usize> = fit_pool
        .iter()
        .enumerate()
        .filter_map(|(i, &e_idx)| (nn5[i] >= nn5_thresh).then_some(e_idx))
        .collect();
    if inliers.len() < MIN_CORE_POOL {
        inliers = fit_pool.clone();
    }
    let n_inliers = inliers.len();

    // Compute raw mean mu_raw and dispersion resultant length R_bar = ||mu_raw||_2.
    let mut mu_acc = vec![0.0f64; dim];
    for &e_idx in &inliers {
        let v = sonic.vector_at(eligible[e_idx].sonic_idx);
        for (acc, &x) in mu_acc.iter_mut().zip(v.iter()) {
            *acc += f64::from(x);
        }
    }
    let inv_n = 1.0 / (n_inliers as f64);
    let mut mu_raw = vec![0.0f32; dim];
    let mut norm_sq = 0.0f64;
    for (dst, acc) in mu_raw.iter_mut().zip(mu_acc.iter()) {
        let m = *acc * inv_n;
        norm_sq += m * m;
        *dst = m as f32;
    }
    let r_bar = (norm_sq.sqrt() as f32).clamp(0.0, 1.0);

    // Mean-center and re-normalize inlier vectors into contiguous matrix.
    let mut v_in_c = vec![0.0f32; n_inliers * dim];
    for (i, &e_idx) in inliers.iter().enumerate() {
        let raw = sonic.vector_at(eligible[e_idx].sonic_idx);
        let dst = &mut v_in_c[i * dim..(i + 1) * dim];
        for ((d, &r), &m) in dst.iter_mut().zip(raw.iter()).zip(mu_raw.iter()) {
            *d = r - m;
        }
        let _ = l2_normalize(dst);
    }

    // Artist-damped weights over fit_pool counts.
    let mut fit_artist_counts: HashMap<&str, usize> = HashMap::new();
    for &e_idx in &fit_pool {
        *fit_artist_counts
            .entry(tracks[eligible[e_idx].track_idx].artist_key)
            .or_default() += 1;
    }
    let weights: Vec<f64> = inliers
        .iter()
        .map(|&e_idx| {
            let t = &tracks[eligible[e_idx].track_idx];
            let count = fit_artist_counts.get(t.artist_key).copied().unwrap_or(1).max(1);
            (1.0 + 1.5 * eligible[e_idx].affinity) / (count as f64).sqrt()
        })
        .collect();

    // Dispersion-bounded k_max.
    let min_cluster_size = 12usize.max((0.03 * n_inliers as f64) as usize);
    let r_k_cap = if r_bar >= 0.80 {
        2
    } else if r_bar >= 0.72 {
        3
    } else if r_bar >= 0.62 {
        5
    } else {
        6
    };
    let k_max = r_k_cap.min(n_inliers / min_cluster_size).min(6);
    if k_max < 2 {
        return (Vec::new(), r_bar, 0);
    }

    // Precompute centered inlier pairwise cosine matrix once for fast exact silhouette across all k.
    let mut sim_c = vec![1.0f32; n_inliers * n_inliers];
    for i in 0..n_inliers {
        let vi = &v_in_c[i * dim..(i + 1) * dim];
        for j in (i + 1)..n_inliers {
            let vj = &v_in_c[j * dim..(j + 1) * dim];
            let s = dot_product_f32(vi, vj);
            sim_c[i * n_inliers + j] = s;
            sim_c[j * n_inliers + i] = s;
        }
    }

    let mut best_accepted: Option<(usize, KMeansFit)> = None;
    let mut k2_fallback: Option<KMeansFit> = None;

    for k in 2..=k_max {
        let fit = fit_weighted_spherical_kmeans(&v_in_c, dim, n_inliers, &weights, &sim_c, k);
        if k == 2 {
            k2_fallback = Some(KMeansFit {
                centroids: fit.centroids.clone(),
                min_size: fit.min_size,
                max_cc: fit.max_cc,
                score: fit.score,
            });
        }
        if fit.min_size < min_cluster_size || fit.max_cc > 0.38 {
            continue;
        }
        let replace = match &best_accepted {
            None => true,
            Some((_, prev)) => fit.score > prev.score,
        };
        if replace {
            best_accepted = Some((k, fit));
        }
    }

    let chosen_centroids = match best_accepted {
        Some((_, fit)) => fit.centroids,
        None => match k2_fallback {
            Some(fit) if fit.min_size >= 12 && fit.max_cc <= 0.55 => fit.centroids,
            _ => return (Vec::new(), r_bar, 0),
        },
    };

    let min_post_assign_size = min_cluster_size.min(10);
    let ordered_clusters = assign_and_filter_core_clusters(
        core_pool,
        eligible,
        tracks,
        sonic,
        &mu_raw,
        &chosen_centroids,
        min_post_assign_size,
    );
    let chosen_k = ordered_clusters.len();
    (ordered_clusters, r_bar, chosen_k)
}

fn assign_and_filter_core_clusters(
    core_pool: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
    mu_raw: &[f32],
    chosen_centroids: &[Vec<f32>],
    min_post_assign_size: usize,
) -> Vec<Vec<usize>> {
    let dim = sonic.dim();
    let k_final = chosen_centroids.len();
    let mut clusters: Vec<Vec<usize>> = vec![Vec::new(); k_final];
    let mut centered_buf = vec![0.0f32; dim];
    for &e_idx in core_pool {
        let raw = sonic.vector_at(eligible[e_idx].sonic_idx);
        for ((d, &r), &m) in centered_buf.iter_mut().zip(raw.iter()).zip(mu_raw.iter()) {
            *d = r - m;
        }
        if !l2_normalize(&mut centered_buf) {
            continue;
        }
        let mut best_c = 0usize;
        let mut best_dot = f32::NEG_INFINITY;
        for (c_idx, centroid) in chosen_centroids.iter().enumerate() {
            let dot = dot_product_f32(&centered_buf, centroid);
            if dot > best_dot {
                best_dot = dot;
                best_c = c_idx;
            }
        }
        if best_dot >= MEMBER_ASSIGN_MIN_DOT {
            clusters[best_c].push(e_idx);
        }
    }

    let mut surviving: Vec<(f64, &str, Vec<usize>)> = clusters
        .into_iter()
        .filter(|members| members.len() >= min_post_assign_size)
        .map(|members| {
            let affinity_mass: f64 = members.iter().map(|&e| eligible[e].affinity).sum();
            let smallest_id = tracks[eligible[members[0]].track_idx].song_id;
            (affinity_mass, smallest_id, members)
        })
        .collect();

    surviving.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    surviving.into_iter().map(|(_, _, m)| m).collect()
}

fn fit_weighted_spherical_kmeans(
    v_in_c: &[f32],
    dim: usize,
    n: usize,
    weights: &[f64],
    sim_c: &[f32],
    k: usize,
) -> KMeansFit {
    let starts = [
        0,
        (n / 5).min(n - 1),
        (n / 3).min(n - 1),
        (n / 2).min(n - 1),
        ((2 * n) / 3).min(n - 1),
        ((4 * n) / 5).min(n - 1),
    ];

    let mut best_obj = f64::NEG_INFINITY;
    let mut best_centroids: Vec<Vec<f32>> = Vec::new();
    let mut best_assign: Vec<usize> = Vec::new();

    for seed0 in starts {
        // Deterministic weighted furthest-first seeding.
        let mut centroids: Vec<Vec<f32>> = Vec::with_capacity(k);
        let mut chosen = vec![false; n];
        chosen[seed0] = true;
        centroids.push(v_in_c[seed0 * dim..(seed0 + 1) * dim].to_vec());

        let mut max_sim = vec![f32::NEG_INFINITY; n];
        for (i, ms) in max_sim.iter_mut().enumerate() {
            *ms = sim_c[i * n + seed0];
        }

        while centroids.len() < k {
            let mut next_seed = 0usize;
            let mut best_dist = f64::NEG_INFINITY;
            for i in 0..n {
                if chosen[i] {
                    continue;
                }
                let d = (1.0 - f64::from(max_sim[i])).max(0.0);
                let score = weights[i] * d;
                if score > best_dist {
                    best_dist = score;
                    next_seed = i;
                }
            }
            chosen[next_seed] = true;
            centroids.push(v_in_c[next_seed * dim..(next_seed + 1) * dim].to_vec());
            for (i, ms) in max_sim.iter_mut().enumerate() {
                let s = sim_c[i * n + next_seed];
                if s > *ms {
                    *ms = s;
                }
            }
        }

        let mut assign = vec![usize::MAX; n];
        let mut sums = vec![vec![0.0f64; dim]; k];
        let mut weight_sums = vec![0.0f64; k];

        for _ in 0..KMEANS_MAX_ITERS {
            let mut changed = false;
            for (i, slot) in assign.iter_mut().enumerate() {
                let vi = &v_in_c[i * dim..(i + 1) * dim];
                let mut best_c = 0usize;
                let mut best_sim = f32::NEG_INFINITY;
                for (c_idx, c) in centroids.iter().enumerate() {
                    let s = dot_product_f32(vi, c);
                    if s > best_sim {
                        best_sim = s;
                        best_c = c_idx;
                    }
                }
                if *slot != best_c {
                    *slot = best_c;
                    changed = true;
                }
            }
            if !changed {
                break;
            }

            for s in &mut sums {
                s.fill(0.0);
            }
            weight_sums.fill(0.0);

            for (i, &c_idx) in assign.iter().enumerate() {
                let w = weights[i];
                let vi = &v_in_c[i * dim..(i + 1) * dim];
                weight_sums[c_idx] += w;
                for (acc, &x) in sums[c_idx].iter_mut().zip(vi.iter()) {
                    *acc += w * f64::from(x);
                }
            }

            for c_idx in 0..k {
                if weight_sums[c_idx] > 0.0 {
                    let mut next: Vec<f32> = sums[c_idx].iter().map(|&v| v as f32).collect();
                    if l2_normalize(&mut next) {
                        centroids[c_idx] = next;
                    }
                }
            }
        }

        let mut obj = 0.0f64;
        for (i, &c_idx) in assign.iter().enumerate() {
            let vi = &v_in_c[i * dim..(i + 1) * dim];
            obj += weights[i] * f64::from(dot_product_f32(vi, &centroids[c_idx]));
        }

        if obj > best_obj {
            best_obj = obj;
            best_centroids = centroids;
            best_assign = assign;
        }
    }

    let mut sizes = vec![0usize; k];
    let mut loose_count = 0usize;
    for (i, &c_idx) in best_assign.iter().enumerate() {
        sizes[c_idx] += 1;
        let vi = &v_in_c[i * dim..(i + 1) * dim];
        if dot_product_f32(vi, &best_centroids[c_idx]) < 0.20 {
            loose_count += 1;
        }
    }
    let min_size = sizes.iter().copied().min().unwrap_or(0);
    let loose_frac = (loose_count as f64) / (n as f64);

    let mut max_cc = f32::NEG_INFINITY;
    for a in 0..k {
        for b in (a + 1)..k {
            let cc = dot_product_f32(&best_centroids[a], &best_centroids[b]);
            if cc > max_cc {
                max_cc = cc;
            }
        }
    }
    if !max_cc.is_finite() {
        max_cc = 0.0;
    }

    let sil = exact_cosine_silhouette(sim_c, n, &best_assign, &sizes, k);
    let score = sil
        - 0.35 * loose_frac
        - 0.45 * (f64::from(max_cc) - 0.25).max(0.0)
        - 0.015 * (k as f64);

    KMeansFit {
        centroids: best_centroids,
        min_size,
        max_cc,
        score,
    }
}

fn exact_cosine_silhouette(
    sim_c: &[f32],
    n: usize,
    assign: &[usize],
    sizes: &[usize],
    k: usize,
) -> f64 {
    if n == 0 || k < 2 {
        return 0.0;
    }
    let mut dist_sums = vec![0.0f64; k];
    let mut total_sil = 0.0f64;

    for i in 0..n {
        let own = assign[i];
        if sizes[own] <= 1 {
            continue;
        }
        dist_sums.fill(0.0);
        let row = &sim_c[i * n..(i + 1) * n];
        for (j, &s) in row.iter().enumerate() {
            if i == j {
                continue;
            }
            let d = (1.0 - f64::from(s)).max(0.0);
            dist_sums[assign[j]] += d;
        }

        let a_i = dist_sums[own] / ((sizes[own] - 1) as f64);
        let mut b_i = f64::INFINITY;
        for (c, &sz) in sizes.iter().enumerate() {
            if c == own || sz == 0 {
                continue;
            }
            let mean_d = dist_sums[c] / (sz as f64);
            if mean_d < b_i {
                b_i = mean_d;
            }
        }
        if !b_i.is_finite() {
            continue;
        }
        let denom = a_i.max(b_i);
        if denom > 1e-12 {
            total_sil += (b_i - a_i) / denom;
        }
    }

    total_sil / (n as f64)
}

#[allow(clippy::too_many_arguments)]
fn finalize_island(
    slug: String,
    i18n_key: String,
    island_index: u8,
    specialty: Option<TasteIslandSpecialty>,
    members: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    shape: &LibraryShapeProfile,
    sonic: &SonicSnapshot,
    bg_stats: &BackgroundTagStats,
    user_id: &str,
    date_key: &str,
    now: DateTime<Utc>,
    target_tracks: usize,
) -> ComputedIsland {
    let raw_centroid = compute_raw_centroid(members, eligible, sonic);
    let top_tags = compute_top_tags(members, eligible, tracks, sonic, bg_stats);
    let anchor_artists = compute_anchor_artists(members, eligible, tracks, sonic, &raw_centroid);
    let (avg_bpm, avg_energy_pct, med_energy) = compute_island_audio_stats(members, eligible, tracks, sonic);
    let daily_track_indices = generate_daily_mix(
        &slug,
        members,
        eligible,
        tracks,
        shape,
        sonic,
        &raw_centroid,
        med_energy,
        user_id,
        date_key,
        now,
        target_tracks,
    );

    ComputedIsland {
        slug,
        i18n_key,
        meta: TasteIslandMeta {
            island_index,
            specialty,
            anchor_artists,
            top_tags,
            pool_size: members.len() as u32,
            avg_bpm,
            avg_energy_pct,
        },
        daily_track_indices,
    }
}

fn compute_raw_centroid(
    members: &[usize],
    eligible: &[EligibleTrack],
    sonic: &SonicSnapshot,
) -> Vec<f32> {
    let dim = sonic.dim();
    let mut acc = vec![0.0f64; dim];
    for &e_idx in members {
        let v = sonic.vector_at(eligible[e_idx].sonic_idx);
        for (a, &x) in acc.iter_mut().zip(v.iter()) {
            *a += f64::from(x);
        }
    }
    let mut out: Vec<f32> = acc.into_iter().map(|v| v as f32).collect();
    let _ = l2_normalize(&mut out);
    out
}

fn is_placeholder_genre(lower: &str) -> bool {
    matches!(lower, "" | "unknown" | "other" | "misc" | "none" | "genre")
}

fn format_genre_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().any(char::is_uppercase) {
        return trimmed.to_string();
    }
    trimmed
        .split_whitespace()
        .map(|word| {
            let mut chars = word.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = first.to_uppercase().to_string();
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn build_background_tag_stats(
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
) -> BackgroundTagStats {
    let mut genre_doc_counts: HashMap<String, usize> = HashMap::new();
    let mut discogs_prob_mass: HashMap<&'static str, f64> = HashMap::new();

    for item in eligible {
        let t = &tracks[item.track_idx];
        let mut seen_genres: HashSet<String> = HashSet::new();
        for g in t.genres {
            let lower = g.trim().to_ascii_lowercase();
            if !is_placeholder_genre(&lower) && seen_genres.insert(lower.clone()) {
                *genre_doc_counts.entry(lower).or_default() += 1;
            }
        }

        if let Some(sem) = sonic.meta_at(item.sonic_idx).semantic.as_deref() {
            let mut track_labels: HashMap<&'static str, f32> = HashMap::new();
            for (idx, prob) in sem.discogs_top() {
                if prob < DISCOGS_MIN_PROB {
                    continue;
                }
                if let Some(label) = discogs_display_label(idx) {
                    track_labels
                        .entry(label)
                        .and_modify(|cur| *cur = cur.max(prob))
                        .or_insert(prob);
                }
            }
            for (label, prob) in track_labels {
                *discogs_prob_mass.entry(label).or_default() += f64::from(prob);
            }
        }
    }

    BackgroundTagStats {
        total_tracks: eligible.len().max(1),
        genre_doc_counts,
        discogs_prob_mass,
    }
}

fn compute_top_tags(
    members: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
    bg: &BackgroundTagStats,
) -> Vec<String> {
    if members.is_empty() {
        return Vec::new();
    }

    let island_len = members.len();
    let mut tracks_with_genre = 0usize;
    let mut island_genre_counts: HashMap<String, usize> = HashMap::new();
    let mut display_casing: HashMap<String, String> = HashMap::new();

    for &e_idx in members {
        let t = &tracks[eligible[e_idx].track_idx];
        let mut seen_local: HashSet<String> = HashSet::new();
        for g in t.genres {
            let trimmed = g.trim();
            let lower = trimmed.to_ascii_lowercase();
            if is_placeholder_genre(&lower) {
                continue;
            }
            if seen_local.insert(lower.clone()) {
                *island_genre_counts.entry(lower.clone()).or_default() += 1;
                display_casing
                    .entry(lower)
                    .and_modify(|cur| {
                        if !cur.chars().any(char::is_uppercase)
                            && trimmed.chars().any(char::is_uppercase)
                        {
                            *cur = trimmed.to_string();
                        }
                    })
                    .or_insert_with(|| format_genre_display(trimmed));
            }
        }
        if !seen_local.is_empty() {
            tracks_with_genre += 1;
        }
    }

    let mut top_tags: Vec<String> = Vec::with_capacity(3);
    let mut seen_lower: HashSet<String> = HashSet::new();

    // Use metadata genre log-lift TF-IDF when >= 25% of island tracks carry valid genres.
    if tracks_with_genre * 4 >= island_len {
        let min_docs = if island_len >= 6 { 2 } else { 1 };
        let mut scored: Vec<(f64, usize, String)> = island_genre_counts
            .into_iter()
            .filter(|&(_, cnt)| cnt >= min_docs)
            .map(|(lower, cnt)| {
                let bg_cnt = bg.genre_doc_counts.get(&lower).copied().unwrap_or(cnt);
                let p_island = (cnt as f64 + 0.5) / (island_len as f64 + 1.0);
                let p_bg = (bg_cnt as f64 + 0.5) / (bg.total_tracks as f64 + 1.0);
                let lift = (p_island / p_bg).ln().max(0.0);
                let tf = (cnt as f64) / (island_len as f64);
                let score = tf * (1.0 + lift);
                let label = display_casing.remove(&lower).unwrap_or(lower);
                (score, cnt, label)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
        });
        for (_, _, label) in scored.into_iter().take(3) {
            let key = label.to_ascii_lowercase();
            if seen_lower.insert(key) {
                top_tags.push(label);
            }
        }
    }

    // Blend/fallback to Discogs-400 probability-mass log-lift whenever < 2 tags were produced.
    if top_tags.len() < 2 {
        let mut island_mass: HashMap<&'static str, f64> = HashMap::new();
        for &e_idx in members {
            if let Some(sem) = sonic.meta_at(eligible[e_idx].sonic_idx).semantic.as_deref() {
                let mut track_labels: HashMap<&'static str, f32> = HashMap::new();
                for (idx, prob) in sem.discogs_top() {
                    if prob < DISCOGS_MIN_PROB {
                        continue;
                    }
                    if let Some(label) = discogs_display_label(idx) {
                        track_labels
                            .entry(label)
                            .and_modify(|cur| *cur = cur.max(prob))
                            .or_insert(prob);
                    }
                }
                for (label, prob) in track_labels {
                    *island_mass.entry(label).or_default() += f64::from(prob);
                }
            }
        }

        let mut scored: Vec<(f64, f64, &'static str)> = island_mass
            .into_iter()
            .map(|(label, mass)| {
                let bg_mass = bg.discogs_prob_mass.get(label).copied().unwrap_or(mass);
                let p_island = (mass + 0.1) / (island_len as f64 + 0.2);
                let p_bg = (bg_mass + 0.1) / (bg.total_tracks as f64 + 0.2);
                let lift = (p_island / p_bg).ln().max(0.0);
                let score = (mass / (island_len as f64)) * (1.0 + lift);
                (score, mass, label)
            })
            .collect();
        scored.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then_with(|| b.1.total_cmp(&a.1))
                .then_with(|| a.2.cmp(b.2))
        });
        for (_, _, label) in scored {
            if top_tags.len() >= 3 {
                break;
            }
            let key = label.to_ascii_lowercase();
            if seen_lower.insert(key) {
                top_tags.push(label.to_string());
            }
        }
    }

    top_tags
}

fn clean_artist_credit(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() > 48 {
        let parts: Vec<&str> = trimmed
            .split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .collect();
        if parts.len() >= 3 {
            return format!("{} & Ensemble", parts[0]);
        }
    }
    trimmed.to_string()
}

fn primary_artist_root(name: &str) -> String {
    let lower = name.to_lowercase();
    let separators = [" x ", " & ", " feat. ", " ft. ", " with ", ", "];
    let cut = separators
        .iter()
        .filter_map(|sep| lower.find(sep))
        .min()
        .unwrap_or(lower.len());
    let root = discovery_name(lower[..cut].trim());
    if root.is_empty() {
        discovery_name(name)
    } else {
        root
    }
}

fn compute_anchor_artists(
    members: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
    raw_centroid: &[f32],
) -> Vec<String> {
    let mut artist_scores: HashMap<&str, (f64, &str)> = HashMap::new();
    for &e_idx in members {
        let item = &eligible[e_idx];
        let t = &tracks[item.track_idx];
        let sim = f64::from(dot_product_f32(sonic.vector_at(item.sonic_idx), raw_centroid).max(0.0));
        let contrib = sim * (1.0 + item.affinity);
        artist_scores
            .entry(t.artist_key)
            .and_modify(|(score, _)| *score += contrib)
            .or_insert((contrib, t.artist));
    }

    let mut ranked: Vec<(f64, String)> = artist_scores
        .into_values()
        .filter_map(|(score, display)| {
            let cleaned = clean_artist_credit(display);
            (!cleaned.is_empty()).then_some((score, cleaned))
        })
        .collect();

    ranked.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut anchors: Vec<String> = Vec::with_capacity(3);
    let mut seen_roots: HashSet<String> = HashSet::new();
    for (_, name) in ranked {
        if anchors.len() >= 3 {
            break;
        }
        let root = primary_artist_root(&name);
        if seen_roots.insert(root) {
            anchors.push(name);
        }
    }
    anchors
}

fn compute_island_audio_stats(
    members: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    sonic: &SonicSnapshot,
) -> (Option<u16>, Option<u8>, f64) {
    let mut bpm_sum = 0.0f64;
    let mut bpm_cnt = 0usize;
    let mut energies: Vec<f64> = Vec::with_capacity(members.len());

    for &e_idx in members {
        let item = &eligible[e_idx];
        let t = &tracks[item.track_idx];
        let meta = sonic.meta_at(item.sonic_idx);
        let bpm = t
            .bpm
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| meta.bpm.filter(|v| v.is_finite() && *v > 0.0));
        if let Some(b) = bpm {
            bpm_sum += f64::from(b);
            bpm_cnt += 1;
        }
        if let Some(e) = meta.energy.filter(|v| v.is_finite()) {
            energies.push(f64::from(e).clamp(0.0, 1.0));
        }
    }

    let avg_bpm = (bpm_cnt > 0).then(|| (bpm_sum / bpm_cnt as f64).round().clamp(1.0, 400.0) as u16);
    let (avg_energy_pct, med_energy) = if energies.is_empty() {
        (None, 0.5)
    } else {
        let mean_e = energies.iter().sum::<f64>() / (energies.len() as f64);
        let pct = (mean_e * 100.0).round().clamp(0.0, 100.0) as u8;
        energies.sort_by(f64::total_cmp);
        let mid = energies.len() / 2;
        let med = if energies.len() % 2 == 1 {
            energies[mid]
        } else {
            0.5 * (energies[mid - 1] + energies[mid])
        };
        (Some(pct), med)
    };

    (avg_bpm, avg_energy_pct, med_energy)
}

#[allow(clippy::too_many_arguments)]
fn generate_daily_mix(
    slug: &str,
    members: &[usize],
    eligible: &[EligibleTrack],
    tracks: &[IslandTrackInput<'_>],
    shape: &LibraryShapeProfile,
    sonic: &SonicSnapshot,
    raw_centroid: &[f32],
    med_energy: f64,
    user_id: &str,
    date_key: &str,
    now: DateTime<Utc>,
    target_tracks: usize,
) -> Vec<usize> {
    let m = members.len();
    let target = target_tracks.min(m);
    if target == 0 || m == 0 {
        return Vec::new();
    }

    let mut sims: Vec<f64> = Vec::with_capacity(m);
    let mut sim_min = f64::INFINITY;
    let mut sim_max = f64::NEG_INFINITY;
    for &e_idx in members {
        let s = f64::from(dot_product_f32(
            sonic.vector_at(eligible[e_idx].sonic_idx),
            raw_centroid,
        ));
        if s < sim_min {
            sim_min = s;
        }
        if s > sim_max {
            sim_max = s;
        }
        sims.push(s);
    }
    let sim_span = sim_max - sim_min;

    let h_days = pool_half_life_days(m, target);
    let tau = pool_tau(m, target);

    struct ScoredMember {
        e_idx: usize,
        g_key: f64,
    }

    let mut scored: Vec<ScoredMember> = Vec::with_capacity(m);
    for (pos, &e_idx) in members.iter().enumerate() {
        let item = &eligible[e_idx];
        let t = &tracks[item.track_idx];
        let sim_norm = if sim_span > 1e-9 {
            ((sims[pos] - sim_min) / sim_span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let rec_m = match t.play_date {
            None => 1.0,
            Some(dt) => {
                let days = ((now - dt).num_seconds().max(0) as f64) / 86_400.0;
                1.0 - 0.85 * 2.0_f64.powf(-days / h_days)
            }
        };
        let aff = compute_affinity(t.rating, t.starred, t.play_count, shape);
        let base = 0.50 * aff + 0.35 * sim_norm + 0.15 * rec_m;
        let g_key = base + tau * deterministic_gumbel(user_id, slug, date_key, t.song_id);
        scored.push(ScoredMember { e_idx, g_key });
    }

    let cmp_desc = |a: &ScoredMember, b: &ScoredMember| {
        b.g_key.total_cmp(&a.g_key).then_with(|| {
            tracks[eligible[a.e_idx].track_idx]
                .song_id
                .cmp(tracks[eligible[b.e_idx].track_idx].song_id)
        })
    };

    if scored.len() > SHORTLIST_LIMIT {
        scored.select_nth_unstable_by(SHORTLIST_LIMIT, cmp_desc);
        scored.truncate(SHORTLIST_LIMIT);
    }
    scored.sort_by(cmp_desc);

    // Collapse canonical_work_key near-duplicates (with empty-title fallback to song_id).
    let mut seen_works: HashSet<String> = HashSet::with_capacity(scored.len());
    let mut shortlist: Vec<(ScoredMember, Option<String>)> = Vec::with_capacity(scored.len());
    for sm in scored {
        let t = &tracks[eligible[sm.e_idx].track_idx];
        let mut work_key = canonical_work_key(t.artist, t.title);
        if work_key
            .split_once(':')
            .is_none_or(|(_, title)| title.is_empty())
        {
            work_key = t.song_id.to_string();
        }
        if seen_works.insert(work_key) {
            let album_key = canonical_album_name(t.album);
            shortlist.push((sm, album_key));
        }
    }

    let p_len = shortlist.len();
    if p_len == 0 {
        return Vec::new();
    }

    let mut artist_counts: HashMap<&str, usize> = HashMap::new();
    for (sm, _) in &shortlist {
        *artist_counts
            .entry(tracks[eligible[sm.e_idx].track_idx].artist_key)
            .or_default() += 1;
    }
    let artist_cap = adaptive_artist_cap(&artist_counts, target);

    let g_max = shortlist[0].0.g_key;
    let g_min = shortlist[p_len - 1].0.g_key;
    let g_span = g_max - g_min;
    let rel: Vec<f64> = shortlist
        .iter()
        .map(|(sm, _)| {
            if g_span > 1e-9 {
                ((sm.g_key - g_min) / g_span).clamp(0.0, 1.0)
            } else {
                1.0
            }
        })
        .collect();

    let shortlist_sidxs: Vec<Option<usize>> = shortlist
        .iter()
        .map(|(sm, _)| Some(eligible[sm.e_idx].sonic_idx))
        .collect();
    let cos_base = shortlist_cosine_baseline(sonic, &shortlist_sidxs);

    let mut picked = vec![false; p_len];
    let mut eliminated = vec![false; p_len];
    let mut max_sim = vec![0.0f64; p_len];
    let mut selected: Vec<usize> = Vec::with_capacity(target.min(p_len));
    let mut sel_artist_counts: HashMap<&str, usize> = HashMap::new();
    let mut sel_album_counts: HashMap<(&str, String), usize> = HashMap::new();

    // First pick: highest-ranked track in shortlist.
    picked[0] = true;
    selected.push(0);
    {
        let t = &tracks[eligible[shortlist[0].0.e_idx].track_idx];
        *sel_artist_counts.entry(t.artist_key).or_default() += 1;
        if let Some(ref alb) = shortlist[0].1 {
            *sel_album_counts.entry((t.artist_key, alb.clone())).or_default() += 1;
        }
    }

    let mut enforce_album_cap = true;
    while selected.len() < target {
        let last = *selected.last().unwrap();
        let last_e = &eligible[shortlist[last].0.e_idx];
        let last_artist = tracks[last_e.track_idx].artist_key;
        let last_vec = sonic.vector_at(last_e.sonic_idx);

        for i in 0..p_len {
            if picked[i] || eliminated[i] {
                continue;
            }
            let cand_e = &eligible[shortlist[i].0.e_idx];
            let cand_artist = tracks[cand_e.track_idx].artist_key;
            let raw_cos = dot_product_f32(sonic.vector_at(cand_e.sonic_idx), last_vec);
            if cand_artist == last_artist && raw_cos > COSINE_DUP_THRESHOLD {
                eliminated[i] = true;
                continue;
            }
            let excess = ((f64::from(raw_cos) - cos_base) / (1.0 - cos_base).max(0.15)).clamp(0.0, 1.0);
            if excess > max_sim[i] {
                max_sim[i] = excess;
            }
        }

        let pick_best = |apply_album_cap: bool| -> Option<usize> {
            let mut best_idx: Option<usize> = None;
            let mut best_mmr = f64::NEG_INFINITY;
            for i in 0..p_len {
                if picked[i] || eliminated[i] {
                    continue;
                }
                let t = &tracks[eligible[shortlist[i].0.e_idx].track_idx];
                if sel_artist_counts.get(t.artist_key).copied().unwrap_or(0) >= artist_cap {
                    continue;
                }
                if apply_album_cap {
                    if let Some(ref alb) = shortlist[i].1 {
                        if sel_album_counts
                            .get(&(t.artist_key, alb.clone()))
                            .copied()
                            .unwrap_or(0)
                            >= MAX_PER_ALBUM
                        {
                            continue;
                        }
                    }
                }
                let mmr = ISLAND_MMR_LAMBDA * rel[i] - (1.0 - ISLAND_MMR_LAMBDA) * max_sim[i];
                let better = match best_idx {
                    None => true,
                    Some(prev) => mmr
                        .total_cmp(&best_mmr)
                        .then_with(|| shortlist[i].0.g_key.total_cmp(&shortlist[prev].0.g_key))
                        .then_with(|| {
                            tracks[eligible[shortlist[prev].0.e_idx].track_idx]
                                .song_id
                                .cmp(t.song_id)
                        })
                        .is_gt(),
                };
                if better {
                    best_idx = Some(i);
                    best_mmr = mmr;
                }
            }
            best_idx
        };

        let mut chosen = pick_best(enforce_album_cap);
        if chosen.is_none() && enforce_album_cap && m >= 10 {
            enforce_album_cap = false;
            chosen = pick_best(false);
        }
        let Some(chosen) = chosen else {
            break;
        };
        picked[chosen] = true;
        selected.push(chosen);
        let t = &tracks[eligible[shortlist[chosen].0.e_idx].track_idx];
        *sel_artist_counts.entry(t.artist_key).or_default() += 1;
        if let Some(ref alb) = shortlist[chosen].1 {
            *sel_album_counts.entry((t.artist_key, alb.clone())).or_default() += 1;
        }
    }

    // Sequence selected tracks with <= 10 sweeps of 2-opt around the island's median energy.
    let nodes: Vec<SeqNode<'_>> = selected
        .iter()
        .map(|&s_pos| {
            let item = &eligible[shortlist[s_pos].0.e_idx];
            let t = &tracks[item.track_idx];
            let meta = sonic.meta_at(item.sonic_idx);
            let ep = meta
                .energy
                .filter(|v| v.is_finite())
                .map_or(med_energy, |e| f64::from(e).clamp(0.0, 1.0));
            let bpm = t
                .bpm
                .filter(|v| v.is_finite() && *v > 0.0)
                .or_else(|| meta.bpm.filter(|v| v.is_finite() && *v > 0.0));
            let camelot = t
                .camelot_key
                .or_else(|| meta.camelot_key.as_deref().and_then(CamelotKey::parse));
            SeqNode {
                artist_key: t.artist_key,
                ep,
                bpm,
                camelot,
                sonic_idx: Some(item.sonic_idx),
            }
        })
        .collect();

    let target_ep = vec![med_energy; nodes.len()];
    let order = sequence_owned_two_opt(&nodes, &target_ep, Some(sonic));
    order
        .into_iter()
        .map(|pos| eligible[shortlist[selected[pos]].0.e_idx].track_idx)
        .collect()
}

/// Builds a unit-normalized user taste centroid from owned indexed tracks, excluding specialty
/// worlds (unless specialist escape >= 45% applies) and applying `-0.35` negative repulsion from
/// disliked (`rating in 1..=2`) owned tracks.
pub fn build_user_taste_centroid(
    owned: &[IslandTrackInput<'_>],
    shape: &LibraryShapeProfile,
    sonic: &SonicSnapshot,
) -> Option<Vec<f32>> {
    let dim = sonic.dim();
    if owned.is_empty() || sonic.is_empty() || dim == 0 {
        return None;
    }

    let fused_all: Vec<DomainScores> = owned
        .iter()
        .map(|t| {
            let sem = sonic
                .get_meta(t.song_id)
                .and_then(|m| m.semantic.as_deref());
            fuse_sonic_domains(t.domains, sem)
        })
        .collect();
    let fused_counts = count_domains(&fused_all);
    let total_owned = owned.len();

    let is_excluded_specialty = |d: DomainScores| -> bool {
        let escaped = |shape_cnt: usize, fused_cnt: usize| {
            shape
                .domain_counts
                .has_specialist_escape(shape.total_tracks, shape_cnt)
                || fused_counts.has_specialist_escape(total_owned, fused_cnt)
        };
        (d.kids >= 0.65 && !escaped(shape.domain_counts.kids, fused_counts.kids))
            || (d.musical >= 0.65 && !escaped(shape.domain_counts.musical, fused_counts.musical))
            || (d.holiday >= 0.65 && !escaped(shape.domain_counts.holiday, fused_counts.holiday))
            || (d.spoken >= 0.55 && !escaped(shape.domain_counts.spoken, fused_counts.spoken))
    };

    let mut pos_pool: Vec<(usize, usize)> = Vec::new();
    let mut disliked_pool: Vec<usize> = Vec::new();

    for (idx, t) in owned.iter().enumerate() {
        let Some(sidx) = sonic.index_of(t.song_id) else {
            continue;
        };
        if matches!(t.rating, 1 | 2) {
            disliked_pool.push(sidx);
        } else if !is_excluded_specialty(fused_all[idx]) {
            pos_pool.push((idx, sidx));
        }
    }

    if pos_pool.is_empty() {
        return None;
    }

    // Sort deterministically by song_id.
    pos_pool.sort_by(|a, b| owned[a.0].song_id.cmp(owned[b.0].song_id));

    let tier1: Vec<(usize, usize)> = pos_pool
        .iter()
        .copied()
        .filter(|&(idx, _)| owned[idx].rating >= 4 || owned[idx].starred)
        .collect();

    let weighted_pos: Vec<(usize, f64)> = if tier1.len() >= 5 {
        let artist_counts = count_artists_in_slice(&tier1, owned);
        tier1
            .into_iter()
            .map(|(idx, sidx)| {
                let t = &owned[idx];
                let base = if t.rating == 5 { 1.5 } else { 1.0 }
                    + if t.starred { 0.4 } else { 0.0 };
                let ac = artist_counts.get(t.artist_key).copied().unwrap_or(1).max(1);
                (sidx, base / (ac as f64).sqrt())
            })
            .collect()
    } else {
        let mut played: Vec<(usize, usize)> = pos_pool
            .iter()
            .copied()
            .filter(|&(idx, _)| owned[idx].play_count > 0)
            .collect();
        if played.len() >= 5 {
            played.sort_by(|a, b| {
                owned[b.0]
                    .play_count
                    .cmp(&owned[a.0].play_count)
                    .then_with(|| owned[a.0].song_id.cmp(owned[b.0].song_id))
            });
            let top_k = played.len().div_ceil(4).max(5).min(played.len());
            played.truncate(top_k);
            let artist_counts = count_artists_in_slice(&played, owned);
            played
                .into_iter()
                .map(|(idx, sidx)| {
                    let t = &owned[idx];
                    let ac = artist_counts.get(t.artist_key).copied().unwrap_or(1).max(1);
                    let w = (1.0 + t.play_count as f64).ln() / (ac as f64).sqrt();
                    (sidx, w)
                })
                .collect()
        } else {
            let artist_counts = count_artists_in_slice(&pos_pool, owned);
            pos_pool
                .into_iter()
                .map(|(idx, sidx)| {
                    let t = &owned[idx];
                    let aff = compute_affinity(t.rating, t.starred, t.play_count, shape);
                    let ac = artist_counts.get(t.artist_key).copied().unwrap_or(1).max(1);
                    (sidx, (0.25 + aff) / (ac as f64).sqrt())
                })
                .collect()
        }
    };

    let mut pos_acc = vec![0.0f64; dim];
    for (sidx, w) in weighted_pos {
        let v = sonic.vector_at(sidx);
        for (acc, &x) in pos_acc.iter_mut().zip(v.iter()) {
            *acc += w * f64::from(x);
        }
    }
    let mut pos_unit: Vec<f32> = pos_acc.into_iter().map(|v| v as f32).collect();
    if !l2_normalize(&mut pos_unit) {
        return None;
    }

    if !disliked_pool.is_empty() {
        let mut neg_acc = vec![0.0f64; dim];
        for sidx in disliked_pool {
            let v = sonic.vector_at(sidx);
            for (acc, &x) in neg_acc.iter_mut().zip(v.iter()) {
                *acc += f64::from(x);
            }
        }
        let mut neg_unit: Vec<f32> = neg_acc.into_iter().map(|v| v as f32).collect();
        if l2_normalize(&mut neg_unit) {
            let mut combined: Vec<f32> = pos_unit
                .iter()
                .zip(neg_unit.iter())
                .map(|(&p, &n)| p - NEG_REPULSION_WEIGHT * n)
                .collect();
            if l2_normalize(&mut combined) {
                return Some(combined);
            }
        }
    }

    Some(pos_unit)
}

/// Reranks triage or rolling discovery candidates by blending audio similarity (`0.60`) with
/// normalized engine score (`0.40`), giving unindexed candidates the median indexed audio affinity
/// (zero penalty) and optionally pinning tracks expiring within `pin_expiring_hours` first.
pub fn rerank_candidates_by_sonic(
    candidates: &[RerankCandidate<'_>],
    taste_centroid: Option<&[f32]>,
    sonic: &SonicSnapshot,
    now: DateTime<Utc>,
    pin_expiring_hours: Option<i64>,
) -> Vec<usize> {
    let n = candidates.len();
    if n == 0 {
        return Vec::new();
    }

    let valid_centroid = taste_centroid.filter(|c| {
        !c.is_empty() && c.len() == sonic.dim() && c.iter().all(|v| v.is_finite())
    });

    let mut raw_sonic: Vec<Option<f64>> = Vec::with_capacity(n);
    let mut indexed_affs: Vec<f64> = Vec::new();
    for c in candidates {
        let aff = match (valid_centroid, c.song_id) {
            (Some(centroid), Some(sid)) => sonic.get_vector(sid).map(|v| {
                let dot = f64::from(dot_product_f32(v, centroid));
                ((dot + 1.0) * 0.5).clamp(0.0, 1.0)
            }),
            _ => None,
        };
        if let Some(a) = aff {
            indexed_affs.push(a);
        }
        raw_sonic.push(aff);
    }

    let median_sonic = if indexed_affs.len() >= 2 {
        median_f64(&mut indexed_affs)
    } else {
        0.50
    };

    // Normalize finite engine scores into [0.0, 1.0], using median for missing scores.
    let finite_engine: Vec<f64> = candidates
        .iter()
        .filter_map(|c| c.engine_score.filter(|s| s.is_finite()))
        .collect();
    let (eng_min, eng_max) = finite_engine
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &v| {
            (lo.min(v), hi.max(v))
        });
    let eng_span = eng_max - eng_min;

    let mut norm_engine: Vec<Option<f64>> = Vec::with_capacity(n);
    let mut present_norm_eng: Vec<f64> = Vec::with_capacity(finite_engine.len());
    for c in candidates {
        let v = c.engine_score.filter(|s| s.is_finite()).map(|s| {
            if finite_engine.len() >= 2 && eng_span > 1e-9 {
                ((s - eng_min) / eng_span).clamp(0.0, 1.0)
            } else if (0.0..=1.0).contains(&s) {
                s
            } else {
                0.50
            }
        });
        if let Some(x) = v {
            present_norm_eng.push(x);
        }
        norm_engine.push(v);
    }
    let median_engine = if !present_norm_eng.is_empty() {
        median_f64(&mut present_norm_eng)
    } else {
        0.50
    };
    drop(finite_engine);

    let scores: Vec<f64> = (0..n)
        .map(|i| {
            let s_aff = raw_sonic[i].unwrap_or(median_sonic);
            let e_norm = norm_engine[i].unwrap_or(median_engine);
            RERANK_SONIC_WEIGHT * s_aff + RERANK_ENGINE_WEIGHT * e_norm
        })
        .collect();

    let cutoff = pin_expiring_hours.map(|h| now + Duration::hours(h.max(0)));
    let mut pinned: Vec<(DateTime<Utc>, f64, usize)> = Vec::new();
    let mut rest: Vec<(f64, usize)> = Vec::new();

    for (i, c) in candidates.iter().enumerate() {
        if let (Some(limit), Some(exp)) = (cutoff, c.expires_at) {
            if exp <= limit {
                pinned.push((exp, scores[i], i));
                continue;
            }
        }
        rest.push((scores[i], i));
    }

    pinned.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    rest.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

    let mut out = Vec::with_capacity(n);
    out.extend(pinned.into_iter().map(|(_, _, i)| i));
    out.extend(rest.into_iter().map(|(_, i)| i));
    out
}

fn count_artists_in_slice<'a>(
    indices: &[(usize, usize)],
    owned: &[IslandTrackInput<'a>],
) -> HashMap<&'a str, usize> {
    let mut counts = HashMap::new();
    for &(idx, _) in indices {
        *counts.entry(owned[idx].artist_key).or_default() += 1;
    }
    counts
}

fn insert_top5(arr: &mut [f32; 5], val: f32) {
    if !val.is_finite() || val <= arr[4] {
        return;
    }
    arr[4] = val;
    let mut i = 4;
    while i > 0 && arr[i] > arr[i - 1] {
        arr.swap(i, i - 1);
        i -= 1;
    }
}

fn percentile_f32(values: &[f32], p: f64) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = (pos - lo as f64) as f32;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        0.5 * (values[mid - 1] + values[mid])
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::engine::moment_mix::ShapeTrackInput;
    use crate::sonic::index::{SonicIndex, SonicSemanticMeta, SonicTrackEntry};

    struct OwnedTrackFixture {
        song_id: String,
        artist: String,
        artist_key: String,
        title: String,
        album: String,
        rating: u8,
        starred: bool,
        play_count: u64,
        play_date: Option<DateTime<Utc>>,
        genres: Vec<String>,
        bpm: Option<f32>,
        camelot_key: Option<CamelotKey>,
        domains: DomainScores,
    }

    impl OwnedTrackFixture {
        fn as_island_input(&self) -> IslandTrackInput<'_> {
            IslandTrackInput {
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
                bpm: self.bpm,
                camelot_key: self.camelot_key,
                domains: self.domains,
            }
        }

        fn as_shape_input(&self) -> ShapeTrackInput {
            ShapeTrackInput {
                rating: self.rating,
                starred: self.starred,
                play_count: self.play_count,
                play_date: self.play_date,
                created_at: None,
                has_genres: !self.genres.is_empty(),
                domains: self.domains,
            }
        }
    }

    fn deterministic_unit_vec(dim: usize, center_axis: usize, noise_scale: f32, seed: u64) -> Vec<f32> {
        let mut v = vec![0.0f32; dim];
        v[center_axis % dim] = 1.0;
        let mut x = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1);
        for slot in &mut v {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let u = ((x >> 33) as f32) / (u32::MAX as f32) - 0.5;
            *slot += u * noise_scale;
        }
        let _ = l2_normalize(&mut v);
        v
    }

    fn build_snapshot(entries: Vec<SonicTrackEntry>, dim: usize) -> SonicSnapshot {
        let mut idx = SonicIndex::new(dim);
        let mut ids = HashSet::with_capacity(entries.len());
        for e in entries {
            ids.insert(e.song_id.clone());
            idx.upsert(e);
        }
        idx.snapshot_for_songs(&ids)
    }

    fn make_shape(fixtures: &[OwnedTrackFixture]) -> LibraryShapeProfile {
        let shape_inputs: Vec<ShapeTrackInput> =
            fixtures.iter().map(OwnedTrackFixture::as_shape_input).collect();
        LibraryShapeProfile::from_tracks(&shape_inputs)
    }

    fn now_utc() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-06-15T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn coverage_gate_returns_empty_below_40_or_30_percent() {
        let dim = 16;
        // Case A: 35 tracks, 100% indexed (< 40 threshold).
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();
        for i in 0..35 {
            let sid = format!("s-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Artist {}", i % 10),
                artist_key: format!("artist {}", i % 10),
                title: format!("Track {i}"),
                album: format!("Album {}", i / 3),
                rating: 4,
                starred: false,
                play_count: 5,
                play_date: None,
                genres: vec!["Indie Rock".into()],
                bpm: Some(120.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(120.0),
                camelot_key: None,
                energy: Some(0.6),
                embedding: deterministic_unit_vec(dim, i % 2, 0.08, i as u64),
                semantic: None,
            });
        }
        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let res = build_taste_islands("u1", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);
        assert!(res.islands.is_empty());
        assert_eq!(res.chosen_k, 0);

        // Case B: 200 tracks, 50 indexed (25% < 30% threshold).
        let mut fixtures_b = Vec::new();
        let mut entries_b = Vec::new();
        for i in 0..200 {
            let sid = format!("b-{i:03}");
            fixtures_b.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Artist {}", i % 20),
                artist_key: format!("artist {}", i % 20),
                title: format!("Track {i}"),
                album: format!("Album {}", i / 4),
                rating: 0,
                starred: false,
                play_count: 2,
                play_date: None,
                genres: vec!["Electronic".into()],
                bpm: Some(125.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            if i < 50 {
                entries_b.push(SonicTrackEntry {
                    song_id: sid,
                    bpm: Some(125.0),
                    camelot_key: None,
                    energy: Some(0.7),
                    embedding: deterministic_unit_vec(dim, i % 2, 0.08, i as u64),
                    semantic: None,
                });
            }
        }
        let shape_b = make_shape(&fixtures_b);
        let snap_b = build_snapshot(entries_b, dim);
        let inputs_b: Vec<_> = fixtures_b
            .iter()
            .map(OwnedTrackFixture::as_island_input)
            .collect();
        let res_b =
            build_taste_islands("u1", "2026-06-15", now_utc(), &inputs_b, &shape_b, &snap_b, 25);
        assert!(res_b.islands.is_empty());
    }

    #[test]
    fn multi_domain_library_isolates_musical_and_holiday_with_zero_bleed() {
        let dim = 16;
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();

        // 2 core clusters (40 tracks each: Indie Rock on axis 0, Trip Hop on axis 1).
        for i in 0..40 {
            let sid = format!("rock-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Rock Band {}", i % 12),
                artist_key: format!("rock band {}", i % 12),
                title: format!("Guitar Song {i}"),
                album: format!("Rock LP {}", i / 3),
                rating: 4,
                starred: i % 5 == 0,
                play_count: 10 + (i as u64 % 5),
                play_date: None,
                genres: vec!["Indie Rock".into()],
                bpm: Some(128.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(128.0),
                camelot_key: None,
                energy: Some(0.78),
                embedding: deterministic_unit_vec(dim, 0, 0.06, i as u64),
                semantic: None,
            });
        }
        for i in 0..40 {
            let sid = format!("trip-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Downtempo Act {}", i % 12),
                artist_key: format!("downtempo act {}", i % 12),
                title: format!("Midnight Beat {i}"),
                album: format!("Trip LP {}", i / 3),
                rating: 5,
                starred: true,
                play_count: 15,
                play_date: None,
                genres: vec!["Trip Hop".into()],
                bpm: Some(88.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(88.0),
                camelot_key: None,
                energy: Some(0.42),
                embedding: deterministic_unit_vec(dim, 1, 0.06, 100 + i as u64),
                semantic: None,
            });
        }

        // 18 Musical tracks (using same vector axis 0 to prove pre-isolation prevents bleed!).
        for i in 0..18 {
            let sid = format!("mus-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Broadway Cast {}", i % 6),
                artist_key: format!("broadway cast {}", i % 6),
                title: format!("Showstopper {i}"),
                album: format!("Musical OST {}", i / 3),
                rating: 4,
                starred: false,
                play_count: 8,
                play_date: None,
                genres: vec!["Musical".into()],
                bpm: Some(110.0),
                camelot_key: None,
                domains: DomainScores {
                    musical: 0.90,
                    ..Default::default()
                },
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(110.0),
                camelot_key: None,
                energy: Some(0.65),
                embedding: deterministic_unit_vec(dim, 0, 0.06, 200 + i as u64),
                semantic: None,
            });
        }

        // 16 Holiday tracks (same vector axis 1 to prove pre-isolation prevents bleed!).
        for i in 0..16 {
            let sid = format!("hol-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Winter Crooner {}", i % 6),
                artist_key: format!("winter crooner {}", i % 6),
                title: format!("Silent Snow {i}"),
                album: format!("Christmas Classics {}", i / 3),
                rating: 4,
                starred: false,
                play_count: 6,
                play_date: None,
                genres: vec!["Holiday".into()],
                bpm: Some(96.0),
                camelot_key: None,
                domains: DomainScores {
                    holiday: 0.90,
                    ..Default::default()
                },
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(96.0),
                camelot_key: None,
                energy: Some(0.50),
                embedding: deterministic_unit_vec(dim, 1, 0.06, 300 + i as u64),
                semantic: None,
            });
        }

        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let res = build_taste_islands("nana", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);

        let core: Vec<_> = res.islands.iter().filter(|i| i.meta.specialty.is_none()).collect();
        let musical = res
            .islands
            .iter()
            .find(|i| i.meta.specialty == Some(TasteIslandSpecialty::Musical))
            .expect("musical specialty island expected");
        let holiday = res
            .islands
            .iter()
            .find(|i| i.meta.specialty == Some(TasteIslandSpecialty::Holiday))
            .expect("holiday specialty island expected");

        assert_eq!(core.len(), 2);
        assert_eq!(musical.slug, "taste_island_specialty_musical");
        assert_eq!(musical.meta.island_index, 0);
        assert_eq!(musical.meta.pool_size, 18);
        assert_eq!(holiday.slug, "taste_island_specialty_holiday");
        assert_eq!(holiday.meta.island_index, 0);
        assert_eq!(holiday.meta.pool_size, 16);

        for c in &core {
            for &idx in &c.daily_track_indices {
                assert!(
                    !fixtures[idx].song_id.starts_with("mus-")
                        && !fixtures[idx].song_id.starts_with("hol-"),
                    "specialty track {} bled into core island {}",
                    fixtures[idx].song_id,
                    c.slug
                );
            }
        }
        for &idx in &musical.daily_track_indices {
            assert!(fixtures[idx].song_id.starts_with("mus-"));
        }
        for &idx in &holiday.daily_track_indices {
            assert!(fixtures[idx].song_id.starts_with("hol-"));
        }
    }

    #[test]
    fn single_genre_specialist_caps_k_max_at_two_without_oversplitting() {
        let dim = 16;
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();
        // Tight single-genre cloud around axis 0 -> R_bar >= 0.90.
        for i in 0..120 {
            let sid = format!("jazz-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Jazz Quartet {}", i % 15),
                artist_key: format!("jazz quartet {}", i % 15),
                title: format!("Blue Note {i}"),
                album: format!("Session {}", i / 4),
                rating: 4,
                starred: i % 4 == 0,
                play_count: 8,
                play_date: None,
                genres: vec!["Jazz".into()],
                bpm: Some(105.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(105.0),
                camelot_key: None,
                energy: Some(0.45),
                embedding: deterministic_unit_vec(dim, 0, 0.12, i as u64),
                semantic: None,
            });
        }
        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let res = build_taste_islands("u-jazz", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);

        assert!(res.r_bar >= 0.80, "expected R_bar >= 0.80, got {}", res.r_bar);
        assert!(res.chosen_k <= 2, "expected chosen_k <= 2, got {}", res.chosen_k);
        assert!(res.islands.len() <= 2);
    }

    #[test]
    fn artist_dominance_guard_verbose_credit_cleanup_and_collab_dedup() {
        let dim = 16;
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();

        // Cluster 0: 132 tracks from one dominant artist + collaborations + verbose ensemble credit.
        for i in 0..132 {
            let sid = format!("dom-{i:03}");
            let (artist, artist_key) = if i < 120 {
                ("Daft Punk".to_string(), "daft punk".to_string())
            } else if i < 126 {
                (
                    "Daft Punk feat. Pharrell Williams".to_string(),
                    "daft punk feat pharrell williams".to_string(),
                )
            } else {
                (
                    "Daft Punk & Julian Casablancas".to_string(),
                    "daft punk julian casablancas".to_string(),
                )
            };
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist,
                artist_key,
                title: format!("Electro Cut {i}"),
                album: format!("Electro LP {}", i / 10),
                rating: 5,
                starred: true,
                play_count: 20,
                play_date: None,
                genres: vec!["French House".into()],
                bpm: Some(122.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(122.0),
                camelot_key: None,
                energy: Some(0.82),
                embedding: deterministic_unit_vec(dim, 0, 0.05, i as u64),
                semantic: None,
            });
        }
        // Add a verbose >48-char multi-artist credit inside cluster 0.
        for i in 0..15 {
            let sid = format!("ens-{i:03}");
            let verbose = "Lin-Manuel Miranda, Leslie Odom Jr., Phillipa Soo, Renée Elise Goldsberry";
            assert!(verbose.chars().count() > 48);
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: verbose.to_string(),
                artist_key: "lin manuel ensemble".to_string(),
                title: format!("Ensemble Cut {i}"),
                album: format!("Ensemble LP {}", i / 4),
                rating: 5,
                starred: true,
                play_count: 18,
                play_date: None,
                genres: vec!["French House".into()],
                bpm: Some(120.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(120.0),
                camelot_key: None,
                energy: Some(0.80),
                embedding: deterministic_unit_vec(dim, 0, 0.05, 500 + i as u64),
                semantic: None,
            });
        }
        // Add a few other artists in cluster 0 so water-filling caps the dominant artist cleanly.
        for i in 0..24 {
            let sid = format!("oth0-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("House Peer {}", i % 8),
                artist_key: format!("house peer {}", i % 8),
                title: format!("Club Track {i}"),
                album: format!("Club LP {}", i / 2),
                rating: 4,
                starred: false,
                play_count: 10,
                play_date: None,
                genres: vec!["French House".into()],
                bpm: Some(124.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(124.0),
                camelot_key: None,
                energy: Some(0.80),
                embedding: deterministic_unit_vec(dim, 0, 0.06, 700 + i as u64),
                semantic: None,
            });
        }

        // Cluster 1: 45 Ambient tracks on axis 1 so artist-damping keeps both islands distinct.
        for i in 0..45 {
            let sid = format!("amb-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Ambient Artist {}", i % 15),
                artist_key: format!("ambient artist {}", i % 15),
                title: format!("Drift {i}"),
                album: format!("Ambient LP {}", i / 3),
                rating: 4,
                starred: false,
                play_count: 6,
                play_date: None,
                genres: vec!["Ambient".into()],
                bpm: Some(72.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(72.0),
                camelot_key: None,
                energy: Some(0.25),
                embedding: deterministic_unit_vec(dim, 1, 0.06, 900 + i as u64),
                semantic: None,
            });
        }

        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let res = build_taste_islands("u-dom", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);

        assert_eq!(res.chosen_k, 2);
        let house_island = res
            .islands
            .iter()
            .find(|i| i.meta.top_tags.iter().any(|t| t.eq_ignore_ascii_case("French House")))
            .expect("house island expected");

        // Collaborations of Daft Punk must be deduplicated into a single anchor root.
        let daft_anchors = house_island
            .meta
            .anchor_artists
            .iter()
            .filter(|a| a.to_ascii_lowercase().contains("daft punk"))
            .count();
        assert_eq!(daft_anchors, 1, "anchors: {:?}", house_island.meta.anchor_artists);

        // Verbose >48-char multi-artist credit must be shortened to "<first> & Ensemble".
        assert!(
            house_island
                .meta
                .anchor_artists
                .iter()
                .any(|a| a == "Lin-Manuel Miranda & Ensemble"),
            "expected cleaned ensemble anchor, got {:?}",
            house_island.meta.anchor_artists
        );

        // Dominant artist must not monopolize the 25-track daily mix.
        let daft_in_mix = house_island
            .daily_track_indices
            .iter()
            .filter(|&&idx| fixtures[idx].artist_key == "daft punk")
            .count();
        assert!(
            daft_in_mix <= 3,
            "dominant artist should be capped by water-filling, got {daft_in_mix}/25"
        );
    }

    #[test]
    fn untagged_v2_library_names_islands_from_discogs400_log_lift() {
        let dim = 16;
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();

        // Cluster 0: 35 untagged tracks with Discogs-400 Trip Hop (133) + Downtempo (52).
        for i in 0..35 {
            let sid = format!("u-trip-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Portis Act {}", i % 10),
                artist_key: format!("portis act {}", i % 10),
                title: format!("Untitled {i}"),
                album: "Unknown".into(),
                rating: 0,
                starred: false,
                play_count: 3,
                play_date: None,
                genres: vec!["Unknown".into()], // placeholder must be ignored!
                bpm: Some(90.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            let sem = SonicSemanticMeta::from_raw(
                &[(133, 0.72), (52, 0.40)],
                &[],
                [None; 10],
            )
            .map(Box::new);
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(90.0),
                camelot_key: None,
                energy: Some(0.42),
                embedding: deterministic_unit_vec(dim, 0, 0.06, i as u64),
                semantic: sem,
            });
        }

        // Cluster 1: 35 untagged tracks with Discogs-400 Indie Rock (345) + Post-Punk (366).
        for i in 0..35 {
            let sid = format!("u-rock-{i:03}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Indie Act {}", i % 10),
                artist_key: format!("indie act {}", i % 10),
                title: format!("Demo {i}"),
                album: String::new(),
                rating: 0,
                starred: false,
                play_count: 3,
                play_date: None,
                genres: Vec::new(),
                bpm: Some(132.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            let sem = SonicSemanticMeta::from_raw(
                &[(345, 0.78), (366, 0.35)],
                &[],
                [None; 10],
            )
            .map(Box::new);
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(132.0),
                camelot_key: None,
                energy: Some(0.80),
                embedding: deterministic_unit_vec(dim, 1, 0.06, 200 + i as u64),
                semantic: sem,
            });
        }

        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let res = build_taste_islands("u-v2", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);

        assert_eq!(res.chosen_k, 2);
        let all_tags: Vec<&str> = res
            .islands
            .iter()
            .flat_map(|isl| isl.meta.top_tags.iter().map(String::as_str))
            .collect();
        assert!(all_tags.contains(&"Trip Hop"), "tags: {all_tags:?}");
        assert!(all_tags.contains(&"Indie Rock"), "tags: {all_tags:?}");
        for isl in &res.islands {
            assert!(!isl.meta.top_tags.is_empty());
            assert!(isl.meta.top_tags.iter().all(|t| !t.eq_ignore_ascii_case("Unknown")));
        }
    }

    #[test]
    fn mega_archivist_10k_tracks_runs_deterministically_and_fast() {
        let dim = 16;
        let n = 10_000usize;
        let mut fixtures = Vec::with_capacity(n);
        let mut entries = Vec::with_capacity(n);
        let genres = ["Ambient", "Indie Rock", "Jazz", "Funk"];

        for i in 0..n {
            let cluster = i % 4;
            let sid = format!("m-{i:05}");
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Archivist Artist {}", i % 400),
                artist_key: format!("archivist artist {}", i % 400),
                title: format!("Piece {i}"),
                album: format!("Release {}", i / 10),
                rating: if i % 7 == 0 { 5 } else { 0 },
                starred: i % 11 == 0,
                play_count: (i % 15) as u64,
                play_date: None,
                genres: vec![genres[cluster].to_string()],
                bpm: Some(90.0 + (cluster as f32) * 15.0),
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: Some(90.0 + (cluster as f32) * 15.0),
                camelot_key: None,
                energy: Some(0.25 + (cluster as f32) * 0.2),
                embedding: deterministic_unit_vec(dim, cluster, 0.08, i as u64),
                semantic: None,
            });
        }

        let shape = make_shape(&fixtures);
        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();

        let started = Instant::now();
        let res1 = build_taste_islands("mega", "2026-06-15", now_utc(), &inputs, &shape, &snap, 25);
        let elapsed = started.elapsed();

        assert_eq!(res1.chosen_k, 4);
        assert_eq!(res1.islands.len(), 4);
        for isl in &res1.islands {
            assert_eq!(isl.daily_track_indices.len(), 25);
        }
        assert!(
            elapsed.as_millis() < 500,
            "expected < 500ms for 10k tracks, took {}ms",
            elapsed.as_millis()
        );

        // Determinism check against reversed input order.
        let mut rev_inputs = inputs.clone();
        rev_inputs.reverse();
        let res2 =
            build_taste_islands("mega", "2026-06-15", now_utc(), &rev_inputs, &shape, &snap, 25);
        assert_eq!(res1.chosen_k, res2.chosen_k);
        assert_eq!(res1.islands.len(), res2.islands.len());
        for (a, b) in res1.islands.iter().zip(res2.islands.iter()) {
            assert_eq!(a.slug, b.slug);
            assert_eq!(a.meta, b.meta);
            let ids_a: Vec<&str> = a.daily_track_indices.iter().map(|&i| inputs[i].song_id).collect();
            let ids_b: Vec<&str> = b
                .daily_track_indices
                .iter()
                .map(|&i| rev_inputs[i].song_id)
                .collect();
            assert_eq!(ids_a, ids_b);
        }
    }

    #[test]
    fn triage_reranking_pins_expiring_applies_zero_unindexed_penalty_and_repels_dislikes() {
        let dim = 8;
        let now = now_utc();

        // Owned library: 8 liked tracks along axis 0, 4 disliked tracks along axis 1.
        let mut owned = Vec::new();
        let mut entries = Vec::new();
        for i in 0..8 {
            let sid = format!("like-{i}");
            owned.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Liked {i}"),
                artist_key: format!("liked {i}"),
                title: format!("Fav {i}"),
                album: format!("Alb {i}"),
                rating: 5,
                starred: true,
                play_count: 12,
                play_date: None,
                genres: vec!["Indie".into()],
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            });
            let mut v = vec![0.0f32; dim];
            v[0] = 1.0;
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: None,
                camelot_key: None,
                energy: Some(0.6),
                embedding: v,
                semantic: None,
            });
        }
        for i in 0..4 {
            let sid = format!("dislike-{i}");
            owned.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Disliked {i}"),
                artist_key: format!("disliked {i}"),
                title: format!("Skip {i}"),
                album: format!("Bad {i}"),
                rating: 1,
                starred: false,
                play_count: 1,
                play_date: None,
                genres: vec!["Noise".into()],
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            });
            let mut v = vec![0.0f32; dim];
            v[1] = 1.0;
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: None,
                camelot_key: None,
                energy: Some(0.9),
                embedding: v,
                semantic: None,
            });
        }

        // Candidate vectors:
        // cand-good: strongly aligned with axis 0, orthogonal to disliked axis 1.
        // cand-mixed: equal blend of axis 0 and disliked axis 1 (repelled by negative centroid!).
        // cand-bad: aligned with disliked axis 1.
        // cand-exp-soon & cand-exp-later: expiring within 24h.
        let mut v_good = vec![0.0f32; dim];
        v_good[0] = 0.7;
        v_good[2] = 0.7;
        let _ = l2_normalize(&mut v_good);

        let mut v_mixed = vec![0.0f32; dim];
        v_mixed[0] = 0.7;
        v_mixed[1] = 0.7;
        let _ = l2_normalize(&mut v_mixed);

        let mut v_bad = vec![0.0f32; dim];
        v_bad[1] = 1.0;

        for (sid, vec) in [
            ("cand-good", v_good),
            ("cand-mixed", v_mixed),
            ("cand-bad", v_bad),
        ] {
            entries.push(SonicTrackEntry {
                song_id: sid.into(),
                bpm: None,
                camelot_key: None,
                energy: Some(0.5),
                embedding: vec,
                semantic: None,
            });
        }

        let shape = make_shape(&owned);
        let snap = build_snapshot(entries, dim);
        let owned_inputs: Vec<_> = owned.iter().map(OwnedTrackFixture::as_island_input).collect();
        let centroid = build_user_taste_centroid(&owned_inputs, &shape, &snap)
            .expect("centroid should build");
        assert!(centroid[0] > 0.8);
        assert!(centroid[1] < -0.2, "expected negative repulsion on axis 1, got {}", centroid[1]);

        let candidates = [
            // 0: bad sonic match, high engine score
            RerankCandidate {
                song_id: Some("cand-bad"),
                engine_score: Some(0.95),
                expires_at: Some(now + Duration::hours(72)),
            },
            // 1: mixed (half liked, half disliked), same engine score as cand-good
            RerankCandidate {
                song_id: Some("cand-mixed"),
                engine_score: Some(0.80),
                expires_at: Some(now + Duration::hours(72)),
            },
            // 2: good match (no dislike bleed), same engine score as cand-mixed
            RerankCandidate {
                song_id: Some("cand-good"),
                engine_score: Some(0.80),
                expires_at: Some(now + Duration::hours(72)),
            },
            // 3: unindexed track with top engine score -> receives median sonic affinity (zero penalty)
            RerankCandidate {
                song_id: Some("cand-unindexed"),
                engine_score: Some(1.0),
                expires_at: Some(now + Duration::hours(72)),
            },
            // 4: expiring in 18h (pinned 2nd)
            RerankCandidate {
                song_id: Some("cand-bad"),
                engine_score: Some(0.10),
                expires_at: Some(now + Duration::hours(18)),
            },
            // 5: expiring in 6h (pinned 1st)
            RerankCandidate {
                song_id: None,
                engine_score: Some(0.05),
                expires_at: Some(now + Duration::hours(6)),
            },
        ];

        let order = rerank_candidates_by_sonic(&candidates, Some(&centroid), &snap, now, Some(24));
        assert_eq!(order[0], 5, "6h expiring track must be pinned first");
        assert_eq!(order[1], 4, "18h expiring track must be pinned second");

        let pos_of = |idx: usize| order.iter().position(|&x| x == idx).unwrap();
        assert!(
            pos_of(2) < pos_of(1),
            "disliked repulsion must rank cand-good ahead of cand-mixed: {order:?}"
        );
        assert!(
            pos_of(3) < pos_of(0),
            "unindexed track with top engine score must beat bad sonic match (zero penalty): {order:?}"
        );
    }

    #[test]
    fn post_assignment_drops_diffuse_clusters_below_minimum_size() {
        let dim = 8;
        let mut fixtures = Vec::new();
        let mut entries = Vec::new();
        let mut eligible = Vec::new();

        // Cluster 0: 12 tightly aligned tracks along axis 0 (survives floor of 10).
        for i in 0..12usize {
            let sid = format!("tight-{i:02}");
            let mut v = vec![0.0f32; dim];
            v[0] = 1.0;
            v[2] = 0.05 * ((i % 3) as f32);
            let _ = l2_normalize(&mut v);
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Artist {i}"),
                artist_key: format!("artist-{i}"),
                title: format!("Tight Track {i}"),
                album: "Tight Album".into(),
                rating: 4,
                starred: false,
                play_count: 5,
                play_date: None,
                genres: vec!["Indie Rock".into()],
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: None,
                camelot_key: None,
                energy: Some(0.6),
                embedding: v,
                semantic: None,
            });
            eligible.push(EligibleTrack {
                track_idx: i,
                sonic_idx: i,
                affinity: 0.7,
                domains: DomainScores::default(),
            });
        }

        // Cluster 1: only 3 tracks align with axis 1 above MEMBER_ASSIGN_MIN_DOT;
        // 10 more tracks lie on orthogonal axes (dot < 0.15) so cluster 1 shrinks to 3 and must be dropped.
        for i in 0..13usize {
            let idx = 12 + i;
            let sid = format!("diffuse-{i:02}");
            let mut v = vec![0.0f32; dim];
            if i < 3 {
                v[1] = 1.0;
            } else {
                v[3 + (i % 5)] = 1.0;
            }
            fixtures.push(OwnedTrackFixture {
                song_id: sid.clone(),
                artist: format!("Diff Artist {i}"),
                artist_key: format!("diff-artist-{i}"),
                title: format!("Diffuse Track {i}"),
                album: "Diffuse Album".into(),
                rating: 0,
                starred: false,
                play_count: 2,
                play_date: None,
                genres: vec!["Electronic".into()],
                bpm: None,
                camelot_key: None,
                domains: DomainScores::default(),
            });
            entries.push(SonicTrackEntry {
                song_id: sid,
                bpm: None,
                camelot_key: None,
                energy: Some(0.5),
                embedding: v,
                semantic: None,
            });
            eligible.push(EligibleTrack {
                track_idx: idx,
                sonic_idx: idx,
                affinity: 0.5,
                domains: DomainScores::default(),
            });
        }

        let snap = build_snapshot(entries, dim);
        let inputs: Vec<_> = fixtures.iter().map(OwnedTrackFixture::as_island_input).collect();
        let core_pool: Vec<usize> = (0..eligible.len()).collect();
        let mu_raw = vec![0.0f32; dim];
        let mut c0 = vec![0.0f32; dim];
        c0[0] = 1.0;
        let mut c1 = vec![0.0f32; dim];
        c1[1] = 1.0;

        let surviving = assign_and_filter_core_clusters(
            &core_pool,
            &eligible,
            &inputs,
            &snap,
            &mu_raw,
            &[c0, c1],
            10,
        );
        assert_eq!(
            surviving.len(),
            1,
            "diffuse 3-track post-assignment cluster must be dropped cleanly"
        );
        assert_eq!(surviving[0].len(), 12);
    }
}
