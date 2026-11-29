//! Peer failover for downloads.
//!
//! A peer can refuse a file when it is asked for it, or accept it and then
//! never deliver a byte. The search that picked it already returned other
//! peers offering the same track, so the track should move to the next-best
//! source rather than fail. This module owns those alternates and the
//! per-track attempt budget; the request that enqueues a file and the waiters
//! (`DownloadMonitor`, discovery's poll loop) decide *when* a source has
//! definitively failed.

use shared::download::{
    is_lossless_format, is_lossy_format, DownloadProgress, DownloadableGroup, DownloadableItem,
    EnqueueStatus, JobSlot, QueuedDownload,
};
use shared::failure::{Failure, Stage};
use soulbeet::matching::text::strip_benign_edition_suffixes;
use soulbeet::matching::version::{path_version_veto, version_veto};
use soulbeet::DownloadBackend;
use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;
use tracing::{info, warn};

use super::enqueue::{enqueue_claimed, held_failure, not_enqueued_failure, transfer_key};
use crate::core::database_failure;
use crate::ledger::{JobEvent, JobState, Ledger};
use crate::models::user_settings::LossyFallback;
use crate::transfer_registry::{BatchRef, TransferRegistry};

/// Sources tried per track before it is declared failed: the peer picked at
/// search time plus three alternates. slskd retries each peer 3 times on its
/// own (~40s) before reporting failure, so this caps a dead track at roughly
/// 2.5 minutes.
pub const MAX_SOURCES_PER_TRACK: usize = 4;

/// Maximum allowed duration difference (in seconds) between the original track
/// and a failover replacement when both durations are known (> 0).
pub const MAX_FAILOVER_DURATION_DIFF_SECS: u32 = 30;

/// Minimum bitrate (kbps) accepted for a lossy failover candidate when the
/// original track was lossless (under `LossyFallback::Auto`) or high-bitrate
/// lossy (>= `HIGH_LOSSY_ORIGIN_BITRATE_KBPS`).
const MIN_HIGH_LOSSY_BITRATE_KBPS: u32 = 192;

/// Lossy bitrate threshold (kbps) above which failover refuses to degrade
/// silently to low-bitrate (< `MIN_HIGH_LOSSY_BITRATE_KBPS`) audio.
const HIGH_LOSSY_ORIGIN_BITRATE_KBPS: u32 = 256;

/// An alternate `enqueue_next` took from a slot and could not enqueue.
pub struct RefusedAlternate {
    pub candidate: DownloadableItem,
    pub failure: Failure,
}

/// An alternate a slot's failover sent, and the backend request it went in.
/// An answer that refused it, or never came, does not prove the backend made
/// no transfer of it: one it made is listed with that request.
#[derive(Clone, Debug, PartialEq)]
pub struct Sent {
    pub candidate: DownloadableItem,
    pub request: String,
}

impl Sent {
    /// Whether `dl` is the transfer this send made: the same file from the
    /// same source, made in its request.
    pub fn made(&self, dl: &DownloadProgress) -> bool {
        dl.source == self.candidate.source
            && dl.item == self.candidate.id
            && dl.request.as_deref() == Some(self.request.as_str())
    }
}

/// What `enqueue_next` did with a slot.
pub struct NextSource {
    /// The accepted alternate and its download. `None` when the slot is out
    /// of sources or budget.
    pub queued: Option<(DownloadableItem, QueuedDownload)>,
    /// Every alternate refused before it, in the order tried.
    pub refused: Vec<RefusedAlternate>,
}

/// Alternates and attempt budget for one track.
struct Slot {
    alternates: VecDeque<DownloadableItem>,
    used: usize,
    max: usize,
}

/// Ranked alternate sources for every track in a batch, indexed by slot.
pub struct SourcePool {
    slots: Vec<Slot>,
}

impl SourcePool {
    /// Alternates for `tracks`, slot N being the alternates of `tracks[N]`,
    /// each slot having used its first of `max_sources` sources. A `None`
    /// entry keeps a slot aligned when its track cannot be recovered, and
    /// that slot simply gets no alternates.
    ///
    /// `rest` must already be in descending score order, which is how
    /// `auto_download` sorts it.
    pub fn from_tracks(
        tracks: &[Option<DownloadableItem>],
        rest: &[DownloadableGroup],
        max_sources: usize,
    ) -> Self {
        Self::from_tracks_with_policy(tracks, rest, max_sources, LossyFallback::default())
    }

    /// Like [`Self::from_tracks`], applying an explicit `lossy_fallback` policy
    /// when selecting quality-compatible alternates.
    pub fn from_tracks_with_policy(
        tracks: &[Option<DownloadableItem>],
        rest: &[DownloadableGroup],
        max_sources: usize,
        lossy_fallback: LossyFallback,
    ) -> Self {
        let mut pool = Self { slots: Vec::new() };
        for track in tracks {
            let alternates = match track {
                Some(track) => alternates_for_with_policy(track, rest, lossy_fallback),
                None => Vec::new(),
            };
            pool.push_slot(alternates, 1, max_sources);
        }
        pool
    }

    /// Adds a slot after the last, which used `used` of its `max_sources`
    /// sources, its transfer being the last of them.
    pub fn push_slot(
        &mut self,
        alternates: Vec<DownloadableItem>,
        used: usize,
        max_sources: usize,
    ) {
        self.slots.push(Slot {
            alternates: alternates.into(),
            used,
            max: max_sources,
        });
    }

    /// This slot's untried alternates, the sources it used and its cap, as
    /// `resumed` and `push_slot` take them; nothing, of the default cap, for
    /// a slot that does not exist.
    pub fn sources_of(&self, slot: usize) -> (Vec<DownloadableItem>, usize, usize) {
        match self.slots.get(slot) {
            Some(s) => (s.alternates.iter().cloned().collect(), s.used, s.max),
            None => (Vec::new(), 0, MAX_SOURCES_PER_TRACK),
        }
    }

    /// A pool resumed after a restart: per slot its untried alternates, the
    /// sources it used and its own cap.
    pub fn resumed(slots: Vec<(Vec<DownloadableItem>, usize, usize)>) -> Self {
        Self {
            slots: slots
                .into_iter()
                .map(|(alternates, used, max)| Slot {
                    alternates: alternates.into(),
                    used,
                    max,
                })
                .collect(),
        }
    }

    /// Single track, N ranked sources. `items[0]` is the source already
    /// enqueued; the rest are filtered for duration, version, and quality-tier
    /// parity against `items[0]` using the default `LossyFallback` policy.
    pub fn single(items: Vec<DownloadableItem>) -> Self {
        Self::single_with_policy(items, LossyFallback::default())
    }

