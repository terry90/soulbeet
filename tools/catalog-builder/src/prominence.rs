//! How well known something is, from what the core export has of it and from listener counts
//! where there are any. Whole numbers alone, so that every machine sorts alike.

use shared::search_norm::TrackVariantKind;

/// 16 times the binary logarithm of `n + 1`, straight between two powers.
fn level(n: u64) -> i32 {
    let n = n.min(1 << 40) + 1;
    let power = n.ilog2();
    let sixteenths = ((n << 4) >> power) & 15;
    (power * 16 + sixteenths as u32) as i32
}

/// Outweighs all the rest, which only counts what editors have entered.
fn heard(listeners: u32) -> i32 {
    6 * level(listeners.into())
}

/// Not for the ones that stand for nobody, like "[unknown]" and Various Artists.
pub fn artist(official_editions: u32, links: u16, listeners: u32) -> i32 {
    2 * level(official_editions.into()) + 3 * level(links.into()) + heard(listeners)
}

pub fn album(
    official_editions: u32,
    links: u32,
    is_plain: bool,
    artist: i32,
    listeners: u32,
) -> i32 {
    let kind = if is_plain { 16 } else { 0 };
    3 * level(official_editions.into())
        + 2 * level(links.into())
        + kind
        + artist / 2
        + heard(listeners)
}

pub struct RecordingFacts {
    pub albums: u32,
    pub official_editions: u32,
    pub links: u16,
    pub isrcs: u32,
    pub variant: TrackVariantKind,
    /// The best known of its artists.
    pub artist: i32,
    pub listeners: u32,
}

pub fn recording(of: &RecordingFacts) -> i32 {
    let variant = match of.variant {
        TrackVariantKind::Studio => 0,
        TrackVariantKind::Karaoke => 128,
        _ => 32,
    };
    3 * level(of.albums.into())
        + 2 * level(of.official_editions.into())
        + 2 * level(of.links.into())
        + level(of.isrcs.into())
        + of.artist / 2
        + heard(of.listeners)
        - variant
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_rises_with_the_count_and_by_sixteen_when_it_doubles() {
        assert_eq!([0, 1, 3, 7].map(level), [0, 16, 32, 48]);
        assert!((0..5000).all(|n| level(n) <= level(n + 1)));
        assert_eq!(level(u64::MAX), level(1 << 40));
    }

    #[test]
    fn a_studio_version_comes_before_its_live_and_karaoke_ones() {
        let score = |variant| {
            recording(&RecordingFacts {
                albums: 2,
                official_editions: 2,
                links: 0,
                isrcs: 1,
                variant,
                artist: 100,
                listeners: 0,
            })
        };
        assert!(score(TrackVariantKind::Studio) > score(TrackVariantKind::Live));
        assert!(score(TrackVariantKind::Live) > score(TrackVariantKind::Karaoke));
    }
}
