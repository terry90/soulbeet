pub mod album;
pub mod context;
pub mod track;

pub use album::AlbumResult;
pub use context::{AutoDownloadSignal, SearchPrefill, SearchReset};
pub use track::TrackResult;

mod download_icon;
pub use download_icon::{DownloadIcon, DownloadRowState};

mod inline_track_panel;
mod inline_track_row;

mod search_bar;
pub use search_bar::SearchBar;

mod discography_heading;
pub use discography_heading::DiscographyHeading;

mod direct_escape;
pub use direct_escape::{direct_track_query, split_artist_title, DirectSearchEscape};

mod download_results;
pub use download_results::{
    apply_deselected_keys, group_backend_id, partition_items_by_backend, sort_groups_by,
    sort_merged_groups, track_selection_key, BackendPollState, BackendSearchStatus, CoverageBadge,
    DownloadResults, SourceSort,
};

mod toast;
pub use toast::{FallbackToast, FallbackToastData};

mod search_type_toggle;
pub use search_type_toggle::{SearchType, SearchTypeToggle};

use api::models::folder::Folder;
use api::models::user_settings::LossyFallback;
use dioxus::logger::tracing::{info, warn};
use dioxus::prelude::*;
use shared::backends::{BackendMeta, Delivery, SLSKD};
use shared::download::{
    AutoDownloadEvent, DownloadQuery, DownloadableGroup, DownloadableItem, EnqueueStatus,
    QueuedDownload, SearchState as DownloadSearchState,
};
use shared::metadata::{
    asks_no_title, Album, AlbumWithTracks, ArtistSummary, Discography, SearchResult, Track,
};
use soulbeet_i18n::{use_i18n, Translator};
use std::collections::{HashMap, HashSet};

use crate::settings_context::use_settings;
use crate::{friendly_error, use_auth, use_system_health, Auth, SystemStatus};

/// The sources a search found, to pick files from, and the search IDs a pick
/// names (one fallback `search_id` plus per-backend IDs for multi-backend searches).
#[derive(Clone, PartialEq, Debug)]
pub struct SourceChoices {
    /// Fallback search_id (e.g. from `FallbackToast` or single-backend search).
    pub search_id: String,
    /// Per-backend search IDs (`backend_id -> search_id`) for multi-backend manual searches.
    pub search_ids_by_backend: HashMap<String, String>,
    pub groups: Vec<DownloadableGroup>,
    /// Why the search may have found nothing, as the backend says it (`SearchStats`).
    pub unanswered_note: Option<String>,
    /// Live per-backend polling status (populated for multi-backend searches).
    pub backend_statuses: Vec<BackendSearchStatus>,
}

impl SourceChoices {
    /// Wraps a single stored search (such as `AutoDownloadEvent::FallbackToManual`).
    pub fn single(
        search_id: String,
        mut groups: Vec<DownloadableGroup>,
        unanswered_note: Option<String>,
    ) -> Self {
        sort_merged_groups(&mut groups);
        Self {
            search_id,
            search_ids_by_backend: HashMap::new(),
            groups,
            unanswered_note,
            backend_statuses: Vec::new(),
        }
    }

    /// Resolves the stored `search_id` that owns items from `backend_id`.
    pub fn search_id_for_backend(&self, backend_id: &str) -> String {
        self.search_ids_by_backend
            .get(backend_id)
            .cloned()
            .unwrap_or_else(|| self.search_id.clone())
    }

    /// Merges a backend's poll results into `self.groups`, ensuring every item carries
    /// its backend ID, deduplicating per `(backend, source, group_id)`, and keeping
    /// `Delivery::AsFound` groups sorted ahead of `Delivery::LossyOnly` by score desc.
    pub fn merge_backend_groups(
        &mut self,
        backend_id: &str,
        incoming: Vec<DownloadableGroup>,
        unanswered_note: Option<String>,
    ) {
        if self.unanswered_note.is_none() {
            self.unanswered_note = unanswered_note;
        }
        for mut new_group in incoming {
            for item in &mut new_group.items {
                if item.backend.is_empty() {
                    item.backend = backend_id.to_string();
                }
            }
            if let Some(pos) = self.groups.iter().position(|x| {
                group_backend_id(x) == Some(backend_id)
                    && x.source == new_group.source
                    && x.group_id == new_group.group_id
            }) {
                self.groups[pos] = new_group;
            } else {
                self.groups.push(new_group);
            }
        }
        sort_merged_groups(&mut self.groups);
        let count = self
            .groups
            .iter()
            .filter(|g| group_backend_id(g) == Some(backend_id))
            .count();
        if let Some(st) = self
            .backend_statuses
            .iter_mut()
            .find(|s| s.id == backend_id)
        {
            st.group_count = count;
        }
    }
}

/// Filters enabled download backends for manual source search according to the
/// user's `lossy_fallback` preference.
///
/// When `lossy_fallback == LossyFallback::Never`, backends whose delivery is
/// `Delivery::LossyOnly` (such as YouTube Music) are excluded so manual search
/// honors the user's lossless-only preference. Falls back to the default backend
/// (`(None, SLSKD)`) when `resolved_backends` is empty.
pub fn filter_manual_search_backends(
    resolved_backends: Vec<BackendMeta>,
    lossy_fallback: LossyFallback,
) -> Vec<(Option<String>, BackendMeta)> {
    if resolved_backends.is_empty() {
        return vec![(None, SLSKD)];
    }
    resolved_backends
        .into_iter()
        .filter(|m| {
            !(lossy_fallback == LossyFallback::Never && m.delivery == Delivery::LossyOnly)
        })
        .map(|m| (Some(m.id.to_string()), m))
        .collect()
}

