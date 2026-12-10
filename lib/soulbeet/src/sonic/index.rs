use std::collections::{HashMap, HashSet};

use shared::endless::{SonicNeighborEdge, SonicNeighborsEntry};
#[cfg(test)]
use shared::endless::SonicNeighborsResponse;

use super::features::{dot_product_f32, l2_normalize};

/// Default number of nearest neighbors exported per track for offline/client graph sync.
pub const DEFAULT_TOP_NEIGHBORS_K: usize = 15;

/// Exponential recency weights for up to 5 recently played tracks when computing a session centroid.
const SESSION_PLAYED_WEIGHTS: [f32; 5] = [1.0, 0.55, 0.30, 0.15, 0.08];

/// Repulsion factor applied per recently skipped track vector.
const SESSION_SKIP_REPULSION: f32 = 0.35;

/// Lightweight per-track sonic attributes stored alongside each embedding vector.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SonicTrackMeta {
    pub bpm: Option<f32>,
    pub camelot_key: Option<String>,
    pub energy: Option<f32>,
}

/// Complete sonic entry inserted into [`SonicIndex`].
#[derive(Debug, Clone, PartialEq)]
pub struct SonicTrackEntry {
    pub song_id: String,
    pub bpm: Option<f32>,
    pub camelot_key: Option<String>,
    pub energy: Option<f32>,
    /// Embedding vector; normalized to unit L2 length on insertion.
    pub embedding: Vec<f32>,
}

/// Owned, lock-free snapshot of a user-scoped subset of indexed songs for off-thread neighbor
/// computation.
#[derive(Debug, Clone)]
pub struct SonicSnapshot {
    dim: usize,
    song_ids: Vec<String>,
    vectors: Vec<f32>,
    meta: Vec<SonicTrackMeta>,
}

impl SonicSnapshot {
    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.song_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.song_ids.is_empty()
    }

    /// Binary-searches the lexicographically sorted `song_ids` table for `song_id`.
    pub fn index_of(&self, song_id: &str) -> Option<usize> {
        self.song_ids
            .binary_search_by(|id| id.as_str().cmp(song_id))
            .ok()
    }

    pub fn get_vector(&self, song_id: &str) -> Option<&[f32]> {
        let idx = self.index_of(song_id)?;
        Some(self.vector_at(idx))
    }

    pub fn get_meta(&self, song_id: &str) -> Option<&SonicTrackMeta> {
        let idx = self.index_of(song_id)?;
        Some(self.meta_at(idx))
    }

    pub fn vector_at(&self, idx: usize) -> &[f32] {
        let start = idx * self.dim;
        &self.vectors[start..start + self.dim]
    }

    pub fn meta_at(&self, idx: usize) -> &SonicTrackMeta {
        &self.meta[idx]
    }

    pub fn song_ids(&self) -> &[String] {
        &self.song_ids
    }

    /// Computes top-`k` nearest neighbors per song purely within this snapshot (outside any lock),
    /// using SIMD-friendly `dot_product_f32`.
    pub fn compute_top_neighbors(&self, k: usize) -> Vec<SonicNeighborsEntry> {
        if self.is_empty() || self.dim == 0 {
            return Vec::new();
        }

        let n = self.song_ids.len();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| self.song_ids[a].cmp(&self.song_ids[b]));

        let mut entries = Vec::with_capacity(n);
        let mut scratch: Vec<(usize, f32)> = Vec::with_capacity(n.saturating_sub(1));

        for &i in &order {
            let vi = &self.vectors[i * self.dim..(i + 1) * self.dim];
            let meta = &self.meta[i];

            let neighbors = if k == 0 || n <= 1 {
                Vec::new()
            } else {
                scratch.clear();
                for j in 0..n {
                    if i == j {
                        continue;
                    }
                    let vj = &self.vectors[j * self.dim..(j + 1) * self.dim];
                    scratch.push((j, dot_product_f32(vi, vj)));
                }
                scratch.sort_by(|a, b| {
                    b.1.total_cmp(&a.1)
                        .then_with(|| self.song_ids[a.0].cmp(&self.song_ids[b.0]))
                });
                scratch
                    .iter()
                    .take(k)
                    .map(|&(j, sim)| SonicNeighborEdge {
                        neighbor_song_id: self.song_ids[j].clone(),
                        similarity: sim,
                    })
                    .collect()
            };

            entries.push(SonicNeighborsEntry {
                song_id: self.song_ids[i].clone(),
                bpm: meta.bpm,
                camelot_key: meta.camelot_key.clone(),
                energy: meta.energy,
                neighbors,
            });
        }

        entries
    }
}

