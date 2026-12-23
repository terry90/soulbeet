//! Shared `WebStudioContext` reactive state handle, `use_studio()`, non-curation actions,
//! and playlist classification helpers.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use dioxus::prelude::*;
use futures::channel::mpsc::UnboundedSender;
use shared::client::{
    ClientBootstrap, ConnectClientMessage, ConnectDevice, DeleteGuardPreview,
    NavidromeSessionInfo, TrackLyrics,
};
use shared::download::{AcquireAndPlayRequest, ArchivalUpgradeJob, DownloadProgress};
use shared::endless::{EndlessFeel, EndlessTrack, QueueItemOrigin};
use shared::events::{CurationPatch, DomainRevisions, StateDomain};
use shared::library_care::BackfillJobStatus;
use shared::navidrome::{DiscoveryProgress, DiscoveryTrack};
use shared::notifications::UserNotificationDto;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixSummary, ContextualMixTrack, SeedRadioRequest,
    UserCultureProfile,
};
use shared::replaygain::ReplayGainInfo;
use shared::transfers::ListedSongs;
use shared::vibe::{SimilarLibraryTrack, TrackSoundProfile, VibeFilter};
use ui::{
    acquire_refusal, format_candidate_reason, friendly_error, web_cover_art_url,
    AcquireStageBadge, AlbumDeletions, Auth, ConnectHubStatus, DrawerTab, OtherDevice,
    PendingDropQueue, PickHeld, PlayerContext, PlayerState, PlayerTrack, ShareModalTarget,
    WaitingSongs,
};

use crate::navidrome_web::{SubsonicAlbumSummary, SubsonicPlaylistSummary};
use crate::views::active_translator;

use super::connect::save_device_name;
use super::favorites::FavoritesState;
use super::hearts::Hearts;
use super::library_imports::LibraryImportList;
use super::list_freshness::ListFreshness;
#[cfg(target_arch = "wasm32")]
use super::mix_context::LIVE_WEATHER_LOCATION_KEY;
use super::mix_context::{local_browser_hour, local_browser_weekday};
use super::sync_ws::{apply_acquire_response, AcquireEffect};
use super::triage::{triage_press, TriagePress};
use super::types::{
    acquire_key, count_acquire_needs_attention, count_active_acquires,
    discovery_track_days_remaining, is_player_track_hidden_by_pending_drop, pick_ids,
    AcquireTrackState, ConnectUiAction, GuardModalState, LiveNotificationToastState,
    ManualChoiceModalState, PlaylistModalState,
    SharedBatchModalRequest, TrackCurationOverride,
};

/// Shared reactive Studio state & actions provided to every view inside the authenticated shell.
#[derive(Clone, Copy)]
pub struct WebStudioContext {
    pub bootstrap: Signal<Option<ClientBootstrap>>,
    pub bootstrap_loaded: Signal<bool>,
    pub browse_loaded: Signal<bool>,
    pub triage_loaded: Signal<bool>,
    pub mixes_loaded: Signal<bool>,
    pub culture_loaded: Signal<bool>,
    pub upgrades_loaded: Signal<bool>,
    /// How fresh `downloads` is.
    pub list_freshness: ListFreshness,
    pub connect_devices: Signal<Vec<ConnectDevice>>,
    pub connect_status: Signal<ConnectHubStatus>,
    pub local_device_id: Signal<String>,
    pub local_device_name: Signal<String>,
    pub controlled_device_id: Signal<Option<String>>,
    pub connect_outbound: Signal<Option<UnboundedSender<ConnectClientMessage>>>,
    pub connect_ui_action: Signal<Option<Callback<ConnectUiAction>>>,
    pub downloads: Signal<HashMap<String, DownloadProgress>>,
    pub downloads_drawer_open: Signal<bool>,
    pub downloads_toggle_ref: Signal<Option<Rc<MountedData>>>,
    pub notifications: Signal<Vec<UserNotificationDto>>,
    pub notifications_loaded: Signal<bool>,
    pub unread_notifications: Signal<u64>,
    pub notifications_drawer_open: Signal<bool>,
    pub notifications_toggle_ref: Signal<Option<Rc<MountedData>>>,
    pub live_notification_toast: Signal<Option<LiveNotificationToastState>>,
    pub live_notification_toast_gen: Signal<u64>,
    pub shared_batch_modal: Signal<Option<SharedBatchModalRequest>>,
    pub outdated: Signal<bool>,
    pub acquire_states: Signal<HashMap<String, AcquireTrackState>>,
    /// Songs that came since the page was loaded, by the key they were asked for with.
    pub acquired_songs: Signal<HashMap<String, PlayerTrack>>,
    pub manual_choice_modal: Signal<Option<ManualChoiceModalState>>,
    pub pending_drops: Signal<PendingDropQueue>,
    pub decisions: ui::Decisions,
    pub guard_modal: Signal<Option<GuardModalState>>,
    pub album_deletions: Signal<AlbumDeletions>,
    pub deleted_song_ids: Signal<Vec<String>>,
    pub deleted_album_ids: Signal<Vec<String>>,
    pub playlist_modal: Signal<Option<PlaylistModalState>>,
    pub undo: ui::UndoHost,
    pub ratings: ui::Ratings,
    pub share_modal: Signal<Option<ShareModalTarget>>,
    pub inspected_track: Signal<Option<PlayerTrack>>,
    pub drawer_tab: Signal<Option<DrawerTab>>,
    /// The full player of a phone shows the lyrics in the place of the cover.
    pub sheet_lyrics: Signal<bool>,
    pub cmdk_open: Signal<bool>,
    pub shortcuts_modal_open: Signal<bool>,
    pub retag_modal_song_id: Signal<Option<String>>,
    pub library_care_backfill: Signal<Option<BackfillJobStatus>>,
    pub notices: ui::Notices,
    pub kept_imports: ui::KeptImports,
    pub playlists: Signal<Vec<SubsonicPlaylistSummary>>,
    pub playlists_refresh_tick: Signal<u64>,
    pub selected_playlist_id: Signal<Option<String>>,
    pub recent_albums: Signal<Vec<SubsonicAlbumSummary>>,
    /// The playlist link typed in the guide on Home. Kept while other pages are open.
    pub first_songs_link: Signal<String>,
    pub starred_tracks: Signal<Vec<PlayerTrack>>,
    pub favorites: Signal<FavoritesState>,
    pub favorites_request: Signal<u64>,
    /// Presses on hearts that the server has not settled yet.
    pub hearts: Signal<Hearts>,
    pub triage_tracks: Signal<Vec<DiscoveryTrack>>,
    /// A failed first fetch must not classify every track as owned.
    pub triage_loaded_for: Signal<Option<String>>,
    pub triage_request: Signal<u64>,
    pub active_play: Signal<Option<shared::client::ActiveDiscoveryPlay>>,
    /// Derived O(1) lookup of pending discovery `song_id -> (discovery_track_id, days_remaining)`
    /// so playback and scrobble suppression work even when Navidrome `ReportRealPath` is disabled.
    pub pending_discovery_songs: Signal<HashMap<String, (String, Option<u32>)>>,
    pub discovery_lifetimes: Signal<HashMap<String, u32>>,
    pub contextual_mixes: Signal<Vec<ContextualMixSummary>>,
    pub contextual_mixes_gen: Signal<u64>,
    pub contextual_mixes_refresh_tick: Signal<u64>,
    pub mix_refresh_tick: Signal<u64>,
    pub committed_drops: Signal<Vec<(u64, String, Option<String>)>>,
    pub culture_profile: Signal<UserCultureProfile>,
    pub curation_overrides: Signal<HashMap<String, TrackCurationOverride>>,
    pub lyrics: Signal<Vec<TrackLyrics>>,
    pub lyrics_song_id: Signal<Option<String>>,
    pub lyrics_loading: Signal<bool>,
    pub lyrics_fetched: Signal<bool>,
    pub lyrics_req_id: Signal<u64>,
    pub lyrics_error: Signal<Option<String>>,
    pub inspector_guard_preview: Signal<Option<DeleteGuardPreview>>,
    pub inspector_guard_song_id: Signal<Option<String>>,
    pub inspector_guard_loading: Signal<bool>,
    pub guard_preview_req_id: Signal<u64>,
    pub inspector_sound_profile: Signal<Option<TrackSoundProfile>>,
    pub inspector_sound_profile_song_id: Signal<Option<String>>,
    pub inspector_sound_profile_loading: Signal<bool>,
    pub inspector_sound_profile_error: Signal<Option<String>>,
    pub sound_profile_req_id: Signal<u64>,
    pub vibe_initial_filter: Signal<Option<VibeFilter>>,
    pub vibe_editing_mix: Signal<Option<ContextualMixDefinition>>,
    /// Monotonic queue/endless revision solely to wake Connect snapshot publishing.
    pub connect_queue_rev: Signal<u64>,
    /// Connect hydration/edit generation token invalidated only by superseding intents.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub transfer_gen: Signal<u64>,
    /// A pending Connect replacement owns the queue until it finishes or a new command wins.
    pub connect_hydration_gen: Signal<Option<u64>>,
    /// Full incoming queue while the audio engine already plays just its active song,
    /// or active slot translation state while pre-install edits wait behind a pending enqueue.
    pub(super) pending_connect_transfer: Signal<Option<super::connect::PendingConnectTransfer>>,
    pub connect_queue_edits: Signal<ui::ConnectQueueEdits>,
    pub radio_req_gen: Signal<u64>,
    pub search_query_override: Signal<Option<String>>,
    pub archival_upgrades: Signal<Vec<ArchivalUpgradeJob>>,
    pub library_imports: LibraryImportList,
    pub live_weather_location: Signal<bool>,
    pub ws_connected: Signal<bool>,
    pub server_epoch: Signal<Option<String>>,
    pub applied_revisions: Signal<DomainRevisions>,
    pub dirty_domains: Signal<HashSet<StateDomain>>,
    pub library_rev: Signal<u64>,
    pub playlists_rev: Signal<u64>,
    pub mixes_rev: Signal<u64>,
    #[allow(dead_code)]
    pub discovery_rev: Signal<u64>,
    #[allow(dead_code)]
    pub curation_rev: Signal<u64>,
    #[allow(dead_code)]
    pub settings_rev: Signal<u64>,
    pub discovery_progress: Signal<Option<DiscoveryProgress>>,
    pub mixes_valid_until_unix_ms: Signal<Option<i64>>,
    pub mixes_last_local_clock: Signal<Option<(u8, u8)>>,
    pub session_gen: Signal<u64>,
    pub settings: Option<ui::Settings>,
}