/// Starts parallel manual source searches across every enabled download backend
/// permitted by the user's `lossy_fallback` setting, polling concurrently and
/// streaming merged groups into `download_options`.
///
/// Falls back to a single default-backend search (`backend: None`) when the
/// enabled backend list is empty or cannot be fetched.
#[allow(clippy::too_many_arguments)]
pub async fn run_multi_backend_source_search(
    auth: Auth,
    query: DownloadQuery,
    enabled_backends: Vec<BackendMeta>,
    mut download_options: Signal<Option<SourceChoices>>,
    mut source_searching: Signal<bool>,
    mut download_error: Signal<String>,
    gen_signal: Signal<u64>,
    expected_gen: u64,
) {
    let t = crate::i18n::active_translator();
    source_searching.set(true);
    download_error.set(String::new());

    let (resolved_backends, lossy_fallback) = futures::future::join(
        async {
            if !enabled_backends.is_empty() {
                enabled_backends
            } else {
                auth.call(api::get_enabled_download_backends())
                    .await
                    .ok()
                    .unwrap_or_default()
            }
        },
        async {
            auth.call(api::get_user_settings())
                .await
                .ok()
                .map(|s| s.lossy_fallback)
                .unwrap_or_default()
        },
    )
    .await;

    if *gen_signal.peek() != expected_gen {
        return;
    }

    // (explicit backend field for DownloadQuery, metadata for display/tracking)
    let had_resolved_backends = !resolved_backends.is_empty();
    let resolved_backends = if query.is_direct() {
        resolved_backends
            .into_iter()
            .filter(BackendMeta::supports_direct_search)
            .collect()
    } else {
        resolved_backends
    };
    if query.is_direct() && had_resolved_backends && resolved_backends.is_empty() {
        download_options.set(Some(SourceChoices {
            search_id: String::new(),
            search_ids_by_backend: HashMap::new(),
            groups: vec![],
            unanswered_note: Some(t.search_no_direct_source().to_string()),
            backend_statuses: vec![],
        }));
        source_searching.set(false);
        return;
    }
    let targets = filter_manual_search_backends(resolved_backends, lossy_fallback);
    if targets.is_empty() {
        download_options.set(Some(SourceChoices {
            search_id: String::new(),
            search_ids_by_backend: HashMap::new(),
            groups: vec![],
            unanswered_note: Some(t.search_lossy_hidden_note().to_string()),
            backend_statuses: vec![],
        }));
        source_searching.set(false);
        return;
    }

    download_options.set(Some(SourceChoices {
        search_id: String::new(),
        search_ids_by_backend: HashMap::new(),
        groups: vec![],
        unanswered_note: None,
        backend_statuses: targets
            .iter()
            .map(|(_, meta)| BackendSearchStatus {
                id: meta.id.to_string(),
                name: meta.name.to_string(),
                delivery: meta.delivery,
                state: BackendPollState::Searching,
                group_count: 0,
                warning: None,
            })
            .collect(),
    }));

    let tasks = targets.into_iter().map(|(explicit_backend, meta)| {
        let q = DownloadQuery {
            backend: explicit_backend,
            ..query.clone()
        };
        async move {
            let search_id = match auth.call(api::start_download_search(q)).await {
                Ok(id) => id,
                Err(e) => {
                    warn!("Failed to start {} download search: {:?}", meta.id, e);
                    if *gen_signal.peek() == expected_gen {
                        let msg = friendly_error(&e);
                        download_options.with_mut(|current| {
                            if let Some(choices) = current.as_mut() {
                                if let Some(st) =
                                    choices.backend_statuses.iter_mut().find(|s| s.id == meta.id)
                                {
                                    st.state = BackendPollState::Failed;
                                    st.warning = Some(msg);
                                }
                            }
                        });
                    }
                    return;
                }
            };

            if *gen_signal.peek() != expected_gen {
                return;
            }

            download_options.with_mut(|current| {
                if let Some(choices) = current.as_mut() {
                    if choices.search_id.is_empty() {
                        choices.search_id = search_id.clone();
                    }
                    choices
                        .search_ids_by_backend
                        .insert(meta.id.to_string(), search_id.clone());
                }
            });

            loop {
                if *gen_signal.peek() != expected_gen {
                    break;
                }
                match auth
                    .call(api::poll_download_search(api::PollQuery {
                        search_id: search_id.clone(),
                    }))
                    .await
                {
                    Ok(response) => {
                        if *gen_signal.peek() != expected_gen {
                            break;
                        }
                        let done = response.state != DownloadSearchState::InProgress;
                        download_options.with_mut(|current| {
                            if let Some(choices) = current.as_mut() {
                                choices.merge_backend_groups(
                                    meta.id,
                                    response.groups,
                                    response.stats.unanswered_note,
                                );
                                if done {
                                    if let Some(st) = choices
                                        .backend_statuses
                                        .iter_mut()
                                        .find(|s| s.id == meta.id)
                                    {
                                        st.state = BackendPollState::Done;
                                    }
                                }
                            }
                        });
                        if done {
                            break;
                        }
                        crate::sleep_ms(350).await;
                    }
                    Err(e) => {
                        info!("Failed to poll {} search: {:?}", meta.id, e);
                        if *gen_signal.peek() == expected_gen {
                            let msg = friendly_error(&e);
                            download_options.with_mut(|current| {
                                if let Some(choices) = current.as_mut() {
                                    if let Some(st) = choices
                                        .backend_statuses
                                        .iter_mut()
                                        .find(|s| s.id == meta.id)
                                    {
                                        st.state = BackendPollState::Failed;
                                        st.warning = Some(msg);
                                    }
                                }
                            });
                        }
                        break;
                    }
                }
            }
        }
    });

    futures::future::join_all(tasks).await;

    if *gen_signal.peek() == expected_gen {
        source_searching.set(false);
    }
}

/// Aggregated outcome of submitting hand-picked items across one or more download backends.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DownloadSubmissionOutcome {
    /// Total number of tracks newly enqueued (`EnqueueStatus::Enqueued`) across all backends.
    pub queued_count: usize,
    /// Number of selected tracks already downloading in one of the user's batches.
    pub already_running_count: usize,
    /// Display names of backends where at least one track was newly enqueued.
    pub queued_backends: Vec<String>,
    /// Selection keys (`track_selection_key`) of items that succeeded (enqueued or already running)
    /// so partial failures can uncheck them immediately and avoid double-submission on retry.
    pub succeeded_item_keys: Vec<String>,
    /// Per-backend failures (`(backend_display_name, error_message)`).
    pub failed_backends: Vec<(String, String)>,
}

impl DownloadSubmissionOutcome {
    /// True when every selected item succeeded (enqueued or already running) with no failures.
    pub fn is_full_success(&self) -> bool {
        (self.queued_count > 0 || self.already_running_count > 0) && self.failed_backends.is_empty()
    }

    /// True when at least one item succeeded and at least one item or backend failed.
    pub fn is_partial(&self) -> bool {
        (self.queued_count > 0 || self.already_running_count > 0)
            && !self.failed_backends.is_empty()
    }

    /// Localized human-readable confirmation summary for queued tracks.
    pub fn confirmation_message_localized(
        &self,
        single_album_title: Option<&str>,
        t: Translator,
    ) -> String {
        if self.queued_count == 0 && self.already_running_count > 0 {
            return t.search_already_downloading(self.already_running_count as u64);
        }
        if self.queued_count == 1 {
            return t.search_queued_n_download(1);
        }
        if let Some(title) = single_album_title.map(str::trim).filter(|t| !t.is_empty()) {
            return t.search_queued_album_download(self.queued_count as u64, title);
        }
        t.search_queued_n_download(self.queued_count as u64)
    }

    /// Human-readable confirmation summary for queued tracks.
    pub fn confirmation_message(&self, single_album_title: Option<&str>) -> String {
        self.confirmation_message_localized(
            single_album_title,
            crate::i18n::active_translator(),
        )
    }

    /// Localized inline error summary covering total or partial submission failures.
    pub fn error_summary_localized(&self, t: Translator) -> Option<String> {
        if self.failed_backends.is_empty() {
            return None;
        }
        let failures: Vec<String> = self
            .failed_backends
            .iter()
            .map(|(name, err)| {
                if name.is_empty() {
                    err.clone()
                } else {
                    format!("{name}: {err}")
                }
            })
            .collect();
        if self.queued_count > 0 {
            Some(t.search_queued_partial_fail(self.queued_count as u64, failures.join("; ")))
        } else if self.already_running_count > 0 {
            Some(t.search_running_partial_fail(
                self.already_running_count as u64,
                failures.join("; "),
            ))
        } else {
            Some(failures.join(" · "))
        }
    }

    /// Inline error summary covering total or partial submission failures.
    pub fn error_summary(&self) -> Option<String> {
        self.error_summary_localized(crate::i18n::active_translator())
    }
}

/// Returns the shared non-empty album title when every selected item belongs to the same album.
pub fn common_album_title(items: &[DownloadableItem]) -> Option<String> {
    let first = items.first()?.album.trim();
    if first.is_empty() {
        return None;
    }
    items
        .iter()
        .all(|item| item.album.trim().eq_ignore_ascii_case(first))
        .then(|| first.to_string())
}

fn push_unique_string(target: &mut Vec<String>, value: String) {
    if !target.contains(&value) {
        target.push(value);
    }
}