/// Contiguous in-memory embedding matrix for fast cosine similarity search and neighbor export.
#[derive(Debug, Clone, Default)]
pub struct SonicIndex {
    dim: usize,
    song_ids: Vec<String>,
    id_to_idx: HashMap<String, usize>,
    vectors: Vec<f32>,
    meta: Vec<SonicTrackMeta>,
    revision: u64,
}

impl SonicIndex {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            song_ids: Vec::new(),
            id_to_idx: HashMap::new(),
            vectors: Vec::new(),
            meta: Vec::new(),
            revision: 0,
        }
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.song_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.song_ids.is_empty()
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Inserts or replaces a track's embedding and sonic metadata.
    ///
    /// Empty, mismatched-dimension, or zero-norm vectors are ignored so matrix invariants hold.
    pub fn upsert(&mut self, mut entry: SonicTrackEntry) {
        if entry.embedding.is_empty() {
            return;
        }
        if self.dim == 0 {
            self.dim = entry.embedding.len();
        } else if entry.embedding.len() != self.dim {
            tracing::warn!(
                song_id = %entry.song_id,
                expected_dim = self.dim,
                actual_dim = entry.embedding.len(),
                "ignoring sonic embedding with mismatched dimension"
            );
            return;
        }

        if !l2_normalize(&mut entry.embedding) {
            tracing::warn!(
                song_id = %entry.song_id,
                "ignoring zero-norm sonic embedding"
            );
            return;
        }

        let meta = SonicTrackMeta {
            bpm: entry.bpm.filter(|v| v.is_finite() && *v > 0.0),
            camelot_key: entry.camelot_key.filter(|k| !k.trim().is_empty()),
            energy: entry.energy.filter(|v| v.is_finite()),
        };

        if let Some(&idx) = self.id_to_idx.get(&entry.song_id) {
            let start = idx * self.dim;
            self.vectors[start..start + self.dim].copy_from_slice(&entry.embedding);
            self.meta[idx] = meta;
        } else {
            let idx = self.song_ids.len();
            self.song_ids.push(entry.song_id.clone());
            self.id_to_idx.insert(entry.song_id, idx);
            self.vectors.extend_from_slice(&entry.embedding);
            self.meta.push(meta);
        }
        self.revision = self.revision.wrapping_add(1);
    }

    /// Removes `song_id` from the index in O(1) via swap-remove.
    pub fn remove(&mut self, song_id: &str) -> bool {
        let Some(idx) = self.id_to_idx.remove(song_id) else {
            return false;
        };
        let last_idx = self.song_ids.len() - 1;
        if idx != last_idx {
            let dst_start = idx * self.dim;
            let src_start = last_idx * self.dim;
            self.vectors
                .copy_within(src_start..src_start + self.dim, dst_start);
            self.song_ids.swap_remove(idx);
            self.meta.swap_remove(idx);
            let moved_id = self.song_ids[idx].clone();
            self.id_to_idx.insert(moved_id, idx);
        } else {
            self.song_ids.pop();
            self.meta.pop();
        }
        self.vectors.truncate(self.song_ids.len() * self.dim);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    pub fn get_vector(&self, song_id: &str) -> Option<&[f32]> {
        let &idx = self.id_to_idx.get(song_id)?;
        let start = idx * self.dim;
        self.vectors.get(start..start + self.dim)
    }

    pub fn get_meta(&self, song_id: &str) -> Option<&SonicTrackMeta> {
        let &idx = self.id_to_idx.get(song_id)?;
        self.meta.get(idx)
    }

    /// Builds a unit-normalized session query vector from recently played tracks (most recent first)
    /// using exponential weights `[1.0, 0.55, 0.30, 0.15, 0.08]` and early-skip repulsion
    /// `-0.35 * v_skipped`.
    ///
    /// Returns `None` if none of `played_ids` exist in the index.
    pub fn session_centroid(
        &self,
        played_ids: &[String],
        skipped_ids: &[String],
    ) -> Option<Vec<f32>> {
        if self.dim == 0 || played_ids.is_empty() {
            return None;
        }

        let mut positive = vec![0.0f32; self.dim];
        let mut matched_played = 0usize;
        for id in played_ids {
            if matched_played >= SESSION_PLAYED_WEIGHTS.len() {
                break;
            }
            if let Some(vec) = self.get_vector(id) {
                let w = SESSION_PLAYED_WEIGHTS[matched_played];
                for (acc, &v) in positive.iter_mut().zip(vec.iter()) {
                    *acc += w * v;
                }
                matched_played += 1;
            }
        }

        if matched_played == 0 {
            return None;
        }

        let mut combined = positive.clone();
        let mut seen_skipped = HashSet::new();
        for id in skipped_ids {
            if !seen_skipped.insert(id.as_str()) {
                continue;
            }
            if let Some(vec) = self.get_vector(id) {
                for (acc, &v) in combined.iter_mut().zip(vec.iter()) {
                    *acc -= SESSION_SKIP_REPULSION * v;
                }
            }
        }

        if l2_normalize(&mut combined) {
            Some(combined)
        } else if l2_normalize(&mut positive) {
            Some(positive)
        } else {
            None
        }
    }

    /// Returns up to `k` tracks within `allowed` with the highest cosine similarity to `query`,
    /// excluding any `song_id` present in `exclude`, sorted descending by similarity.
    pub fn top_k_similar(
        &self,
        query: &[f32],
        k: usize,
        allowed: &HashSet<&str>,
        exclude: &HashSet<&str>,
    ) -> Vec<(String, f32)> {
        if self.dim == 0
            || query.len() != self.dim
            || k == 0
            || self.song_ids.is_empty()
            || allowed.is_empty()
            || !query.iter().all(|v| v.is_finite())
        {
            return Vec::new();
        }

        let mut scored: Vec<(usize, f32)> = Vec::with_capacity(allowed.len().min(self.song_ids.len()));
        if allowed.len() < self.song_ids.len() {
            for &song_id in allowed {
                if exclude.contains(song_id) {
                    continue;
                }
                if let Some(&idx) = self.id_to_idx.get(song_id) {
                    let start = idx * self.dim;
                    let sim = dot_product_f32(query, &self.vectors[start..start + self.dim]);
                    scored.push((idx, sim));
                }
            }
        } else {
            for (idx, song_id) in self.song_ids.iter().enumerate() {
                let id = song_id.as_str();
                if !allowed.contains(id) || exclude.contains(id) {
                    continue;
                }
                let start = idx * self.dim;
                let sim = dot_product_f32(query, &self.vectors[start..start + self.dim]);
                scored.push((idx, sim));
            }
        }

        scored.sort_by(|a, b| {
            b.1.total_cmp(&a.1)
                .then_with(|| self.song_ids[a.0].cmp(&self.song_ids[b.0]))
        });
        scored.truncate(k);

        scored
            .into_iter()
            .map(|(idx, sim)| (self.song_ids[idx].clone(), sim))
            .collect()
    }

    /// Computes cosine similarity between `query` and an indexed `song_id`.
    pub fn cosine_to(&self, query: &[f32], song_id: &str) -> Option<f32> {
        if self.dim == 0 || query.len() != self.dim {
            return None;
        }
        let vec = self.get_vector(song_id)?;
        let sim = dot_product_f32(query, vec);
        Some(if sim.is_finite() { sim } else { 0.0 })
    }

    /// Copies only the songs present in `allowed` into an owned [`SonicSnapshot`] sorted
    /// lexicographically by `song_id`, so callers can release the read lock immediately and
    /// run deterministic off-thread math purely within the allowed song set.
    pub fn snapshot_for_songs(&self, allowed: &HashSet<String>) -> SonicSnapshot {
        if self.is_empty() || self.dim == 0 || allowed.is_empty() {
            return SonicSnapshot {
                dim: self.dim,
                song_ids: Vec::new(),
                vectors: Vec::new(),
                meta: Vec::new(),
            };
        }

        let mut matched: Vec<usize> = Vec::with_capacity(allowed.len().min(self.song_ids.len()));
        if allowed.len() < self.song_ids.len() {
            for id in allowed {
                if let Some(&idx) = self.id_to_idx.get(id) {
                    matched.push(idx);
                }
            }
        } else {
            for (idx, id) in self.song_ids.iter().enumerate() {
                if allowed.contains(id) {
                    matched.push(idx);
                }
            }
        }
        matched.sort_unstable_by(|&a, &b| self.song_ids[a].cmp(&self.song_ids[b]));

        let mut song_ids = Vec::with_capacity(matched.len());
        let mut vectors = Vec::with_capacity(matched.len() * self.dim);
        let mut meta = Vec::with_capacity(matched.len());
        for idx in matched {
            let start = idx * self.dim;
            song_ids.push(self.song_ids[idx].clone());
            vectors.extend_from_slice(&self.vectors[start..start + self.dim]);
            meta.push(self.meta[idx].clone());
        }

        SonicSnapshot {
            dim: self.dim,
            song_ids,
            vectors,
            meta,
        }
    }

    /// Exports the precomputed top-`k` nearest neighbors per indexed song, sorted descending by
    /// similarity. Test-only: production code must use [`Self::snapshot_for_songs`] to isolate
    /// per-user song sets.
    #[cfg(test)]
    pub fn export_top_neighbors(&self, k: usize) -> SonicNeighborsResponse {
        if self.is_empty() {
            return SonicNeighborsResponse {
                version: self.revision,
                available: false,
                entries: Vec::new(),
            };
        }

        let all_ids: HashSet<String> = self.song_ids.iter().cloned().collect();
        let snapshot = self.snapshot_for_songs(&all_ids);
        let entries = snapshot.compute_top_neighbors(k);

        SonicNeighborsResponse {
            version: self.revision,
            available: true,
            entries,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, emb: Vec<f32>, bpm: Option<f32>, key: Option<&str>) -> SonicTrackEntry {
        SonicTrackEntry {
            song_id: id.into(),
            bpm,
            camelot_key: key.map(str::to_string),
            energy: Some(0.7),
            embedding: emb,
        }
    }

    #[test]
    fn upsert_remove_and_lookup_maintain_compact_matrix() {
        let mut idx = SonicIndex::new(3);
        idx.upsert(entry("s1", vec![1.0, 0.0, 0.0], Some(120.0), Some("8A")));
        idx.upsert(entry("s2", vec![0.0, 2.0, 0.0], Some(128.0), Some("9A")));
        idx.upsert(entry("s3", vec![0.0, 0.0, 3.0], Some(90.0), Some("5B")));

        assert_eq!(idx.len(), 3);
        assert_eq!(idx.revision(), 3);
        assert_eq!(idx.get_vector("s2").unwrap(), &[0.0, 1.0, 0.0]);
        assert_eq!(idx.get_meta("s1").unwrap().bpm, Some(120.0));

        // Update existing entry in place.
        idx.upsert(entry("s1", vec![0.6, 0.8, 0.0], Some(122.0), Some("8B")));
        assert_eq!(idx.len(), 3);
        assert_eq!(idx.revision(), 4);
        assert_eq!(idx.get_meta("s1").unwrap().bpm, Some(122.0));
        assert_eq!(idx.get_meta("s1").unwrap().camelot_key.as_deref(), Some("8B"));

        // Swap-remove middle element and verify swapped last element remains addressable.
        assert!(idx.remove("s2"));
        assert!(!idx.remove("s2"));
        assert_eq!(idx.len(), 2);
        assert_eq!(idx.get_vector("s2"), None);
        assert_eq!(idx.get_vector("s3").unwrap(), &[0.0, 0.0, 1.0]);
        assert_eq!(idx.get_meta("s3").unwrap().bpm, Some(90.0));
    }

    #[test]
    fn session_centroid_applies_recency_weights_and_skip_repulsion() {
        let mut idx = SonicIndex::new(2);
        idx.upsert(entry("p1", vec![1.0, 0.0], None, None));
        idx.upsert(entry("p2", vec![0.0, 1.0], None, None));
        idx.upsert(entry("skip", vec![0.0, 1.0], None, None));

        // Without skips: weight 1.0 on p1 (1, 0) + 0.55 on p2 (0, 1), normalized.
        let c = idx
            .session_centroid(&["p1".into(), "p2".into()], &[])
            .unwrap();
        let norm = (1.0f32 + 0.55 * 0.55).sqrt();
        assert!((c[0] - 1.0 / norm).abs() < 1e-5);
        assert!((c[1] - 0.55 / norm).abs() < 1e-5);

        // With skip on (0, 1): y component drops by 0.35 (0.55 - 0.35 = 0.20).
        let c_repelled = idx
            .session_centroid(&["p1".into(), "p2".into()], &["skip".into()])
            .unwrap();
        let norm2 = (1.0f32 + 0.20 * 0.20).sqrt();
        assert!((c_repelled[0] - 1.0 / norm2).abs() < 1e-5);
        assert!((c_repelled[1] - 0.20 / norm2).abs() < 1e-5);

        // Missing played IDs returns None.
        assert_eq!(idx.session_centroid(&["missing".into()], &[]), None);
    }

    #[test]
    fn top_k_similar_cosine_to_and_export_neighbors() {
        let mut idx = SonicIndex::new(2);
        idx.upsert(entry("a", vec![1.0, 0.0], Some(120.0), Some("8A")));
        idx.upsert(entry("b", vec![0.9, 0.43589], Some(122.0), Some("8A")));
        idx.upsert(entry("c", vec![0.0, 1.0], Some(140.0), Some("1A")));
        idx.upsert(entry("d", vec![-1.0, 0.0], Some(90.0), Some("2B")));

        let query = idx.get_vector("a").unwrap().to_vec();
        assert!((idx.cosine_to(&query, "a").unwrap() - 1.0).abs() < 1e-5);
        assert!((idx.cosine_to(&query, "d").unwrap() + 1.0).abs() < 1e-5);

        let allowed: HashSet<&str> = ["a", "b", "c", "d"].into_iter().collect();
        let exclude: HashSet<&str> = ["a"].into_iter().collect();
        let top2 = idx.top_k_similar(&query, 2, &allowed, &exclude);
        assert_eq!(top2.len(), 2);
        assert_eq!(top2[0].0, "b");
        assert_eq!(top2[1].0, "c");

        // Scoping `allowed` strictly isolates results to the caller's songs.
        let scoped: HashSet<&str> = ["a", "c", "d"].into_iter().collect();
        let scoped_top = idx.top_k_similar(&query, 2, &scoped, &exclude);
        assert_eq!(scoped_top.len(), 2);
        assert_eq!(scoped_top[0].0, "c");
        assert_eq!(scoped_top[1].0, "d");

        let graph = idx.export_top_neighbors(2);
        assert!(graph.available);
        assert_eq!(graph.version, idx.revision());
        assert_eq!(graph.entries.len(), 4);
        assert_eq!(graph.entries[0].song_id, "a");
        assert_eq!(graph.entries[0].neighbors.len(), 2);
        assert_eq!(graph.entries[0].neighbors[0].neighbor_song_id, "b");
        assert_eq!(graph.entries[0].neighbors[1].neighbor_song_id, "c");
        assert!(
            graph.entries[0].neighbors[0].similarity > graph.entries[0].neighbors[1].similarity
        );
    }

    #[test]
    fn snapshot_for_songs_isolates_user_tracks_and_preserves_top_k_slots() {
        let mut idx = SonicIndex::new(2);
        // User A owns a1 and a2 (a2 is moderately close to a1).
        idx.upsert(entry("a1", vec![1.0, 0.0], Some(120.0), Some("8A")));
        idx.upsert(entry("a2", vec![0.7, 0.714], Some(122.0), Some("8A")));
        // User B owns b1 and b2 which are nearly identical to a1; they must NEVER leak or
        // displace a2 from a1's top-1 neighbor slot.
        idx.upsert(entry("b1", vec![0.999, 0.044], Some(120.0), Some("8A")));
        idx.upsert(entry("b2", vec![0.998, 0.063], Some(120.0), Some("8A")));

        let allowed_a: HashSet<String> = ["a2".into(), "a1".into()].into_iter().collect();
        let snap_a = idx.snapshot_for_songs(&allowed_a);
        assert_eq!(snap_a.len(), 2);

        let entries_a = snap_a.compute_top_neighbors(1);
        assert_eq!(entries_a.len(), 2);
        // Lexicographic ordering guarantees deterministic output independent of HashSet iteration.
        assert_eq!(entries_a[0].song_id, "a1");
        assert_eq!(entries_a[1].song_id, "a2");
        assert_eq!(entries_a[0].neighbors.len(), 1);
        assert_eq!(entries_a[0].neighbors[0].neighbor_song_id, "a2");
        for e in &entries_a {
            assert!(allowed_a.contains(&e.song_id));
            for edge in &e.neighbors {
                assert!(allowed_a.contains(&edge.neighbor_song_id));
            }
        }
    }

    #[test]
    fn snapshot_accessors_lookup_sorted_vectors_and_meta() {
        let mut idx = SonicIndex::new(2);
        idx.upsert(entry("z-last", vec![0.0, 1.0], Some(140.0), Some("9B")));
        idx.upsert(entry("a-first", vec![1.0, 0.0], Some(118.0), Some("8A")));
        idx.upsert(entry("m-mid", vec![0.6, 0.8], Some(125.0), Some("7A")));

        let allowed: HashSet<String> = ["z-last", "a-first", "m-mid"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let snap = idx.snapshot_for_songs(&allowed);

        assert_eq!(snap.song_ids(), &["a-first", "m-mid", "z-last"]);
        assert_eq!(snap.index_of("a-first"), Some(0));
        assert_eq!(snap.index_of("m-mid"), Some(1));
        assert_eq!(snap.index_of("z-last"), Some(2));
        assert_eq!(snap.index_of("missing"), None);

        assert_eq!(snap.get_vector("a-first"), Some(snap.vector_at(0)));
        assert_eq!(snap.get_vector("z-last").unwrap(), &[0.0, 1.0]);
        assert_eq!(snap.get_vector("missing"), None);

        assert_eq!(snap.get_meta("m-mid"), Some(snap.meta_at(1)));
        assert_eq!(snap.get_meta("m-mid").unwrap().bpm, Some(125.0));
        assert_eq!(snap.get_meta("z-last").unwrap().camelot_key.as_deref(), Some("9B"));
        assert_eq!(snap.get_meta("missing"), None);
    }
}