    /// Like [`Self::single`], applying an explicit `lossy_fallback` policy.
    pub fn single_with_policy(
        items: Vec<DownloadableItem>,
        lossy_fallback: LossyFallback,
    ) -> Self {
        let mut iter = items.into_iter();
        let alternates: VecDeque<DownloadableItem> = match iter.next() {
            Some(first) => {
                let mut ranked: Vec<(u8, DownloadableItem)> = iter
                    .filter_map(|candidate| {
                        let tier_rank =
                            compatible_candidate_rank(&first, &candidate, lossy_fallback)?;
                        Some((tier_rank, candidate))
                    })
                    .collect();
                ranked.sort_by_key(|(rank, _)| *rank);
                ranked.into_iter().map(|(_, item)| item).collect()
            }
            None => VecDeque::new(),
        };
        Self {
            slots: vec![Slot {
                alternates,
                used: 1,
                max: MAX_SOURCES_PER_TRACK,
            }],
        }
    }

    /// How many slots the pool has.
    pub fn slot_count(&self) -> usize {
        self.slots.len()
    }

    /// How many sources this slot has consumed, including the original.
    pub fn attempts_used(&self, slot: usize) -> usize {
        self.slots.get(slot).map(|s| s.used).unwrap_or(0)
    }

    /// The most sources this slot may use, or the default cap for a slot that
    /// does not exist.
    pub fn max_sources(&self, slot: usize) -> usize {
        self.slots
            .get(slot)
            .map_or(MAX_SOURCES_PER_TRACK, |s| s.max)
    }

    /// Whether `take_next` would give this slot an alternate: the slot exists, has budget left
    /// and an alternate.
    pub fn has_next(&self, slot: usize) -> bool {
        self.slots
            .get(slot)
            .is_some_and(|s| s.used < s.max && !s.alternates.is_empty())
    }

    /// Next alternate for this slot, or `None` when `has_next` says there is none.
    pub fn take_next(&mut self, slot: usize) -> Option<DownloadableItem> {
        if !self.has_next(slot) {
            return None;
        }
        let slot = self.slots.get_mut(slot)?;
        let item = slot.alternates.pop_front()?;
        slot.used += 1;
        Some(item)
    }

    /// Enqueue this slot's next alternate into `batch`'s folder, walking past
    /// the ones it cannot have (another batch owns the transfer, the peer is
    /// offline, slskd is already fetching it) until one is accepted or the
    /// slot runs dry. The accepted alternate's key stays claimed by `batch`.
    /// A refused alternate still costs the slot a source, so three dead peers
    /// in a row spend the whole budget without a transfer ever being
    /// attempted. Every refused alternate comes back with its failure.
    pub async fn enqueue_next(
        &mut self,
        slot: usize,
        backend: &Arc<dyn DownloadBackend>,
        batch: &BatchRef,
    ) -> NextSource {
        self.enqueue_next_noting(
            slot,
            backend,
            batch,
            |_, _| std::future::ready(Ok(())),
            |_, _| {},
        )
        .await
    }

    /// `enqueue_next`, awaiting `sending` with each alternate and the backend
    /// request it goes in before it is sent to the backend, and calling
    /// `refusing` with each refused alternate and its failure before the next
    /// one is tried. When `sending` fails, that alternate is refused with its
    /// failure and not sent, and no other is tried.
    pub async fn enqueue_next_noting<F, Noted, R>(
        &mut self,
        slot: usize,
        backend: &Arc<dyn DownloadBackend>,
        batch: &BatchRef,
        mut sending: F,
        mut refusing: R,
    ) -> NextSource
    where
        F: FnMut(&DownloadableItem, &str) -> Noted,
        Noted: Future<Output = Result<(), Failure>>,
        R: FnMut(&DownloadableItem, &Failure),
    {
        let mut refused = Vec::new();
        let mut refuse = |candidate: DownloadableItem, failure: Failure| {
            refusing(&candidate, &failure);
            refused.push(RefusedAlternate { candidate, failure });
        };
        while let Some(item) = self.take_next(slot) {
            let key = transfer_key(backend.id(), &item.source, &item.id);
            let registry = TransferRegistry::global();
            let claim = registry.claim(std::slice::from_ref(&key), batch);
            let failure = if claim.claimed.is_empty() {
                held_failure(&claim, batch)
            } else {
                let request = backend.new_request();
                if let Err(failure) = sending(&item, &request).await {
                    registry.release(&key, &batch.owner);
                    refuse(item, failure);
                    break;
                }
                match enqueue_claimed(backend, vec![item.clone()], batch, &request).await {
                    Ok(queued) => {
                        if let Some(ok) =
                            queued.iter().find(|d| d.status == EnqueueStatus::Enqueued)
                        {
                            info!("Failover enqueued {} from {}", ok.item, ok.source);
                            return NextSource {
                                queued: Some((item, ok.clone())),
                                refused,
                            };
                        }
                        not_enqueued_failure(&queued)
                    }
                    Err(e) => e.failure(Stage::Enqueue, e.to_string()),
                }
            };
            refuse(item, failure);
        }
        NextSource {
            queued: None,
            refused,
        }
    }

