//! What the listener decides about a song: Drop, Keep, the heart and Remove.

use client_core::db::upsert_discovery_track;
use client_core::error::CoreResult;
use client_core::models::OutboxMutation;
use client_core::SoulbeetCore;
use dioxus::prelude::*;
use ui::{
    song_ids, DecisionSong, PendingDropItem, PlayerContext, PlayerTrack, Removal, SongDecision,
};

use super::silent_sync::sync_silently;
use super::{discard_error, spawn_studio_task, DesktopStudio};

impl DesktopStudio {
    /// Every button, key and menu entry that decides about a song ends here.
    pub fn decide(&mut self, player: PlayerContext, track: PlayerTrack, decision: SongDecision) {
        if self.says_device_is_away(player, &track) {
            return;
        }
        match decision {
            SongDecision::Drop if track.is_discovery => self.drop_pick(player, track),
            SongDecision::Drop | SongDecision::Remove => self.ask_to_remove(track),
            SongDecision::Keep => self.keep_pick(player, track, false),
            SongDecision::FavoriteAndKeep => self.keep_pick(player, track, true),
            SongDecision::Favorite(true) if track.is_discovery => {
                self.keep_pick(player, track, true)
            }
            SongDecision::Favorite(on) => self.star_track(player, track, on),
            SongDecision::Radio => self.start_local_radio(player, track),
        }
    }

    /// Keeps a Discovery song, `favorite` also as a favorite. Without a connection the decision
    /// waits on this computer and counts all the same.
    fn keep_pick(&mut self, player: PlayerContext, track: PlayerTrack, favorite: bool) {
        let item = PendingDropItem::from(&track);
        if self.pending_drops.peek().waits(&item) && !self.undo.undo(&item.undo_key()) {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let decision = if favorite {
            SongDecision::FavoriteAndKeep
        } else {
            SongDecision::Keep
        };
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        if !self.decisions.begin(&ids, decision) {
            return;
        }
        let mut studio = *self;
        spawn_studio_task(self.core, async move {
            let song_id = track.id.clone();
            let discovery_track_id = track.discovery_track_id.clone();
            let saved = core
                .enqueue_mutation(if favorite {
                    OutboxMutation::Star {
                        song_id,
                        starred: true,
                        discovery_track_id,
                    }
                } else {
                    OutboxMutation::Keep {
                        song_id,
                        discovery_track_id,
                        target_folder_id: None,
                    }
                })
                .await;
            if !studio.is_current_core(&core) {
                return;
            }
            let t = studio.settings_translator();
            let seq = match saved {
                Ok(seq) => seq,
                Err(err) => {
                    studio.decisions.end_refused(&ids);
                    let reason = discard_error(t, &err);
                    studio.notices.show(t.player_keep_failed(&track.title, &reason));
                    return;
                }
            };
            studio.show_kept(player, &track, favorite);
            studio.decisions.end_kept(&ids);
            studio.decisions.say(if favorite { t.player_favorited() } else { t.player_kept() });
            studio.finish_curation(&core).await;
            // A refused heart is told with the others, see `show_refused_changes`.
            if favorite || !was_refused(&core, seq).await {
                return;
            }
            if let Err(err) = wait_again(&core, &track).await {
                tracing::warn!("a refused song still counts as kept until the next sync: {err}");
            }
            if !studio.is_current_core(&core) {
                return;
            }
            studio.give_back(player, &track);
            studio.bump_library();
            let reason = t.errors_try_again();
            studio.notices.show(t.player_keep_failed(&track.title, reason));
            // The server may know more, for example that the song is gone.
            let config = studio.config.peek().clone();
            let current = || studio.is_current_core(&core);
            let mut shown = studio;
            let show = async { shown.bump_library() };
            let tell = studio.tell_lost_removals(&core);
            let (account, status) = (studio.bootstrap, studio.sync_status);
            sync_silently(&core, &config, account, status, current, show, tell).await;
        });
    }

    /// The song is a library song now, everywhere it is shown.
    fn show_kept(&mut self, player: PlayerContext, track: &PlayerTrack, favorite: bool) {
        let pick = track.discovery_track_id.as_deref();
        {
            let mut state = player.state_signal();
            let mut state = state.write();
            for id in song_ids(pick, &track.id) {
                state.apply_curation_update(&id, favorite.then_some(true), None, true);
            }
            state.finalize_promoted_discovery(&track.id, pick);
        }
        self.change_inspected(track, |shown| {
            shown.is_discovery = false;
            shown.discovery_track_id = None;
            shown.days_remaining = None;
            shown.starred |= favorite;
        });
        self.push_mini_snapshot(player);
    }

    /// The server refused to keep the song, so it waits for its decision again.
    pub(super) fn give_back(&mut self, player: PlayerContext, track: &PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        {
            let mut state = player.state_signal();
            let mut state = state.write();
            state.apply_curation_update(&track.id, Some(track.starred), None, false);
            state.restore_discovery_state(
                &track.id,
                track.discovery_track_id.as_deref(),
                track.days_remaining,
            );
        }
        self.change_inspected(track, |shown| *shown = track.clone());
        self.push_mini_snapshot(player);
        self.decisions.end_refused(&ids);
    }

    fn change_inspected(&mut self, track: &PlayerTrack, change: impl FnOnce(&mut PlayerTrack)) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        let mut inspected = self.inspected_track.write();
        if let Some(shown) = inspected.as_mut().filter(|t| DecisionSong::from(&**t).is(&ids)) {
            change(shown);
        }
    }

