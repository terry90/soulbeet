//! What a search tells about one source, and the orders sources can be shown in.

use std::cmp::Ordering;

use crate::backends::{delivery, Delivery};
use crate::download::{DownloadableGroup, DownloadableItem};

/// An order for the sources.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SourceSort {
    #[default]
    BestMatch,
    Fastest,
    MostTracks,
    FreeSlot,
    Lossless,
}

impl SourceSort {
    pub const ALL: [SourceSort; 5] = [
        SourceSort::BestMatch,
        SourceSort::Fastest,
        SourceSort::MostTracks,
        SourceSort::FreeSlot,
        SourceSort::Lossless,
    ];
}

pub(super) fn compare(a: &DownloadableGroup, b: &DownloadableGroup, sort: SourceSort) -> Ordering {
    let lossy_only = |group| is_lossy_only(group);
    let known = |score: f64| if score.is_finite() { score } else { f64::MIN };
    let score = || known(b.score).total_cmp(&known(a.score));
    let speed = || upload_speed(b).cmp(&upload_speed(a));
    let slot = |group| match has_free_slot(group) {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    };
    let queue = |group| queue_length(group).unwrap_or(u64::MAX);
    match sort {
        SourceSort::BestMatch => (lossy_only(a).cmp(&lossy_only(b)))
            .then_with(score)
            .then_with(speed),
        SourceSort::Fastest => speed().then_with(|| slot(a).cmp(&slot(b))).then_with(score),
        SourceSort::MostTracks => b.items.len().cmp(&a.items.len()).then_with(score),
        SourceSort::FreeSlot => (slot(a).cmp(&slot(b)))
            .then_with(|| queue(a).cmp(&queue(b)))
            .then_with(speed)
            .then_with(score),
        SourceSort::Lossless => (is_lossless(b).cmp(&is_lossless(a)))
            .then_with(|| lossy_only(a).cmp(&lossy_only(b)))
            .then_with(score),
    }
}

/// The id of the backend that found the group.
pub(super) fn backend_id(group: &DownloadableGroup) -> &str {
    group.items.first().map_or("", |item| item.backend.as_str())
}

pub(super) fn is_lossy_only(group: &DownloadableGroup) -> bool {
    delivery(backend_id(group)) == Delivery::LossyOnly
}

fn is_lossless(group: &DownloadableGroup) -> bool {
    const LOSSLESS: [&str; 9] = [
        "flac", "wav", "alac", "aiff", "aif", "ape", "wv", "dsf", "dff",
    ];
    let names_one = |text: &str| {
        let first = text.split_whitespace().next().unwrap_or_default();
        LOSSLESS
            .iter()
            .any(|known| first.eq_ignore_ascii_case(known))
            || text.to_lowercase().contains("lossless")
    };
    !is_lossy_only(group)
        && (names_one(&group.quality)
            || group.items.first().is_some_and(|item| {
                item.facts.extension.as_deref().is_some_and(names_one) || names_one(&item.quality)
            }))
}

/// The format most of the group's files have, as in "FLAC 16/44.1" or "MP3 320".
pub(super) fn quality(group: &DownloadableGroup) -> String {
    let labels: Vec<String> = group.items.iter().map(song_quality).collect();
    let uses = |label: &String| labels.iter().filter(|other| *other == label).count();
    let most = labels.iter().rev().max_by_key(|label| uses(label));
    named_quality(most.unwrap_or(&group.quality))
}

/// Empty when a service could not say what its files are.
pub fn named_quality(quality: &str) -> String {
    let quality = quality.trim().to_uppercase();
    match quality.as_str() {
        "UNKNOWN" => String::new(),
        _ => quality,
    }
}

