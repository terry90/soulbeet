//! A bounded set of collection bookmarks, independent of play counts and the live queue.
use serde::{Deserialize, Serialize};

pub const VISIBLE: usize = 6;
pub const CAPACITY: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumePoint {
    /// Playlists include ephemeral mixes using the native library's mix:<slug> ID.
    pub playlist: bool,
    pub collection_id: String,
    pub song_id: String,
    pub song_title: String,
    pub album: String,
    pub cover_art_id: Option<String>,
    pub index: u32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub played_at_ms: i64,
}

impl ResumePoint {
    pub fn valid(&self) -> bool {
        let id =
            |s: &str| !s.trim().is_empty() && s.len() <= 512 && !s.contains(['?', '#', '&', '/']);
        id(&self.collection_id)
            && id(&self.song_id)
            && self.cover_art_id.as_deref().is_none_or(id)
            && self.song_title.len() <= 1024
            && self.album.len() <= 1024
            && self.played_at_ms > 0
            && self.position_ms <= 604_800_000
            && self.duration_ms <= 604_800_000
    }

    pub fn same_collection(&self, other: &Self) -> bool {
        self.playlist == other.playlist && self.collection_id == other.collection_id
    }

    pub fn finishing(&self) -> bool {
        self.duration_ms > 0
            && self.position_ms
                >= self
                    .duration_ms
                    .saturating_sub(3000)
                    .max(self.duration_ms * 95 / 100)
    }

    /// Prefer the same occurrence. Reordering or deleting a song must never seek into another.
    pub fn target(&self, ids: &[&str]) -> (usize, u64) {
        let index = self.index as usize;
        let found = if ids.get(index) == Some(&self.song_id.as_str()) {
            Some(index)
        } else {
            ids.iter().position(|&id| id == self.song_id)
        };
        match found {
            Some(i) if self.finishing() => (if i + 1 < ids.len() { i + 1 } else { 0 }, 0),
            Some(i) => (i, self.position_ms),
            None => (0, 0),
        }
    }
}

pub fn merge(points: &mut Vec<ResumePoint>, incoming: impl IntoIterator<Item = ResumePoint>) {
    points.extend(incoming);
    points.sort_by_key(|p| std::cmp::Reverse(p.played_at_ms));
    let mut keys = std::collections::HashSet::new();
    points.retain(|p| p.valid() && keys.insert((p.playlist, p.collection_id.clone())));
    points.truncate(CAPACITY);
}

#[cfg(test)]
mod tests {
    use super::*;
    fn point(id: &str, time: i64) -> ResumePoint {
        ResumePoint {
            collection_id: id.into(),
            song_id: "song".into(),
            index: 2,
            position_ms: 42500,
            duration_ms: 120000,
            played_at_ms: time,
            ..Default::default()
        }
    }

    #[test]
    fn history_ignores_stale_retries_and_keeps_distinct_collections() {
        let mut points = vec![point("a", 9)];
        merge(
            &mut points,
            [
                point("b", 6),
                point("a", 3),
                ResumePoint {
                    playlist: true,
                    ..point("a", 7)
                },
                point("", 10),
            ],
        );
        assert_eq!(
            points.iter().map(|p| p.played_at_ms).collect::<Vec<_>>(),
            [9, 7, 6]
        );
        merge(&mut points, (10..40).map(|i| point(&i.to_string(), i)));
        assert_eq!(points.len(), CAPACITY);
        assert_eq!(points.last().unwrap().played_at_ms, 28);
    }

    #[test]
    fn resume_follows_song_across_reorders_and_never_uses_an_unrelated_offset() {
        let mut p = point("a", 1);
        assert_eq!(p.target(&["song", "b", "song"]), (2, 42500));
        assert_eq!(p.target(&["b", "song"]), (1, 42500));
        assert_eq!(p.target(&["a", "b", "c"]), (0, 0));
        p.position_ms = 119000;
        assert_eq!(p.target(&["a", "song", "c"]), (2, 0));
        assert_eq!(p.target(&["a", "song"]), (0, 0));
    }
}