/// Folds one backend's `api::download` response into `outcome`, counting only items whose
/// `EnqueueStatus` succeeded and recording per-item failures and succeeded selection keys.
pub fn record_backend_outcome_localized(
    outcome: &mut DownloadSubmissionOutcome,
    display_name: String,
    batch: &[DownloadableItem],
    result: Result<Vec<QueuedDownload>, String>,
    t: Translator,
) {
    match result {
        Err(err_msg) => {
            outcome.failed_backends.push((display_name, err_msg));
        }
        Ok(queued_items) => {
            if batch.is_empty() {
                return;
            }
            if queued_items.is_empty() {
                outcome
                    .failed_backends
                    .push((display_name, t.search_no_tracks_queued().to_string()));
                return;
            }

            // Match each returned QueuedDownload back to the submitted batch item.
            // Pass 1 matches exact (id, source). Pass 2 handles enqueue-time failover where
            // the backend substituted an alternate peer at the same slot index.
            let mut batch_matched = vec![false; batch.len()];
            let mut q_to_batch: Vec<Option<usize>> = vec![None; queued_items.len()];

            for (q_idx, q) in queued_items.iter().enumerate() {
                if let Some(b_idx) = batch.iter().enumerate().position(|(idx, item)| {
                    !batch_matched[idx] && item.id == q.item && item.source == q.source
                }) {
                    batch_matched[b_idx] = true;
                    q_to_batch[q_idx] = Some(b_idx);
                }
            }
            for (q_idx, q) in queued_items.iter().enumerate() {
                if q_to_batch[q_idx].is_some() {
                    continue;
                }
                if let Some(b_idx) = batch
                    .iter()
                    .enumerate()
                    .position(|(idx, item)| !batch_matched[idx] && item.id == q.item)
                {
                    batch_matched[b_idx] = true;
                    q_to_batch[q_idx] = Some(b_idx);
                } else if queued_items.len() == batch.len() && !batch_matched[q_idx] {
                    batch_matched[q_idx] = true;
                    q_to_batch[q_idx] = Some(q_idx);
                }
            }

            let mut batch_enqueued = 0usize;
            let mut error_counts: Vec<(String, usize)> = Vec::new();
            let mut record_err = |msg: String| {
                if let Some((_, count)) = error_counts.iter_mut().find(|(m, _)| *m == msg) {
                    *count += 1;
                } else {
                    error_counts.push((msg, 1));
                }
            };

            for (q_idx, q) in queued_items.iter().enumerate() {
                match &q.status {
                    EnqueueStatus::Enqueued => {
                        batch_enqueued += 1;
                        outcome.queued_count += 1;
                        if let Some(b_idx) = q_to_batch[q_idx] {
                            push_unique_string(
                                &mut outcome.succeeded_item_keys,
                                track_selection_key(&batch[b_idx]),
                            );
                        }
                    }
                    EnqueueStatus::AlreadyRunning => {
                        outcome.already_running_count += 1;
                        if let Some(b_idx) = q_to_batch[q_idx] {
                            push_unique_string(
                                &mut outcome.succeeded_item_keys,
                                track_selection_key(&batch[b_idx]),
                            );
                        }
                    }
                    EnqueueStatus::AlreadyInFlight(cause) => {
                        let msg = if cause.raw.trim().is_empty() {
                            t.search_transfer_in_flight().to_string()
                        } else {
                            cause.raw.trim().to_string()
                        };
                        record_err(msg);
                    }
                    EnqueueStatus::Failed(failure) => {
                        let msg = if failure.message.trim().is_empty() {
                            t.search_enqueue_failed().to_string()
                        } else {
                            failure.message.trim().to_string()
                        };
                        record_err(msg);
                    }
                }
            }

            let unanswered = batch_matched.iter().filter(|&&matched| !matched).count();
            if unanswered > 0 {
                record_err(t.search_backend_unanswered(unanswered as u64));
            }

            if batch_enqueued > 0 && !display_name.is_empty() {
                push_unique_string(&mut outcome.queued_backends, display_name.clone());
            }

            if !error_counts.is_empty() {
                let formatted: Vec<String> = error_counts
                    .into_iter()
                    .map(|(msg, count)| {
                        if count > 1 {
                            t.search_msg_n_tracks(count as u64, msg)
                        } else {
                            msg
                        }
                    })
                    .collect();
                outcome
                    .failed_backends
                    .push((display_name, formatted.join("; ")));
            }
        }
    }
}

/// Folds one backend's `api::download` response into `outcome`, counting only items whose
/// `EnqueueStatus` succeeded and recording per-item failures and succeeded selection keys.
pub fn record_backend_outcome(
    outcome: &mut DownloadSubmissionOutcome,
    display_name: String,
    batch: &[DownloadableItem],
    result: Result<Vec<QueuedDownload>, String>,
) {
    record_backend_outcome_localized(
        outcome,
        display_name,
        batch,
        result,
        crate::i18n::active_translator(),
    );
}

/// Submits hand-picked `items` to `api::download`, partitioning by `item.backend` so
/// each request honors the server's single-backend-per-request contract and passes
/// the matching backend `search_id`.
///
/// Aggregates succeeded counts across all selected backends, records exact succeeded
/// item selection keys so partial retries never double-submit already-queued tracks,
/// and reports both request-level and per-item enqueue failures clearly.
pub async fn submit_multi_backend_download(
    auth: Auth,
    choices: &SourceChoices,
    items: Vec<DownloadableItem>,
) -> DownloadSubmissionOutcome {
    let t = crate::i18n::active_translator();
    let by_backend = partition_items_by_backend(items);
    let tasks = by_backend.into_iter().map(|(backend_id, batch)| {
        let search_id = choices.search_id_for_backend(&backend_id);
        let display_name = if backend_id.is_empty() {
            String::new()
        } else {
            shared::backends::name(&backend_id).to_string()
        };
        let request_items = batch.clone();
        async move {
            let res = auth
                .call(api::download(api::DownloadRequest {
                    items: request_items,
                    search_id,
                }))
                .await;
            (backend_id, display_name, batch, res)
        }
    });

    let results = futures::future::join_all(tasks).await;
    let mut outcome = DownloadSubmissionOutcome::default();
    for (backend_id, display_name, batch, res) in results {
        match res {
            Ok(queued_items) => {
                info!(
                    "Download request completed on backend {} ({} entries)",
                    backend_id,
                    queued_items.len()
                );
                record_backend_outcome_localized(
                    &mut outcome,
                    display_name,
                    &batch,
                    Ok(queued_items),
                    t,
                );
            }
            Err(e) => {
                warn!("Failed to start downloads on {}: {:?}", backend_id, e);
                record_backend_outcome_localized(
                    &mut outcome,
                    display_name,
                    &batch,
                    Err(friendly_error(&e)),
                    t,
                );
            }
        }
    }
    outcome
}

/// A download query for `album`.
pub fn album_query(album: &Album) -> DownloadQuery {
    DownloadQuery::new(vec![]).album(album.clone())
}

/// The artist whose albums a search lists: one given with no title.
pub fn discography_artist(artist: Option<String>, query: &str) -> Option<String> {
    artist.filter(|_| asks_no_title(query))
}

/// What an artist-only search listed.
#[derive(Clone, PartialEq, Debug)]
pub struct Listed {
    /// The name searched for.
    pub name: String,
    /// The artist whose albums are listed; None when no artist carries the name.
    pub artist: Option<ArtistSummary>,
    /// The other artists carrying the name.
    pub others: Vec<ArtistSummary>,
    pub albums_complete: bool,
    pub singles_complete: bool,
    pub shown: usize,
}