    /// A Discovery song leaves at once and can be brought back for five seconds.
    fn drop_pick(&mut self, player: PlayerContext, track: PlayerTrack) {
        let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
        // A second press must not cut short the time to undo the first.
        if !self.pending_drops.peek().waits(&PendingDropItem::from(&track))
            && self.decisions.begin(&ids, SongDecision::Drop)
        {
            self.remove_with_undo(player, track, Removal::Drop);
        }
    }

    /// For a library song the delete guard asks first, and allows nothing while it still loads.
    fn ask_to_remove(&mut self, track: PlayerTrack) {
        if track.id.is_empty() || self.pending_drops.peek().waits(&PendingDropItem::from(&track)) {
            return;
        }
        self.guard_modal_track.set(Some(track.clone()));
        self.audit_delete_guard(track.id);
    }
}

/// The server refused the change for good. Without an answer it is still on its way.
async fn was_refused(core: &SoulbeetCore, seq: i64) -> bool {
    let refused = core.dead_letter_outbox().await;
    refused.is_ok_and(|rows| rows.iter().any(|row| row.seq == seq))
}

/// This computer counts the song as kept since the decision was saved. Now it is a new song again,
/// also where the lists are read from.
async fn wait_again(core: &SoulbeetCore, track: &PlayerTrack) -> CoreResult<()> {
    let ids = song_ids(track.discovery_track_id.as_deref(), &track.id);
    for mut pick in core.list_discovery_triage(false).await? {
        if ids.contains(&pick.id) || pick.song_id.as_ref().is_some_and(|id| ids.contains(id)) {
            pick.status = "pending".into();
            upsert_discovery_track(core.pool(), &pick, false).await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use client_core::models::{
        CachePolicy, ClientConfig, DevicePlatform, LocalDiscoveryTrack, SoulbeetAuth,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;
    use crate::desktop_state::load_pending_discovery_tracks;

    async fn server_that_refuses() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 4096]).await;
                let reply = "HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        base
    }

    #[tokio::test]
    async fn a_refused_song_is_a_new_song_again_in_every_list() {
        let dir = tempfile::tempdir().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(server_that_refuses().await),
            soulbeet_auth: Some(SoulbeetAuth::Bearer("token".into())),
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        })
        .await
        .unwrap();
        sqlx::query("INSERT INTO tracks (id, title, artist_name, album_name, is_discovery, updated_at) VALUES ('s1', 'Paper Lanterns', 'Static Harbor', '', 1, 1)")
            .execute(core.pool())
            .await
            .unwrap();
        let pick = LocalDiscoveryTrack {
            id: "pick-1".into(),
            song_id: Some("s1".into()),
            artist: "Static Harbor".into(),
            title: "Paper Lanterns".into(),
            album: None,
            folder_path: None,
            profile_slug: Some("Balanced".into()),
            mix_slug: None,
            status: "pending".into(),
            created_at: None,
            expires_at: None,
            reason_json: None,
            exclude_from_core_taste: false,
            updated_at: 1,
        };
        upsert_discovery_track(core.pool(), &pick, false).await.unwrap();
        let waiting = || async {
            let songs = load_pending_discovery_tracks(&core, false).await;
            songs.into_iter().map(|(song, _)| song).collect::<Vec<_>>()
        };
        let song = waiting().await.remove(0);
        assert!(song.is_discovery && !song.starred);

        let keep = OutboxMutation::Keep {
            song_id: "s1".into(),
            discovery_track_id: Some("pick-1".into()),
            target_folder_id: None,
        };
        let seq = core.enqueue_mutation(keep).await.unwrap();
        assert!(waiting().await.is_empty());
        core.drain_outbox().await.unwrap();
        assert!(was_refused(&core, seq).await);
        assert!(waiting().await.is_empty(), "the refusal alone changes nothing here");
        wait_again(&core, &song).await.unwrap();
        assert_eq!(waiting().await, std::slice::from_ref(&song));
        sqlx::query("DELETE FROM mutation_outbox").execute(core.pool()).await.unwrap();

        let favorite = OutboxMutation::Star {
            song_id: "s1".into(),
            starred: true,
            discovery_track_id: Some("pick-1".into()),
        };
        core.enqueue_mutation(favorite).await.unwrap();
        assert!(waiting().await.is_empty());
        core.drain_outbox().await.unwrap();
        assert_eq!(waiting().await, [song], "its heart went back with it");
    }
}