pub fn use_studio() -> WebStudioContext {
    use_context::<WebStudioContext>()
}

/// Whether the server has to be asked for the song: not while it is on its way.
pub(super) fn begin_acquire(
    states: &mut HashMap<String, AcquireTrackState>,
    key: &str,
    state: AcquireTrackState,
) -> bool {
    let on_its_way = states.get(key).is_some_and(|known| known.badge.is_in_flight());
    if !on_its_way {
        states.insert(key.to_string(), state);
    }
    !on_its_way
}

fn song_or_notice(notices: ui::Notices, track: &PlayerTrack) -> bool {
    let ready = !track.id.is_empty();
    if !ready {
        notices.show(ui::i18n::active_translator().discover_preview_pending().to_string());
    }
    ready
}

/// Play now in the details of `track`.
pub fn play_inspected(notices: ui::Notices, player: PlayerContext, track: PlayerTrack) {
    if song_or_notice(notices, &track) {
        player.play_track(track);
    }
}

/// Runs a request whose answer goes into `state` of the player. It lives as long as `state`, also
/// when the page or the row that asked is gone.
pub(super) fn spawn_with_state<T: 'static>(
    state: Signal<T>,
    request: impl std::future::Future<Output = ()> + 'static,
) {
    dioxus::core::Runtime::current().in_scope(state.origin_scope(), || spawn(request));
}

impl WebStudioContext {
    /// The favorites as every list shows and plays them, without what waits for Undo.
    pub fn use_starred_tracks(self) -> Rc<[PlayerTrack]> {
        use_memo(move || {
            let deleted = self.deleted_song_ids.read();
            let leaving = self.pending_drops.read();
            self.starred_tracks
                .read()
                .iter()
                .filter(|t| !deleted.contains(&t.id))
                .filter(|t| !is_player_track_hidden_by_pending_drop(&leaving, t))
                .cloned()
                .map(|mut track| {
                    self.apply_curation_overrides(&mut track);
                    track
                })
                .collect::<Rc<[_]>>()
        })()
    }

    pub async fn refresh_pending_tracks(mut self, auth: Auth) {
        let Some(user) = auth.peek_user_id() else { return };
        let session = *self.session_gen.peek();
        let request = self.triage_request.peek().wrapping_add(1);
        self.triage_request.set(request);
        let tracks = auth.call(api::list_pending_discovery_tracks()).await;
        if request != *self.triage_request.peek()
            || session != *self.session_gen.peek()
            || auth.peek_user_id().as_ref() != Some(&user)
        {
            return;
        }
        if let Ok(tracks) = tracks {
            if *self.triage_tracks.peek() != tracks {
                self.triage_tracks.set(tracks);
            }
            if self.triage_loaded_for.peek().as_ref() != Some(&user) {
                self.triage_loaded_for.set(Some(user));
            }
        } else if self.triage_loaded_for.peek().is_some() {
            self.triage_loaded_for.set(None);
        }
        if !*self.triage_loaded.peek() {
            self.triage_loaded.set(true);
        }
    }

    pub fn preview_can_count(&self) -> Option<bool> {
        let play = self.active_play.read();
        let play = play.as_ref()?;
        if play.is_preview != Some(true) {
            return None;
        }
        let current = self.bootstrap.read();
        if play.expected_user_id != current.as_ref()?.user_id {
            return None;
        }
        #[cfg(feature = "web")]
        if web_sys::window()?.location().origin().ok()? != play.expected_server {
            return None;
        }
        let generation = self.settings.and_then(|settings| settings.preview_history());
        Some(play.submitted || (generation.is_some() && play.generation == generation))
    }

    pub fn navidrome_info(&self) -> Option<NavidromeSessionInfo> {
        self.bootstrap
            .read()
            .as_ref()
            .and_then(|b| b.navidrome.clone())
    }

    pub fn open_share_modal(&mut self, target: ShareModalTarget) {
        self.share_modal.set(Some(target));
    }

    pub fn open_share_track(&mut self, track: &PlayerTrack) {
        if track.id.is_empty() || track.is_discovery {
            return;
        }
        self.open_share_modal(ShareModalTarget::Track {
            song_id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
        });
    }

    /// Opens the non-hijacking `SharedBatchModal` and closes competing drawers/toasts.
    pub fn open_shared_batch(
        &mut self,
        batch_id: impl Into<String>,
        notification_id: Option<String>,
        recipient_user_id: Option<String>,
    ) {
        let batch_id = batch_id.into().trim().to_string();
        if batch_id.is_empty() {
            return;
        }
        self.notifications_drawer_open.set(false);
        self.downloads_drawer_open.set(false);
        self.dismiss_live_notification_toast();
        self.shared_batch_modal.set(Some(SharedBatchModalRequest {
            batch_id,
            notification_id: notification_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            recipient_user_id: recipient_user_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }));
    }

    /// Toggles the Notifications inbox drawer while keeping it mutually exclusive with Transfers
    /// (and with the contextual right drawer when in `< xl` overlay mode).
    pub fn toggle_notifications_drawer(&mut self) {
        let next = !*self.notifications_drawer_open.peek();
        if next {
            self.downloads_drawer_open.set(false);
            if is_overlay_viewport_now() {
                self.drawer_tab.set(None);
            }
            self.dismiss_live_notification_toast();
        }
        self.notifications_drawer_open.set(next);
    }

    /// Toggles the Transfers drawer while keeping it mutually exclusive with Notifications
    /// (and with the contextual right drawer when in `< xl` overlay mode).
    pub fn toggle_downloads_drawer(&mut self) {
        let next = !*self.downloads_drawer_open.peek();
        if next {
            self.notifications_drawer_open.set(false);
            if is_overlay_viewport_now() {
                self.drawer_tab.set(None);
            }
        }
        self.downloads_drawer_open.set(next);
    }

    /// Opens the Transfers drawer while closing mutually exclusive transient drawers.
    pub fn open_downloads_drawer(&mut self) {
        self.notifications_drawer_open.set(false);
        if is_overlay_viewport_now() {
            self.drawer_tab.set(None);
        }
        self.downloads_drawer_open.set(true);
    }

    /// Merges a fetched notifications page into local state without losing live WS
    /// notifications that arrived while the HTTP request was in flight.
    pub fn apply_fetched_notifications_page(
        &mut self,
        known_before_fetch: &HashSet<String>,
        page_items: Vec<UserNotificationDto>,
        page_unread_count: u64,
    ) {
        let (merged_items, merged_unread) = merge_notification_page(
            &self.notifications.peek(),
            known_before_fetch,
            page_items,
            page_unread_count,
        );
        if *self.notifications.peek() != merged_items {
            self.notifications.set(merged_items);
        }
        if *self.unread_notifications.peek() != merged_unread {
            self.unread_notifications.set(merged_unread);
        }
    }

    /// Dismisses the top-right clickable live notification toast immediately.
    pub fn dismiss_live_notification_toast(&mut self) {
        let next_gen = self.live_notification_toast_gen.peek().wrapping_add(1);
        self.live_notification_toast_gen.set(next_gen);
        self.live_notification_toast.set(None);
    }

    /// Shows or coalesces a live incoming notification in the top-right clickable toast.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn push_live_notification_toast(&mut self, notification: &UserNotificationDto) {
        let next_gen = self.live_notification_toast_gen.peek().wrapping_add(1);
        self.live_notification_toast_gen.set(next_gen);

        let payload = notification.share_payload();
        let sender = payload
            .as_ref()
            .map(|p| p.sender_username.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Someone".to_string());
        let batch_id = payload.map(|p| p.batch_id);

        let next_state = match self.live_notification_toast.peek().clone() {
            Some(existing) => {
                let count = existing.count.saturating_add(1);
                let (title, body) = if existing.sender == sender {
                    (
                        format!("{sender} shared {count} new items"),
                        "Click to open your notifications".to_string(),
                    )
                } else {
                    (
                        format!("{count} new notifications"),
                        "Music shared with you is ready to preview".to_string(),
                    )
                };
                LiveNotificationToastState {
                    count,
                    sender,
                    title,
                    body,
                    batch_id: None,
                    notification_id: None,
                    gen: next_gen,
                }
            }
            None => LiveNotificationToastState {
                count: 1,
                sender,
                title: notification.title.clone(),
                body: notification.body.clone(),
                batch_id,
                notification_id: Some(notification.id.clone()),
                gen: next_gen,
            },
        };
        self.live_notification_toast.set(Some(next_state));
    }

    /// Optimistically marks a notification read in local state and updates unread count.
    pub fn mark_notification_read_local(&mut self, notification_id: &str) {
        let mut decremented = false;
        {
            let mut list = self.notifications.write();
            if let Some(item) = list.iter_mut().find(|n| n.id == notification_id) {
                if item.read_at.is_none() {
                    item.read_at = Some(chrono::Utc::now().to_rfc3339());
                    decremented = true;
                }
            }
        }
        if decremented {
            let next = self.unread_notifications.peek().saturating_sub(1);
            self.unread_notifications.set(next);
        }
    }

