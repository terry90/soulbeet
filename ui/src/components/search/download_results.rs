use dioxus::logger::tracing::info;
use dioxus::prelude::*;
use shared::backends::{BackendMeta, Delivery};
use shared::download::{DownloadableGroup, DownloadableItem};
use soulbeet_i18n::{format as i18n_format, use_i18n, Locale, Translator};
use std::cmp::Ordering;
use std::collections::HashSet;

use crate::{Auth, Checkbox, IconUser, LossyChip};

/// Live polling state of one download backend in a manual source search.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BackendPollState {
    Searching,
    Done,
    Failed,
}

/// Live status of a download backend participating in a manual source search.
#[derive(Clone, PartialEq, Debug)]
pub struct BackendSearchStatus {
    pub id: String,
    pub name: String,
    pub delivery: Delivery,
    pub state: BackendPollState,
    pub group_count: usize,
    pub warning: Option<String>,
}

/// Sort order for candidate groups in the manual source picker.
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

    pub fn label(self) -> &'static str {
        match self {
            SourceSort::BestMatch => "Recommended",
            SourceSort::Fastest => "Fastest",
            SourceSort::MostTracks => "Most Tracks",
            SourceSort::FreeSlot => "Free Slot",
            SourceSort::Lossless => "Lossless",
        }
    }

    pub fn label_localized(self, t: Translator) -> &'static str {
        match self {
            SourceSort::BestMatch => t.search_sort_recommended(),
            SourceSort::Fastest => t.search_sort_fastest(),
            SourceSort::MostTracks => t.search_sort_most_tracks(),
            SourceSort::FreeSlot => t.search_sort_free_slot(),
            SourceSort::Lossless => t.player_lossless(),
        }
    }
}

/// Track coverage classification for a candidate group header pill.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CoverageBadge {
    /// Group meets or exceeds `expected_count` (when `expected_count > 1`).
    Complete(String),
    /// Group has fewer items than `expected_count` (when `expected_count > 1`).
    Incomplete(String),
    /// `expected_count` is unknown (or `<= 1`), but group contains multiple tracks.
    CountOnly(String),
}

/// Builds the localized track coverage pill for a group header.
pub fn track_coverage_badge_localized(
    item_count: usize,
    expected_count: Option<u32>,
    t: Translator,
) -> Option<CoverageBadge> {
    if let Some(expected) = expected_count.filter(|&n| n > 1) {
        let expected_usize = expected as usize;
        if item_count >= expected_usize {
            return Some(CoverageBadge::Complete(
                t.search_coverage_of_tracks(u64::from(expected), item_count),
            ));
        }
        return Some(CoverageBadge::Incomplete(
            t.search_coverage_incomplete(u64::from(expected), item_count),
        ));
    }
    if item_count > 1 {
        return Some(CoverageBadge::CountOnly(
            t.player_track_count(item_count as u64),
        ));
    }
    None
}

/// Builds the track coverage pill for a group header.
#[allow(dead_code)]
pub fn track_coverage_badge(
    item_count: usize,
    expected_count: Option<u32>,
) -> Option<CoverageBadge> {
    track_coverage_badge_localized(
        item_count,
        expected_count,
        crate::i18n::active_translator(),
    )
}

/// Formats a byte count as human-readable B / KB / MB / GB; returns `None` for 0.
pub fn format_bytes(bytes: u64) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b >= GB {
        Some(format!("{:.2} GB", b / GB))
    } else if b >= 100.0 * MB {
        Some(format!("{:.0} MB", b / MB))
    } else if b >= MB {
        Some(format!("{:.1} MB", b / MB))
    } else if b >= KB {
        Some(format!("{:.0} KB", b / KB))
    } else {
        Some(format!("{bytes} B"))
    }
}

fn format_bytes_localized(locale: Locale, bytes: u64) -> Option<String> {
    if bytes == 0 {
        return None;
    }
    if locale == Locale::En {
        format_bytes(bytes)
    } else {
        Some(i18n_format::format_bytes(locale, bytes))
    }
}

/// Formats peer upload speed (bytes/sec) as B/s, KB/s, or MB/s; returns `None` for 0.
pub fn format_upload_speed(bytes_per_sec: u64) -> Option<String> {
    if bytes_per_sec == 0 {
        return None;
    }
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let bps = bytes_per_sec as f64;
    if bps >= MB {
        Some(format!("{:.1} MB/s", bps / MB))
    } else if bps >= KB {
        Some(format!("{} KB/s", (bps / KB).round() as u64))
    } else {
        Some(format!("{bytes_per_sec} B/s"))
    }
}

/// Formats a track duration in seconds as `MM:SS` (or `H:MM:SS` for >= 1 hour); returns `None` for 0.
pub fn format_duration(secs: u32) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let rem = secs % 60;
    if hours > 0 {
        Some(format!("{hours}:{mins:02}:{rem:02}"))
    } else {
        Some(format!("{mins:02}:{rem:02}"))
    }
}

/// Returns whether a directory segment looks like a disc/side/edition marker worth preserving
/// next to the track basename (e.g. `CD1`, `Disc 2`, `Vinyl`, `Bonus`).
fn is_disc_or_side_segment(segment: &str) -> bool {
    let lower = segment.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    let prefixes = ["cd", "disc", "disk", "side ", "vinyl", "bonus", "lp"];
    prefixes.iter().any(|p| {
        if let Some(rest) = lower.strip_prefix(p) {
            let trimmed = rest.trim_start_matches([' ', '-', '_', '.']);
            // Accept exact match ("vinyl", "bonus") or short disc/side suffix ("1", "2", "a", "b", "disc 1")
            trimmed.is_empty()
                || trimmed.len() <= 8
                    && trimmed
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphanumeric())
        } else {
            false
        }
    })
}