/// The format of a song and how good it is.
pub fn song_quality(item: &DownloadableItem) -> String {
    let facts = &item.facts;
    let format = (facts.extension.as_deref().unwrap_or(&item.quality)).to_uppercase();
    if matches!(format.as_str(), "FLAC" | "WAV") {
        return match (facts.bit_depth, facts.sample_rate_hz.map(kilohertz)) {
            (Some(depth), Some(rate)) => format!("{format} {depth}/{rate}"),
            (None, Some(rate)) => format!("{format} {rate}"),
            _ => format,
        };
    }
    let estimate = facts.backend_facts.get("estimated_kbps");
    match facts.bitrate_kbps.filter(|&kbps| kbps > 0) {
        Some(kbps) => format!("{format} {kbps}"),
        None => match estimate.and_then(serde_json::Value::as_u64) {
            Some(kbps) => format!("{format} ~{kbps}"),
            None => format,
        },
    }
}

/// 44100 as "44.1", 48000 as "48".
fn kilohertz(hz: u32) -> String {
    let khz = f64::from(hz) / 1000.0;
    match khz.fract() == 0.0 {
        true => format!("{khz:.0}"),
        false => format!("{khz:.1}"),
    }
}

pub(super) fn total_bytes(group: &DownloadableGroup) -> u64 {
    match group.total_size {
        0 => group.items.iter().filter_map(|item| item.size).sum(),
        size => size,
    }
}

/// Bytes per second.
pub(super) fn upload_speed(group: &DownloadableGroup) -> Option<u64> {
    (group.items.iter())
        .filter_map(|item| item.facts.source_upload_speed)
        .filter(|&speed| speed > 0)
        .max()
}

pub(super) fn has_free_slot(group: &DownloadableGroup) -> Option<bool> {
    (group.items.iter()).find_map(|item| item.facts.source_has_free_slot)
}

pub(super) fn queue_length(group: &DownloadableGroup) -> Option<u64> {
    (group.items.iter()).find_map(|item| item.facts.source_queue_length)
}

fn text_fact<'a>(group: &'a DownloadableGroup, name: &str) -> Option<&'a str> {
    let facts = &group.items.first()?.facts.backend_facts;
    (facts.get(name)?.as_str().map(str::trim)).filter(|text| !text.is_empty())
}

/// Who offers the files.
pub(super) fn owner(group: &DownloadableGroup) -> Option<String> {
    match (text_fact(group, "nick"), text_fact(group, "hub_name")) {
        (Some(nick), Some(hub)) => Some(format!("{nick} · {hub}")),
        (Some(nick), None) => Some(nick.to_string()),
        _ => Some(group.source.trim().to_string()).filter(|source| !source.is_empty()),
    }
}

/// The page of the group on its service's site.
pub(super) fn page(group: &DownloadableGroup) -> Option<String> {
    text_fact(group, "item_url")
        .filter(|url| url.starts_with("https://"))
        .map(str::to_string)
}

/// The name of the file at its source, behind the name of its disc's folder when it is in one.
pub(super) fn file_name(item: &DownloadableItem) -> Option<String> {
    let parts = path_of(item);
    let (name, folders) = parts.split_last()?;
    Some(match folders.last().filter(|folder| names_a_disc(folder)) {
        Some(disc) => format!("{disc}/{name}"),
        None => name.to_string(),
    })
}

fn path_of(item: &DownloadableItem) -> Vec<&str> {
    (item.id.split(['\\', '/']).map(str::trim))
        .filter(|part| !part.is_empty())
        .collect()
}

/// The folders a file is in, from the first one down.
pub(super) fn folders(item: &DownloadableItem) -> Vec<&str> {
    let mut path = path_of(item);
    path.pop();
    path
}

/// Whether a folder is one disc or side of a release, as in "CD1", "Disc 2" or "Vinyl".
pub(super) fn names_a_disc(folder: &str) -> bool {
    let folder = folder.to_ascii_lowercase();
    ["cd", "disc", "disk", "side ", "vinyl", "bonus", "lp"]
        .iter()
        .filter_map(|kind| folder.strip_prefix(kind))
        .map(|rest| rest.trim_start_matches([' ', '-', '_', '.']))
        .any(|rest| rest.len() <= 3 || rest.starts_with(|c: char| c.is_ascii_digit()))
}