    /// `enqueue_next` for this slot, which downloads for `job` and whose
    /// source ended with `left` (its row, marked with the batch and `job`,
    /// its failure set), with every step stored in `ledger`: `left` first,
    /// which ends that attempt while the slot is still downloading; then each
    /// alternate and the backend request it goes in, before it is sent, so a
    /// restart knows which peer may hold the slot's transfer and in which
    /// request; then each refused alternate, before the next is tried, so an
    /// accepted one is the newest attempt. An alternate the ledger cannot
    /// store is not sent. Returns what `enqueue_next` did, and every
    /// alternate it sent: the only transfers the slot may adopt besides its
    /// own (`Sent::made`).
    pub async fn fail_over(
        &mut self,
        slot: usize,
        backend: &Arc<dyn DownloadBackend>,
        batch: &BatchRef,
        ledger: &Ledger,
        job: &JobSlot,
        left: DownloadProgress,
    ) -> (NextSource, Vec<Sent>) {
        let filename = left.item.clone();
        ledger.record(JobEvent::Slots {
            state: JobState::Downloading,
            rows: vec![left],
        });
        let mut sends = Vec::new();
        let record = |item: &DownloadableItem, request: &str| {
            sends.push(Sent {
                candidate: item.clone(),
                request: request.to_string(),
            });
            let ledger = ledger.clone();
            let attempt = JobEvent::Attempt {
                slot: job.clone(),
                candidate: Some(Box::new(item.clone())),
                request: Some(request.to_string()),
            };
            async move {
                ledger
                    .record_stored(attempt)
                    .await
                    .map_err(|e| database_failure(Stage::Enqueue, e))
            }
        };
        let refusing = |item: &DownloadableItem, failure: &Failure| {
            warn!(
                "Failover source {} refused {} for {}: {}: {}",
                item.source,
                item.id,
                filename,
                failure.code.as_str(),
                failure.message
            );
            ledger.record(JobEvent::Refused {
                slot: job.clone(),
                candidate: Box::new(item.clone()),
                failure: failure.clone(),
            });
        };
        let next = self
            .enqueue_next_noting(slot, backend, batch, record, refusing)
            .await;
        (next, sends)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QualityTier {
    Lossless,
    Lossy,
    Unknown,
}

fn file_stem(id: &str) -> &str {
    let base = id.rsplit(['/', '\\']).next().unwrap_or(id);
    match base.rfind('.') {
        Some(dot) if dot > 0 => &base[..dot],
        _ => base,
    }
}

fn item_extension(item: &DownloadableItem) -> Option<&str> {
    item.facts
        .extension
        .as_deref()
        .filter(|e| !e.is_empty())
        .or_else(|| {
            let base = item.id.rsplit(['/', '\\']).next().unwrap_or(&item.id);
            base.rsplit_once('.')
                .map(|(_, ext)| ext)
                .filter(|e| !e.is_empty())
        })
}

fn item_quality_tier(item: &DownloadableItem) -> QualityTier {
    if let Some(ext) = item_extension(item) {
        if is_lossless_format(ext) {
            if is_lossy_format(&item.quality) {
                return QualityTier::Lossy;
            }
            return QualityTier::Lossless;
        }
        // m4a/mp4 containers can carry either ALAC (lossless) or AAC (lossy).
        if (ext.eq_ignore_ascii_case("m4a") || ext.eq_ignore_ascii_case("mp4"))
            && is_lossless_format(&item.quality)
        {
            return QualityTier::Lossless;
        }
        if is_lossy_format(ext) {
            return QualityTier::Lossy;
        }
    }
    if is_lossless_format(&item.quality) {
        QualityTier::Lossless
    } else if is_lossy_format(&item.quality) {
        QualityTier::Lossy
    } else {
        QualityTier::Unknown
    }
}

fn item_bitrate_kbps(item: &DownloadableItem) -> Option<u32> {
    if let Some(br) = item.facts.bitrate_kbps.filter(|&b| b > 0) {
        return Some(br);
    }
    let lower = item.quality.to_ascii_lowercase();
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    for (idx, tok) in tokens.iter().enumerate() {
        let cleaned = tok.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let stripped = cleaned
            .strip_suffix("kbps")
            .or_else(|| cleaned.strip_suffix('k'));
        if let Some(br) = stripped
            .and_then(|num| num.parse::<u32>().ok())
            .filter(|br| (32..=10_000).contains(br))
        {
            return Some(br);
        }
        if let Ok(br) = cleaned.parse::<u32>() {
            let next_is_unit = tokens
                .get(idx + 1)
                .is_some_and(|n| n.starts_with("kbps") || *n == "k");
            if (next_is_unit || (64..=320).contains(&br)) && (32..=10_000).contains(&br) {
                return Some(br);
            }
        }
    }
    None
}

fn duration_within_cap(track: &DownloadableItem, candidate: &DownloadableItem) -> bool {
    match (
        track.duration.filter(|&d| d > 0),
        candidate.duration.filter(|&d| d > 0),
    ) {
        (Some(expected), Some(actual)) => {
            expected.abs_diff(actual) <= MAX_FAILOVER_DURATION_DIFF_SECS
        }
        _ => true,
    }
}

fn version_compatible(track: &DownloadableItem, candidate: &DownloadableItem) -> bool {
    let wanted_artist = (!track.artist.trim().is_empty()).then_some(track.artist.as_str());
    let wanted_album_clean = strip_benign_edition_suffixes(&track.album);
    let wanted_album =
        (!wanted_album_clean.trim().is_empty()).then_some(wanted_album_clean.as_str());
    let wanted_track = format!(
        "{} {}",
        strip_benign_edition_suffixes(&track.title),
        strip_benign_edition_suffixes(file_stem(&track.id))
    );
    let wanted_context = [wanted_artist, Some(wanted_track.as_str()), wanted_album]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");

    if version_veto(
        &strip_benign_edition_suffixes(&candidate.title),
        &wanted_context,
    ) {
        return false;
    }
    if !candidate.album.trim().is_empty()
        && version_veto(
            &strip_benign_edition_suffixes(&candidate.album),
            &wanted_context,
        )
    {
        return false;
    }
    !path_version_veto(&candidate.id, wanted_artist, &wanted_track, wanted_album)
}

/// Returns `Some(tier_priority)` (0 = same or better quality tier, 1 = permitted
/// fallback tier) if `candidate` satisfies quality-tier parity with `track`
/// under `lossy_fallback`, or `None` if the quality downgrade is disallowed.
fn quality_tier_rank(
    track: &DownloadableItem,
    candidate: &DownloadableItem,
    lossy_fallback: LossyFallback,
) -> Option<u8> {
    let track_tier = item_quality_tier(track);
    let cand_tier = item_quality_tier(candidate);
    match track_tier {
        QualityTier::Lossless => match cand_tier {
            QualityTier::Lossless => Some(0),
            QualityTier::Lossy => match lossy_fallback {
                LossyFallback::Never | LossyFallback::Ask => None,
                LossyFallback::Auto => {
                    if item_bitrate_kbps(candidate)
                        .is_some_and(|br| br < MIN_HIGH_LOSSY_BITRATE_KBPS)
                    {
                        None
                    } else {
                        Some(1)
                    }
                }
            },
            QualityTier::Unknown => match lossy_fallback {
                LossyFallback::Never | LossyFallback::Ask => None,
                LossyFallback::Auto => Some(1),
            },
        },
        QualityTier::Lossy => match cand_tier {
            QualityTier::Lossless => Some(0),
            QualityTier::Lossy => {
                let track_br = item_bitrate_kbps(track);
                let cand_br = item_bitrate_kbps(candidate);
                if track_br.is_some_and(|tb| tb >= HIGH_LOSSY_ORIGIN_BITRATE_KBPS)
                    && cand_br.is_some_and(|cb| cb < MIN_HIGH_LOSSY_BITRATE_KBPS)
                {
                    return None;
                }
                if track_br
                    .zip(cand_br)
                    .is_some_and(|(tb, cb)| cb.saturating_add(64) < tb)
                {
                    return Some(1);
                }
                Some(0)
            }
            QualityTier::Unknown => Some(1),
        },
        QualityTier::Unknown => Some(0),
    }
}

/// Returns `Some(tier_priority)` when `candidate` is a safe failover
/// replacement for `track` (same backend, above floor, duration within 30s,
/// no version veto, and quality-tier parity satisfied).
fn compatible_candidate_rank(
    track: &DownloadableItem,
    candidate: &DownloadableItem,
    lossy_fallback: LossyFallback,
) -> Option<u8> {
    if candidate.backend != track.backend || candidate.below_floor {
        return None;
    }
    if !duration_within_cap(track, candidate) {
        return None;
    }
    if !version_compatible(track, candidate) {
        return None;
    }
    quality_tier_rank(track, candidate, lossy_fallback)
}

/// The item of each group of `rest` offering `track` (same normalized title)
/// on `track`'s backend, filtered for duration parity (<= 30s when both known),
/// version compatibility, and quality-tier parity under the default
/// `LossyFallback` policy. `rest` must be sorted by descending score, so the
/// best group comes first within each quality tier. Matching is by title, never
/// by filename: the same track has a completely different remote path on each
/// peer. A group offers a title twice only when its album has it twice, one
/// file per track, as two discs can: then the file closest to the track's
/// length is that track's own.
pub fn alternates_for(
    track: &DownloadableItem,
    rest: &[DownloadableGroup],
) -> Vec<DownloadableItem> {
    alternates_for_with_policy(track, rest, LossyFallback::default())
}

/// Like [`alternates_for`], applying an explicit `lossy_fallback` policy.
/// Same-tier (or better) alternates always precede permitted fallback-tier
/// alternates while preserving `rest`'s score ordering within each tier.
pub fn alternates_for_with_policy(
    track: &DownloadableItem,
    rest: &[DownloadableGroup],
    lossy_fallback: LossyFallback,
) -> Vec<DownloadableItem> {
    let wanted = shared::recommendation::normalize_for_matching(&track.title);
    // How far a file's length is from the track's, unknown last.
    let distance = |candidate: &DownloadableItem| {
        let diff = track
            .duration
            .filter(|&t| t > 0)
            .zip(candidate.duration.filter(|&c| c > 0))
            .map(|(t, c)| t.abs_diff(c));
        (diff.is_none(), diff)
    };
    let mut ranked: Vec<(u8, DownloadableItem)> = rest
        .iter()
        .filter_map(|group| {
            group
                .items
                .iter()
                .filter_map(|candidate| {
                    if shared::recommendation::normalize_for_matching(&candidate.title) != wanted {
                        return None;
                    }
                    let tier_rank = compatible_candidate_rank(track, candidate, lossy_fallback)?;
                    Some((tier_rank, candidate))
                })
                .min_by_key(|&(tier_rank, candidate)| (tier_rank, distance(candidate)))
                .map(|(tier_rank, candidate)| (tier_rank, candidate.clone()))
        })
        .collect();
    ranked.sort_by_key(|(tier_rank, _)| *tier_rank);
    ranked.into_iter().map(|(_, item)| item).collect()
}

/// The index in `items` of the item `queued` was enqueued from (same id and
/// source). Matching keys on both: `QueuedDownload::item` is the item's `id`
/// verbatim, both being the remote filename, and the same filename can be
/// offered by more than one peer.
pub fn item_index<'a>(
    queued: &QueuedDownload,
    items: impl IntoIterator<Item = &'a DownloadableItem>,
) -> Option<usize> {
    items
        .into_iter()
        .position(|item| item.id == queued.item && item.source == queued.source)
}

#[cfg(all(test, feature = "server"))]
mod tests {
    use super::*;
    use crate::server_fns::download::enqueue::{ALREADY_MINE, ANOTHER_FOLDER, NOTHING_ENQUEUED};
    use crate::server_fns::download::test_support::{
        batch, group, item, item_on, key, same_user_into, ScriptedOutcome, StubBackend,
    };
    use crate::transfer_registry::TransferRegistry;
    use shared::download::DownloadableItem;
    use shared::failure::{FailureCode, RetryAdvice};
    use soulbeet::DownloadBackend;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn queued(source: &str, item: &str) -> QueuedDownload {
        QueuedDownload {
            id: item.to_string(),
            source: source.to_string(),
            item: item.to_string(),
            size: 0,
            status: EnqueueStatus::Enqueued,
        }
    }