/// The listing of the search for `name` and its rows, from what it found.
pub fn listed_from(name: String, found: Option<Discography>) -> (Listed, Vec<SearchResult>) {
    let Some(found) = found else {
        let listed = Listed {
            name,
            artist: None,
            others: vec![],
            albums_complete: true,
            singles_complete: true,
            shown: 0,
        };
        return (listed, vec![]);
    };
    let listed = Listed {
        name,
        artist: Some(found.artist),
        others: found.others,
        albums_complete: found.albums_complete,
        singles_complete: found.singles_complete,
        shown: found.albums.len(),
    };
    let rows = found.albums.into_iter().map(SearchResult::Album).collect();
    (listed, rows)
}

/// What a search that found nothing says (localized).
pub fn empty_message_localized(listed: Option<&Listed>, t: Translator) -> String {
    match listed {
        Some(Listed {
            artist: Some(artist),
            ..
        }) => t.search_no_releases_mb(&artist.name),
        Some(Listed { name, .. }) => t.search_no_artist_mb(name),
        None => t.search_no_signals().to_string(),
    }
}

/// What a search that found nothing says.
pub fn empty_message(listed: Option<&Listed>) -> String {
    empty_message_localized(listed, crate::i18n::active_translator())
}

/// Standalone Studio multi-backend search component (reusable outside the web shell).
#[component]
pub fn Search() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut settings = use_settings();
    let mut search_results = use_signal::<Option<Vec<SearchResult>>>(|| None);
    // Set while the results are an artist's albums.
    let mut listed = use_signal::<Option<Listed>>(|| None);
    let mut search = use_signal(String::new);
    let mut artist = use_signal::<Option<String>>(|| None);
    let mut artist_open = use_signal(|| false);
    let mut search_type = use_signal(|| settings.last_search_type());
    let mut loading = use_signal(|| false);
    let mut source_searching = use_signal(|| false);
    let mut source_search_gen = use_signal(|| 0u64);
    let mut expanded_albums = use_signal::<HashSet<String>>(HashSet::new);
    let mut album_cache = use_signal::<HashMap<String, AlbumWithTracks>>(HashMap::new);
    let mut download_options = use_signal::<Option<SourceChoices>>(|| None);
    let mut is_downloading = use_signal(|| false);
    let mut download_error = use_signal(String::new);
    let mut deselect_keys = use_signal(Vec::<String>::new);
    let mut search_error = use_signal(String::new);
    let mut enabled_backends = use_signal::<Vec<BackendMeta>>(Vec::new);
    let search_reset = try_use_context::<SearchReset>();
    let search_prefill = try_use_context::<SearchPrefill>();

    let system_health = use_system_health();

    // Download state tracking
    let mut download_states = use_signal::<HashMap<String, DownloadRowState>>(HashMap::new);
    let mut batch_to_item = use_signal::<HashMap<String, String>>(HashMap::new);
    let mut user_folder = use_signal::<Option<Folder>>(|| None);
    let mut fallback_toasts = use_signal::<Vec<FallbackToastData>>(Vec::new);
    let mut batch_to_name = use_signal::<HashMap<String, String>>(HashMap::new);

    let mut synced = use_signal(|| false);

    use_effect(move || {
        if settings.is_loaded() && !synced() {
            search_type.set(settings.last_search_type());
            synced.set(true);
        }
    });

    use_effect(move || {
        let current_type = search_type();
        if synced() {
            spawn(async move {
                let _ = settings.set_last_search_type(current_type).await;
            });
        }
    });

    use_future(move || async move {
        if let Ok(folder) = auth.call(api::get_user_folder()).await {
            user_folder.set(folder);
        }
    });

    use_future(move || async move {
        if let Ok(list) = auth.call(api::get_enabled_download_backends()).await {
            enabled_backends.set(list);
        }
    });

    use_effect(move || {
        if let Some(reset) = search_reset {
            if reset.0() > 0 {
                let next_gen = source_search_gen.peek().wrapping_add(1);
                source_search_gen.set(next_gen);
                search_results.set(None);
                listed.set(None);
                search_error.set(String::new());
                download_error.set(String::new());
                download_options.set(None);
                search.set(String::new());
                artist.set(None);
                artist_open.set(false);
                expanded_albums.write().clear();
                album_cache.write().clear();
                loading.set(false);
                source_searching.set(false);
            }
        }
    });

    let mut pending_events = use_signal::<Vec<AutoDownloadEvent>>(Vec::new);
    let auto_dl = try_use_context::<AutoDownloadSignal>();
    use_effect(move || {
        let Some(mut ctx) = auto_dl else { return };
        let Some(event) = (ctx.0)() else { return };
        (ctx.0).set(None);

        let mut events_to_process = pending_events.peek().clone();
        events_to_process.push(event);
        let mut still_pending = Vec::new();

        for event in events_to_process {
            let batch_id = match &event {
                AutoDownloadEvent::Searching { batch_id, .. }
                | AutoDownloadEvent::ScoringResults { batch_id, .. }
                | AutoDownloadEvent::PickedSource { batch_id, .. }
                | AutoDownloadEvent::Downloading { batch_id }
                | AutoDownloadEvent::FallbackToManual { batch_id, .. }
                | AutoDownloadEvent::Failed { batch_id, .. } => batch_id.clone(),
            };

            let item_id = batch_to_item.peek().get(&batch_id).cloned();
            let Some(item_id) = item_id else {
                still_pending.push(event);
                continue;
            };

            match event {
                AutoDownloadEvent::Searching { .. } | AutoDownloadEvent::ScoringResults { .. } => {
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Searching);
                    if let Some(cached) = album_cache.peek().get(&item_id) {
                        let mut states = download_states.write();
                        for track in &cached.tracks {
                            states.insert(track.id.clone(), DownloadRowState::Searching);
                        }
                    }
                }
                AutoDownloadEvent::PickedSource { .. } | AutoDownloadEvent::Downloading { .. } => {
                    let item_id_timer = item_id.clone();
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Done);
                    if let Some(cached) = album_cache.peek().get(&item_id) {
                        let mut states = download_states.write();
                        for track in &cached.tracks {
                            states.insert(track.id.clone(), DownloadRowState::Done);
                        }
                    }
                    spawn(async move {
                        crate::sleep_ms(5000).await;
                        let current = download_states.peek().get(&item_id_timer).cloned();
                        if matches!(current, Some(DownloadRowState::Done)) {
                            download_states
                                .write()
                                .insert(item_id_timer, DownloadRowState::Idle);
                        }
                    });
                }
                AutoDownloadEvent::FallbackToManual {
                    batch_id,
                    search_id,
                    results,
                    reason,
                    ..
                } => {
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Idle);
                    let track_name = batch_to_name
                        .peek()
                        .get(&batch_id)
                        .cloned()
                        .unwrap_or(item_id.clone());
                    let toast_id = batch_id.clone();
                    fallback_toasts.write().push(FallbackToastData {
                        id: batch_id,
                        track_name,
                        search_id,
                        results,
                        reason,
                    });
                    spawn(async move {
                        crate::sleep_ms(8000).await;
                        fallback_toasts.write().retain(|t| t.id != toast_id);
                    });
                }
                AutoDownloadEvent::Failed { failure, .. } => {
                    download_states
                        .write()
                        .insert(item_id, DownloadRowState::Failed(failure.message));
                }
            }
        }
        pending_events.set(still_pending);
    });

    use_effect(move || {
        let _trigger = batch_to_item.read().len();
        if pending_events.peek().is_empty() {
            return;
        }
        let events = pending_events.peek().clone();
        let mut still_pending = Vec::new();
        for event in events {
            let batch_id = match &event {
                AutoDownloadEvent::Searching { batch_id, .. }
                | AutoDownloadEvent::ScoringResults { batch_id, .. }
                | AutoDownloadEvent::PickedSource { batch_id, .. }
                | AutoDownloadEvent::Downloading { batch_id }
                | AutoDownloadEvent::FallbackToManual { batch_id, .. }
                | AutoDownloadEvent::Failed { batch_id, .. } => batch_id.clone(),
            };
            let item_id = batch_to_item.peek().get(&batch_id).cloned();
            let Some(item_id) = item_id else {
                still_pending.push(event);
                continue;
            };
            match event {
                AutoDownloadEvent::Searching { .. } | AutoDownloadEvent::ScoringResults { .. } => {
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Searching);
                    if let Some(cached) = album_cache.peek().get(&item_id) {
                        let mut states = download_states.write();
                        for track in &cached.tracks {
                            states.insert(track.id.clone(), DownloadRowState::Searching);
                        }
                    }
                }
                AutoDownloadEvent::PickedSource { .. } | AutoDownloadEvent::Downloading { .. } => {
                    let item_id_timer = item_id.clone();
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Done);
                    if let Some(cached) = album_cache.peek().get(&item_id) {
                        let mut states = download_states.write();
                        for track in &cached.tracks {
                            states.insert(track.id.clone(), DownloadRowState::Done);
                        }
                    }
                    spawn(async move {
                        crate::sleep_ms(5000).await;
                        let current = download_states.peek().get(&item_id_timer).cloned();
                        if matches!(current, Some(DownloadRowState::Done)) {
                            download_states
                                .write()
                                .insert(item_id_timer, DownloadRowState::Idle);
                        }
                    });
                }
                AutoDownloadEvent::FallbackToManual {
                    batch_id,
                    search_id,
                    results,
                    reason,
                    ..
                } => {
                    download_states
                        .write()
                        .insert(item_id.clone(), DownloadRowState::Idle);
                    let track_name = batch_to_name
                        .peek()
                        .get(&batch_id)
                        .cloned()
                        .unwrap_or(item_id.clone());
                    let toast_id = batch_id.clone();
                    fallback_toasts.write().push(FallbackToastData {
                        id: batch_id,
                        track_name,
                        search_id,
                        results,
                        reason,
                    });
                    spawn(async move {
                        crate::sleep_ms(8000).await;
                        fallback_toasts.write().retain(|t| t.id != toast_id);
                    });
                }
                AutoDownloadEvent::Failed { failure, .. } => {
                    download_states
                        .write()
                        .insert(item_id, DownloadRowState::Failed(failure.message));
                }
            }
        }
        pending_events.set(still_pending);
    });

    if !auth.is_logged_in() {
        info!("User not logged in");
        return rsx! {};
    }

    let mut start_auto_download = move |item_id: String, query: DownloadQuery| {
        if user_folder.read().is_none() {
            return;
        }
        download_states
            .write()
            .insert(item_id.clone(), DownloadRowState::Searching);

        if expanded_albums.read().contains(&item_id) {
            if let Some(cached) = album_cache.read().get(&item_id) {
                let mut states = download_states.write();
                for track in &cached.tracks {
                    states.insert(track.id.clone(), DownloadRowState::Searching);
                }
            }
        }

        let display_name = query
            .album
            .as_ref()
            .map(|a| a.title.clone())
            .or_else(|| {
                query
                    .tracks
                    .first()
                    .map(|t| format!("{} - {}", t.artist, t.title))
            })
            .unwrap_or_else(|| t.modal_unknown().to_string());

        spawn(async move {
            let result = auth
                .call(api::auto_download(api::AutoDownloadRequest { query }))
                .await;

            match result {
                Ok(api::AutoDownloadResult::Accepted { batch_id }) => {
                    batch_to_item.write().insert(batch_id.clone(), item_id);
                    batch_to_name.write().insert(batch_id, display_name);
                }
                Ok(api::AutoDownloadResult::Error(failure)) => {
                    download_states
                        .write()
                        .insert(item_id, DownloadRowState::Failed(failure.message));
                }
                Err(e) => {
                    download_states
                        .write()
                        .insert(item_id, DownloadRowState::Failed(e.to_string()));
                }
            }
        });
    };

    let mut handle_auto_download = move |item_id: String, query: DownloadQuery| {
        start_auto_download(item_id, query);
    };

    let mut open_source_picker = move |query: DownloadQuery| {
        deselect_keys.set(Vec::new());
        let next_gen = source_search_gen.peek().wrapping_add(1);
        source_search_gen.set(next_gen);
        let backends = enabled_backends.peek().clone();
        spawn(run_multi_backend_source_search(
            auth,
            query,
            backends,
            download_options,
            source_searching,
            download_error,
            source_search_gen,
            next_gen,
        ));
    };

    let mut start_search = move || {
        download_error.set(String::new());
        deselect_keys.set(Vec::new());
        let next_gen = source_search_gen.peek().wrapping_add(1);
        source_search_gen.set(next_gen);
        download_options.set(None);
        source_searching.set(false);
        search_error.set(String::new());
        loading.set(true);
    };

    let list_discography = move |name: String, chosen: Option<String>| async move {
        start_search();
        let found = auth
            .call(api::artist_discography(api::DiscographyQuery {
                artist: name.clone(),
                mbid: chosen,
            }))
            .await;
        match found {
            Ok(found) => {
                let (listing, rows) = listed_from(name, found);
                listed.set(Some(listing));
                search_results.set(Some(rows));
            }
            Err(e) => search_error.set(friendly_error(&e)),
        }
        loading.set(false);
    };

    let perform_search = move || async move {
        if let Some(name) = discography_artist(artist(), &search()) {
            return list_discography(name, None).await;
        }
        start_search();

        let query_data = api::SearchQuery {
            artist: artist(),
            query: search(),
        };

        let result = match search_type() {
            SearchType::Album => auth.call(api::search_album(query_data)).await,
            SearchType::Track => auth.call(api::search_track(query_data)).await,
        };

        match result {
            Ok(data) => {
                listed.set(None);
                search_results.set(Some(data));
            }
            Err(e) => search_error.set(friendly_error(&e)),
        }
        loading.set(false);
    };

    use_effect(move || {
        if let Some(mut prefill) = search_prefill {
            if let Some((prefill_artist, prefill_query)) = (prefill.0)() {
                artist.set(Some(prefill_artist));
                search.set(prefill_query);
                (prefill.0).set(None);
                spawn(perform_search());
            }
        }
    });

    let mut toggle_expand = move |album_id: String| {
        let is_expanded = expanded_albums.read().contains(&album_id);
        if is_expanded {
            expanded_albums.write().remove(&album_id);
        } else {
            expanded_albums.write().insert(album_id.clone());
            let needs_fetch = !album_cache.read().contains_key(&album_id);
            if needs_fetch {
                let aid = album_id.clone();
                spawn(async move {
                    match auth
                        .call(api::find_album(api::AlbumQuery { id: aid.clone() }))
                        .await
                    {
                        Ok(album_data) => {
                            album_cache.write().insert(aid, album_data);
                        }
                        Err(e) => {
                            info!("Failed to fetch album details for {}: {:?}", aid, e);
                            expanded_albums.write().remove(&aid);
                        }
                    }
                });
            }
        }
    };

    let mut handle_track_download = move |track: Track| {
        start_auto_download(track.id.clone(), DownloadQuery::from(track));
    };

    rsx! {
      div {
        class: "w-full max-w-4xl space-y-6 mx-auto",

        if let Some(choices) = download_options.read().clone() {
          DownloadResults {
            results: choices.groups.clone(),
            backend_statuses: choices.backend_statuses.clone(),
            unanswered_note: choices.unanswered_note.clone(),
            error_message: {
                let err = download_error();
                (!err.is_empty()).then_some(err)
            },
            deselect_keys: Some(deselect_keys),
            is_searching: source_searching(),
            is_downloading,
            on_download: move |items| {
                let choices_c = choices.clone();
                spawn(async move {
                    download_error.set(String::new());
                    let outcome = submit_multi_backend_download(auth, &choices_c, items).await;
                    is_downloading.set(false);
                    if let Some(err) = outcome.error_summary_localized(t) {
                        if !outcome.succeeded_item_keys.is_empty() {
                            deselect_keys.set(outcome.succeeded_item_keys.clone());
                        }
                        download_error.set(err);
                    } else if outcome.is_full_success() {
                        deselect_keys.set(Vec::new());
                        let next_gen = source_search_gen.peek().wrapping_add(1);
                        source_search_gen.set(next_gen);
                        download_options.set(None);
                        source_searching.set(false);
                    }
                });
            },
            on_back: move |_| {
                deselect_keys.set(Vec::new());
                let next_gen = source_search_gen.peek().wrapping_add(1);
                source_search_gen.set(next_gen);
                download_options.set(None);
                download_error.set(String::new());
                source_searching.set(false);
            },
          }
        } else {
          div { class: "w-full space-y-2",
            SearchBar {
              search,
              artist,
              artist_open,
              search_type,
              loading: loading(),
              on_search: move |_| {
                  spawn(perform_search());
              },
            }

            SystemStatus { health: system_health.get(), navidrome_status: auth.navidrome_status() }
          }

          if !search_error().is_empty() {
            p { class: "text-[13px] text-beet-crimson-text bg-beet-crimson-surface border border-beet-crimson-text/30 rounded-[10px] px-4 py-2.5",
              "{search_error}"
            }
          }
          if !download_error().is_empty() {
            p { class: "text-[13px] text-beet-crimson-text bg-beet-crimson-surface border border-beet-crimson-text/30 rounded-[10px] px-4 py-2.5",
              "{download_error}"
            }
          }

          if loading() {
            div { class: "flex flex-col justify-center items-center py-10 gap-3",
              div { class: "animate-spin rounded-full h-10 w-10 border-2 border-beet-border-default border-t-beet-leaf-text" }
            }
          } else {
            match (&*search_results.read(), listed()) {
                (Some(ref data), listing) if !data.is_empty() || listing.as_ref().is_some_and(|l| l.artist.is_some()) => {
                  rsx! {
                    div { class: "w-full bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 rounded-[16px]",
                      if let Some(Listed { name, artist: Some(found), others, albums_complete, singles_complete, shown }) = listing.clone() {
                        DiscographyHeading {
                          name: name.clone(),
                          artist: found,
                          others,
                          albums_complete,
                          singles_complete,
                          shown,
                          on_pick: move |mbid: String| {
                              spawn(list_discography(name.clone(), Some(mbid)));
                          },
                        }
                      } else {
                        h5 { class: "text-[17px] font-display font-semibold mb-4 border-b border-beet-border-subtle pb-2.5 text-beet-text-primary",
                          "{t.search_results_heading()}"
                        }
                      }
                      if data.is_empty() {
                        p { class: "text-center text-beet-text-tertiary py-8 text-[13px]", "{empty_message_localized(listing.as_ref(), t)}" }
                      } else {
                        ul { class: "list-none p-0 space-y-2.5",
                          for item in data.iter() {
                            match item {
                                SearchResult::Track(ref track) => {
                                    let track_clone = track.clone();
                                    let track_clone_2 = track.clone();
                                    let track_for_dl = track.clone();
                                    let track_id = track.id.clone();
                                    let dl_state = download_states.read().get(&track_id).cloned().unwrap_or_default();
                                    let has_folder = user_folder.read().is_some();
                                    let effective_state = if !has_folder { DownloadRowState::Disabled } else { dl_state };
                                    rsx! {
                                      li { key: "{track.id}",
                                        TrackResult {
                                          on_search_sources: move || {
                                              open_source_picker(DownloadQuery::from(track_clone.clone()));
                                          },
                                          on_album_click: {
                                              let album_id_for_expand = track_clone_2.album_id.clone();
                                              move || {
                                                  if let Some(ref aid) = album_id_for_expand {
                                                      toggle_expand(aid.clone());
                                                  }
                                              }
                                          },
                                          track: track.clone(),
                                          download_state: effective_state,
                                          on_download: move |_| {
                                              handle_auto_download(track_for_dl.id.clone(), DownloadQuery::from(track_for_dl.clone()));
                                          },
                                        }
                                      }
                                    }
                                }
                                SearchResult::Album(ref album) => {
                                    let album_clone = album.clone();
                                    let album_for_dl = album.clone();
                                    let album_id = album.id.clone();
                                    let dl_state = download_states.read().get(&album_id).cloned().unwrap_or_default();
                                    let has_folder = user_folder.read().is_some();
                                    let effective_state = if !has_folder { DownloadRowState::Disabled } else { dl_state };

                                    let is_expanded = expanded_albums.read().contains(&album_id);
                                    let cached = album_cache.read().get(&album_id).cloned();
                                    let tracks_for_panel: Option<Vec<Track>> = if is_expanded {
                                        cached.map(|awt| awt.tracks)
                                    } else {
                                        Some(vec![])
                                    };

                                    rsx! {
                                      li { key: "{album.id}",
                                        AlbumResult {
                                          is_expanded,
                                          on_toggle: {
                                              let id = album_clone.id.clone();
                                              move || {
                                                  toggle_expand(id.clone());
                                              }
                                          },
                                          on_search_sources: {
                                              let album_for_search = album.clone();
                                              move || {
                                                  open_source_picker(album_query(&album_for_search));
                                              }
                                          },
                                          album: album.clone(),
                                          download_state: effective_state,
                                          has_folder,
                                          on_download: move |_| {
                                              let query = album_query(&album_for_dl);
                                              handle_auto_download(album_for_dl.id.clone(), query);
                                          },
                                          tracks: tracks_for_panel,
                                          download_states,
                                          on_track_download: move |track: Track| {
                                              handle_track_download(track);
                                          },
                                        }
                                      }
                                    }
                                }
                            }
                          }
                        }
                      }
                    }
                  }
                },
                (Some(_), listing) => rsx! {
                  div { class: "text-center text-beet-text-tertiary py-10 text-[13px]",
                    p { "{empty_message_localized(listing.as_ref(), t)}" }
                    if search_type() == SearchType::Track && !search().trim().is_empty() && listing.is_none() {
                      DirectSearchEscape {
                        query: search(),
                        artist_hint: artist(),
                        on_search_sources: move |q: DownloadQuery| open_source_picker(q),
                      }
                    }
                  }
                },
                (None, _) => rsx! {},
            }
          }
        }

        // Fallback toasts lifted cleanly above the 84px Studio player bar
        if !fallback_toasts.read().is_empty() {
          div { class: "fixed bottom-24 right-5 flex flex-col-reverse gap-2 z-40 w-80 md:w-96",
            for toast_data in fallback_toasts.read().iter() {
              FallbackToast {
                key: "{toast_data.id}",
                toast: toast_data.clone(),
                on_pick_source: move |choices: SourceChoices| {
                    let next_gen = source_search_gen.peek().wrapping_add(1);
                    source_search_gen.set(next_gen);
                    download_options.set(Some(choices));
                    source_searching.set(false);
                },
                on_dismiss: move |id: String| {
                    fallback_toasts.write().retain(|t| t.id != id);
                },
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

    #[test]
    fn an_album_query_carries_the_album() {
        let album = Album {
            id: "8c1e2b5d-0f3a-4e6b-9d7c-2a1b3c4d5e6f".to_string(),
            title: "Winter Songs".to_string(),
            artist: "Marrow Choir".to_string(),
            release_date: None,
            mbid: None,
            cover_url: None,
            release_types: None,
            first_release_date: None,
        };
        let query = album_query(&album);
        assert!(query.tracks.is_empty());
        assert_eq!(query.album, Some(album));
    }

    #[test]
    fn a_search_with_an_artist_and_no_title_lists_the_discography() {
        let chevelle = || Some("Chevelle".to_string());
        assert_eq!(discography_artist(chevelle(), ""), chevelle());
        assert_eq!(discography_artist(chevelle(), " * "), chevelle());
        assert_eq!(discography_artist(chevelle(), "Vena Sera"), None);
        assert_eq!(discography_artist(None, ""), None);

        let (nobody, rows) = listed_from("Nirvana".into(), None);
        assert_eq!((nobody.artist.as_ref(), rows.len()), (None, 0));
        assert_eq!(
            empty_message(Some(&nobody)),
            "No artist named “Nirvana” on MusicBrainz."
        );

        let album = |id: &str, title: &str| Album {
            id: id.into(),
            title: title.into(),
            artist: "Chevelle".into(),
            release_date: None,
            mbid: Some(id.into()),
            cover_url: None,
            release_types: Some(vec!["Album".into()]),
            first_release_date: None,
        };
        let artist = ArtistSummary {
            mbid: "8456e9f7-debf-4579-a86c-33a325a35d2d".into(),
            name: "Chevelle".into(),
            disambiguation: None,
        };
        let (listed, rows) = listed_from(
            "chevelle".into(),
            Some(Discography {
                artist: artist.clone(),
                others: vec![],
                albums: vec![
                    album("c9a3fe11-45a8-4045-9d15-1b80b8333f81", "Point #1"),
                    album("accde5f7-04da-4c66-bb8e-7bb3d39ad326", "Wonder What’s Next"),
                ],
                albums_complete: true,
                singles_complete: false,
            }),
        );
        let titles: Vec<&str> = rows
            .iter()
            .map(|r| match r {
                SearchResult::Album(a) => a.title.as_str(),
                SearchResult::Track(t) => panic!("a track row: {t:?}"),
            })
            .collect();
        assert_eq!(titles, ["Point #1", "Wonder What’s Next"]);
        assert_eq!(
            (
                listed.artist,
                listed.shown,
                listed.albums_complete,
                listed.singles_complete
            ),
            (Some(artist.clone()), 2, true, false)
        );
        let (none_listed, _) = listed_from(
            "Chevelle".into(),
            Some(Discography {
                artist,
                others: vec![],
                albums: vec![],
                albums_complete: true,
                singles_complete: true,
            }),
        );
        assert_eq!(
            empty_message(Some(&none_listed)),
            "No albums, EPs or singles by Chevelle on MusicBrainz."
        );
        assert_eq!(empty_message(None), "No signals found in the ether.");
    }

    #[test]
    fn manual_search_respects_lossy_fallback_never() {
        use shared::backends::{ARCHIVE, YTDLP};

        let enabled = vec![SLSKD, ARCHIVE, YTDLP];

        // LossyFallback::Never must exclude Delivery::LossyOnly backends (e.g. YouTube Music).
        let never_targets = filter_manual_search_backends(enabled.clone(), LossyFallback::Never);
        let never_ids: Vec<&str> = never_targets.iter().map(|(_, m)| m.id).collect();
        assert_eq!(never_ids, vec![SLSKD.id, ARCHIVE.id]);

        // Ask and Auto both allow manual search to query lossy-only backends.
        let ask_targets = filter_manual_search_backends(enabled.clone(), LossyFallback::Ask);
        let ask_ids: Vec<&str> = ask_targets.iter().map(|(_, m)| m.id).collect();
        assert_eq!(ask_ids, vec![SLSKD.id, ARCHIVE.id, YTDLP.id]);

        let auto_targets = filter_manual_search_backends(enabled, LossyFallback::Auto);
        let auto_ids: Vec<&str> = auto_targets.iter().map(|(_, m)| m.id).collect();
        assert_eq!(auto_ids, vec![SLSKD.id, ARCHIVE.id, YTDLP.id]);

        // If only a lossy-only backend was passed under Never, nothing is queried.
        let only_lossy = filter_manual_search_backends(vec![YTDLP], LossyFallback::Never);
        assert!(only_lossy.is_empty());

        // Empty enabled list still falls back to default backend.
        let empty = filter_manual_search_backends(vec![], LossyFallback::Never);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].0, None);
        assert_eq!(empty[0].1.id, SLSKD.id);
    }

    #[test]
    fn download_submission_outcome_formats_full_partial_and_failed_states() {
        let full_album = DownloadSubmissionOutcome {
            queued_count: 12,
            queued_backends: vec!["Soulseek".into()],
            ..Default::default()
        };
        assert!(full_album.is_full_success());
        assert!(!full_album.is_partial());
        assert_eq!(
            full_album.confirmation_message(Some("Come Over")),
            "Queued \"Come Over\" (12 tracks) for download"
        );
        assert_eq!(full_album.error_summary(), None);

        let single_track = DownloadSubmissionOutcome {
            queued_count: 1,
            queued_backends: vec!["Soulseek".into()],
            ..Default::default()
        };
        assert_eq!(
            single_track.confirmation_message(Some("Come Over")),
            "Queued 1 track for download"
        );

        let partial = DownloadSubmissionOutcome {
            queued_count: 8,
            queued_backends: vec!["Soulseek".into()],
            failed_backends: vec![("NetEase (GD Studio)".into(), "rate limited".into())],
            ..Default::default()
        };
        assert!(!partial.is_full_success());
        assert!(partial.is_partial());
        assert_eq!(
            partial.confirmation_message(None),
            "Queued 8 tracks for download"
        );
        assert_eq!(
            partial.error_summary(),
            Some("Queued 8 tracks, but failed on NetEase (GD Studio): rate limited".into())
        );

        let total_fail = DownloadSubmissionOutcome {
            failed_backends: vec![("Soulseek".into(), "peer offline".into())],
            ..Default::default()
        };
        assert!(!total_fail.is_full_success());
        assert!(!total_fail.is_partial());
        assert_eq!(
            total_fail.error_summary(),
            Some("Soulseek: peer offline".into())
        );
    }

    fn test_item(backend: &str, source: &str, id: &str) -> DownloadableItem {
        DownloadableItem {
            id: id.into(),
            backend: backend.into(),
            source: source.into(),
            title: id.into(),
            artist: "Kowloon".into(),
            album: "Come Over".into(),
            size: Some(30_000_000),
            duration: Some(240),
            quality: "flac".into(),
            quality_score: 1.0,
            backend_data: None,
            match_score: 0.9,
            below_floor: false,
            facts: Default::default(),
        }
    }

    fn queued_entry(source: &str, item: &str, status: EnqueueStatus) -> QueuedDownload {
        QueuedDownload {
            id: format!("t-{item}"),
            source: source.into(),
            item: item.into(),
            size: 30_000_000,
            status,
        }
    }

    #[test]
    fn record_backend_outcome_handles_partial_backend_failure_and_deselects_succeeded_only() {
        let slsk1 = test_item("slskd", "peer_a", "01.flac");
        let slsk2 = test_item("slskd", "peer_a", "02.flac");
        let gd1 = test_item("gdstudio", "netease", "song-42");

        let mut selected: HashSet<String> = [
            track_selection_key(&slsk1),
            track_selection_key(&slsk2),
            track_selection_key(&gd1),
        ]
        .into_iter()
        .collect();

        let mut outcome = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut outcome,
            "Soulseek".into(),
            &[slsk1.clone(), slsk2.clone()],
            Ok(vec![
                queued_entry("peer_a", "01.flac", EnqueueStatus::Enqueued),
                queued_entry("peer_a", "02.flac", EnqueueStatus::Enqueued),
            ]),
        );
        record_backend_outcome(
            &mut outcome,
            "NetEase (GD Studio)".into(),
            std::slice::from_ref(&gd1),
            Err("rate limited".into()),
        );

        assert_eq!(outcome.queued_count, 2);
        assert!(outcome.is_partial());
        assert!(!outcome.is_full_success());
        assert_eq!(outcome.queued_backends, vec!["Soulseek".to_string()]);
        assert_eq!(
            outcome.succeeded_item_keys,
            vec![track_selection_key(&slsk1), track_selection_key(&slsk2)]
        );
        assert_eq!(
            outcome.error_summary(),
            Some("Queued 2 tracks, but failed on NetEase (GD Studio): rate limited".into())
        );

        // Deselecting succeeded items leaves only the failed GD Studio item checked for retry.
        let removed = apply_deselected_keys(&mut selected, &outcome.succeeded_item_keys);
        assert_eq!(removed, 2);
        assert_eq!(selected.len(), 1);
        assert!(selected.contains(&track_selection_key(&gd1)));
    }

    #[test]
    fn record_backend_outcome_handles_partial_per_item_enqueue_failures() {
        use shared::failure::{Cause, Failure, FailureCode, RetryAdvice, Service, Stage};

        let t1 = test_item("slskd", "peer_a", "01.flac");
        let t2 = test_item("slskd", "peer_a", "02.flac");
        let t3 = test_item("slskd", "peer_a", "03.flac");

        let mut selected: HashSet<String> = [
            track_selection_key(&t1),
            track_selection_key(&t2),
            track_selection_key(&t3),
        ]
        .into_iter()
        .collect();

        let mut outcome = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut outcome,
            "Soulseek".into(),
            &[t1.clone(), t2.clone(), t3.clone()],
            Ok(vec![
                queued_entry("peer_a", "01.flac", EnqueueStatus::Enqueued),
                queued_entry(
                    "peer_a",
                    "02.flac",
                    EnqueueStatus::Failed(Failure::new(
                        FailureCode::EnqueueFailed,
                        Stage::Enqueue,
                        RetryAdvice::OtherSource,
                        "Peer rejected file",
                    )),
                ),
                queued_entry(
                    "peer_a",
                    "03.flac",
                    EnqueueStatus::AlreadyInFlight(Cause::new(
                        Service::Slskd,
                        Some(409),
                        "Transfer already in flight",
                    )),
                ),
            ]),
        );

        assert_eq!(outcome.queued_count, 1);
        assert!(outcome.is_partial());
        assert!(!outcome.is_full_success());
        assert_eq!(outcome.succeeded_item_keys, vec![track_selection_key(&t1)]);
        let err = outcome.error_summary().expect("expected error summary");
        assert!(err.contains("Queued 1 track"), "{err}");
        assert!(err.contains("Peer rejected file"), "{err}");
        assert!(err.contains("Transfer already in flight"), "{err}");

        // Only t1 is unchecked; t2 and t3 remain selected for retry.
        apply_deselected_keys(&mut selected, &outcome.succeeded_item_keys);
        assert!(!selected.contains(&track_selection_key(&t1)));
        assert!(selected.contains(&track_selection_key(&t2)));
        assert!(selected.contains(&track_selection_key(&t3)));
    }

    #[test]
    fn record_backend_outcome_handles_failover_unanswered_and_already_running() {
        // 1. Enqueue-time failover (alternate peer returned at same slot index)
        let orig = test_item("slskd", "peer_offline", "a/01.flac");
        let mut failover_outcome = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut failover_outcome,
            "Soulseek".into(),
            std::slice::from_ref(&orig),
            Ok(vec![queued_entry(
                "peer_backup",
                "b/01.flac",
                EnqueueStatus::Enqueued,
            )]),
        );
        assert_eq!(failover_outcome.queued_count, 1);
        assert!(failover_outcome.is_full_success());
        assert_eq!(
            failover_outcome.succeeded_item_keys,
            vec![track_selection_key(&orig)]
        );

        // 2. Unanswered item in a multi-track batch stays selected and reports failure
        let a = test_item("slskd", "peer_a", "01.flac");
        let b = test_item("slskd", "peer_a", "02.flac");
        let mut partial_answer = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut partial_answer,
            "Soulseek".into(),
            &[a.clone(), b.clone()],
            Ok(vec![queued_entry(
                "peer_a",
                "01.flac",
                EnqueueStatus::Enqueued,
            )]),
        );
        assert_eq!(partial_answer.queued_count, 1);
        assert!(partial_answer.is_partial());
        assert_eq!(
            partial_answer.succeeded_item_keys,
            vec![track_selection_key(&a)]
        );
        assert!(
            partial_answer
                .error_summary()
                .unwrap_or_default()
                .contains("did not confirm enqueue"),
            "{:?}",
            partial_answer.error_summary()
        );

        // 3. AlreadyRunning deselects cleanly without false error
        let running = test_item("slskd", "peer_a", "05.flac");
        let mut running_outcome = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut running_outcome,
            "Soulseek".into(),
            std::slice::from_ref(&running),
            Ok(vec![queued_entry(
                "peer_a",
                "05.flac",
                EnqueueStatus::AlreadyRunning,
            )]),
        );
        assert_eq!(running_outcome.queued_count, 0);
        assert_eq!(running_outcome.already_running_count, 1);
        assert!(running_outcome.is_full_success());
        assert_eq!(
            running_outcome.succeeded_item_keys,
            vec![track_selection_key(&running)]
        );
        assert_eq!(
            running_outcome.confirmation_message(None),
            "Track is already downloading"
        );

        // 4. Empty Ok response is treated as failure, not success
        let mut empty_outcome = DownloadSubmissionOutcome::default();
        record_backend_outcome(
            &mut empty_outcome,
            "Soulseek".into(),
            &[a],
            Ok(vec![]),
        );
        assert_eq!(empty_outcome.queued_count, 0);
        assert!(!empty_outcome.is_full_success());
        assert!(empty_outcome.error_summary().is_some());
    }

    #[test]
    fn common_album_title_detects_single_vs_mixed_albums() {
        let mk = |album: &str| DownloadableItem {
            id: "1.flac".into(),
            backend: "slskd".into(),
            source: "peer".into(),
            title: "Song".into(),
            artist: "Artist".into(),
            album: album.into(),
            size: None,
            duration: None,
            quality: "flac".into(),
            quality_score: 1.0,
            backend_data: None,
            match_score: 0.9,
            below_floor: false,
            facts: Default::default(),
        };
        assert_eq!(
            common_album_title(&[mk("Come Over"), mk("come over")]),
            Some("Come Over".into())
        );
        assert_eq!(common_album_title(&[mk("Album A"), mk("Album B")]), None);
        assert_eq!(common_album_title(&[mk("   ")]), None);
        assert_eq!(common_album_title(&[]), None);
    }
}