    /// Optimistically marks every loaded notification read in local state.
    pub fn mark_all_notifications_read_local(&mut self) {
        let now = chrono::Utc::now().to_rfc3339();
        {
            let mut list = self.notifications.write();
            for item in list.iter_mut() {
                if item.read_at.is_none() {
                    item.read_at = Some(now.clone());
                }
            }
        }
        self.unread_notifications.set(0);
    }

    /// Optimistically removes a dismissed notification from local state.
    pub fn dismiss_notification_local(&mut self, notification_id: &str) {
        let mut was_unread = false;
        {
            let mut list = self.notifications.write();
            if let Some(pos) = list.iter().position(|n| n.id == notification_id) {
                was_unread = list[pos].is_unread();
                list.remove(pos);
            }
        }
        if was_unread {
            let next = self.unread_notifications.peek().saturating_sub(1);
            self.unread_notifications.set(next);
        }
    }

    pub fn set_live_weather_location(&self, enabled: bool) {
        let mut sig = self.live_weather_location;
        sig.set(enabled);
        #[cfg(target_arch = "wasm32")]
        if let Some(storage) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
            if enabled {
                let _ = storage.set_item(LIVE_WEATHER_LOCATION_KEY, "1");
            } else {
                let _ = storage.remove_item(LIVE_WEATHER_LOCATION_KEY);
            }
        }
    }

    pub fn next_contextual_mixes_gen(&self) -> u64 {
        let mut gen_sig = self.contextual_mixes_gen;
        let next = (*gen_sig.peek()).wrapping_add(1);
        gen_sig.set(next);
        next
    }

    pub fn apply_contextual_mixes_if_current(
        &self,
        gen: u64,
        mixes: Vec<ContextualMixSummary>,
    ) -> bool {
        if *self.contextual_mixes_gen.peek() != gen {
            return false;
        }
        let valid_until = mixes.iter().filter_map(|m| m.valid_until_unix_ms).min();
        if *self.mixes_valid_until_unix_ms.peek() != valid_until {
            let mut valid_sig = self.mixes_valid_until_unix_ms;
            valid_sig.set(valid_until);
        }
        if let (Some(h), Some(wd)) = (local_browser_hour(), local_browser_weekday()) {
            let next_clock = Some((h, wd));
            if *self.mixes_last_local_clock.peek() != next_clock {
                let mut clock_sig = self.mixes_last_local_clock;
                clock_sig.set(next_clock);
            }
        }
        let changed =
            !shared::recommendation::same_display_mixes(&self.contextual_mixes.peek(), &mixes);
        if changed {
            let mut sig = self.contextual_mixes;
            sig.set(mixes);
        }
        if !*self.mixes_loaded.peek() {
            let mut loaded = self.mixes_loaded;
            loaded.set(true);
        }
        if changed {
            let mut this = *self;
            this.reclassify_playlists();
        }
        true
    }

    /// Resets per-slice loading flags and clears user-scoped session data on sign-out
    /// or user switch so stale data never leaks across accounts.
    pub fn reset_session_slices(&mut self) {
        self.notices.clear();
        self.kept_imports.clear();
        self.bootstrap.set(None);
        self.bootstrap_loaded.set(false);
        self.browse_loaded.set(false);
        self.triage_loaded.set(false);
        self.mixes_loaded.set(false);
        self.culture_loaded.set(false);
        self.upgrades_loaded.set(false);
        self.notifications.set(Vec::new());
        self.notifications_loaded.set(false);
        self.unread_notifications.set(0);
        self.notifications_drawer_open.set(false);
        self.live_notification_toast.set(None);
        let next_notif_toast_gen = self.live_notification_toast_gen.peek().wrapping_add(1);
        self.live_notification_toast_gen.set(next_notif_toast_gen);
        self.shared_batch_modal.set(None);
        self.playlists.set(Vec::new());
        self.recent_albums.set(Vec::new());
        self.first_songs_link.set(String::new());
        self.starred_tracks.set(Vec::new());
        self.favorites.set(FavoritesState::default());
        self.hearts.set(Hearts::default());
        self.pending_drops.set(PendingDropQueue::default());
        self.decisions.end_all();
        self.deleted_song_ids.set(Vec::new());
        self.triage_tracks.set(Vec::new());
        self.triage_loaded_for.set(None);
        self.active_play.set(None);
        self.pending_discovery_songs.set(HashMap::new());
        self.discovery_lifetimes.set(HashMap::new());
        self.contextual_mixes.set(Vec::new());
        self.culture_profile.set(UserCultureProfile::default());
        self.curation_overrides.write().clear();
        self.archival_upgrades.set(Vec::new());
        self.controlled_device_id.set(None);
        self.downloads.write().clear();
        self.acquire_states.write().clear();
        self.acquired_songs.write().clear();
        self.manual_choice_modal.set(None);
        self.server_epoch.set(None);
        self.applied_revisions.set(DomainRevisions::default());
        self.dirty_domains.write().clear();
        self.discovery_progress.set(None);
        self.library_care_backfill.set(None);
        self.retag_modal_song_id.set(None);
        self.shortcuts_modal_open.set(false);
        self.inspector_guard_preview.set(None);
        self.inspector_guard_song_id.set(None);
        let next_sp_req = self.sound_profile_req_id.peek().wrapping_add(1);
        self.sound_profile_req_id.set(next_sp_req);
        self.inspector_sound_profile.set(None);
        self.inspector_sound_profile_song_id.set(None);
        self.inspector_sound_profile_loading.set(false);
        self.inspector_sound_profile_error.set(None);
        self.vibe_initial_filter.set(None);
        self.vibe_editing_mix.set(None);
        self.mixes_valid_until_unix_ms.set(None);
        self.mixes_last_local_clock.set(None);
        let next_session = self.session_gen.peek().wrapping_add(1);
        self.session_gen.set(next_session);
    }

    /// Applies an authoritative cross-device `CurationPatch` immediately in-memory without
    /// interrupting, seeking, or resetting active playback. When `patch.dropped == Some(true)`,
    /// removes all non-current/upcoming occurrences of `patch.song_id` from the queue so
    /// playback never advances into a remotely dropped track. Returns `true` if any upcoming
    /// queue entries were removed.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn apply_remote_curation_patch(
        &mut self,
        mut player_state: Signal<PlayerState>,
        patch: &CurationPatch,
    ) -> bool {
        let song_id = patch.song_id.trim();
        if song_id.is_empty() {
            return false;
        }
        // An open press on the heart is newer. This may be the echo of the one before.
        let starred = patch.starred.filter(|_| self.hearts.peek().get(song_id).is_none());
        if patch.dropped == Some(true) {
            self.ratings.forget(song_id);
        }
        // One star that waits for Undo, or a rating on its way, is newer than its own echo.
        let rating = patch
            .rating
            .filter(|rating| self.ratings.reported(song_id, (*rating).min(5)));
        let is_discovery = if patch.kept == Some(true) || patch.dropped == Some(true) {
            Some(false)
        } else {
            None
        };
        self.record_curation_override_with_discovery(
            song_id,
            starred,
            rating,
            is_discovery,
        );

        let mut removed_upcoming = false;
        // Patch active playback metadata badges in-place (audio-safe: never touch active audio).
        // When remotely dropped, also purge all non-current/upcoming occurrences from the queue.
        {
            let needs_player_patch = {
                let st = player_state.peek();
                let cur_match = st
                    .current_track
                    .as_ref()
                    .is_some_and(|t| t.id == song_id);
                let queue_match = st.queue.iter().any(|t| {
                    t.id == song_id || t.discovery_track_id.as_deref() == Some(song_id)
                });
                cur_match || queue_match
            };
            if needs_player_patch {
                let mut st = player_state.write();
                let patch_track = |t: &mut PlayerTrack| {
                    if t.id != song_id {
                        return;
                    }
                    if let Some(s) = starred {
                        t.starred = s;
                    }
                    if let Some(r) = rating {
                        t.rating = r.min(5);
                    }
                    if is_discovery == Some(false) {
                        t.is_discovery = false;
                        t.discovery_track_id = None;
                        t.days_remaining = None;
                    }
                };
                if let Some(ref mut cur) = st.current_track {
                    patch_track(cur);
                }
                for item in st.queue.iter_mut() {
                    patch_track(item);
                }
                // Mirrored rows wait for the device itself: their places count in its queue.
                if patch.dropped == Some(true) && st.remote_device_id.is_none() {
                    let mut dummy_pos = 0.0;
                    let mut dummy_dur = 0.0;
                    removed_upcoming = st.remove_upcoming_track_from_queue(
                        song_id,
                        &mut dummy_pos,
                        &mut dummy_dur,
                    );
                }
            }
        }

        // Prune immediately from starred list if unstarred or dropped.
        if (starred == Some(false) || patch.dropped == Some(true))
            && self.starred_tracks.peek().iter().any(|t| t.id == song_id)
        {
            self.starred_tracks.write().retain(|t| t.id != song_id);
        }

        // Prune immediately from pending discovery triage if kept or dropped.
        if patch.kept == Some(true) || patch.dropped == Some(true) {
            if self.pending_discovery_songs.peek().contains_key(song_id) {
                self.pending_discovery_songs.write().remove(song_id);
            }
            if self
                .triage_tracks
                .peek()
                .iter()
                .any(|t| t.song_id.as_deref() == Some(song_id))
            {
                self.triage_tracks
                    .write()
                    .retain(|t| t.song_id.as_deref() != Some(song_id));
            }
        }

        if patch.dropped == Some(true)
            && !self.deleted_song_ids.peek().iter().any(|id| id == song_id)
        {
            self.deleted_song_ids.write().push(song_id.to_string());
        }
        removed_upcoming
    }

    pub fn has_active_acquisitions(&self) -> bool {
        self.acquire_states
            .read()
            .values()
            .any(|s| s.badge.is_in_flight())
    }

    pub fn active_transfers_count(&self) -> usize {
        let dl_count = self
            .downloads
            .read()
            .values()
            .filter(|d| shared::transfers::is_active(d))
            .count();
        dl_count + self.active_acquires_count()
    }

    /// Requests on their way that no download on the list stands for yet.
    pub fn active_acquires_count(&self) -> usize {
        count_active_acquires(self.acquire_states.read().values(), &self.downloads.read())
    }

    /// Count of Acquire & Play requests currently awaiting user action
    /// (`NeedsManualChoice` or `Failed`).
    pub fn acquire_needs_attention_count(&self) -> usize {
        count_acquire_needs_attention(self.acquire_states.read().values(), &self.downloads.read())
    }

    /// Lets go of the requests their downloads stand for, which would come back once the download
    /// is taken off the list.
    pub(super) fn leave_requests_to_downloads(&mut self) {
        let downloads = self.downloads.read();
        let is_left = |state: &AcquireTrackState| state.is_left_to_its_download(&downloads);
        if self.acquire_states.read().values().any(is_left) {
            (self.acquire_states.write()).retain(|_, state| !is_left(state));
        }
    }

    /// How many downloads, Instant Play requests and songs of library imports wait for their
    /// listener.
    pub fn needs_attention_count(&self) -> usize {
        let cards = shared::transfers::transfer_cards(self.downloads.read().values());
        shared::transfers::attention_count(&cards)
            + self.acquire_needs_attention_count()
            + self.library_imports.open_songs()
    }

    /// Pending rolling discovery tracks for core Triage surfaces, excluding seasonal pack tracks
    /// (which are managed via their seasonal playlist and calendar auto-expiry) as well as any
    /// items optimistically hidden in the 5s Undo queue, kept or being kept.
    pub fn visible_triage_tracks(&self) -> Vec<DiscoveryTrack> {
        let pending = self.pending_drops.read();
        self.triage_tracks
            .read()
            .iter()
            .filter(|t| {
                !t.is_seasonal()
                    && !pending.is_hidden(&t.id)
                    && t.song_id
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .is_none_or(|sid| !pending.is_hidden(sid))
                    && !self.decisions.leaves_picks(&pick_ids(t))
            })
            .cloned()
            .collect()
    }

    /// Whether it is known which songs of the library wait for Drop or Keep.
    pub fn waiting_songs(&self) -> WaitingSongs {
        if self.triage_loaded_for.read().is_none() {
            return if *self.triage_loaded.read() {
                WaitingSongs::Unread
            } else {
                WaitingSongs::Asked
            };
        }
        // Songs are looked up in a map that follows the list one step later.
        let looked_up = self.pending_discovery_songs.read();
        let has_all = self.triage_tracks.read().iter().all(|t| {
            t.song_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .is_none_or(|id| looked_up.contains_key(id))
                || self.decisions.leaves_picks(&pick_ids(t))
        });
        if has_all {
            WaitingSongs::Known
        } else {
            WaitingSongs::Asked
        }
    }

    /// Returns `true` when `song_id` belongs to a currently pending discovery track (not
    /// overridden to promoted/owned in this session), even when Navidrome `ReportRealPath` is off.
    #[cfg_attr(not(feature = "web"), allow(dead_code))]
    pub fn is_pending_discovery_song(&self, song_id: &str) -> bool {
        if song_id.is_empty() {
            return false;
        }
        if let Some(Some(explicit)) = self
            .curation_overrides
            .peek()
            .get(song_id)
            .map(|ov| ov.is_discovery)
        {
            return explicit;
        }
        self.pending_discovery_songs.peek().contains_key(song_id)
    }

    /// Non-subscribing normalization for playback commands (`PlayTrack`, `PlayQueue`, etc.)
    /// so pending discovery tracks played from Playlists, Albums, or Search carry `is_discovery = true`
    /// even if Navidrome `ReportRealPath` is disabled.
    pub fn normalize_pending_discovery_track(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        if let Some(ov) = self.curation_overrides.peek().get(&track.id).copied() {
            if let Some(is_disc) = ov.is_discovery {
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
                return;
            }
        }
        if let Some((disc_id, days_rem)) = self.pending_discovery_songs.peek().get(&track.id) {
            track.is_discovery = true;
            if track.discovery_track_id.is_none() {
                track.discovery_track_id = Some(disc_id.clone());
            }
            track.days_remaining = *days_rem;
        }
    }

    /// Applies reactive star/rating/discovery overrides from this session onto a track before rendering.
    pub fn apply_curation_overrides(&self, track: &mut PlayerTrack) {
        if track.id.is_empty() {
            return;
        }
        let mut explicit_is_discovery = None;
        if let Some(ov) = self.curation_overrides.read().get(&track.id).copied() {
            if let Some(s) = ov.starred {
                track.starred = s;
            }
            if let Some(r) = ov.rating {
                track.rating = r.min(5);
            }
            if let Some(is_disc) = ov.is_discovery {
                explicit_is_discovery = Some(is_disc);
                track.is_discovery = is_disc;
                if !is_disc {
                    track.discovery_track_id = None;
                    track.days_remaining = None;
                }
            }
        }
        if explicit_is_discovery.is_none() {
            if let Some((disc_id, days_rem)) = self.pending_discovery_songs.read().get(&track.id) {
                track.is_discovery = true;
                if track.discovery_track_id.is_none() {
                    track.discovery_track_id = Some(disc_id.clone());
                }
                track.days_remaining = *days_rem;
            }
        }
    }

    pub(super) fn record_curation_override(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
    ) {
        self.record_curation_override_with_discovery(song_id, starred, rating, None);
    }

    pub(super) fn record_curation_override_with_discovery(
        &mut self,
        song_id: &str,
        starred: Option<bool>,
        rating: Option<u8>,
        is_discovery: Option<bool>,
    ) {
        if song_id.is_empty() {
            return;
        }
        let mut map = self.curation_overrides.write();
        let entry = map.entry(song_id.to_string()).or_default();
        if let Some(s) = starred {
            entry.starred = Some(s);
        }
        if let Some(r) = rating {
            entry.rating = Some(r.min(5));
        }
        if let Some(disc) = is_discovery {
            entry.is_discovery = Some(disc);
        }
        drop(map);

        // Keep `inspected_track` synchronized immediately
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            if !t.id.is_empty() && t.id == song_id {
                if let Some(s) = starred {
                    t.starred = s;
                }
                if let Some(r) = rating {
                    t.rating = r.min(5);
                }
                if let Some(disc) = is_discovery {
                    t.is_discovery = disc;
                    if !disc {
                        t.days_remaining = None;
                    }
                }
            }
        }
    }

    pub(super) fn finalize_inspected_promoted_discovery(
        &mut self,
        effective_id: &str,
        orig_song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let mut inspected = self.inspected_track.write();
        if let Some(t) = inspected.as_mut() {
            let matches = (!effective_id.is_empty() && t.id == effective_id)
                || (!orig_song_id.is_empty() && t.id == orig_song_id)
                || discovery_track_id
                    .filter(|d| !d.is_empty())
                    .is_some_and(|did| t.discovery_track_id.as_deref() == Some(did));
            if matches {
                t.is_discovery = false;
                t.discovery_track_id = None;
                t.days_remaining = None;
            }
        }
    }

    /// A dropped pick leaves the details panel, where it could be decided on once more.
    pub(super) fn close_inspected_pick(&mut self, song_id: &str, discovery_track_id: Option<&str>) {
        let shown = self.inspected_track.peek().as_ref().is_some_and(|track| {
            (!song_id.is_empty() && track.id == song_id)
                || discovery_track_id
                    .filter(|id| !id.is_empty())
                    .is_some_and(|id| track.discovery_track_id.as_deref() == Some(id))
        });
        if shown {
            self.inspected_track.set(None);
        }
    }

    pub(super) fn set_triage_rating(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
        rating: u8,
    ) {
        let clamped = rating.min(5);
        let stored = (clamped > 0).then_some(clamped);
        let mut triage = self.triage_tracks.write();
        for dt in triage.iter_mut() {
            let match_song = !song_id.is_empty() && dt.song_id.as_deref() == Some(song_id);
            let match_disc = discovery_track_id
                .filter(|d| !d.is_empty())
                .is_some_and(|did| dt.id == did);
            if match_song || match_disc {
                dt.rating = stored;
            }
        }
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.notices.show(msg.into());
    }

    /// Shows the sources that were found for a request. Without any, as when the search for it was
    /// missed, it starts again.
    pub fn open_acquire_picker(&mut self, auth: Auth, player: PlayerContext, key: &str) {
        let choice = self.acquire_states.peek().get(key).and_then(|state| {
            let (search_id, groups) = state.manual_choice.as_ref()?;
            Some(ManualChoiceModalState {
                recording_mbid: state.request.recording_mbid.clone(),
                catalog_id: state.catalog_id.clone(),
                artist: state.request.artist.clone(),
                title: state.request.title.clone(),
                search_id: search_id.clone(),
                groups: groups.clone(),
            })
        });
        if let Some(choice) = choice {
            self.downloads_drawer_open.set(false);
            self.manual_choice_modal.set(Some(choice));
        } else {
            self.retry_acquire(auth, player, key);
        }
    }

    /// The listener has sent a source for it, so nothing is left to choose or to try again.
    pub fn song_was_sent(&mut self, track: &shared::metadata::Track) {
        let key = acquire_key(track.mbid.as_deref(), Some(&track.id), &track.artist, &track.title);
        let mut states = self.acquire_states.write();
        if states.get(&key).is_some_and(|state| !state.badge.is_in_flight()) {
            states.remove(&key);
        }
    }

    pub fn dismiss_acquire_state(&mut self, key: &str) {
        self.acquire_states.write().remove(key);
    }

    pub fn open_create_playlist(
        &mut self,
        initial_name: impl Into<String>,
        initial_song_ids: Vec<String>,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Create {
            initial_name: initial_name.into(),
            initial_song_ids,
        }));
    }

    pub fn open_edit_playlist(
        &mut self,
        playlist_id: String,
        initial_name: String,
        initial_comment: String,
        initial_public: bool,
    ) {
        self.playlist_modal.set(Some(PlaylistModalState::Edit {
            playlist_id,
            initial_name,
            initial_comment,
            initial_public,
        }));
    }

    pub fn open_add_to_playlist(
        &mut self,
        item_label: impl Into<String>,
        song_ids: Vec<String>,
    ) {
        let clean_ids: Vec<String> = song_ids
            .into_iter()
            .filter(|id| !id.trim().is_empty())
            .collect();
        if clean_ids.is_empty() {
            self.show_toast("This track is not in Navidrome yet.");
            return;
        }
        self.notices.clear_confirmation();
        self.playlist_modal
            .set(Some(PlaylistModalState::AddTracks {
                item_label: item_label.into(),
                song_ids: clean_ids,
            }));
    }

    pub fn static_playlist_targets(&self) -> Vec<ui::PlaylistTargetOption> {
        self.playlists
            .read()
            .iter()
            .filter(|pl| pl.is_editable())
            .map(|pl| ui::PlaylistTargetOption {
                id: pl.id.clone(),
                name: pl.name.clone(),
                song_count: pl.song_count,
            })
            .collect()
    }

    /// Triggers a root-scoped playlist list refresh in `StudioShell` so navigating away
    /// immediately after a mutation never cancels the in-flight refresh.
    pub fn refresh_playlists(&mut self) {
        let next = self.playlists_refresh_tick.peek().wrapping_add(1);
        self.playlists_refresh_tick.set(next);
    }

    /// Triggers a root-scoped contextual mixes refresh in `StudioShell` so navigating away
    /// immediately after toggling settings never cancels the in-flight fetch.
    pub fn refresh_contextual_mixes(&mut self) {
        let next = self.contextual_mixes_refresh_tick.peek().wrapping_add(1);
        self.contextual_mixes_refresh_tick.set(next);
    }

    /// Records a committed drop so active mix detail views prune the dropped track
    /// immediately without flicker, silently refetch the mix (and auto-refilled tracks),
    /// and update root-scoped contextual mix summaries.
    pub fn notify_mix_drop_committed(
        &mut self,
        song_id: &str,
        discovery_track_id: Option<&str>,
    ) {
        let next = self.mix_refresh_tick.peek().wrapping_add(1);
        {
            let mut log = self.committed_drops.write();
            log.push((
                next,
                song_id.to_string(),
                discovery_track_id.map(str::to_string),
            ));
            if log.len() > 16 {
                let excess = log.len() - 16;
                log.drain(0..excess);
            }
        }
        self.mix_refresh_tick.set(next);
        self.refresh_contextual_mixes();
    }

    /// Resolves an artist name in Navidrome and opens `/artist/:id`, falling back to Search.
    pub fn navigate_to_artist(&mut self, nav: dioxus::router::Navigator, artist_name: String) {
        let trimmed = artist_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            nav.push(crate::Route::SearchPage {
                query: crate::views::SearchRouteQuery::with_query(trimmed),
            });
            return;
        };
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(artist) = hits
                    .artists
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.artists.first())
                {
                    nav.push(crate::Route::ArtistDetailPage {
                        id: artist.id.clone(),
                    });
                    return;
                }
            }
            nav.push(crate::Route::SearchPage {
                query: crate::views::SearchRouteQuery::with_query(trimmed),
            });
        });
    }

    /// Resolves an album name in Navidrome and opens `/album/:id`, falling back to Search.
    pub fn navigate_to_album(&mut self, nav: dioxus::router::Navigator, album_name: String) {
        let trimmed = album_name.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        let Some(info) = self.navidrome_info() else {
            nav.push(crate::Route::SearchPage {
                query: crate::views::SearchRouteQuery::with_query(trimmed),
            });
            return;
        };
        spawn(async move {
            if let Ok(hits) = crate::navidrome_web::search_navidrome(&info, &trimmed).await {
                if let Some(album) = hits
                    .albums
                    .iter()
                    .find(|a| a.name.eq_ignore_ascii_case(&trimmed))
                    .or_else(|| hits.albums.first())
                {
                    nav.push(crate::Route::AlbumDetailPage {
                        id: album.id.clone(),
                    });
                    return;
                }
            }
            nav.push(crate::Route::SearchPage {
                query: crate::views::SearchRouteQuery::with_query(trimmed),
            });
        });
    }

    /// The device is there to get a command.
    pub fn reaches_device(&self, device_id: &str) -> bool {
        self.connect_outbound.peek().is_some()
            && self.connect_devices.peek().iter().any(|d| d.device_id == device_id)
    }

    pub fn send_connect(&self, msg: ConnectClientMessage) {
        let queued = match &msg {
            ConnectClientMessage::SendCommand {
                command: shared::client::ConnectCommand::EnqueueNext { song_ids, .. }, ..
            } => Some(self.notices.pending_queue(true, song_ids.len())),
            ConnectClientMessage::SendCommand {
                command: shared::client::ConnectCommand::EnqueueLast { song_ids }, ..
            } => Some(self.notices.pending_queue(false, song_ids.len())),
            _ => None,
        };
        let sent = self.pass_on(msg);
        if let Some(complete) = queued {
            complete(sent);
        }
    }

    /// Sends without a word on the screen.
    fn pass_on(&self, msg: ConnectClientMessage) -> bool {
        self.connect_outbound.peek().as_ref().is_some_and(|tx| tx.unbounded_send(msg).is_ok())
    }

    /// Undo brings a song back where it was on the device it left.
    pub(super) fn bring_back(&self, song_id: &str, device: &OtherDevice) -> bool {
        self.reaches_device(&device.id)
            && self.pass_on(ConnectClientMessage::SendCommand {
                target_device_id: device.id.clone(),
                command: shared::client::ConnectCommand::EnqueueNext {
                    song_ids: vec![song_id.to_string()],
                    taken_out: Some(device.copies),
                },
            })
    }

    pub fn control_device(&self, target_id: Option<String>) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::ControlDevice(target_id));
        }
    }

    pub fn claim_active_device(&self) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::ClaimActive);
        }
    }

    pub fn transfer_to_device(&self, target_id: String) {
        if let Some(cb) = *self.connect_ui_action.peek() {
            cb.call(ConnectUiAction::TransferTo(target_id));
        }
    }

    pub fn rename_local_device(&mut self, name: String) {
        let trimmed: String = name.trim().chars().take(128).collect();
        if trimmed.is_empty() {
            return;
        }
        self.local_device_name.set(trimmed.clone());
        save_device_name(&trimmed);
        let local_id = self.local_device_id.peek().clone();
        {
            let mut list = self.connect_devices.write();
            if let Some(dev) = list.iter_mut().find(|d| d.device_id == local_id) {
                dev.name = trimmed.clone();
            }
        }
        self.send_connect(ConnectClientMessage::RenameDevice {
            name: trimmed.clone(),
        });
        self.show_toast(format!("Renamed device to {trimmed}"));
    }

    pub fn toggle_drawer(&mut self, tab: DrawerTab) {
        let current = *self.drawer_tab.peek();
        if current == Some(tab) {
            self.drawer_tab.set(None);
        } else {
            self.notifications_drawer_open.set(false);
            self.downloads_drawer_open.set(false);
            self.drawer_tab.set(Some(tab));
        }
    }

    pub fn inspect_track(&mut self, auth: Auth, mut track: PlayerTrack) {
        self.apply_curation_overrides(&mut track);
        let song_id = track.id.clone();
        self.inspected_track.set(Some(track));
        self.notifications_drawer_open.set(false);
        self.downloads_drawer_open.set(false);
        self.drawer_tab.set(Some(DrawerTab::Inspector));
        if !song_id.is_empty() {
            self.fetch_guard_preview(auth, song_id);
        }
    }

    pub fn track_from_discovery(&self, dt: &DiscoveryTrack) -> PlayerTrack {
        let days_remaining = discovery_track_days_remaining(dt, &self.discovery_lifetimes.read());
        let nav = self.navidrome_info();
        let song_id = dt.song_id.clone().unwrap_or_default();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !song_id.is_empty())
            .map(|_| web_cover_art_url(&song_id, 256));
        let reason_label = dt.reason.as_deref().map(format_candidate_reason);
        let suffix = std::path::Path::new(&dt.path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let mut track = PlayerTrack {
            id: song_id.clone(),
            title: dt.title.clone(),
            artist: dt.artist.clone(),
            album_id: None,
            album: (!dt.album.is_empty()).then(|| dt.album.clone()),
            cover_art_url,
            cover_art_id: (!song_id.is_empty()).then_some(song_id),
            duration_secs: None,
            is_discovery: true,
            discovery_track_id: Some(dt.id.clone()),
            days_remaining,
            starred: false,
            rating: dt.rating.unwrap_or(0).min(5),
            codec_badge: None,
            suffix,
            content_type: None,
            is_offline_cached: false,
            reason_label,
            replay_gain: None,
            origin: QueueItemOrigin::Manual,
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    /// Maps all currently visible pending discovery tracks with a playable Navidrome song ID
    /// into a continuous triage playback queue.
    pub fn triage_queue_tracks(&self, visible: &[DiscoveryTrack]) -> Vec<PlayerTrack> {
        visible
            .iter()
            .map(|dt| self.track_from_discovery(dt))
            .filter(|t| !t.id.is_empty())
            .collect()
    }

    /// Whether `track` has a song by now. Says so when it has none, and what plays goes on.
    pub fn has_song_to_play(&self, track: &PlayerTrack) -> bool {
        song_or_notice(self.notices, track)
    }

    /// Enqueues the full pending triage list starting at `selected` (or toggles play/pause when
    /// `selected` is already active inside the triage queue so pausing/resuming never restarts).
    pub fn play_or_toggle_triage(
        &self,
        player: PlayerContext,
        visible: &[DiscoveryTrack],
        selected: &PlayerTrack,
        allow_toggle_pause: bool,
    ) {
        let queue = self.triage_queue_tracks(visible);
        let press = {
            let state = player.state_signal();
            let state = state.read();
            triage_press(&state, &queue, selected, allow_toggle_pause)
        };
        match press {
            TriagePress::NotReady => {
                self.has_song_to_play(selected);
            }
            TriagePress::Toggle if player.is_playing() && player.leave_preview() => {}
            TriagePress::Toggle => player.toggle_play_pause(),
            TriagePress::Queue(start) => player.preview(|| player.play_queue(queue, start)),
            TriagePress::Alone => player.preview(|| player.play_track(selected.clone())),
        }
    }

    pub fn track_from_contextual(&self, ct: &ContextualMixTrack) -> PlayerTrack {
        let nav = self.navidrome_info();
        let cover_art_url = nav
            .as_ref()
            .filter(|_| !ct.song_id.is_empty())
            .map(|_| web_cover_art_url(&ct.song_id, 256));
        let mut track = PlayerTrack {
            id: ct.song_id.clone(),
            title: ct.title.clone(),
            artist: ct.artist.clone(),
            album_id: None,
            album: ct.album.clone(),
            cover_art_url,
            cover_art_id: (!ct.song_id.is_empty()).then(|| ct.song_id.clone()),
            duration_secs: ct.duration_s,
            is_discovery: !ct.owned || ct.discovery_track_id.is_some(),
            discovery_track_id: ct.discovery_track_id.clone(),
            days_remaining: None,
            starred: ct.starred,
            rating: ct.rating.unwrap_or(0).min(5),
            codec_badge: None,
            suffix: ct.suffix.clone(),
            content_type: ct.content_type.clone(),
            is_offline_cached: false,
            reason_label: ct.reason.as_ref().map(format_candidate_reason),
            replay_gain: None,
            origin: QueueItemOrigin::Manual,
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    pub fn track_from_endless(&self, t: &EndlessTrack) -> PlayerTrack {
        let cover_id = t
            .cover_art_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| (!t.song_id.trim().is_empty()).then_some(t.song_id.as_str()))
            .map(str::to_string);
        let cover_art_url = cover_id
            .as_deref()
            .map(|cid| web_cover_art_url(cid, 256));
        let reason_label = (!t.reason_label.trim().is_empty()).then(|| t.reason_label.clone());
        let mut track = PlayerTrack {
            id: t.song_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album_id: None,
            album: t.album.clone().filter(|a| !a.trim().is_empty()),
            cover_art_url,
            cover_art_id: cover_id,
            duration_secs: (t.duration > 0).then_some(t.duration as u32),
            is_discovery: t.is_discovery,
            discovery_track_id: None,
            days_remaining: None,
            starred: t.starred,
            rating: t.rating.min(5),
            codec_badge: None,
            suffix: t.suffix.clone(),
            content_type: t.content_type.clone(),
            is_offline_cached: false,
            reason_label,
            replay_gain: t.replay_gain.and_then(ReplayGainInfo::sanitized),
            origin: QueueItemOrigin::Endless,
        };
        self.normalize_pending_discovery_track(&mut track);
        self.apply_curation_overrides(&mut track);
        track
    }

    /// Toggles Endless continuation on the active player and persists the preference in local mode.
    pub fn toggle_endless(&mut self, auth: Auth, player: PlayerContext, enabled: bool) {
        let previous = player.endless();
        player.set_endless(enabled);
        self.save_endless(
            auth,
            api::UpdateUserSettings {
                endless_enabled: Some(enabled),
                ..Default::default()
            },
            move |saved| {
                if player.endless() == enabled {
                    player.set_endless(saved.map_or(previous, |s| s.endless_enabled));
                }
            },
        );
    }

    /// Updates Endless feel on the active player and persists the preference in local mode.
    pub fn set_endless_feel(&mut self, auth: Auth, player: PlayerContext, feel: EndlessFeel) {
        let previous = player.endless_feel();
        player.set_endless_feel(feel);
        self.save_endless(
            auth,
            api::UpdateUserSettings {
                endless_feel: Some(feel.as_str().to_string()),
                ..Default::default()
            },
            move |saved| {
                if player.endless_feel() == feel {
                    player.set_endless_feel(saved.map_or(previous, |s| {
                        EndlessFeel::from_str_lossy(&s.endless_feel)
                    }));
                }
            },
        );
    }

    fn save_endless(
        mut self,
        auth: Auth,
        mut update: api::UpdateUserSettings,
        restore: impl FnOnce(Option<api::UserSettings>) + 'static,
    ) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        let (Some(mut settings), Some(user)) = (self.settings, auth.peek_user_id()) else {
            return;
        };
        let session = *self.session_gen.peek();
        update.expected_user_id = Some(user.clone());
        spawn(async move {
            if let Err(error) = settings.update(update).await {
                if *self.session_gen.peek() != session || auth.peek_user_id().as_ref() != Some(&user) {
                    return;
                }
                if self.controlled_device_id.peek().is_none() {
                    restore(settings.get());
                }
                self.show_toast(friendly_error(&error));
            }
        });
    }

    /// Strips unplayed Endless tracks after the active track so the player fetches a fresh batch.
    pub fn refresh_endless(&mut self, player: PlayerContext) {
        if self.controlled_device_id.peek().is_some() {
            return;
        }
        player.refresh_endless();
    }

    pub fn sync_playlist_count(&mut self, playlist_id: &str, count: u32) {
        if playlist_id.is_empty() {
            return;
        }
        let mut list = self.playlists.write();
        if let Some(pl) = list.iter_mut().find(|p| p.id == playlist_id) {
            pl.song_count = count;
        }
    }

    pub fn reclassify_playlists(&mut self) {
        if self.playlists.peek().is_empty() {
            return;
        }
        let mixes = self.contextual_mixes.peek().clone();
        let changed = self.playlists.peek().iter().any(|pl| pl.category != pl.classify(&mixes));
        if !changed {
            return;
        }
        let mut list = self.playlists.write();
        classify_playlists_in_place(&mut list, &mixes);
    }

    /// Classify a freshly fetched playlist list against the latest contextual mixes before writing
    /// `self.playlists` once, preventing a 1-frame unclassified flash in the sidebar/library.
    pub fn set_classified_playlists(&mut self, mut list: Vec<SubsonicPlaylistSummary>) {
        let mixes = self.contextual_mixes.peek().clone();
        classify_playlists_in_place(&mut list, &mixes);
        if *self.playlists.peek() != list {
            self.playlists.set(list);
        }
    }

    pub fn fetch_lyrics_for(&mut self, auth: Auth, track: PlayerTrack) {
        let next_req = self.lyrics_req_id.peek().wrapping_add(1);
        self.lyrics_req_id.set(next_req);
        if track.id.is_empty() {
            self.lyrics.set(Vec::new());
            self.lyrics_song_id.set(None);
            self.lyrics_loading.set(false);
            self.lyrics_fetched.set(false);
            self.lyrics_error.set(None);
            return;
        }
        let song_id = track.id.clone();
        let artist = Some(track.artist.clone());
        let title = Some(track.title.clone());
        self.lyrics.set(Vec::new());
        self.lyrics_song_id.set(Some(song_id.clone()));
        self.lyrics_loading.set(true);
        self.lyrics_fetched.set(false);
        self.lyrics_error.set(None);

        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_track_lyrics(song_id.clone(), artist, title))
                .await
            {
                Ok(entries) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics.set(entries);
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
                Err(e) => {
                    if *studio.lyrics_req_id.peek() == next_req
                        && studio.lyrics_song_id.peek().as_deref() == Some(song_id.as_str())
                    {
                        studio.lyrics_error.set(Some(friendly_error(&e)));
                        studio.lyrics_fetched.set(true);
                        studio.lyrics_loading.set(false);
                    }
                }
            }
        });
    }

    pub fn fetch_guard_preview(&mut self, auth: Auth, song_id: String) {
        if song_id.is_empty() {
            return;
        }
        let next_req = self.guard_preview_req_id.peek().wrapping_add(1);
        self.guard_preview_req_id.set(next_req);
        if self
            .inspector_guard_preview
            .peek()
            .as_ref()
            .is_some_and(|p| p.song_id != song_id)
        {
            self.inspector_guard_preview.set(None);
        }
        self.inspector_guard_song_id.set(Some(song_id.clone()));
        self.inspector_guard_loading.set(true);
        let mut studio = *self;
        spawn(async move {
            let result = auth.call(api::curation_guard_preview(song_id)).await;
            if *studio.guard_preview_req_id.peek() != next_req {
                return;
            }
            match result {
                Ok(preview) => {
                    studio.inspector_guard_preview.set(Some(preview));
                }
                Err(e) => {
                    warn!("Guard preview failed: {e}");
                    studio.inspector_guard_preview.set(None);
                    studio.inspector_guard_song_id.set(None);
                }
            }
            studio.inspector_guard_loading.set(false);
        });
    }

    pub fn fetch_sound_profile(&mut self, auth: Auth, song_id: String) {
        let clean = song_id.trim().to_string();
        if clean.is_empty() {
            return;
        }
        let next_req = self.sound_profile_req_id.peek().wrapping_add(1);
        self.sound_profile_req_id.set(next_req);
        if self
            .inspector_sound_profile
            .peek()
            .as_ref()
            .is_some_and(|p| p.song_id != clean)
        {
            self.inspector_sound_profile.set(None);
        }
        self.inspector_sound_profile_song_id
            .set(Some(clean.clone()));
        self.inspector_sound_profile_error.set(None);
        self.inspector_sound_profile_loading.set(true);
        let mut studio = *self;
        spawn(async move {
            let result = auth
                .call(api::get_track_sound_profile(clean.clone(), Some(6)))
                .await;
            if *studio.sound_profile_req_id.peek() != next_req {
                return;
            }
            match result {
                Ok(profile) => {
                    studio.inspector_sound_profile.set(Some(profile));
                    studio.inspector_sound_profile_error.set(None);
                }
                Err(e) => {
                    studio.inspector_sound_profile.set(None);
                    studio
                        .inspector_sound_profile_error
                        .set(Some(friendly_error(&e)));
                }
            }
            studio.inspector_sound_profile_loading.set(false);
        });
    }

    pub fn player_track_from_similar(&self, t: &SimilarLibraryTrack) -> PlayerTrack {
        let cover_id = t
            .cover_art_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| t.song_id.clone());
        let cover = self
            .navidrome_info()
            .as_ref()
            .map(|_| web_cover_art_url(&cover_id, 256));
        let mut pt = PlayerTrack {
            id: t.song_id.clone(),
            title: t.title.clone(),
            artist: t.artist.clone(),
            album: t.album.clone(),
            cover_art_url: cover,
            cover_art_id: Some(cover_id),
            duration_secs: t.duration_s,
            starred: t.starred,
            rating: t.rating.unwrap_or(0).min(5),
            suffix: t.suffix.clone(),
            content_type: t.content_type.clone(),
            reason_label: Some(t.match_reason.clone()),
            origin: QueueItemOrigin::Manual,
            ..Default::default()
        };
        self.apply_curation_overrides(&mut pt);
        pt
    }

    pub fn drift_from_track(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        track: PlayerTrack,
        similar: Vec<SimilarLibraryTrack>,
    ) {
        if similar.is_empty() {
            self.start_radio(auth, player, track);
            return;
        }
        let seed_id = track.id.trim().to_string();
        let similar_tracks: Vec<PlayerTrack> = similar
            .iter()
            .filter(|s| s.song_id.trim() != seed_id)
            .map(|s| self.player_track_from_similar(s))
            .collect();
        if similar_tracks.is_empty() {
            self.start_radio(auth, player, track);
            return;
        }
        let is_current = !seed_id.is_empty()
            && player
                .current_track()
                .is_some_and(|cur| cur.id.trim() == seed_id);
        if is_current {
            let count = similar_tracks.len();
            player.replace_upcoming(similar_tracks);
            if player.remote_device_id().is_none() {
                self.show_toast(format!(
                    "Drifting from {} ({count} similar tracks queued)",
                    track.title
                ));
            }
        } else {
            let mut queue = Vec::with_capacity(similar_tracks.len() + 1);
            queue.push(track.clone());
            queue.extend(similar_tracks);
            let count = queue.len();
            player.play_queue(queue, 0);
            if player.remote_device_id().is_none() {
                self.show_toast(format!(
                    "Drifting from {} ({count} tracks)",
                    track.title
                ));
            }
        }
    }

    pub fn trigger_contextual_mixes_refresh(&mut self) {
        let next_tick = self.contextual_mixes_refresh_tick.peek().wrapping_add(1);
        self.contextual_mixes_refresh_tick.set(next_tick);
        let next_rev = self.mixes_rev.peek().wrapping_add(1);
        self.mixes_rev.set(next_rev);
    }

    pub fn start_radio(&mut self, auth: Auth, player: PlayerContext, track: PlayerTrack) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: Seed Radio requires a network connection.");
            return;
        }
        player.music_chosen();
        let my_gen = self.radio_req_gen.peek().wrapping_add(1);
        self.radio_req_gen.set(my_gen);
        let seed_id_at_start = track.id.trim().to_string();
        let seeded_from_current = !seed_id_at_start.is_empty()
            && player
                .state_signal()
                .peek()
                .current_track
                .as_ref()
                .map(|t| t.id.trim())
                == Some(seed_id_at_start.as_str());
        let mut studio = *self;
        let req = SeedRadioRequest {
            seed_song_id: (!track.id.is_empty()).then(|| track.id.clone()),
            seed_artist: Some(track.artist.clone()),
            seed_track: Some(track.title.clone()),
            seed_artist_mbid: None,
            limit: Some(25),
        };
        studio.show_toast(format!("Building radio from {}…", track.artist));
        spawn(async move {
            let result = auth.call(api::start_seed_radio(req)).await;
            if *studio.radio_req_gen.peek() != my_gen {
                return;
            }
            match result {
                Ok(res) => {
                    let seed_id = track.id.trim();
                    let current_id = player
                        .state_signal()
                        .peek()
                        .current_track
                        .as_ref()
                        .map(|t| t.id.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let matches_current =
                        !seed_id.is_empty() && current_id.as_deref() == Some(seed_id);
                    if seeded_from_current && !matches_current {
                        return;
                    }
                    let nav = studio.navidrome_info();
                    let tracks: Vec<PlayerTrack> = res
                        .owned_tracks
                        .into_iter()
                        .map(|t| {
                            let cover_id = t
                                .cover_art_id
                                .clone()
                                .filter(|s| !s.trim().is_empty())
                                .unwrap_or_else(|| t.song_id.clone());
                            let cover = nav
                                .as_ref()
                                .map(|_| web_cover_art_url(&cover_id, 256));
                            let reason_label = t
                                .reason_label
                                .clone()
                                .filter(|s| !s.trim().is_empty())
                                .or_else(|| Some(format_candidate_reason(&t.reason)));
                            let mut pt = PlayerTrack {
                                id: t.song_id.clone(),
                                title: t.title,
                                artist: t.artist,
                                album: t.album,
                                cover_art_url: cover,
                                cover_art_id: Some(cover_id),
                                duration_secs: t.duration,
                                starred: t.starred,
                                rating: t.rating.unwrap_or(0).min(5),
                                suffix: t.suffix,
                                content_type: t.content_type,
                                reason_label,
                                replay_gain: t.replay_gain.and_then(ReplayGainInfo::sanitized),
                                origin: QueueItemOrigin::Manual,
                                ..Default::default()
                            };
                            studio.apply_curation_overrides(&mut pt);
                            pt
                        })
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast("No matching library tracks found for radio seed.");
                    } else if matches_current {
                        let upcoming: Vec<PlayerTrack> = tracks
                            .into_iter()
                            .filter(|t| t.id.trim() != seed_id)
                            .collect();
                        if upcoming.is_empty() {
                            studio.show_toast("No additional tracks found for radio");
                        } else {
                            let count = upcoming.len();
                            player.replace_upcoming(upcoming);
                            if player.remote_device_id().is_none() {
                                studio.show_toast(format!(
                                    "Radio queued after {} ({count} tracks)",
                                    track.title
                                ));
                            }
                        }
                    } else {
                        let count = tracks.len();
                        player.play_queue(tracks, 0);
                        if player.remote_device_id().is_none() {
                            studio.show_toast(format!(
                                "Started {} radio ({count} tracks)",
                                res.seed_label
                            ));
                        }
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Radio failed: {}", friendly_error(&e)));
                }
            }
        });
    }

    pub fn play_contextual_mix(&mut self, auth: Auth, player: PlayerContext, slug: String) {
        if player.offline_only() {
            self.show_toast("Offline Only mode is active: contextual mixes require a network connection.");
            return;
        }
        let mut studio = *self;
        spawn(async move {
            match auth
                .call(api::get_contextual_mix_playlist(slug.clone(), Some(false)))
                .await
            {
                Ok(pl) => {
                    {
                        let mut mixes = studio.contextual_mixes.write();
                        if let Some(slot) = mixes.iter_mut().find(|m| m.slug == slug) {
                            *slot = pl.summary.clone();
                        }
                    }
                    let pending_drops = studio.pending_drops.peek().clone();
                    let tracks: Vec<PlayerTrack> = pl
                        .tracks
                        .iter()
                        .map(|t| studio.track_from_contextual(t))
                        .filter(|t| !is_player_track_hidden_by_pending_drop(&pending_drops, t))
                        .collect();
                    if tracks.is_empty() {
                        studio.show_toast(
                            "No ready tracks in this mix yet. Generate Discovery or add library tracks.",
                        );
                    } else {
                        let title = ui::format_mix_title(&pl.summary);
                        let count = tracks.len();
                        let mix_slug = pl.summary.slug.clone();
                        let playlist_id = pl.summary.navidrome_playlist_id.clone();
                        player.play_queue(tracks, 0);
                        player.set_playback_source(Some(mix_slug), playlist_id);
                        studio.show_toast(format!("Playing {title} ({count} tracks)"));
                    }
                }
                Err(e) => {
                    studio.show_toast(format!("Could not load mix: {}", friendly_error(&e)));
                }
            }
        });
    }

    /// In Offline Only nobody says what becomes of a song that is on its way.
    pub fn forget_acquires(&mut self) {
        self.acquire_states.write().clear();
        self.manual_choice_modal.set(None);
    }

    /// Whether the song is on its way now.
    pub fn trigger_acquire(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        req: AcquireAndPlayRequest,
        catalog_id: Option<String>,
        auto_play: bool,
    ) -> bool {
        let catalog_id = catalog_id
            .map(|id| id.trim().to_string())
            .filter(|id| !id.is_empty());
        let state = AcquireTrackState::pending(req, catalog_id, auto_play, None);
        self.submit_acquire(auth, player, state)
    }

    pub fn retry_acquire(&mut self, auth: Auth, player: PlayerContext, key: &str) {
        let retry = self
            .acquire_states
            .peek()
            .get(key)
            .and_then(AcquireTrackState::retry);
        if let Some(retry) = retry {
            self.submit_acquire(auth, player, retry);
        }
    }

    /// Whether nothing can be asked for now, and says why. While the list of transfers is old, the
    /// song may be on its way already.
    pub fn holds_request(&mut self, player: PlayerContext) -> bool {
        let is_old = !*self.outdated.peek() && self.list_freshness.peek().holds_requests();
        let held = PickHeld::of(player.offline_only(), is_old);
        if let Some(held) = held {
            self.show_toast(held.why(active_translator()));
        }
        held.is_some()
    }

    /// Asks for a song once, however often and from wherever it is pressed until it is there.
    fn submit_acquire(
        &mut self,
        auth: Auth,
        player: PlayerContext,
        mut state: AcquireTrackState,
    ) -> bool {
        let songs = ListedSongs::of(self.downloads.peek().values());
        let listed = songs.status(
            &state.request.artist,
            &state.request.title,
            state.request.album.as_deref(),
        );
        if (listed.and_then(AcquireStageBadge::of_listed))
            .is_some_and(|badge| badge.opens_transfers())
        {
            self.open_downloads_drawer();
            return false;
        }
        if self.holds_request(player) {
            return false;
        }
        let mut studio = *self;
        let request = Rc::clone(&state.request);
        let key = acquire_key(
            request.recording_mbid.as_deref(),
            state.catalog_id.as_deref(),
            &request.artist,
            &request.title,
        );
        state.playback_device_id = studio.controlled_device_id.peek().clone();
        state.music_choice = Some(player.music_choice());
        if !begin_acquire(&mut studio.acquire_states.write(), &key, state) {
            return true;
        }
        // The reply has the ID that the buffered download events need.
        spawn_with_state(studio.acquire_states, async move {
            let response = auth
                .call(api::acquire_and_play((*request).clone()))
                .await
                .map_err(|error| acquire_refusal(&error, active_translator()));
            let effect = apply_acquire_response(
                &mut studio.acquire_states.write(),
                &key,
                &request,
                response,
                studio.controlled_device_id.peek().as_deref(),
            );
            studio.apply_acquire_effect(player, effect);
        });
        true
    }

    fn acquired_track(
        &self,
        request: &AcquireAndPlayRequest,
        song_id: String,
        codec: Option<String>,
    ) -> PlayerTrack {
        let mut track = PlayerTrack {
            cover_art_url: self
                .navidrome_info()
                .map(|_| web_cover_art_url(&song_id, 256)),
            cover_art_id: Some(song_id.clone()),
            id: song_id,
            title: request.title.clone(),
            artist: request.artist.clone(),
            album: request.album.clone(),
            duration_secs: request.duration_s,
            codec_badge: codec,
            ..Default::default()
        };
        self.apply_curation_overrides(&mut track);
        track
    }

    pub(super) fn apply_acquire_effect(
        &mut self,
        player: PlayerContext,
        effect: Option<AcquireEffect>,
    ) {
        let t = active_translator();
        let in_library = |title: &str, already_owned: bool| match already_owned {
            true => t.search_already_in_library(title),
            false => t.search_added_named(title),
        };
        match effect {
            Some(AcquireEffect::Play {
                key,
                request,
                song_id,
                codec,
                music_choice,
                already_owned,
            }) => {
                let track = self.acquired_track(&request, song_id, codec);
                self.acquired_songs.write().insert(key, track.clone());
                // Music that was chosen in the meantime goes on.
                if music_choice.is_none_or(|choice| choice == player.music_choice()) {
                    player.play_track(track);
                    self.show_toast(t.search_playing_named(&request.title));
                } else {
                    self.show_toast(in_library(&request.title, already_owned));
                }
            }
            Some(AcquireEffect::Added {
                key,
                request,
                song_id,
                codec,
                already_owned,
            }) => {
                if let Some(song_id) = song_id {
                    let track = self.acquired_track(&request, song_id, codec);
                    self.acquired_songs.write().insert(key, track);
                }
                self.show_toast(in_library(&request.title, already_owned));
            }
            Some(AcquireEffect::Toast(message)) => self.show_toast(message),
            None => {}
        }
    }
}