    /// Three tracks of one album as the search returned them, `dirA` first.
    fn searched() -> Vec<DownloadableItem> {
        vec![
            item("peer_a", "One", "dirA/01.flac"),
            item("peer_a", "Two", "dirB/02.flac"),
            item("peer_a", "Three", "dirB/03.flac"),
        ]
    }

    #[test]
    fn matches_alternates_by_title_across_differing_paths() {
        let tracks = vec![Some(item(
            "ElevatorsForPeople",
            "Wake Up",
            "music\\Kowloon\\Come Over (2021)\\Kowloon - Come Over - 07 - Wake Up - [FLAC 44.1kHz].flac",
        ))];
        let rest = vec![group(
            "Cornflake9026",
            vec![item(
                "Cornflake9026",
                "Wake Up ",
                "music\\Kowloon\\Kowloon - Come Over\\07 - Wake Up.flac",
            )],
            0.9,
        )];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        let next = pool.take_next(0).expect("alternate for slot 0");
        assert_eq!(next.source, "Cornflake9026");
    }

    #[test]
    fn alternates_follow_the_order_of_the_remaining_groups() {
        let tracks = vec![Some(item("peer_a", "Wake Up", "a.flac"))];
        let rest = vec![
            group("peer_b", vec![item("peer_b", "Wake Up", "b.flac")], 0.9),
            group("peer_c", vec![item("peer_c", "Wake Up", "c.flac")], 0.8),
            group("peer_d", vec![item("peer_d", "Wake Up", "d.flac")], 0.7),
        ];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_b".into()));
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_c".into()));
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_d".into()));
        assert!(pool.take_next(0).is_none());
    }

    #[test]
    fn a_resumed_pool_keeps_its_budget() {
        // Three sources used: one more is left of MAX_SOURCES_PER_TRACK, not two.
        let mut pool = SourcePool::resumed(vec![(
            vec![
                item("peer_c", "One", "c/01.flac"),
                item("peer_d", "One", "d/01.flac"),
            ],
            3,
            MAX_SOURCES_PER_TRACK,
        )]);
        assert_eq!(pool.take_next(0).map(|i| i.id), Some("c/01.flac".into()));
        assert!(pool.take_next(0).is_none());
    }

    #[test]
    fn item_index_finds_the_item_of_the_same_file_from_the_same_peer() {
        assert_eq!(
            item_index(&queued("peer_a", "dirB/02.flac"), &searched()),
            Some(1)
        );
        assert_eq!(
            item_index(&queued("peer_b", "dirB/02.flac"), &searched()),
            None
        );
    }

    #[test]
    fn from_tracks_slots_follow_the_given_order() {
        // The enqueue order is not the search order: slskd returns its enqueue
        // results grouped by peer, so slot 0 here is
        // the track the alternate group happens to list second. Slots must
        // follow the tracks handed in, never the order found in `rest`.
        let rest = vec![group(
            "peer_b",
            vec![
                item("peer_b", "Come Over", "b-come-over.flac"),
                item("peer_b", "Wake Up", "b-wake-up.flac"),
            ],
            0.9,
        )];
        let tracks = vec![
            Some(item("peer_a", "Wake Up", "a-wake-up.flac")),
            Some(item("peer_a", "Come Over", "a-come-over.flac")),
        ];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        assert_eq!(
            pool.take_next(0).map(|i| i.id),
            Some("b-wake-up.flac".to_string())
        );
        assert_eq!(
            pool.take_next(1).map(|i| i.id),
            Some("b-come-over.flac".to_string())
        );
    }