/// Extracts a concise remote filename (basename, or `CD1/filename` when inside a disc subfolder)
/// from `item.id` so users can spot Live/Remix/Vinyl/CD1 vs CD2 before queuing.
pub fn display_remote_filename(item: &DownloadableItem) -> Option<String> {
    let raw = item.id.trim();
    if raw.is_empty() {
        return None;
    }
    let parts: Vec<&str> = raw
        .split(['\\', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    let basename = *parts.last()?;
    if parts.len() >= 2 {
        let parent = parts[parts.len() - 2];
        if is_disc_or_side_segment(parent) {
            return Some(format!("{parent}/{basename}"));
        }
    }
    Some(basename.to_string())
}

/// Human-readable peer or source identifier for a candidate group.
pub fn display_peer_name(group: &DownloadableGroup) -> Option<String> {
    if let Some(first) = group.items.first() {
        let nick = first
            .facts
            .backend_facts
            .get("nick")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(nick) = nick {
            let hub = first
                .facts
                .backend_facts
                .get("hub_name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            return Some(match hub {
                Some(h) => format!("{nick} · {h}"),
                None => nick.to_string(),
            });
        }
    }
    let src = group.source.trim();
    (!src.is_empty()).then(|| src.to_string())
}

/// Total group size in bytes, falling back to summing item sizes when `group.total_size == 0`.
pub fn group_total_bytes(group: &DownloadableGroup) -> u64 {
    if group.total_size > 0 {
        group.total_size
    } else {
        group.items.iter().filter_map(|i| i.size).sum()
    }
}

/// Peer upload speed (bytes/sec) reported for this group, when known and non-zero.
pub fn group_upload_speed(group: &DownloadableGroup) -> Option<u64> {
    group
        .items
        .iter()
        .filter_map(|i| i.facts.source_upload_speed)
        .filter(|&s| s > 0)
        .max()
}

/// Whether this group's peer reports a free upload slot.
pub fn group_has_free_slot(group: &DownloadableGroup) -> Option<bool> {
    group
        .items
        .iter()
        .find_map(|i| i.facts.source_has_free_slot)
}

/// Queue length reported by this group's peer.
pub fn group_queue_length(group: &DownloadableGroup) -> Option<u64> {
    group
        .items
        .iter()
        .find_map(|i| i.facts.source_queue_length)
}

/// Order of a group in the Lossless sort: every file lossless, then mixed with lossy files, then
/// all lossy or from a lossy-only backend.
fn lossless_rank(group: &DownloadableGroup) -> u8 {
    if group_backend_id(group).map(shared::backends::delivery) == Some(Delivery::LossyOnly) {
        return 2;
    }
    match group.all_lossless() {
        Some(true) => 0,
        None => 1,
        Some(false) => 2,
    }
}

/// Partitions selected items by `item.backend`, preserving first-seen backend order
/// so multi-backend manual selections can be submitted as separate per-backend requests.
pub fn partition_items_by_backend(
    items: Vec<DownloadableItem>,
) -> Vec<(String, Vec<DownloadableItem>)> {
    let mut by_backend: Vec<(String, Vec<DownloadableItem>)> = Vec::new();
    for item in items {
        let key = item.backend.clone();
        if let Some((_, bucket)) = by_backend.iter_mut().find(|(b, _)| *b == key) {
            bucket.push(item);
        } else {
            by_backend.push((key, vec![item]));
        }
    }
    by_backend
}

fn cmp_f64_desc(a: f64, b: f64) -> Ordering {
    let a_ok = a.is_finite();
    let b_ok = b.is_finite();
    match (a_ok, b_ok) {
        (true, true) => b.partial_cmp(&a).unwrap_or(Ordering::Equal),
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (false, false) => Ordering::Equal,
    }
}

/// Sorts candidate groups in-place according to the active `SourceSort` mode.
pub fn sort_groups_by(groups: &mut [DownloadableGroup], sort: SourceSort) {
    let delivery_rank = |group: &DownloadableGroup| match group_backend_id(group)
        .map(shared::backends::delivery)
    {
        Some(Delivery::LossyOnly) => 1u8,
        _ => 0u8,
    };
    let free_slot_rank = |group: &DownloadableGroup| match group_has_free_slot(group) {
        Some(true) => 0u8,
        None => 1u8,
        Some(false) => 2u8,
    };

    groups.sort_by(|a, b| match sort {
        SourceSort::BestMatch => delivery_rank(a)
            .cmp(&delivery_rank(b))
            .then_with(|| cmp_f64_desc(a.score, b.score))
            .then_with(|| {
                group_upload_speed(b)
                    .unwrap_or(0)
                    .cmp(&group_upload_speed(a).unwrap_or(0))
            }),
        SourceSort::Fastest => group_upload_speed(b)
            .unwrap_or(0)
            .cmp(&group_upload_speed(a).unwrap_or(0))
            .then_with(|| free_slot_rank(a).cmp(&free_slot_rank(b)))
            .then_with(|| cmp_f64_desc(a.score, b.score)),
        SourceSort::MostTracks => b
            .item_count
            .cmp(&a.item_count)
            .then_with(|| cmp_f64_desc(a.score, b.score)),
        SourceSort::FreeSlot => free_slot_rank(a)
            .cmp(&free_slot_rank(b))
            .then_with(|| {
                group_queue_length(a)
                    .unwrap_or(u64::MAX)
                    .cmp(&group_queue_length(b).unwrap_or(u64::MAX))
            })
            .then_with(|| {
                group_upload_speed(b)
                    .unwrap_or(0)
                    .cmp(&group_upload_speed(a).unwrap_or(0))
            })
            .then_with(|| cmp_f64_desc(a.score, b.score)),
        SourceSort::Lossless => lossless_rank(a)
            .cmp(&lossless_rank(b))
            .then_with(|| delivery_rank(a).cmp(&delivery_rank(b)))
            .then_with(|| cmp_f64_desc(a.score, b.score)),
    });
}

/// Format a sample rate in Hz as kHz, trimming a trailing .0 (44100 -> "44.1", 48000 -> "48").
fn format_khz(hz: u32) -> String {
    let khz = f64::from(hz) / 1000.0;
    if khz.fract() == 0.0 {
        format!("{}", khz as i64)
    } else {
        format!("{khz:.1}")
    }
}

/// The bitrate a backend estimates, when it only has an estimate (`backend_facts.estimated_kbps`).
fn estimated_kbps(item: &DownloadableItem) -> Option<u64> {
    item.facts
        .backend_facts
        .get("estimated_kbps")
        .and_then(|v| v.as_u64())
}

/// The badge text and Midnight Studio color tokens of a file, from the facts its backend reported.
fn quality_label(item: &DownloadableItem) -> (String, &'static str) {
    let format = item
        .facts
        .extension
        .clone()
        .unwrap_or_else(|| item.quality.to_lowercase());
    let known_bitrate = item.facts.bitrate_kbps.filter(|&br| br > 0);
    let estimate = || estimated_kbps(item).filter(|_| known_bitrate.is_none());
    let label = if format == "mp3" {
        match (known_bitrate, estimate()) {
            (Some(br), _) if br >= 320 => "320k".to_string(),
            (Some(br), _) if br >= 256 => "256k".to_string(),
            (Some(br), _) if br >= 192 => "192k".to_string(),
            (Some(br), _) => format!("{br}k"),
            (None, Some(est)) => format!("~{est}k"),
            (None, None) => "MP3".to_string(),
        }
    } else if matches!(format.as_str(), "flac" | "wav") {
        // Lossless: show bit depth / sample rate like slskd does (e.g. FLAC 16/44.1)
        match (item.facts.bit_depth, item.facts.sample_rate_hz) {
            (Some(d), Some(r)) => {
                format!("{} {}/{}", format.to_uppercase(), d, format_khz(r))
            }
            (None, Some(r)) => format!("{} {}", format.to_uppercase(), format_khz(r)),
            _ => format.to_uppercase(),
        }
    } else {
        match estimate() {
            Some(est) => format!("{} ~{est}k", format.to_uppercase()),
            None => format.to_uppercase(),
        }
    };

    let color = match format.as_str() {
        "flac" | "wav" => "bg-beet-leaf-surface text-beet-leaf-text border-beet-leaf/30",
        "m4a" | "aac" | "ogg" | "opus" => {
            "bg-beet-accent-surface text-beet-accent-text border-beet-accent/30"
        }
        _ => "bg-beet-surface-high text-beet-text-secondary border-beet-border-default",
    };
    (label, color)
}

fn quality_badge(item: &DownloadableItem) -> Element {
    let (label, color) = quality_label(item);
    rsx! {
        span {
            class: "text-[10px] tabular-nums-mono font-semibold px-1.5 py-0.5 rounded border {color} shrink-0",
            "{label}"
        }
    }
}

/// The registry backend ID of a group's items, when non-empty.
pub fn group_backend_id(group: &DownloadableGroup) -> Option<&str> {
    group
        .items
        .first()
        .map(|i| i.backend.as_str())
        .filter(|b| !b.is_empty())
}

/// The backend a group's files came from, when this build knows it.
fn backend_of(group: &DownloadableGroup) -> Option<&'static BackendMeta> {
    group_backend_id(group).and_then(shared::backends::meta)
}