fn is_overlay_viewport_now() -> bool {
    #[cfg(target_arch = "wasm32")]
    {
        web_sys::window()
            .and_then(|w| w.match_media("(max-width: 1279px)").ok().flatten())
            .is_some_and(|mql| mql.matches())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
}

/// Merges a freshly fetched notification page with any live WebSocket notifications
/// that arrived while the HTTP request was in flight (present in `current` and absent
/// from both `known_before_fetch` and `page_items`), preserving newest-first order.
pub(crate) fn merge_notification_page(
    current: &[UserNotificationDto],
    known_before_fetch: &HashSet<String>,
    mut page_items: Vec<UserNotificationDto>,
    page_unread_count: u64,
) -> (Vec<UserNotificationDto>, u64) {
    let page_ids: HashSet<String> = page_items.iter().map(|n| n.id.clone()).collect();
    let local_read_by_id: HashMap<&str, &str> = current
        .iter()
        .filter_map(|n| n.read_at.as_deref().map(|r| (n.id.as_str(), r)))
        .collect();

    let mut adjusted_unread = page_unread_count;
    for item in &mut page_items {
        if item.is_unread() {
            if let Some(&local_read) = local_read_by_id.get(item.id.as_str()) {
                item.read_at = Some(local_read.to_string());
                adjusted_unread = adjusted_unread.saturating_sub(1);
            }
        }
    }

    let mut live_extras: Vec<UserNotificationDto> = Vec::new();
    let mut extra_unread = 0u64;
    for item in current {
        if !known_before_fetch.contains(&item.id) && !page_ids.contains(&item.id) {
            if item.is_unread() {
                extra_unread = extra_unread.saturating_add(1);
            }
            live_extras.push(item.clone());
        }
    }

    live_extras.extend(page_items);
    if live_extras.len() > 100 {
        live_extras.truncate(100);
    }

    (live_extras, adjusted_unread.saturating_add(extra_unread))
}

pub(super) fn classify_playlists_in_place(
    playlists: &mut [SubsonicPlaylistSummary],
    mixes: &[ContextualMixSummary],
) {
    for pl in playlists.iter_mut() {
        pl.category = pl.classify(mixes);
    }
}

#[cfg(feature = "web")]
pub(super) fn spawn_mix_playlist_live_count_sync(
    mut studio: WebStudioContext,
    nav: NavidromeSessionInfo,
    boot_gen: Signal<u64>,
    expected_boot_gen: u64,
) {
    let mix_ids: Vec<String> = studio
        .playlists
        .peek()
        .iter()
        .filter(|p| p.category.is_soulbeet_mix() && !p.is_smart)
        .map(|p| p.id.clone())
        .collect();
    if mix_ids.is_empty() {
        return;
    }
    spawn(async move {
        use futures::stream::{self, StreamExt};
        let resolved: Vec<(String, Option<u32>)> = stream::iter(mix_ids.into_iter().map(|pid| {
            let nav = nav.clone();
            async move {
                let cnt = crate::navidrome_web::fetch_playlist_live_count(&nav, &pid).await;
                (pid, cnt)
            }
        }))
        .buffer_unordered(6)
        .collect()
        .await;
        if *boot_gen.peek() != expected_boot_gen {
            return;
        }
        for (pid, cnt) in resolved {
            if let Some(count) = cnt {
                studio.sync_playlist_count(&pid, count);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::notifications::NotificationKind;

    fn sample_notif(id: &str, read_at: Option<&str>) -> UserNotificationDto {
        UserNotificationDto {
            id: id.to_string(),
            kind: NotificationKind::ShareReceived,
            title: format!("Title {id}"),
            body: String::new(),
            payload: serde_json::json!({}),
            created_at: "2026-12-12T00:00:00Z".to_string(),
            read_at: read_at.map(str::to_string),
        }
    }

    #[test]
    fn merge_notification_page_preserves_live_ws_notifications_arrived_during_boot() {
        let current = vec![sample_notif("live-1", None)];
        let known_before = HashSet::new();
        let page = vec![
            sample_notif("boot-1", None),
            sample_notif("boot-2", Some("2026-12-12T00:01:00Z")),
        ];

        let (merged, unread) = merge_notification_page(&current, &known_before, page, 1);
        let ids: Vec<&str> = merged.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, vec!["live-1", "boot-1", "boot-2"]);
        assert_eq!(unread, 2);
    }

    #[test]
    fn merge_notification_page_drops_remotely_dismissed_and_preserves_local_read() {
        let current = vec![
            sample_notif("live-new", None),
            sample_notif("dismissed-remotely", None),
            sample_notif("read-locally", Some("2026-12-12T00:05:00Z")),
        ];
        let known_before: HashSet<String> = ["dismissed-remotely", "read-locally"]
            .into_iter()
            .map(str::to_string)
            .collect();
        let page = vec![sample_notif("read-locally", None)];

        let (merged, unread) = merge_notification_page(&current, &known_before, page, 1);
        let ids: Vec<&str> = merged.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, vec!["live-new", "read-locally"]);
        assert!(merged[1].read_at.is_some());
        assert_eq!(unread, 1);
    }
}