    #[test]
    fn an_unrecoverable_track_keeps_the_slots_after_it_aligned() {
        let rest = vec![group(
            "peer_b",
            vec![
                item("peer_b", "Wake Up", "b-wake-up.flac"),
                item("peer_b", "Come Over", "b-come-over.flac"),
            ],
            0.9,
        )];
        // Slot 1's track could not be matched back to the picked group. It
        // must still take a slot: compacting it away would shift "Come Over"
        // down to slot 1 and hand slot 2's failover the wrong track.
        let tracks = vec![
            Some(item("peer_a", "Wake Up", "a-wake-up.flac")),
            None,
            Some(item("peer_a", "Come Over", "a-come-over.flac")),
        ];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        assert_eq!(
            pool.take_next(0).map(|i| i.id),
            Some("b-wake-up.flac".to_string())
        );
        assert!(pool.take_next(1).is_none());
        assert_eq!(
            pool.take_next(2).map(|i| i.id),
            Some("b-come-over.flac".to_string())
        );
    }

    #[test]
    fn ignores_alternates_for_a_different_title() {
        let tracks = vec![Some(item("peer_a", "Wake Up", "a.flac"))];
        let rest = vec![group(
            "peer_b",
            vec![item("peer_b", "Come Over", "b.flac")],
            0.9,
        )];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        assert!(pool.take_next(0).is_none());
    }

    #[test]
    fn only_groups_on_the_picks_backend_offer_alternates() {
        let track = item_on("a", "peer_a", "Wake Up", "a.flac");
        let rest = vec![
            group(
                "peer_b",
                vec![item_on("b", "peer_b", "Wake Up", "b.flac")],
                0.9,
            ),
            group(
                "peer_c",
                vec![item_on("a", "peer_c", "Wake Up", "c.flac")],
                0.8,
            ),
        ];
        let offered: Vec<(String, String)> = alternates_for(&track, &rest)
            .into_iter()
            .map(|i| (i.backend, i.source))
            .collect();
        assert_eq!(offered, vec![("a".to_string(), "peer_c".to_string())]);
    }

    #[test]
    fn a_title_a_group_offers_twice_is_the_file_of_the_tracks_length() {
        let night = |source: &str, id: &str, duration: u32| DownloadableItem {
            duration: Some(duration),
            ..item(source, "O Holy Night", id)
        };
        // Each album has a studio "O Holy Night" on disc 1 and a longer live one on disc 2.
        let rest = vec![
            group(
                "peer_b",
                vec![
                    night("peer_b", "b/CD1/03.flac", 263),
                    night("peer_b", "b/CD2/03.flac", 301),
                ],
                0.9,
            ),
            group(
                "peer_c",
                vec![
                    night("peer_c", "c/CD1/03.flac", 262),
                    night("peer_c", "c/CD2/03.flac", 300),
                ],
                0.8,
            ),
        ];
        let tracks = vec![
            Some(night("peer_a", "a/CD1/03.flac", 263)),
            Some(night("peer_a", "a/CD2/03.flac", 301)),
        ];

        let mut pool = SourcePool::from_tracks(&tracks, &rest, MAX_SOURCES_PER_TRACK);
        let ids = |pool: &mut SourcePool, slot: usize| -> Vec<String> {
            std::iter::from_fn(|| pool.take_next(slot))
                .map(|i| i.id)
                .collect()
        };
        assert_eq!(ids(&mut pool, 0), vec!["b/CD1/03.flac", "c/CD1/03.flac"]);
        assert_eq!(ids(&mut pool, 1), vec!["b/CD2/03.flac", "c/CD2/03.flac"]);
    }

    #[test]
    fn stops_after_the_source_budget_is_spent() {
        let items: Vec<DownloadableItem> = (0..8)
            .map(|i| item(&format!("peer_{i}"), "Wake Up", &format!("{i}.flac")))
            .collect();

        let mut pool = SourcePool::single(items);
        // slot starts having used its first source, so 3 alternates remain
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_1".into()));
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_2".into()));
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_3".into()));
        assert!(pool.take_next(0).is_none());
        assert_eq!(pool.attempts_used(0), MAX_SOURCES_PER_TRACK);
    }

    #[test]
    fn dry_pool_and_unknown_slot_return_none() {
        let mut pool = SourcePool::single(vec![item("peer_a", "Wake Up", "a.flac")]);
        assert!(pool.take_next(0).is_none());
        assert!(pool.take_next(9).is_none());
    }

    #[test]
    fn each_slot_keeps_its_own_cap() {
        let rest = vec![
            group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.9),
            group("peer_c", vec![item("peer_c", "One", "c/01.flac")], 0.8),
        ];
        let mut pool =
            SourcePool::from_tracks(&[Some(item("peer_a", "One", "a/01.flac"))], &rest, 1);
        assert_eq!(
            pool.take_next(0),
            None,
            "a slot with one source has no failover"
        );
        pool.push_slot(
            vec![
                item("peer_b", "One", "b/01.flac"),
                item("peer_c", "One", "c/01.flac"),
            ],
            1,
            2,
        );
        assert_eq!(pool.max_sources(0), 1);
        assert_eq!(pool.max_sources(1), 2);
        assert_eq!(pool.take_next(1).map(|i| i.source), Some("peer_b".into()));
        assert_eq!(pool.take_next(1), None);
    }

    #[test]
    fn a_pushed_slot_offers_its_own_alternates() {
        let mut pool = SourcePool::from_tracks(
            &[Some(item("peer_a", "One", "a/01.flac"))],
            &[group(
                "peer_b",
                vec![item("peer_b", "One", "b/01.flac")],
                0.9,
            )],
            MAX_SOURCES_PER_TRACK,
        );
        pool.push_slot(
            vec![item("peer_c", "Two", "c/02.flac")],
            1,
            MAX_SOURCES_PER_TRACK,
        );
        assert_eq!(pool.attempts_used(1), 1);
        assert_eq!(
            pool.take_next(1).map(|i| i.id),
            Some("c/02.flac".to_string())
        );
        assert_eq!(
            pool.take_next(0).map(|i| i.id),
            Some("b/01.flac".to_string())
        );
    }

    #[test]
    fn a_slots_sources_carry_over_to_another_pool_with_its_budget() {
        let rest = vec![
            group("peer_b", vec![item("peer_b", "One", "b/01.flac")], 0.9),
            group("peer_c", vec![item("peer_c", "One", "c/01.flac")], 0.8),
            group("peer_d", vec![item("peer_d", "One", "d/01.flac")], 0.7),
        ];
        let mut pool = SourcePool::from_tracks(
            &[Some(item("peer_a", "One", "a/01.flac"))],
            &rest,
            MAX_SOURCES_PER_TRACK,
        );
        pool.take_next(0);
        let (alternates, used, max) = pool.sources_of(0);
        assert_eq!((alternates.len(), used, max), (2, 2, MAX_SOURCES_PER_TRACK));

        let mut moved = SourcePool { slots: vec![] };
        moved.push_slot(alternates, used, max);
        assert_eq!(moved.take_next(0).map(|i| i.id), Some("c/01.flac".into()));
        assert_eq!(moved.take_next(0).map(|i| i.id), Some("d/01.flac".into()));
        assert!(moved.take_next(0).is_none(), "its budget is spent");
        assert_eq!(pool.sources_of(9), (vec![], 0, MAX_SOURCES_PER_TRACK));
    }

