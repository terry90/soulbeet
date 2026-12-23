//! What can be done with a whole album, playlist or mix.

use std::sync::Arc;

use client_core::cache::PendingPin;
use client_core::error::CoreError;
use client_core::models::{LocalAlbum, PinTarget};
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use shared::failure::FailureCode;
use ui::{
    album_deletion_words, classify_album_guard_mode, deletion_failure_words, deletion_looks,
    deletion_progress, failure_code_message, sleep_ms, AlbumDeletion, AlbumDeletions, AlbumGuardModalMode,
    PlayerContext, PlayerTrack, Translator,
};

use super::{collection_queue, discard_error, refusal_reason, spawn_studio_task, DesktopStudio};

/// Why the server did not delete something, never in its own English words.
fn deletion_error(t: Translator, error: &CoreError) -> String {
    match (error.failure_code(), error) {
        (Some(code), _) => failure_code_message(code, t).into(),
        (_, CoreError::ServerHttp { status: 403, .. }) => t.errors_permission_denied().into(),
        (_, CoreError::ServerHttp { status: 429, .. }) => t.errors_code_rate_limited().into(),
        _ if error.server_is_away() => t.errors_server_unreachable().into(),
        _ => refusal_reason(t, error),
    }
}

/// Songs on their way into a playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaylistAddition {
    pub title: String,
    pub artist: String,
    pub song_ids: Vec<String>,
}

/// What the downloader does for the offline copy of a collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OfflineWork {
    Waiting,
    Loading { left: usize },
    /// A song is missing although it was asked for.
    Failed,
}

impl OfflineWork {
    /// What is said of a kept collection while nothing of it is loading.
    pub(super) fn at_rest(pending: &Result<PendingPin, CoreError>) -> Option<Self> {
        match pending {
            Ok(pending) if pending.missing.is_empty() => None,
            Ok(pending) if !pending.incomplete => Some(Self::Waiting),
            _ => Some(Self::Failed),
        }
    }
}

/// How much of a collection is saved on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineCopy {
    None,
    Waiting,
    Loading { done: usize, total: usize },
    Incomplete { done: usize, total: usize },
    Complete,
}