/// Sorts merged multi-backend groups: `Delivery::AsFound` (lossless/original) first
/// ordered by score descending, then `Delivery::LossyOnly` ordered by score descending.
pub fn sort_merged_groups(groups: &mut [DownloadableGroup]) {
    let delivery_rank = |group: &DownloadableGroup| match group_backend_id(group)
        .map(shared::backends::delivery)
    {
        Some(Delivery::LossyOnly) => 1u8,
        _ => 0u8,
    };
    groups.sort_by(|a, b| {
        delivery_rank(a).cmp(&delivery_rank(b)).then_with(|| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
}

/// The page of the group's source at its backend, when the backend gave an https one.
fn item_url(group: &DownloadableGroup) -> Option<String> {
    let url = group
        .items
        .first()?
        .facts
        .backend_facts
        .get("item_url")?
        .as_str()?;
    url.starts_with("https://").then(|| url.to_string())
}

fn is_lossy(meta: Option<&BackendMeta>) -> bool {
    meta.is_some_and(|m| m.delivery == Delivery::LossyOnly)
}

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    pub results: Vec<DownloadableGroup>,
    /// Live per-backend polling statuses (for multi-backend filter pills and inline warnings).
    #[props(default)]
    pub backend_statuses: Vec<BackendSearchStatus>,
    /// Shown under "No results found": why no source may have answered.
    pub unanswered_note: Option<String>,
    /// Inline error message shown when download submission fails (keeping selection intact).
    #[props(default)]
    pub error_message: Option<String>,
    /// Selection keys (`track_selection_key`) to uncheck after a partial submission succeeds,
    /// so retrying only re-submits the items that actually failed.
    #[props(default)]
    pub deselect_keys: Option<Signal<Vec<String>>>,
    /// When true, renders in-flow inside Direct search mode (full width, no redundant
    /// "Download Options" / Back header, and "All Results" filter label).
    #[props(default)]
    pub embedded: bool,
    /// Optional subtle note shown beside the download action button (e.g. import mode hint).
    #[props(default)]
    pub footer_note: Option<String>,
    pub is_searching: bool,
    pub is_downloading: Signal<bool>,
    #[props(into)]
    pub on_download: EventHandler<Vec<DownloadableItem>>,
    #[props(into)]
    pub on_back: EventHandler<()>,
}

#[derive(Props, Clone, PartialEq)]
struct AlbumResultItemProps {
    album: DownloadableGroup,
    /// The backend the group's files came from.
    backend: Option<&'static BackendMeta>,
    selected_tracks: Signal<HashSet<String>>,
    on_album_select_all: EventHandler<DownloadableGroup>,
    on_track_toggle: EventHandler<String>,
    is_best: bool,
    starts_expanded: bool,
}

#[derive(Props, Clone, PartialEq)]
struct TrackItemProps {
    track: DownloadableItem,
    is_selected: bool,
    on_toggle: EventHandler<String>,
}

/// Stable selection key for a track row across multi-backend manual results.
pub fn track_selection_key(track: &DownloadableItem) -> String {
    format!("{}::{}::{}", track.backend, track.id, track.source)
}

/// Removes `keys` from `selected`, returning how many selected items were unchecked.
pub fn apply_deselected_keys(selected: &mut HashSet<String>, keys: &[String]) -> usize {
    let mut removed = 0;
    for key in keys {
        if selected.remove(key) {
            removed += 1;
        }
    }
    removed
}

#[component]
fn TrackItem(props: TrackItemProps) -> Element {
    let t = use_i18n();
    let unique_id = track_selection_key(&props.track);
    let remote_name = display_remote_filename(&props.track);
    let duration_str = props.track.duration.and_then(format_duration);
    let size_str = props.track.size.and_then(|b| format_bytes_localized(t.0, b));

    rsx! {
        li {
            key: "{unique_id}",
            class: "flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] hover:bg-beet-surface-high cursor-pointer transition-colors",
            onclick: move |_| props.on_toggle.call(unique_id.clone()),

            Checkbox { is_selected: props.is_selected }

            div { class: "flex-1 min-w-0",
                label { class: "block cursor-pointer text-beet-text-primary text-[13px] font-medium leading-snug truncate",
                    "{props.track.title}"
                }
                if let Some(remote) = remote_name {
                    p {
                        class: "text-[11px] tabular-nums-mono text-beet-text-tertiary truncate mt-0.5",
                        title: "{props.track.id}",
                        "{remote}"
                    }
                }
            }

            div { class: "flex items-center gap-2 shrink-0",
                if let Some(dur) = duration_str {
                    span { class: "text-[11px] tabular-nums-mono text-beet-text-secondary w-11 text-right",
                        "{dur}"
                    }
                }
                if let Some(size) = size_str {
                    span { class: "hidden sm:inline-block text-[11px] tabular-nums-mono text-beet-text-tertiary w-16 text-right",
                        "{size}"
                    }
                }
                {quality_badge(&props.track)}
            }
        }
    }
}

#[component]
fn AlbumResultItem(props: AlbumResultItemProps) -> Element {
    let t = use_i18n();
    let album = props.album.clone();
    let source_page = item_url(&album);
    let mut is_expanded = use_signal(|| props.starts_expanded);

    let coverage = track_coverage_badge_localized(album.item_count, album.expected_count, t);
    let total_size_label = format_bytes_localized(t.0, group_total_bytes(&album));
    let peer_name = display_peer_name(&album);
    let upload_speed = group_upload_speed(&album);
    let speed_label = upload_speed.and_then(format_upload_speed);
    let has_free_slot = group_has_free_slot(&album);
    let queue_length = group_queue_length(&album).filter(|&q| q > 0);
    let speed_color = match upload_speed {
        Some(bps) if bps >= 1_048_576 => "text-beet-leaf-text",
        Some(bps) if bps < 102_400 => "text-beet-gold",
        _ => "text-beet-text-secondary",
    };

    let group_selected_count = {
        let selected = props.selected_tracks.read();
        album
            .items
            .iter()
            .filter(|t| selected.contains(&track_selection_key(t)))
            .count()
    };

    rsx! {
        // Keep `rounded-md` on the group card container for stable E2E group selection.
        div {
            class: "bg-beet-surface-low border border-beet-border-subtle hover:border-beet-border-default p-3.5 sm:p-4 rounded-md transition-colors",

            // Clickable header for expand/collapse
            div {
                class: "flex justify-between items-start gap-3 cursor-pointer",
                onclick: move |_| is_expanded.toggle(),

                div { class: "flex-grow min-w-0",
                    // Top status & health badges
                    div { class: "flex flex-wrap items-center gap-1.5 mb-2",
                        if props.is_best {
                            span {
                                class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-accent-surface text-beet-accent-text border-beet-accent/40",
                                "{t.search_best_match()}"
                            }
                        }
                        if let Some(meta) = props.backend {
                            span {
                                class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-surface-high text-beet-text-secondary border-beet-border-default",
                                "{meta.name}"
                            }
                            LossyChip { meta }
                        }
                        match &coverage {
                            Some(CoverageBadge::Complete(label)) => rsx! {
                                span {
                                    class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-leaf-surface text-beet-leaf-text border-beet-leaf/30",
                                    "{label}"
                                }
                            },
                            Some(CoverageBadge::Incomplete(label)) => rsx! {
                                span {
                                    class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-gold-surface text-beet-gold border-beet-gold/40",
                                    "{label}"
                                }
                            },
                            Some(CoverageBadge::CountOnly(label)) => rsx! {
                                span {
                                    class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-surface-high text-beet-text-secondary border-beet-border-default",
                                    "{label}"
                                }
                            },
                            None => rsx! {},
                        }
                        if has_free_slot == Some(true) {
                            span {
                                class: "inline-flex items-center gap-1 text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border bg-beet-leaf-surface text-beet-leaf-text border-beet-leaf/30",
                                span {
                                    class: "size-1.5 rounded-full bg-beet-leaf-solid shrink-0",
                                    aria_hidden: "true",
                                }
                                "{t.search_free_slot()}"
                            }
                        }
                        if let Some(q) = queue_length {
                            {
                                let q_cls = if q >= 50 {
                                    "bg-beet-crimson-surface text-beet-crimson-text border-beet-crimson-text/30"
                                } else {
                                    "bg-beet-gold-surface text-beet-gold border-beet-gold/35"
                                };
                                rsx! {
                                    span {
                                        class: "text-[10px] tabular-nums-mono font-semibold px-2 py-0.5 rounded-full border {q_cls}",
                                        "{t.search_queue_pos(q)}"
                                    }
                                }
                            }
                        }
                    }

                    h4 { class: "text-[15px] leading-snug font-semibold text-beet-leaf-text break-words",
                        "{album.title}"
                    }
                    if let Some(artist) = album.artist.as_ref().filter(|a| !a.is_empty()) {
                        p { class: "mt-0.5 text-[13px] text-beet-text-secondary break-words", "{artist}" }
                    }

                    // Technical metadata & peer health strip
                    div { class: "mt-2 flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11px] tabular-nums-mono text-beet-text-tertiary",
                        span { class: "uppercase tracking-wide",
                            "{album.format_label()}"
                        }
                        if let Some(size) = total_size_label {
                            span { class: "text-beet-border-strong", "·" }
                            span { class: "text-beet-text-secondary", "{size}" }
                        }
                        if let Some(speed) = speed_label {
                            span { class: "text-beet-border-strong", "·" }
                            span { class: "font-semibold {speed_color}", "{speed}" }
                        }
                        if let Some(peer) = peer_name {
                            span { class: "text-beet-border-strong", "·" }
                            span {
                                class: "inline-flex items-center gap-1 text-beet-text-secondary max-w-[240px] truncate",
                                title: "{peer}",
                                IconUser { size: 11, class: "shrink-0 text-beet-text-tertiary".to_string() }
                                span { class: "truncate", "{peer}" }
                            }
                        }
                    }

                    if let Some(attribution) = props.backend.and_then(|m| m.attribution) {
                        p { class: "mt-1 text-[11px] text-beet-text-tertiary tabular-nums-mono break-words",
                            "{attribution}"
                        }
                    }
                    if let Some(url) = source_page {
                        a {
                            class: "mt-1 inline-block text-[12px] text-beet-leaf-text hover:underline decoration-dotted",
                            href: "{url}",
                            target: "_blank",
                            rel: "noopener noreferrer",
                            onclick: move |e| e.stop_propagation(),
                            "{t.search_source_page()}"
                        }
                    }
                }

                // Expand/collapse chevron
                svg {
                    class: "w-4 h-4 mt-1 transition-transform duration-200 shrink-0",
                    class: if *is_expanded.read() {
                        "rotate-90 text-beet-text-secondary"
                    } else {
                        "text-beet-text-tertiary"
                    },
                    fill: "none",
                    stroke: "currentColor",
                    stroke_width: "2",
                    view_box: "0 0 24 24",
                    path {
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        d: "M8.25 4.5l7.5 7.5-7.5 7.5",
                    }
                }
            }

            // Track list and Select All only visible when expanded
            if *is_expanded.read() {
                div { class: "flex items-center justify-between gap-2 mt-3 mb-2 pt-2.5 border-t border-beet-border-subtle",
                    button {
                        r#type: "button",
                        class: "inline-flex items-center min-h-[36px] py-1.5 px-3 tabular-nums-mono uppercase text-[10px] whitespace-nowrap tracking-wider font-semibold border border-beet-leaf/30 text-beet-leaf-text hover:bg-beet-leaf-solid hover:text-beet-leaf-ink transition-colors cursor-pointer rounded-[8px]",
                        onclick: move |_| props.on_album_select_all.call(album.clone()),
                        "{t.modal_select_all()}"
                    }
                    if group_selected_count > 0 {
                        span { class: "text-[11px] tabular-nums-mono text-beet-leaf-text",
                            "{t.playlists_selected_of_total(group_selected_count, props.album.items.len())}"
                        }
                    }
                }
                ul { class: "space-y-1",
                    for track in props.album.items {
                        TrackItem {
                            is_selected: props.selected_tracks.read().contains(&track_selection_key(&track)),
                            track,
                            on_toggle: props.on_track_toggle,
                        }
                    }
                }
            }
        }
    }
}

/// The groups, best first, each with the backend it came from (`backends`, one per group), and
/// "Lossy, from {name}" before the first group of a backend that delivers lossy files only
/// when all lossy groups form a contiguous tail section.
#[component]
fn GroupList(
    groups: Vec<DownloadableGroup>,
    backends: Vec<Option<&'static BackendMeta>>,
    selected_tracks: Signal<HashSet<String>>,
    on_album_select_all: EventHandler<DownloadableGroup>,
    on_track_toggle: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let first_lossy = backends.iter().position(|b| is_lossy(*b));
    let tail_is_all_lossy =
        first_lossy.is_some_and(|idx| backends[idx..].iter().all(|b| is_lossy(*b)));
    let lossy_header_meta = if tail_is_all_lossy {
        first_lossy.and_then(|idx| backends.get(idx).copied().flatten())
    } else {
        None
    };

    let mut head: Vec<(usize, DownloadableGroup, Option<&'static BackendMeta>)> = groups
        .into_iter()
        .zip(backends)
        .enumerate()
        .map(|(idx, (album, backend))| (idx, album, backend))
        .collect();
    let split_at = if lossy_header_meta.is_some() {
        first_lossy.unwrap_or(head.len())
    } else {
        head.len()
    };
    let tail = head.split_off(split_at);

    rsx! {
        for (idx, album, backend) in head {
            {
                let backend_key = backend
                    .map(|m| m.id)
                    .or_else(|| group_backend_id(&album))
                    .unwrap_or("unknown");
                rsx! {
                    AlbumResultItem {
                        key: "{backend_key}-{album.group_id}-{album.source}",
                        backend,
                        album,
                        selected_tracks,
                        on_album_select_all,
                        on_track_toggle,
                        is_best: idx == 0,
                        starts_expanded: idx == 0,
                    }
                }
            }
        }
        if let Some(meta) = lossy_header_meta {
            h4 { class: "pt-2 text-[13px] tabular-nums-mono font-semibold text-beet-gold",
                "{t.search_lossy_from(meta.name)}"
            }
        }
        for (idx, album, backend) in tail {
            {
                let backend_key = backend
                    .map(|m| m.id)
                    .or_else(|| group_backend_id(&album))
                    .unwrap_or("unknown");
                rsx! {
                    AlbumResultItem {
                        key: "{backend_key}-{album.group_id}-{album.source}",
                        backend,
                        album,
                        selected_tracks,
                        on_album_select_all,
                        on_track_toggle,
                        is_best: idx == 0,
                        starts_expanded: idx == 0,
                    }
                }
            }
        }
    }
}

/// Builds the list of backend filter entries (id, display name, group count, live state)
/// from explicit `backend_statuses` when present, or inferred from `results`.
fn backend_filter_entries(
    results: &[DownloadableGroup],
    statuses: &[BackendSearchStatus],
) -> Vec<(String, String, usize, BackendPollState)> {
    if !statuses.is_empty() {
        return statuses
            .iter()
            .map(|st| {
                let count = results
                    .iter()
                    .filter(|g| group_backend_id(g) == Some(st.id.as_str()))
                    .count();
                (st.id.clone(), st.name.clone(), count, st.state)
            })
            .collect();
    }

    let mut entries: Vec<(String, String, usize, BackendPollState)> = Vec::new();
    for group in results {
        let Some(id) = group_backend_id(group) else {
            continue;
        };
        if let Some(entry) = entries.iter_mut().find(|(eid, _, _, _)| eid == id) {
            entry.2 += 1;
        } else {
            entries.push((
                id.to_string(),
                shared::backends::name(id).to_string(),
                1,
                BackendPollState::Done,
            ));
        }
    }
    entries
}

/// Main component responsible for displaying multi-backend manual download options.
#[component]
pub fn DownloadResults(props: Props) -> Element {
    let t = use_i18n();
    let mut selected_tracks = use_signal(HashSet::<String>::new);
    let mut active_backend_filter = use_signal(|| None::<String>);
    let mut active_sort = use_signal(SourceSort::default);
    let results = props.results.clone();
    let mut has_folder = use_signal(|| true);
    let mut folder_checked = use_signal(|| false);
    let mut is_downloading = props.is_downloading;
    let auth = try_use_context::<Auth>();

    use_future(move || async move {
        if let Some(auth) = auth {
            if let Ok(folder) = auth.call(api::get_user_folder()).await {
                has_folder.set(folder.is_some());
            }
        }
        folder_checked.set(true);
    });

    let deselect_signal = props.deselect_keys;
    use_effect(move || {
        let Some(mut keys_sig) = deselect_signal else {
            return;
        };
        let keys_to_remove = keys_sig.read().clone();
        if !keys_to_remove.is_empty() {
            {
                let mut selected = selected_tracks.write();
                apply_deselected_keys(&mut selected, &keys_to_remove);
            }
            keys_sig.write().clear();
        }
    });

    let handle_album_select_all = move |group: DownloadableGroup| {
        let mut selected = selected_tracks.write();
        let all_selected = group
            .items
            .iter()
            .all(|t| selected.contains(&track_selection_key(t)));

        if all_selected {
            for item in &group.items {
                selected.remove(&track_selection_key(item));
            }
        } else {
            for item in &group.items {
                selected.insert(track_selection_key(item));
            }
        }
    };

    let handle_track_toggle = move |filename: String| {
        info!("Toggle track selection: {}", filename);
        let mut selected = selected_tracks.write();
        if selected.contains(&filename) {
            selected.remove(&filename);
        } else {
            selected.insert(filename);
        }
    };

    let handle_download = move |_| {
        // Prevent double-clicks by checking if already downloading
        if *is_downloading.read() {
            info!("Download already in progress, ignoring click");
            return;
        }

        let selected_ids = selected_tracks.read();

        let items_to_download: Vec<DownloadableItem> = props
            .results
            .iter()
            .flat_map(|group| group.items.iter())
            .filter(|item| selected_ids.contains(&track_selection_key(item)))
            .cloned()
            .collect();

        drop(selected_ids);

        if items_to_download.is_empty() {
            return;
        }

        // Set downloading state immediately to prevent double-clicks
        is_downloading.set(true);

        props.on_download.call(items_to_download);
    };

    let filter_entries = backend_filter_entries(&results, &props.backend_statuses);
    let show_backend_filters = filter_entries.len() > 1;
    let active_filter = active_backend_filter().filter(|bid| {
        show_backend_filters && filter_entries.iter().any(|(id, ..)| id == bid)
    });
    let current_sort = active_sort();

    let mut visible_results: Vec<DownloadableGroup> = match active_filter.as_deref() {
        Some(bid) => results
            .iter()
            .filter(|g| group_backend_id(g) == Some(bid))
            .cloned()
            .collect(),
        None => results.clone(),
    };
    sort_groups_by(&mut visible_results, current_sort);

    let warnings: Vec<(&str, &str)> = props
        .backend_statuses
        .iter()
        .filter_map(|st| st.warning.as_deref().map(|w| (st.name.as_str(), w)))
        .collect();

    let (selected_count, selected_backend_count) = {
        let selected_ids = selected_tracks.read();
        let selected_items: Vec<DownloadableItem> = results
            .iter()
            .flat_map(|g| g.items.iter())
            .filter(|i| selected_ids.contains(&track_selection_key(i)))
            .cloned()
            .collect();
        let total = selected_items.len();
        let backends = partition_items_by_backend(selected_items).len();
        (total, backends)
    };
    let inline_error = props
        .error_message
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let container_width = if props.embedded {
        "w-full"
    } else {
        "w-full max-w-3xl mx-auto"
    };
    let all_filter_label = if props.embedded {
        t.search_all_results_n(results.len())
    } else {
        t.search_all_sources_n(results.len())
    };
    let footer_note = props
        .footer_note
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    rsx! {
        div { class: "bg-beet-surface border border-beet-border-subtle text-beet-text-primary p-4 sm:p-6 rounded-[16px] {container_width} font-display relative space-y-5",
            // Header (omitted when embedded in-flow inside Direct search mode)
            if !props.embedded {
                div { class: "relative flex items-center justify-center min-h-[40px]",
                    button {
                        r#type: "button",
                        class: "absolute left-0 top-1/2 -translate-y-1/2 min-w-[40px] min-h-[40px] w-[40px] h-[40px] inline-flex items-center justify-center rounded-full hover:bg-beet-surface-high text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer",
                        aria_label: t.modal_back(),
                        onclick: move |_| props.on_back.call(()),
                        svg {
                            class: "w-5 h-5",
                            fill: "none",
                            stroke: "currentColor",
                            view_box: "0 0 24 24",
                            path {
                                stroke_linecap: "round",
                                stroke_linejoin: "round",
                                stroke_width: "2",
                                d: "M15 19l-7-7 7-7",
                            }
                        }
                    }
                    h3 { class: "text-[20px] font-bold text-center text-beet-text-primary",
                        "{t.search_download_options()}"
                    }
                }
            }

            // Dynamic Backend Filter Pills (when >1 backend is enabled/present)
            if show_backend_filters {
                div { class: "flex flex-wrap items-center gap-2",
                    {
                        let all_active = active_filter.is_none();
                        let all_cls = if all_active {
                            "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text"
                        } else {
                            "bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary"
                        };
                        rsx! {
                            button {
                                r#type: "button",
                                class: "inline-flex items-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] font-medium transition-colors cursor-pointer {all_cls}",
                                onclick: move |_| active_backend_filter.set(None),
                                "{all_filter_label}"
                            }
                        }
                    }
                    for (bid, name, count, state) in filter_entries.iter() {
                        {
                            let bid_click = bid.clone();
                            let is_active = active_filter.as_deref() == Some(bid.as_str());
                            let pill_cls = if is_active {
                                "bg-beet-accent-surface border-beet-accent/40 text-beet-accent-text"
                            } else {
                                "bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary"
                            };
                            rsx! {
                                button {
                                    key: "backend-filter-{bid}",
                                    r#type: "button",
                                    class: "inline-flex items-center gap-1.5 min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] font-medium transition-colors cursor-pointer {pill_cls}",
                                    onclick: move |_| active_backend_filter.set(Some(bid_click.clone())),
                                    if *state == BackendPollState::Searching {
                                        span {
                                            class: "size-2.5 rounded-full border-[1.5px] border-beet-border-default border-t-beet-leaf-text animate-spin shrink-0",
                                            aria_hidden: "true",
                                        }
                                    } else if *state == BackendPollState::Failed {
                                        span {
                                            class: "size-1.5 rounded-full bg-beet-gold shrink-0",
                                            aria_hidden: "true",
                                        }
                                    }
                                    span { "{name} ({count})" }
                                }
                            }
                        }
                    }
                }
            }

            // Sort selector pills
            if !results.is_empty() {
                div {
                    class: "flex flex-wrap items-center gap-2",
                    role: "group",
                    aria_label: t.search_sort_sources_aria(),
                    span { class: "text-[11px] tabular-nums-mono uppercase tracking-wider text-beet-text-tertiary mr-1",
                        "{t.search_sort_label()}"
                    }
                    for mode in SourceSort::ALL {
                        {
                            let is_active = current_sort == mode;
                            let pill_cls = if is_active {
                                "bg-beet-leaf-surface border-beet-leaf/40 text-beet-leaf-text"
                            } else {
                                "bg-beet-surface-low border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:border-beet-border-default"
                            };
                            rsx! {
                                button {
                                    key: "sort-{mode.label()}",
                                    r#type: "button",
                                    aria_pressed: if is_active { "true" } else { "false" },
                                    class: "inline-flex items-center min-h-[36px] py-1.5 px-3 rounded-full border text-[12px] font-medium transition-colors cursor-pointer {pill_cls}",
                                    onclick: move |_| active_sort.set(mode),
                                    "{mode.label_localized(t)}"
                                }
                            }
                        }
                    }
                }
            }

            // Non-fatal per-backend warning pills
            if !warnings.is_empty() {
                div { class: "space-y-1.5",
                    for (name, msg) in warnings {
                        div {
                            key: "warn-{name}",
                            class: "rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 px-3 py-2 text-[12px] text-beet-gold",
                            span { class: "font-semibold", "{name}: " }
                            span { "{msg}" }
                        }
                    }
                }
            }

            // Warning when the user has not configured their personal library folder yet
            if folder_checked() && !has_folder() {
                div { class: "rounded-[10px] bg-beet-gold-surface border border-beet-gold/30 px-3 py-2 text-[12px] text-beet-gold",
                    "{t.search_no_folder_download()}"
                }
            }

            // Live search status & candidate groups
            div { class: "space-y-3",
                if props.is_searching {
                    div { class: "relative overflow-hidden flex flex-col items-center justify-center p-4 bg-beet-surface-low border border-beet-border-subtle rounded-[12px] gap-2",
                        div { class: "size-6 animate-spin rounded-full border-2 border-beet-border-default border-t-beet-leaf-text" }
                        p { class: "text-[13px] text-beet-text-secondary text-center",
                            "{t.search_searching_sources()}"
                        }
                        span {
                            class: "beet-seam-light absolute inset-x-0 bottom-0",
                            aria_hidden: "true",
                        }
                    }
                } else if visible_results.is_empty() {
                    div { class: "text-center text-beet-text-tertiary py-8 text-[13px]",
                        p { "{t.search_no_results_found()}" }
                        if let Some(note) = &props.unanswered_note {
                            p { class: "text-[12px] mt-2 tabular-nums-mono", "{note}" }
                        }
                    }
                }
                GroupList {
                    backends: visible_results.iter().map(backend_of).collect::<Vec<_>>(),
                    groups: visible_results,
                    selected_tracks,
                    on_album_select_all: handle_album_select_all,
                    on_track_toggle: handle_track_toggle,
                }
            }

            // Inline error message shown next to action bar so selection stays visible
            if let Some(err) = inline_error {
                p {
                    role: "alert",
                    class: "rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 px-3.5 py-2.5 text-[12px] text-beet-crimson-text",
                    "{err}"
                }
            }

            // Sticky Studio "Start download" button (respects right drawer width & mobile bottom chrome)
            div { class: "sticky bottom-4 z-30 flex flex-wrap items-center justify-between gap-3 pointer-events-none pt-3",
                if let Some(note) = footer_note {
                    p { class: "pointer-events-auto text-[12px] text-beet-text-tertiary leading-snug max-w-xl",
                        "{note}"
                    }
                } else {
                    div {}
                }
                div { class: "flex items-center gap-2.5 ml-auto",
                    if selected_backend_count > 1 {
                        span { class: "pointer-events-auto text-[11px] tabular-nums-mono font-medium px-2.5 py-1 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-secondary shadow",
                            "{t.search_n_sources(selected_backend_count as u64)}"
                        }
                    }
                    button {
                        r#type: "button",
                        class: "pointer-events-auto inline-flex items-center justify-center gap-2 min-h-[44px] h-12 px-5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink font-semibold text-[14px] shadow-lg hover:brightness-105 transition-[color,background-color,border-color,filter] disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer",
                        aria_label: t.search_start_download(),
                        disabled: selected_count == 0 || !has_folder() || *is_downloading.read(),
                        onclick: handle_download,
                        if *is_downloading.read() {
                            div { class: "animate-spin rounded-full h-5 w-5 border-2 border-beet-leaf-ink/30 border-t-beet-leaf-ink" }
                            span { "{t.care_starting()}" }
                        } else {
                            svg {
                                class: "w-5 h-5",
                                fill: "none",
                                stroke: "currentColor",
                                view_box: "0 0 24 24",
                                path {
                                    stroke_linecap: "round",
                                    stroke_linejoin: "round",
                                    stroke_width: "2",
                                    d: "M4 16v1a3 3 0 003 3h10a3 3 0 003-3v-1m-4-4l-4 4m0 0l-4-4m4 4V4",
                                }
                            }
                            if selected_count > 0 {
                                span { "{t.search_download_n(selected_count)}" }
                            } else {
                                span { "{t.search_start_download()}" }
                            }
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
    use shared::backends::{Switch, ARCHIVE, SLSKD};
    use shared::download::FileFacts;

    static GD: BackendMeta = BackendMeta {
        id: "gdstudio",
        name: "NetEase (GD Studio)",
        service: "GD Studio",
        switch: Switch::AdminToggle,
        attribution: Some("NetEase via GD音乐台 (music.gdstudio.xyz)"),
        ..SLSKD
    };
    static YOUTUBE: BackendMeta = BackendMeta {
        id: "ytdlp",
        name: "YouTube Music",
        service: "YouTube",
        delivery: Delivery::LossyOnly,
        switch: Switch::AdminToggle,
        ..SLSKD
    };

    fn item(backend: &str, facts: FileFacts) -> DownloadableItem {
        DownloadableItem {
            id: "07 - Wake Up.flac".into(),
            backend: backend.into(),
            source: "peer".into(),
            title: "Wake Up".into(),
            artist: "Kowloon".into(),
            album: "Come Over".into(),
            size: None,
            duration: None,
            quality: facts.extension.clone().unwrap_or_default(),
            quality_score: 1.0,
            backend_data: None,
            match_score: 0.9,
            below_floor: false,
            facts,
        }
    }

    fn facts(ext: &str) -> FileFacts {
        FileFacts {
            extension: Some(ext.into()),
            ..FileFacts::default()
        }
    }

    fn estimated(ext: &str, kbps: u64) -> FileFacts {
        let mut facts = facts(ext);
        facts
            .backend_facts
            .insert("estimated_kbps".into(), kbps.into());
        facts
    }

    #[test]
    fn the_badge_reads_the_files_facts() {
        let label = |facts| quality_label(&item("slskd", facts)).0;
        for (facts, wanted) in [
            (
                FileFacts {
                    bitrate_kbps: Some(320),
                    ..facts("mp3")
                },
                "320k",
            ),
            (
                FileFacts {
                    bitrate_kbps: Some(224),
                    ..facts("mp3")
                },
                "192k",
            ),
            (
                FileFacts {
                    bitrate_kbps: Some(128),
                    ..facts("mp3")
                },
                "128k",
            ),
            (facts("mp3"), "MP3"),
            (
                FileFacts {
                    bit_depth: Some(16),
                    sample_rate_hz: Some(44_100),
                    ..facts("flac")
                },
                "FLAC 16/44.1",
            ),
            (
                FileFacts {
                    sample_rate_hz: Some(48_000),
                    ..facts("wav")
                },
                "WAV 48",
            ),
            (facts("flac"), "FLAC"),
            (facts("m4a"), "M4A"),
            (estimated("mp3", 160), "~160k"),
            (estimated("opus", 130), "OPUS ~130k"),
            (
                FileFacts {
                    bitrate_kbps: Some(256),
                    ..estimated("mp3", 160)
                },
                "256k",
            ),
        ] {
            assert_eq!(label(facts.clone()), wanted, "{facts:?}");
        }
    }

    fn group(backend: &str, url: Option<&str>) -> DownloadableGroup {
        group_scored(backend, url, 0.9)
    }

    fn group_scored(backend: &str, url: Option<&str>, score: f64) -> DownloadableGroup {
        let mut facts = facts("flac");
        if let Some(url) = url {
            facts.backend_facts.insert("item_url".into(), url.into());
        }
        DownloadableGroup {
            source: format!("{backend}-source"),
            group_id: format!("{backend}/group-{score}"),
            title: format!("Come Over from {backend}"),
            artist: Some("Kowloon".into()),
            item_count: 1,
            expected_count: None,
            total_size: 1,
            items: vec![item(backend, facts)],
            quality: "flac".into(),
            score,
        }
    }

    fn render(
        groups: Vec<DownloadableGroup>,
        backends: Vec<Option<&'static BackendMeta>>,
    ) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(groups, backends): (Vec<DownloadableGroup>, Vec<Option<&'static BackendMeta>>)| {
                let selected_tracks = use_signal(HashSet::new);
                rsx! {
                    GroupList {
                        groups,
                        backends,
                        selected_tracks,
                        on_album_select_all: |_| {},
                        on_track_toggle: |_| {},
                    }
                }
            },
            (groups, backends),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn every_known_backend_shows_its_badge_and_source_page_when_https() {
        let html = render(
            vec![
                group("slskd", None),
                group("gdstudio", Some("https://music.163.com/song?id=1")),
                group("other", Some("http://example.invalid/item")),
            ],
            vec![Some(&SLSKD), Some(&GD), None],
        );
        assert!(html.contains(">Soulseek</span>"), "{html}");
        assert!(html.contains(">NetEase (GD Studio)</span>"), "{html}");
        assert!(
            html.contains(">NetEase via GD音乐台 (music.gdstudio.xyz)</p>"),
            "{html}"
        );
        assert!(
            html.contains("href=\"https://music.163.com/song?id=1\""),
            "{html}"
        );
        assert!(!html.contains("example.invalid"), "{html}");
        assert_eq!(html.matches("Source page").count(), 1, "{html}");
        assert!(!html.contains("Lossy"), "{html}");
    }

    #[test]
    fn lossy_groups_carry_the_chip_after_one_heading() {
        let html = render(
            vec![
                group("slskd", None),
                group("ytdlp", None),
                group("ytdlp", None),
            ],
            vec![Some(&SLSKD), Some(&YOUTUBE), Some(&YOUTUBE)],
        );
        assert_eq!(
            html.matches("Lossy, from YouTube Music").count(),
            1,
            "{html}"
        );
        assert_eq!(html.matches("LOSSY · YOUTUBE MUSIC").count(), 2, "{html}");
        let heading = html.find("Lossy, from YouTube Music").unwrap();
        assert!(html.find("Come Over from slskd").unwrap() < heading);
        assert!(heading < html.find("Come Over from ytdlp").unwrap());
    }

    #[test]
    fn sort_merged_groups_places_as_found_before_lossy_by_score_desc() {
        let mut groups = vec![
            group_scored("ytdlp", None, 0.99),
            group_scored("archive", None, 0.72),
            group_scored("slskd", None, 0.91),
            group_scored("ytdlp", None, 0.65),
        ];
        sort_merged_groups(&mut groups);
        let order: Vec<(&str, f64)> = groups
            .iter()
            .map(|g| (group_backend_id(g).unwrap_or(""), g.score))
            .collect();
        assert_eq!(
            order,
            vec![
                ("slskd", 0.91),
                ("archive", 0.72),
                ("ytdlp", 0.99),
                ("ytdlp", 0.65),
            ]
        );
    }

    #[test]
    fn backend_filter_entries_preserve_status_order_and_counts() {
        let groups = vec![
            group_scored("slskd", None, 0.9),
            group_scored("archive", None, 0.8),
            group_scored("archive", None, 0.7),
        ];
        let statuses = vec![
            BackendSearchStatus {
                id: SLSKD.id.into(),
                name: SLSKD.name.into(),
                delivery: SLSKD.delivery,
                state: BackendPollState::Searching,
                group_count: 1,
                warning: None,
            },
            BackendSearchStatus {
                id: ARCHIVE.id.into(),
                name: ARCHIVE.name.into(),
                delivery: ARCHIVE.delivery,
                state: BackendPollState::Done,
                group_count: 2,
                warning: None,
            },
        ];
        let entries = backend_filter_entries(&groups, &statuses);
        assert_eq!(
            entries,
            vec![
                (
                    "slskd".to_string(),
                    "Soulseek".to_string(),
                    1,
                    BackendPollState::Searching
                ),
                (
                    "archive".to_string(),
                    "Internet Archive".to_string(),
                    2,
                    BackendPollState::Done
                ),
            ]
        );
    }

    #[test]
    fn formatting_helpers_handle_size_speed_duration_and_coverage() {
        assert_eq!(format_bytes(0), None);
        assert_eq!(format_bytes(512), Some("512 B".into()));
        assert_eq!(format_bytes(180 * 1024), Some("180 KB".into()));
        assert_eq!(format_bytes(42_500_000), Some("40.5 MB".into()));
        assert_eq!(format_bytes(342 * 1024 * 1024), Some("342 MB".into()));
        assert_eq!(format_bytes(1_331_439_862), Some("1.24 GB".into()));

        assert_eq!(format_upload_speed(0), None);
        assert_eq!(format_upload_speed(750), Some("750 B/s".into()));
        assert_eq!(format_upload_speed(180 * 1024), Some("180 KB/s".into()));
        assert_eq!(
            format_upload_speed((4.2 * 1_048_576.0) as u64),
            Some("4.2 MB/s".into())
        );

        assert_eq!(format_duration(0), None);
        assert_eq!(format_duration(263), Some("04:23".into()));
        assert_eq!(format_duration(65), Some("01:05".into()));
        assert_eq!(format_duration(3661), Some("1:01:01".into()));

        assert_eq!(
            track_coverage_badge(16, Some(16)),
            Some(CoverageBadge::Complete("16/16 tracks".into()))
        );
        assert_eq!(
            track_coverage_badge(18, Some(16)),
            Some(CoverageBadge::Complete("18/16 tracks".into()))
        );
        assert_eq!(
            track_coverage_badge(4, Some(16)),
            Some(CoverageBadge::Incomplete("4/16 tracks · Incomplete".into()))
        );
        assert_eq!(
            track_coverage_badge(12, None),
            Some(CoverageBadge::CountOnly("12 tracks".into()))
        );
        assert_eq!(track_coverage_badge(1, Some(1)), None);
        assert_eq!(track_coverage_badge(1, None), None);
    }

    #[test]
    fn remote_filename_and_peer_name_extract_meaningful_labels() {
        let mut slsk_track = item("slskd", facts("flac"));
        slsk_track.id = r"@@vinyl_ripper\Music\Kowloon\Come Over\CD2\01 - Wake Up (Live).flac".into();
        assert_eq!(
            display_remote_filename(&slsk_track),
            Some("CD2/01 - Wake Up (Live).flac".into())
        );

        slsk_track.id = "/Music/Kowloon/Come Over/07 - Wake Up (Vinyl Rip).flac".into();
        assert_eq!(
            display_remote_filename(&slsk_track),
            Some("07 - Wake Up (Vinyl Rip).flac".into())
        );

        slsk_track.id = "   ".into();
        assert_eq!(display_remote_filename(&slsk_track), None);

        let mut dc_group = group("airdcpp", None);
        dc_group.source = "CID123@adc://hub.example:1511".into();
        dc_group.items[0]
            .facts
            .backend_facts
            .insert("nick".into(), "dc_audiophile".into());
        dc_group.items[0]
            .facts
            .backend_facts
            .insert("hub_name".into(), "FLAC Lounge".into());
        assert_eq!(
            display_peer_name(&dc_group),
            Some("dc_audiophile · FLAC Lounge".into())
        );

        let slsk_group = group("slskd", None);
        assert_eq!(display_peer_name(&slsk_group), Some("slskd-source".into()));
    }

    #[allow(clippy::too_many_arguments)]
    fn peer_group(
        id: &str,
        backend: &str,
        quality: &str,
        score: f64,
        item_count: usize,
        speed: Option<u64>,
        free_slot: Option<bool>,
        queue: Option<u64>,
    ) -> DownloadableGroup {
        let mut f = facts(quality);
        f.source_upload_speed = speed;
        f.source_has_free_slot = free_slot;
        f.source_queue_length = queue;
        let mut g = DownloadableGroup {
            source: format!("peer-{id}"),
            group_id: id.into(),
            title: format!("Album {id}"),
            artist: Some("Artist".into()),
            item_count,
            expected_count: Some(16),
            total_size: (item_count as u64) * 25 * 1024 * 1024,
            items: vec![item(backend, f)],
            quality: quality.into(),
            score,
        };
        g.items[0].source = g.source.clone();
        g
    }

    #[test]
    fn sort_groups_by_orders_all_five_modes_correctly() {
        let fast_mp3 = peer_group(
            "fast_mp3",
            "slskd",
            "mp3",
            0.80,
            16,
            Some(8_000_000),
            Some(true),
            Some(0),
        );
        let slow_queued_flac = peer_group(
            "slow_queued_flac",
            "slskd",
            "flac",
            0.92,
            16,
            Some(50_000),
            Some(false),
            Some(500),
        );
        let incomplete_fast_flac = peer_group(
            "incomplete_fast_flac",
            "slskd",
            "flac",
            0.60,
            4,
            Some(4_500_000),
            Some(true),
            Some(0),
        );
        let medium_open_flac = peer_group(
            "medium_open_flac",
            "slskd",
            "flac",
            0.95,
            14,
            Some(2_200_000),
            Some(true),
            Some(1),
        );

        fn ids(groups: &[DownloadableGroup]) -> Vec<&str> {
            groups.iter().map(|g| g.group_id.as_str()).collect()
        }

        let mut g = vec![
            fast_mp3.clone(),
            slow_queued_flac.clone(),
            incomplete_fast_flac.clone(),
            medium_open_flac.clone(),
        ];
        sort_groups_by(&mut g, SourceSort::BestMatch);
        assert_eq!(
            ids(&g),
            vec![
                "medium_open_flac",
                "slow_queued_flac",
                "fast_mp3",
                "incomplete_fast_flac"
            ]
        );

        sort_groups_by(&mut g, SourceSort::Fastest);
        assert_eq!(
            ids(&g),
            vec![
                "fast_mp3",
                "incomplete_fast_flac",
                "medium_open_flac",
                "slow_queued_flac"
            ]
        );

        sort_groups_by(&mut g, SourceSort::MostTracks);
        assert_eq!(
            ids(&g),
            vec![
                "slow_queued_flac",
                "fast_mp3",
                "medium_open_flac",
                "incomplete_fast_flac"
            ]
        );

        sort_groups_by(&mut g, SourceSort::FreeSlot);
        assert_eq!(
            ids(&g),
            vec![
                "fast_mp3",
                "incomplete_fast_flac",
                "medium_open_flac",
                "slow_queued_flac"
            ]
        );

        sort_groups_by(&mut g, SourceSort::Lossless);
        assert_eq!(
            ids(&g),
            vec![
                "medium_open_flac",
                "slow_queued_flac",
                "incomplete_fast_flac",
                "fast_mp3"
            ]
        );
    }

    #[test]
    fn lossless_sort_puts_mixed_folders_after_all_lossless_ones() {
        let peer = |id: &str, extensions: &[&str], score: f64| {
            let mut group = group_scored("slskd", None, score);
            group.group_id = id.into();
            group.items = extensions
                .iter()
                .map(|ext| item("slskd", facts(ext)))
                .collect();
            group.item_count = extensions.len();
            group.quality = extensions[0].into();
            group
        };
        let mut groups = vec![
            peer("mp3", &["mp3", "mp3", "mp3"], 0.99),
            peer("mixed", &["flac", "mp3", "flac"], 0.98),
            peer("flac", &["flac", "flac", "flac"], 0.60),
        ];

        sort_groups_by(&mut groups, SourceSort::Lossless);
        let ids: Vec<&str> = groups.iter().map(|g| g.group_id.as_str()).collect();
        assert_eq!(ids, ["flac", "mixed", "mp3"]);

        let labels: Vec<String> = groups.iter().map(|g| g.format_label()).collect();
        assert_eq!(labels, ["flac", "flac + mp3", "mp3"]);
    }

    #[test]
    fn partition_items_by_backend_splits_mixed_selections_preserving_order() {
        let mut s1 = item("slskd", facts("flac"));
        s1.id = "01.flac".into();
        let mut g1 = item("gdstudio", facts("flac"));
        g1.id = "09.flac".into();
        let mut s2 = item("slskd", facts("flac"));
        s2.id = "02.flac".into();
        let mut dc1 = item("airdcpp", facts("flac"));
        dc1.id = "10.flac".into();
        let mut g2 = item("gdstudio", facts("flac"));
        g2.id = "11.flac".into();

        let buckets = partition_items_by_backend(vec![s1, g1, s2, dc1, g2]);
        let summary: Vec<(&str, Vec<&str>)> = buckets
            .iter()
            .map(|(b, items)| (b.as_str(), items.iter().map(|i| i.id.as_str()).collect()))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("slskd", vec!["01.flac", "02.flac"]),
                ("gdstudio", vec!["09.flac", "11.flac"]),
                ("airdcpp", vec!["10.flac"]),
            ]
        );
        assert!(partition_items_by_backend(vec![]).is_empty());
    }

    #[test]
    fn download_results_renders_coverage_peer_health_filenames_durations_and_sort_pills() {
        let mut complete_facts = FileFacts {
            extension: Some("flac".into()),
            bit_depth: Some(16),
            sample_rate_hz: Some(44_100),
            source_upload_speed: Some((4.2 * 1_048_576.0) as u64),
            source_has_free_slot: Some(true),
            source_queue_length: Some(0),
            ..FileFacts::default()
        };
        complete_facts.bitrate_kbps = Some(980);
        let mut t1 = item("slskd", complete_facts);
        t1.id = r"@@hi_res_peer\Music\Come Over\CD1\01 - Wake Up (Studio).flac".into();
        t1.title = "Wake Up".into();
        t1.duration = Some(263);
        t1.size = Some(31_457_280);

        let complete_group = DownloadableGroup {
            source: "hi_res_peer".into(),
            group_id: "g-complete".into(),
            title: "Come Over".into(),
            artist: Some("Kowloon".into()),
            item_count: 16,
            expected_count: Some(16),
            total_size: 342 * 1024 * 1024,
            items: vec![t1],
            quality: "flac".into(),
            score: 0.96,
        };

        let incomplete_group = peer_group(
            "g-partial",
            "slskd",
            "flac",
            0.52,
            4,
            Some(180 * 1024),
            Some(false),
            Some(500),
        );

        let mut dom = VirtualDom::new_with_props(
            |(results, err): (Vec<DownloadableGroup>, Option<String>)| {
                let is_downloading = use_signal(|| false);
                rsx! {
                    DownloadResults {
                        results,
                        backend_statuses: vec![],
                        unanswered_note: None,
                        error_message: err,
                        is_searching: false,
                        is_downloading,
                        on_download: |_| {},
                        on_back: |_| {},
                    }
                }
            },
            (
                vec![complete_group, incomplete_group],
                Some("Soulseek rejected transfer".into()),
            ),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        // Sort pills include "Recommended" plus the top candidate's "Best match" badge.
        for label in ["Recommended", "Fastest", "Most Tracks", "Free Slot", "Lossless"] {
            assert!(html.contains(label), "missing sort pill {label}: {html}");
        }
        assert_eq!(
            html.matches("Best match").count(),
            1,
            "expected exactly one 'Best match' top candidate badge: {html}"
        );
        // Coverage pills (complete + incomplete)
        assert!(html.contains("16/16 tracks"), "{html}");
        assert!(html.contains("4/16 tracks · Incomplete"), "{html}");
        // Peer health & size
        assert!(html.contains("342 MB"), "{html}");
        assert!(html.contains("4.2 MB/s"), "{html}");
        assert!(html.contains("Free slot"), "{html}");
        assert!(html.contains("hi_res_peer"), "{html}");
        assert!(html.contains("Queue: 500"), "{html}");
        assert!(html.contains("180 KB/s"), "{html}");
        // Expanded track row: remote filename + MM:SS duration + file size
        assert!(html.contains("CD1/01 - Wake Up (Studio).flac"), "{html}");
        assert!(html.contains("04:23"), "{html}");
        assert!(html.contains("30.0 MB"), "{html}");
        // Inline error alert inside a <p> element
        assert!(
            html.contains("<p role=\"alert\""),
            "inline error must render inside a <p role=\"alert\"> element: {html}"
        );
        assert!(html.contains("Soulseek rejected transfer"), "{html}");
    }

    #[test]
    fn inline_error_renders_inside_p_element_for_e2e_selector() {
        let broken = "No metadata source plugin loaded";
        let mut dom = VirtualDom::new_with_props(
            |err: Option<String>| {
                let is_downloading = use_signal(|| false);
                rsx! {
                    DownloadResults {
                        results: vec![group("slskd", None)],
                        backend_statuses: vec![],
                        unanswered_note: None,
                        error_message: err,
                        is_searching: false,
                        is_downloading,
                        on_download: |_| {},
                        on_back: |_| {},
                    }
                }
            },
            Some(format!("Soulseek: {broken}")),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);

        let p_start = html
            .find("<p role=\"alert\"")
            .expect("expected <p role=\"alert\"> in rendered HTML");
        let p_end = html[p_start..]
            .find("</p>")
            .map(|rel| p_start + rel)
            .expect("expected closing </p> for alert");
        let p_fragment = &html[p_start..p_end];
        assert!(
            p_fragment.contains(broken),
            "expected error message inside <p role=\"alert\">, got: {p_fragment}"
        );
    }

    #[test]
    fn apply_deselected_keys_removes_only_succeeded_items_and_keeps_failed_selected() {
        let mut slsk_ok = item("slskd", facts("flac"));
        slsk_ok.id = "01 - Wake Up.flac".into();
        let mut slsk_fail = item("slskd", facts("flac"));
        slsk_fail.id = "02 - Come Over.flac".into();
        let mut gd_fail = item("gdstudio", facts("flac"));
        gd_fail.id = "track-99".into();

        let ok_key = track_selection_key(&slsk_ok);
        let slsk_fail_key = track_selection_key(&slsk_fail);
        let gd_fail_key = track_selection_key(&gd_fail);

        let mut selected: HashSet<String> = [
            ok_key.clone(),
            slsk_fail_key.clone(),
            gd_fail_key.clone(),
        ]
        .into_iter()
        .collect();

        let removed = apply_deselected_keys(&mut selected, std::slice::from_ref(&ok_key));
        assert_eq!(removed, 1);
        assert!(!selected.contains(&ok_key));
        assert!(selected.contains(&slsk_fail_key));
        assert!(selected.contains(&gd_fail_key));
    }

    #[test]
    fn group_list_distinguishes_same_group_id_and_source_across_backends() {
        let mut g1 = group("slskd", None);
        g1.group_id = "shared-album".into();
        g1.source = "mirror".into();
        let mut g2 = group("gdstudio", None);
        g2.group_id = "shared-album".into();
        g2.source = "mirror".into();

        let html = render(vec![g1, g2], vec![Some(&SLSKD), Some(&GD)]);
        assert!(html.contains(">Soulseek</span>"), "{html}");
        assert!(html.contains(">NetEase (GD Studio)</span>"), "{html}");
    }

    #[test]
    fn partial_failure_deselects_succeeded_tracks_and_retry_submits_only_failed() {
        use crate::components::simple::click;
        use std::cell::RefCell;
        use std::rc::Rc;

        let mut t1 = item("slskd", facts("flac"));
        t1.id = "01 - Wake Up.flac".into();
        t1.title = "Wake Up".into();
        let mut t2 = item("slskd", facts("flac"));
        t2.id = "02 - Come Over.flac".into();
        t2.title = "Come Over".into();
        let t1_key = track_selection_key(&t1);

        let g = DownloadableGroup {
            source: "peer_a".into(),
            group_id: "album-1".into(),
            title: "Come Over".into(),
            artist: Some("Kowloon".into()),
            item_count: 2,
            expected_count: Some(2),
            total_size: 60_000_000,
            items: vec![t1.clone(), t2.clone()],
            quality: "flac".into(),
            score: 0.95,
        };

        type SubmissionLog = Rc<RefCell<Vec<Vec<String>>>>;
        let submissions: SubmissionLog = Rc::new(RefCell::new(Vec::new()));
        let submissions_prop = submissions.clone();

        let mut dom = VirtualDom::new_with_props(
            |(results, succeeded_key, submissions): (
                Vec<DownloadableGroup>,
                String,
                SubmissionLog,
            )| {
                let mut is_downloading = use_signal(|| false);
                let mut deselect_keys = use_signal(Vec::<String>::new);
                let mut err_msg = use_signal(|| None::<String>);

                rsx! {
                    DownloadResults {
                        results,
                        backend_statuses: vec![],
                        unanswered_note: None,
                        error_message: err_msg(),
                        deselect_keys: Some(deselect_keys),
                        is_searching: false,
                        is_downloading,
                        on_download: move |items: Vec<DownloadableItem>| {
                            let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
                            let call_num = {
                                let mut log = submissions.borrow_mut();
                                log.push(ids);
                                log.len()
                            };
                            is_downloading.set(false);
                            if call_num == 1 {
                                // Simulate partial failure: track 1 enqueued, track 2 failed.
                                deselect_keys.set(vec![succeeded_key.clone()]);
                                err_msg.set(Some(
                                    "Queued 1 track, but failed on Soulseek: Peer rejected file"
                                        .into(),
                                ));
                            } else {
                                err_msg.set(None);
                            }
                        },
                        on_back: |_| {},
                    }
                }
            },
            (vec![g], t1_key, submissions_prop),
        );

        let edits = dom.rebuild_to_vec().edits;
        let clicks: Vec<dioxus::core::ElementId> = edits
            .iter()
            .filter_map(|edit| match edit {
                dioxus::core::Mutation::NewEventListener { name, id } if *name == "click" => {
                    Some(*id)
                }
                _ => None,
            })
            .collect();
        let dl_btn = edits
            .iter()
            .find_map(|edit| match edit {
                dioxus::core::Mutation::SetAttribute { name, id, .. } if *name == "disabled" => {
                    Some(*id)
                }
                _ => None,
            })
            .expect("expected disabled Start download button");

        let render_clean = |dom: &VirtualDom| dioxus_ssr::render(dom).replace("<!-- -->", "");

        // Click listeners in Dioxus template build order:
        // 0: Start download, 1: group header, 2: Select All, 3..=4: TrackItems, 5: Back, 6..=10: 5 sort pills
        assert_eq!(clicks.len(), 11, "unexpected click listeners: {clicks:?}");
        assert_eq!(dl_btn, clicks[0], "expected Start download at clicks[0]");

        // Click "Select All"
        click(&mut dom, clicks[2]);
        let after_select = render_clean(&dom);
        assert!(
            after_select.contains("Download (2)"),
            "expected both tracks selected: {after_select}"
        );

        // First submission: track 1 succeeds, track 2 fails -> track 1 must be unchecked automatically
        click(&mut dom, dl_btn);
        let after_partial = render_clean(&dom);
        assert!(
            after_partial.contains("Download (1)"),
            "expected succeeded track deselected, leaving only 1 failed track: {after_partial}"
        );
        assert!(
            after_partial.contains("<p role=\"alert\""),
            "expected <p role=\"alert\"> for partial error: {after_partial}"
        );
        assert!(
            after_partial.contains("Peer rejected file"),
            "expected partial failure alert: {after_partial}"
        );

        // Retry download: only the failed track must be submitted (no double-submission)
        click(&mut dom, dl_btn);
        let log = submissions.borrow();
        assert_eq!(log.len(), 2);
        assert_eq!(
            log[0],
            vec![
                "01 - Wake Up.flac".to_string(),
                "02 - Come Over.flac".to_string()
            ]
        );
        assert_eq!(log[1], vec!["02 - Come Over.flac".to_string()]);
    }

    #[test]
    fn embedded_mode_omits_header_uses_all_results_and_renders_footer_note() {
        let slsk_item = item("slskd", facts("flac"));
        let mut dc_item = item("airdcpp", facts("flac"));
        dc_item.source = "dc-peer".into();
        let groups = vec![
            DownloadableGroup {
                source: "slsk-peer".into(),
                group_id: "g1".into(),
                title: "77 Live [FLAC]".into(),
                artist: None,
                item_count: 1,
                expected_count: None,
                total_size: 40_000_000,
                items: vec![slsk_item],
                quality: "FLAC".into(),
                score: 0.9,
            },
            DownloadableGroup {
                source: "dc-peer".into(),
                group_id: "g2".into(),
                title: "77 Live (DC) [FLAC]".into(),
                artist: None,
                item_count: 1,
                expected_count: None,
                total_size: 42_000_000,
                items: vec![dc_item],
                quality: "FLAC".into(),
                score: 0.95,
            },
        ];

        let mut dom = VirtualDom::new_with_props(
            |groups: Vec<DownloadableGroup>| {
                let is_downloading = use_signal(|| false);
                rsx! {
                    DownloadResults {
                        results: groups,
                        unanswered_note: None,
                        embedded: true,
                        footer_note: Some("Queues as album import.".to_string()),
                        is_searching: false,
                        is_downloading,
                        on_download: move |_| {},
                        on_back: move |_| {},
                    }
                }
            },
            groups,
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom).replace("<!-- -->", "");
        assert!(!html.contains("Download Options"), "embedded mode should omit header: {html}");
        assert!(html.contains("All Results (2)"), "embedded mode should show All Results: {html}");
        assert!(
            html.contains("Queues as album import."),
            "embedded mode should render footer_note: {html}"
        );
    }
}