    #[tokio::test]
    async fn enqueues_the_next_alternate() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Enqueued]);

        let (_, queued) = pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .expect("enqueued");
        assert_eq!(queued.source, "peer_b");
    }

    #[tokio::test]
    async fn skips_an_alternate_whose_enqueue_errors() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        // peer_b's enqueue is rejected (Ok response, item status Failed), peer_c's succeeds
        let backend: Arc<dyn DownloadBackend> =
            StubBackend::new(vec![ScriptedOutcome::Rejected, ScriptedOutcome::Enqueued]);

        let (_, queued) = pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .expect("enqueued");
        assert_eq!(queued.source, "peer_c");
    }

    #[tokio::test]
    async fn skips_an_alternate_whose_transport_call_errors() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        // peer_b's download() call itself fails, peer_c's succeeds
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::TransportError,
            ScriptedOutcome::Enqueued,
        ]);

        let (_, queued) = pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .expect("enqueued");
        assert_eq!(queued.source, "peer_c");
    }

    #[tokio::test]
    async fn already_in_flight_alternate_is_skipped() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::AlreadyInFlight,
            ScriptedOutcome::Enqueued,
        ]);

        let (candidate, queued) = pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .expect("enqueued");
        assert_eq!(
            (candidate.source.as_str(), candidate.id.as_str()),
            ("peer_c", "c.flac")
        );
        assert_eq!(queued.source, "peer_c");
        assert_eq!(queued.id, "t-c.flac");
        assert_eq!(pool.attempts_used(0), 3);
    }

    #[tokio::test]
    async fn failover_enqueues_into_the_batch_folder() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();

        pool.enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .expect("enqueued");
        assert_eq!(stub.destinations(), vec!["X [12345678]".to_string()]);
    }

    #[tokio::test]
    async fn a_claimed_key_is_released_when_slskd_says_already_in_flight() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::AlreadyInFlight,
            ScriptedOutcome::Enqueued,
        ]);
        let mine = batch("X");
        let someone_else = batch("Y").owner;

        let (_, queued) = pool
            .enqueue_next(0, &backend, &mine)
            .await
            .queued
            .expect("enqueued");

        assert_eq!(queued.source, "peer_c");
        let registry = TransferRegistry::global();
        assert!(
            registry.may_adopt(&key(&backend, "peer_b", "b.flac"), &someone_else),
            "the refused alternate's key was released"
        );
        assert!(registry.may_adopt(&key(&backend, "peer_c", "c.flac"), &mine.owner));
        assert!(
            !registry.may_adopt(&key(&backend, "peer_c", "c.flac"), &someone_else),
            "the accepted alternate stays claimed by its batch"
        );
    }

    #[tokio::test]
    async fn an_alternate_another_user_is_downloading_is_skipped() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let stub = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let backend: Arc<dyn DownloadBackend> = stub.clone();
        let other = batch("Other");
        TransferRegistry::global().claim(&[key(&backend, "peer_b", "b.flac")], &other);

        let next = pool.enqueue_next(0, &backend, &batch("X")).await;

        assert_eq!(next.queued.expect("enqueued").1.source, "peer_c");
        assert_eq!(
            next.refused[0].failure.code,
            FailureCode::AlreadyInFlightOtherUser
        );
        assert_eq!(stub.destinations().len(), 1, "peer_b was never asked");
        assert!(
            TransferRegistry::global().may_adopt(&key(&backend, "peer_b", "b.flac"), &other.owner)
        );
    }

    #[tokio::test]
    async fn returns_none_when_every_alternate_fails() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Rejected]);

        assert!(pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .is_none());
    }

    #[tokio::test]
    async fn stops_enqueueing_once_the_budget_is_spent() {
        // 1 already-used source plus 6 alternates: more alternates than the
        // budget (MAX_SOURCES_PER_TRACK - 1 = 3) allows.
        let items: Vec<DownloadableItem> = (0..7)
            .map(|i| item(&format!("peer_{i}"), "Wake Up", &format!("{i}.flac")))
            .collect();
        let mut pool = SourcePool::single(items);
        // Every alternate the backend is asked about is rejected. A
        // regression that drained `alternates` directly instead of going
        // through `take_next` would call the backend a 4th time here.
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
            ScriptedOutcome::Rejected,
        ]);

        assert!(pool
            .enqueue_next(0, &backend, &batch("X"))
            .await
            .queued
            .is_none());
        assert_eq!(pool.attempts_used(0), MAX_SOURCES_PER_TRACK);
    }

    #[tokio::test]
    async fn enqueue_next_reports_every_refused_alternate() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
            item("peer_d", "Wake Up", "d.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::Rejected,
            ScriptedOutcome::TransportError,
            ScriptedOutcome::Enqueued,
        ]);
        let next = pool.enqueue_next(0, &backend, &batch("X")).await;
        assert_eq!(next.queued.unwrap().1.source, "peer_d");
        let refused: Vec<(&str, FailureCode)> = next
            .refused
            .iter()
            .map(|r| (r.candidate.source.as_str(), r.failure.code))
            .collect();
        assert_eq!(
            refused,
            vec![
                ("peer_b", FailureCode::PeerOffline),
                ("peer_c", FailureCode::BackendResponseUnreadable)
            ]
        );
    }

    #[tokio::test]
    async fn enqueue_next_codes_alternates_the_same_user_already_holds() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
            item("peer_d", "Wake Up", "d.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Enqueued]);
        let mine = batch("X");
        TransferRegistry::global().claim(
            &[key(&backend, "peer_b", "b.flac")],
            &same_user_into(&mine, PathBuf::from("/other-library")),
        );
        TransferRegistry::global().claim(
            &[key(&backend, "peer_c", "c.flac")],
            &same_user_into(&mine, PathBuf::from("/music")),
        );
        let next = pool.enqueue_next(0, &backend, &mine).await;
        assert_eq!(next.queued.unwrap().1.source, "peer_d");
        let refused: Vec<(&str, FailureCode, &str)> = next
            .refused
            .iter()
            .map(|r| {
                (
                    r.candidate.source.as_str(),
                    r.failure.code,
                    r.failure.message.as_str(),
                )
            })
            .collect();
        assert_eq!(
            refused,
            vec![
                (
                    "peer_b",
                    FailureCode::AlreadyInFlightOtherFolder,
                    ANOTHER_FOLDER
                ),
                ("peer_c", FailureCode::AlreadyRunning, ALREADY_MINE)
            ]
        );
    }

    #[tokio::test]
    async fn an_alternate_the_backend_answers_nothing_for_is_refused_as_nothing_enqueued() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![ScriptedOutcome::Unanswered]);

        let next = pool.enqueue_next(0, &backend, &batch("X")).await;

        assert!(next.queued.is_none());
        let f = &next.refused[0].failure;
        assert_eq!(
            (f.code, f.stage, f.retry, f.message.as_str()),
            (
                FailureCode::EnqueueFailed,
                Stage::Enqueue,
                RetryAdvice::OtherSource,
                NOTHING_ENQUEUED
            )
        );
        assert!(TransferRegistry::global()
            .may_adopt(&key(&backend, "peer_b", "b.flac"), &batch("Y").owner));
    }

    #[tokio::test]
    async fn every_alternate_refused_is_reported_when_none_is_accepted() {
        let items = vec![
            item("peer_a", "Wake Up", "a.flac"),
            item("peer_b", "Wake Up", "b.flac"),
            item("peer_c", "Wake Up", "c.flac"),
        ];
        let mut pool = SourcePool::single(items);
        let backend: Arc<dyn DownloadBackend> = StubBackend::new(vec![
            ScriptedOutcome::AlreadyInFlight,
            ScriptedOutcome::Rejected,
        ]);
        let next = pool.enqueue_next(0, &backend, &batch("X")).await;
        assert!(next.queued.is_none());
        let refused: Vec<(&str, &str, FailureCode)> = next
            .refused
            .iter()
            .map(|r| {
                (
                    r.candidate.source.as_str(),
                    r.candidate.id.as_str(),
                    r.failure.code,
                )
            })
            .collect();
        assert_eq!(
            refused,
            vec![
                ("peer_b", "b.flac", FailureCode::EnqueueFailed),
                ("peer_c", "c.flac", FailureCode::PeerOffline)
            ]
        );
    }

    fn with_quality(
        mut candidate: DownloadableItem,
        quality: &str,
        ext: Option<&str>,
        bitrate_kbps: Option<u32>,
    ) -> DownloadableItem {
        candidate.quality = quality.to_string();
        candidate.facts.extension = ext.map(str::to_string);
        candidate.facts.bitrate_kbps = bitrate_kbps;
        candidate
    }

    #[test]
    fn alternates_reject_duration_mismatch_over_30s_and_accept_within_30s() {
        let mut original = item("peer_a", "Wake Up", "a/01 - Wake Up.flac");
        original.duration = Some(200);

        let mk = |source: &str, id: &str, duration: Option<u32>| DownloadableItem {
            duration,
            ..item(source, "Wake Up", id)
        };

        let rest = vec![
            // 8-minute live cut (diff 280s > 30s) -> REJECTED.
            group("peer_live", vec![mk("peer_live", "live.flac", Some(480))], 0.95),
            // 30s preview (diff 170s > 30s) -> REJECTED.
            group("peer_preview", vec![mk("peer_preview", "preview.flac", Some(30))], 0.94),
            // Just over cap (diff 31s > 30s) -> REJECTED.
            group("peer_over", vec![mk("peer_over", "over.flac", Some(231))], 0.93),
            // Exact upper boundary (diff 30s <= 30s) -> ACCEPTED.
            group("peer_hi", vec![mk("peer_hi", "hi.flac", Some(230))], 0.92),
            // Exact lower boundary (diff 30s <= 30s) -> ACCEPTED.
            group("peer_lo", vec![mk("peer_lo", "lo.flac", Some(170))], 0.91),
            // Unknown duration -> ACCEPTED (do not reject backends lacking duration metadata).
            group("peer_unknown", vec![mk("peer_unknown", "unk.flac", None)], 0.90),
        ];

        let offered: Vec<String> = alternates_for(&original, &rest)
            .into_iter()
            .map(|i| i.source)
            .collect();
        assert_eq!(offered, vec!["peer_hi", "peer_lo", "peer_unknown"]);
    }

    #[test]
    fn alternates_reject_version_veto_mismatches_and_allow_matching_live_tracks() {
        let studio = item("peer_a", "Wake Up", "album/01 - Wake Up.flac");
        let rest = vec![
            group(
                "peer_live",
                vec![item("peer_live", "Wake Up", "album/01 - Wake Up (Live).flac")],
                0.95,
            ),
            group(
                "peer_remix",
                vec![item(
                    "peer_remix",
                    "Wake Up",
                    "album/01 - Wake Up [Club Remix].flac",
                )],
                0.94,
            ),
            group(
                "peer_acoustic",
                vec![item(
                    "peer_acoustic",
                    "Wake Up",
                    "album/01 - Wake Up (Acoustic).flac",
                )],
                0.93,
            ),
            group(
                "peer_studio",
                vec![item("peer_studio", "Wake Up", "album/01 - Wake Up.flac")],
                0.90,
            ),
        ];

        let offered: Vec<String> = alternates_for(&studio, &rest)
            .into_iter()
            .map(|i| i.source)
            .collect();
        assert_eq!(offered, vec!["peer_studio"]);

        // When the original track itself is Live, a Live alternate is allowed while a
        // Remix alternate is still vetoed.
        let live_origin = item(
            "peer_a",
            "Wake Up (Live)",
            "album/01 - Wake Up (Live).flac",
        );
        let live_rest = vec![
            group(
                "peer_live_ok",
                vec![item(
                    "peer_live_ok",
                    "Wake Up (Live)",
                    "album/01 - Wake Up (Live at Wembley).flac",
                )],
                0.95,
            ),
            group(
                "peer_live_remix",
                vec![item(
                    "peer_live_remix",
                    "Wake Up (Live)",
                    "album/01 - Wake Up (Live Remix).flac",
                )],
                0.94,
            ),
        ];
        let offered_live: Vec<String> = alternates_for(&live_origin, &live_rest)
            .into_iter()
            .map(|i| i.source)
            .collect();
        assert_eq!(offered_live, vec!["peer_live_ok"]);
    }

    #[test]
    fn alternates_enforce_lossless_quality_tier_parity_under_default_and_never_policies() {
        let flac_origin = with_quality(
            item("peer_a", "Wake Up", "a/01.flac"),
            "FLAC",
            Some("flac"),
            Some(950),
        );
        let rest = vec![
            group(
                "peer_mp3_128",
                vec![with_quality(
                    item("peer_mp3_128", "Wake Up", "b/01.mp3"),
                    "128kbps MP3",
                    Some("mp3"),
                    Some(128),
                )],
                0.95,
            ),
            group(
                "peer_mp3_320",
                vec![with_quality(
                    item("peer_mp3_320", "Wake Up", "c/01.mp3"),
                    "320kbps MP3",
                    Some("mp3"),
                    Some(320),
                )],
                0.90,
            ),
            group(
                "peer_flac_ok",
                vec![with_quality(
                    item("peer_flac_ok", "Wake Up", "d/01.flac"),
                    "FLAC",
                    Some("flac"),
                    Some(900),
                )],
                0.85,
            ),
        ];

        // Default (`LossyFallback::Ask`): FLAC album track must never silently degrade to MP3.
        let default_offered: Vec<String> = alternates_for(&flac_origin, &rest)
            .into_iter()
            .map(|i| i.source)
            .collect();
        assert_eq!(default_offered, vec!["peer_flac_ok"]);

        // `LossyFallback::Never`: also lossless-only.
        let never_offered: Vec<String> =
            alternates_for_with_policy(&flac_origin, &rest, LossyFallback::Never)
                .into_iter()
                .map(|i| i.source)
                .collect();
        assert_eq!(never_offered, vec!["peer_flac_ok"]);
    }

    #[test]
    fn alternates_prefer_lossless_and_reject_low_bitrate_lossy_under_auto_policy() {
        let flac_origin = with_quality(
            item("peer_a", "Wake Up", "a/01.flac"),
            "FLAC",
            Some("flac"),
            Some(950),
        );
        let rest = vec![
            group(
                "peer_mp3_320",
                vec![with_quality(
                    item("peer_mp3_320", "Wake Up", "b/01.mp3"),
                    "320kbps MP3",
                    Some("mp3"),
                    Some(320),
                )],
                0.95,
            ),
            group(
                "peer_mp3_128",
                vec![with_quality(
                    item("peer_mp3_128", "Wake Up", "c/01.mp3"),
                    "128kbps MP3",
                    Some("mp3"),
                    Some(128),
                )],
                0.92,
            ),
            group(
                "peer_flac_1",
                vec![with_quality(
                    item("peer_flac_1", "Wake Up", "d/01.flac"),
                    "FLAC",
                    Some("flac"),
                    Some(900),
                )],
                0.85,
            ),
            group(
                "peer_flac_2",
                vec![with_quality(
                    item("peer_flac_2", "Wake Up", "e/01.wav"),
                    "WAV",
                    Some("wav"),
                    Some(1411),
                )],
                0.80,
            ),
        ];

        // Under `LossyFallback::Auto`, same-tier lossless alternates always come first in
        // descending group-score order, followed by high-bitrate lossy; 128 kbps MP3 is rejected.
        let offered: Vec<String> =
            alternates_for_with_policy(&flac_origin, &rest, LossyFallback::Auto)
                .into_iter()
                .map(|i| i.source)
                .collect();
        assert_eq!(offered, vec!["peer_flac_1", "peer_flac_2", "peer_mp3_320"]);
    }

    #[test]
    fn alternates_enforce_bitrate_parity_for_high_bitrate_lossy_tracks() {
        let mp3_320 = with_quality(
            item("peer_a", "Wake Up", "a/01.mp3"),
            "320kbps MP3",
            Some("mp3"),
            Some(320),
        );
        let rest = vec![
            group(
                "peer_128",
                vec![with_quality(
                    item("peer_128", "Wake Up", "b/01.mp3"),
                    "128kbps MP3",
                    Some("mp3"),
                    Some(128),
                )],
                0.95,
            ),
            group(
                "peer_192",
                vec![with_quality(
                    item("peer_192", "Wake Up", "c/01.mp3"),
                    "192kbps MP3",
                    Some("mp3"),
                    Some(192),
                )],
                0.92,
            ),
            group(
                "peer_320",
                vec![with_quality(
                    item("peer_320", "Wake Up", "d/01.mp3"),
                    "320kbps MP3",
                    Some("mp3"),
                    Some(320),
                )],
                0.88,
            ),
            group(
                "peer_flac",
                vec![with_quality(
                    item("peer_flac", "Wake Up", "e/01.flac"),
                    "FLAC",
                    Some("flac"),
                    Some(900),
                )],
                0.85,
            ),
        ];

        // 128 kbps is rejected; same/better tier (320k MP3, FLAC) precedes 192k fallback.
        let offered: Vec<String> = alternates_for(&mp3_320, &rest)
            .into_iter()
            .map(|i| i.source)
            .collect();
        assert_eq!(offered, vec!["peer_320", "peer_flac", "peer_192"]);
    }

    #[test]
    fn source_pool_single_enforces_duration_version_and_quality_guards() {
        let mut flac = item("peer_a", "Wake Up", "a/01 - Wake Up.flac");
        flac.duration = Some(200);

        let mut too_long = item("peer_long", "Wake Up", "b/01 - Wake Up.flac");
        too_long.duration = Some(420);

        let live = item("peer_live", "Wake Up", "c/01 - Wake Up (Live).flac");

        let mp3_128 = with_quality(
            item("peer_128", "Wake Up", "d/01 - Wake Up.mp3"),
            "128kbps MP3",
            Some("mp3"),
            Some(128),
        );

        let mut ok_flac = item("peer_ok", "Wake Up", "e/01 - Wake Up.flac");
        ok_flac.duration = Some(215);

        let mut pool = SourcePool::single(vec![flac, too_long, live, mp3_128, ok_flac]);
        assert_eq!(pool.take_next(0).map(|i| i.source), Some("peer_ok".into()));
        assert!(pool.take_next(0).is_none());
    }

    #[test]
    fn version_compatible_accepts_deluxe_version_and_vetoes_live_parent_folder() {
        let mut studio = item(
            "peer_a",
            "Wake Up",
            "Music/Kowloon/Come Over/01 - Wake Up.flac",
        );
        studio.artist = "Kowloon".into();
        studio.album = "Come Over".into();

        // Benign (Deluxe Version) on title, album, and path is accepted.
        let mut deluxe = item(
            "peer_deluxe",
            "Wake Up (Deluxe Version)",
            "Music/Kowloon/Come Over (Deluxe Version)/01 - Wake Up (Deluxe Version).flac",
        );
        deluxe.artist = "Kowloon".into();
        deluxe.album = "Come Over (Deluxe Version)".into();
        assert!(version_compatible(&studio, &deluxe));

        // Unrequested live album folder is vetoed even when the filename stem is clean.
        let mut live_folder = item(
            "peer_live",
            "Wake Up",
            "Album (Live at Wembley)/01 - Wake Up.flac",
        );
        live_folder.artist = "Kowloon".into();
        live_folder.album = "Come Over".into();
        assert!(!version_compatible(&studio, &live_folder));

        // Band named "Live" is not falsely vetoed by its own artist folder/prefix.
        let mut band_live = item(
            "peer_a",
            "Lightning Crashes",
            "Music/Live/Throwing Copper/03 - Lightning Crashes.flac",
        );
        band_live.artist = "Live".into();
        band_live.album = "Throwing Copper".into();
        let mut band_live_alt = item(
            "peer_b",
            "Lightning Crashes",
            "Live/Throwing Copper/03 - Live - Lightning Crashes.flac",
        );
        band_live_alt.artist = "Live".into();
        band_live_alt.album = "Throwing Copper".into();
        assert!(version_compatible(&band_live, &band_live_alt));
    }
}