impl OfflineCopy {
    fn new(kept: bool, saved: usize, total: usize, work: Option<OfflineWork>) -> Self {
        match work {
            _ if !kept => Self::None,
            _ if total > 0 && saved >= total => Self::Complete,
            // A pin can hold more than this collection.
            Some(OfflineWork::Loading { left }) => {
                Self::Loading { done: total.saturating_sub(left).max(saved), total }
            }
            Some(OfflineWork::Failed) => Self::Incomplete { done: saved, total },
            Some(OfflineWork::Waiting) | None => Self::Waiting,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Collections {
    pub add_to_playlist: Signal<Option<PlaylistAddition>>,
    pub album_deletions: Signal<AlbumDeletions>,
    /// The mix being filled again.
    pub refreshing_mix: Signal<Option<String>>,
    offline_work: Signal<Vec<(PinTarget, OfflineWork)>>,
    /// Pins of offline copies that were removed, with the key of the Undo that gives them back.
    leaving: Signal<Vec<(PinTarget, String)>>,
}

pub(super) fn use_collections() -> Collections {
    Collections {
        add_to_playlist: use_signal(|| None),
        album_deletions: use_signal(AlbumDeletions::default),
        refreshing_mix: use_signal(|| None),
        offline_work: use_signal(Vec::new),
        leaving: use_signal(Vec::new),
    }
}

impl Collections {
    /// Nothing of one account is left for the next.
    pub(super) fn clear(mut self) {
        self.add_to_playlist.set(None);
        self.album_deletions.set(AlbumDeletions::default());
        self.refreshing_mix.set(None);
        self.offline_work.set(Vec::new());
        self.leaving.set(Vec::new());
    }

    /// Whether one of the `pins` that hold a collection is to stay.
    pub fn is_kept(self, pins: &[PinTarget]) -> bool {
        let leaving = self.leaving.read();
        pins.iter().any(|pin| !leaving.iter().any(|(other, _)| other == pin))
    }

    pub(super) fn leave(mut self, pins: &[PinTarget], undo: &str) {
        self.leaving.write().extend(pins.iter().map(|pin| (pin.clone(), undo.to_string())));
    }

    /// The key of the Undo that gives `pin` back, if it was removed.
    pub(super) fn leaves_with(self, pin: &PinTarget) -> Option<String> {
        self.leaving.peek().iter().find(|(other, _)| other == pin).map(|(_, undo)| undo.clone())
    }

    pub(super) fn stay(mut self, pin: &PinTarget) {
        if self.leaves_with(pin).is_some() {
            self.leaving.write().retain(|(other, _)| other != pin);
        }
    }

    pub(super) fn set_offline_work(mut self, target: &PinTarget, work: Option<OfflineWork>) {
        let mut all = self.offline_work.write();
        all.retain(|(other, _)| other != target);
        all.extend(work.map(|work| (target.clone(), work)));
    }

    pub(super) fn is_loading(self, target: &PinTarget) -> bool {
        let all = self.offline_work.peek();
        all.iter().any(|(other, work)| other == target && matches!(work, OfflineWork::Loading { left } if *left > 0))
    }

    /// The songs of `target` were read again after its last download.
    pub fn forget_finished_work(mut self, target: &PinTarget) {
        let finished = (target.clone(), OfflineWork::Loading { left: 0 });
        if self.offline_work.peek().contains(&finished) {
            self.offline_work.write().retain(|work| *work != finished);
        }
    }

    /// `pins` hold the songs, `saved` of `total` were here when last read.
    pub fn offline_copy(self, pins: &[PinTarget], saved: usize, total: usize) -> OfflineCopy {
        let work = self.offline_work.read().iter().find(|(pin, _)| pins.contains(pin)).map(|w| w.1);
        OfflineCopy::new(self.is_kept(pins), saved, total, work)
    }
}

impl DesktopStudio {
    pub fn open_add_to_playlist(&mut self, track: PlayerTrack) {
        self.add_songs_to_playlist(track.title, track.artist, vec![track.id]);
    }

    pub fn add_songs_to_playlist(&mut self, title: String, artist: String, song_ids: Vec<String>) {
        self.notices.clear_confirmation();
        self.collections.add_to_playlist.set(Some(PlaylistAddition { title, artist, song_ids }));
    }

    /// Puts what can be played now at the end of the queue.
    pub fn queue_collection(&self, player: PlayerContext, tracks: Vec<PlayerTrack>) {
        player.enqueue_last_batch(collection_queue(tracks, player.offline_only(), 0).0);
    }

    /// Opens the deletion dialog, which first asks the server who else listens to the album.
    pub fn ask_album_deletion(&mut self, album: &LocalAlbum) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let album_id = album.id.clone();
        let mut albums = self.collections.album_deletions;
        let asked =
            AlbumDeletion::asked(album_id.clone(), album.name.clone(), album.artist_name.clone());
        if !albums.write().ask(asked) {
            return;
        }
        let mut studio = *self;
        spawn_studio_task(albums, async move {
            let checked = core.album_delete_preview(&album_id).await;
            if let Err(err) = &checked {
                tracing::warn!("Album check failed: {err}");
            }
            let failed = checked.is_err();
            if albums.write().checked(&album_id, checked.ok()) && failed {
                studio.show_notice(studio.settings_translator().guard_check_failed());
            }
        });
    }

    pub fn confirm_album_deletion(&mut self, player: PlayerContext) {
        let mut albums = self.collections.album_deletions;
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let Some((AlbumDeletion { album_id, album_name, .. }, preview)) = albums.write().start()
        else {
            return;
        };
        let hide_only = classify_album_guard_mode(&preview) == AlbumGuardModalMode::ProtectAll;
        let mut studio = *self;
        spawn_studio_task(albums, async move {
            let done = core.drop_album(&album_id, hide_only).await;
            if !studio.is_current_core(&core) {
                return;
            }
            let t = studio.settings_translator();
            let err = match done {
                Ok(done) => {
                    for id in &done.protected_song_ids {
                        player.song_is_gone(id);
                        player
                            .state_signal()
                            .write()
                            .apply_curation_update(id, Some(false), Some(1), false);
                    }
                    let deleted = done.deleted_song_ids.len();
                    let songs = deleted + done.protected_song_ids.len() + done.blocked_song_ids.len();
                    if studio.album_songs_deleted(player, &core, &done.deleted_song_ids).await {
                        albums.write().answer(&album_id, None);
                        studio.show_notice(album_deletion_words(t, &album_name, deleted, songs));
                    }
                    return;
                }
                Err(err) => err,
            };
            tracing::warn!("Album deletion failed: {err}");
            let mut found = Some(preview.clone());
            let (mut gone, mut over) = (Vec::new(), false);
            let songs = preview.tracks.len();
            let looks = err.leaves_open_what_happened();
            if looks {
                albums.write().look(&album_id);
                for pause in deletion_looks(err.server_is_away() && !hide_only) {
                    sleep_ms(*pause).await;
                    let _ = studio.sync_changed_songs(Some(core.clone())).await;
                    let album_is_gone = matches!(core.get_album(&album_id).await, Ok(None));
                    let checked = core.album_delete_preview(&album_id).await;
                    if !studio.is_current_core(&core) {
                        return;
                    }
                    let unknown = |err: &CoreError| err.failure_code() == Some(FailureCode::UnknownHandle);
                    let album_is_gone = album_is_gone || checked.as_ref().is_err_and(unknown);
                    // What the first check found can be too much by now.
                    found = checked.ok().filter(|_| !album_is_gone);
                    if found.is_none() && !album_is_gone {
                        continue;
                    }
                    (gone, over) = deletion_progress(&preview, found.as_ref());
                    if over {
                        break;
                    }
                }
            }
            if !gone.is_empty() {
                // The scan on the server can end after the sync before the last look.
                if let Err(err) = core.forget_deleted(&album_id, &gone, gone.len() == songs).await {
                    tracing::warn!("A deleted album is still listed on this device: {err}");
                }
                if !studio.album_songs_deleted(player, &core, &gone).await {
                    return;
                }
            }
            let still_there = looks && found.is_some();
            albums.write().answer(&album_id, found.filter(|_| !over));
            studio.show_notice(if over {
                album_deletion_words(t, &album_name, gone.len(), songs)
            } else {
                deletion_failure_words(t, &album_name, &deletion_error(t, &err), still_there)
            });
        });
    }

    /// Takes deleted songs out of the queue and the lists. Their copies leave room for downloads
    /// that wait for it. Tells whether the listener is still the same one.
    async fn album_songs_deleted(
        &mut self,
        player: PlayerContext,
        core: &Arc<SoulbeetCore>,
        song_ids: &[String],
    ) -> bool {
        for id in song_ids {
            player.song_is_gone(id);
            player.remove_track_from_queue(id);
        }
        self.push_mini_snapshot(player);
        self.refresh_cache_and_playlists().await;
        if !self.is_current_core(core) {
            return false;
        }
        self.bump_library();
        self.refresh_pinned_downloads(core.clone(), None);
        true
    }

    pub fn refresh_mix(&mut self, slug: String) {
        let mut refreshing = self.collections.refreshing_mix;
        let Some(core) = self.core.peek().clone().filter(|_| refreshing.peek().is_none()) else {
            return;
        };
        refreshing.set(Some(slug.clone()));
        let mut studio = *self;
        spawn_studio_task(refreshing, async move {
            let mut done = core.refresh_contextual_mix(&slug).await;
            if done.is_ok() {
                // The songs of a mix that is stored as a playlist come only with a sync.
                done = studio.sync_changed_songs(Some(core.clone())).await;
            }
            if !studio.is_current_core(&core) {
                return;
            }
            let t = studio.settings_translator();
            match done {
                Ok(()) => {
                    studio.spawn_refresh_contextual_mixes();
                    studio.show_notice(t.mix_detail_refreshed_toast());
                }
                Err(err) => {
                    tracing::warn!("Mix refresh failed: {err}");
                    studio.show_notice(t.mix_detail_refresh_failed_toast(discard_error(t, &err)));
                }
            }
            refreshing.set(None);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offline_copy_counts_what_is_saved_and_what_is_left() {
        use OfflineWork::{Failed, Loading, Waiting};
        let copy = |work| OfflineCopy::new(true, 3, 12, work);
        assert_eq!(copy(None), OfflineCopy::Waiting);
        assert_eq!(copy(Some(Waiting)), OfflineCopy::Waiting);
        assert_eq!(copy(Some(Failed)), OfflineCopy::Incomplete { done: 3, total: 12 });
        assert_eq!(copy(Some(Loading { left: 4 })), OfflineCopy::Loading { done: 8, total: 12 });
        // Everything has arrived, the list of songs is read again in a moment.
        assert_eq!(copy(Some(Loading { left: 0 })), OfflineCopy::Loading { done: 12, total: 12 });
        assert_eq!(OfflineCopy::new(true, 12, 12, Some(Failed)), OfflineCopy::Complete);
        assert_eq!(OfflineCopy::new(false, 12, 12, None), OfflineCopy::None);
        assert_eq!(OfflineCopy::new(false, 3, 12, Some(Loading { left: 1 })), OfflineCopy::None);
        // Nothing of nothing is no copy.
        assert_eq!(OfflineCopy::new(true, 0, 0, None), OfflineCopy::Waiting);
    }

    #[test]
    fn a_copy_with_a_song_that_failed_is_incomplete_until_every_song_is_here() {
        let pending = |missing: usize, incomplete| {
            let missing = vec!["song".to_string(); missing];
            OfflineWork::at_rest(&Ok(PendingPin { due: missing.clone(), missing, incomplete }))
        };
        assert_eq!(pending(2, true), Some(OfflineWork::Failed));
        assert_eq!(pending(2, false), Some(OfflineWork::Waiting));
        assert_eq!(pending(0, true), None);
        assert_eq!(OfflineWork::at_rest(&Err(CoreError::AudioStorageFull)), Some(OfflineWork::Failed));
    }

    #[test]
    fn songs_that_come_into_kept_music_later_are_missing_until_they_are_saved() {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::APP, || {
            let work = Collections {
                add_to_playlist: Signal::new(None),
                album_deletions: Signal::new(AlbumDeletions::default()),
                refreshing_mix: Signal::new(None),
                offline_work: Signal::new(Vec::new()),
                leaving: Signal::new(Vec::new()),
            };
            let mix = PinTarget::Playlist("mix".into());
            work.set_offline_work(&mix, Some(OfflineWork::Loading { left: 0 }));
            assert_eq!(work.offline_copy(std::slice::from_ref(&mix), 12, 12), OfflineCopy::Complete);
            work.forget_finished_work(&mix);
            assert_eq!(work.offline_copy(std::slice::from_ref(&mix), 12, 13), OfflineCopy::Waiting);

            let running = OfflineWork::Loading { left: 1 };
            work.set_offline_work(&mix, Some(running));
            work.forget_finished_work(&mix);
            assert_eq!(
                work.offline_copy(std::slice::from_ref(&mix), 12, 13),
                OfflineCopy::Loading { done: 12, total: 13 }
            );
        });
    }
}
