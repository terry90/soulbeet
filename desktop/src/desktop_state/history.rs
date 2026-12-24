use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use client_core::{ActiveDiscoveryPlay, DiscoveryHistory, DiscoveryPlay, SoulbeetCore};
use dioxus::prelude::*;
use ui::{PlayerContext, PlayerTrack};
use uuid::Uuid;

use super::{AccountTasks, DesktopStudio, LocalDiscoveryTrack, OutboxMutation, StateDomain};

pub(super) fn history_only(
    domain: StateDomain,
    previous: u64,
    revision: u64,
    resource_id: Option<&str>,
) -> bool {
    domain == StateDomain::Settings
        && previous.checked_add(1) == Some(revision)
        && resource_id == Some("scrobble_discovery_previews")
}

#[derive(Default)]
pub(super) struct ScrobbleTracker {
    play: Option<ActiveDiscoveryPlay>,
    load_gen: u64,
    lookup_id: u64,
    restored: bool,
    announced: bool,
    duration_secs: f64,
    last_tick: Option<Instant>,
    elapsed: Duration,
}

enum Report {
    Library(OutboxMutation),
    Preview(DiscoveryPlay),
}

impl ScrobbleTracker {
    pub(super) fn prepare(
        &mut self,
        track: &PlayerTrack,
        load_gen: u64,
        restored: bool,
        checkpoint: Option<ActiveDiscoveryPlay>,
    ) {
        let checkpoint = checkpoint.filter(|p| p.matches_song(Some(&track.id)));
        *self = Self {
            load_gen,
            lookup_id: self.lookup_id.wrapping_add(1),
            restored,
            duration_secs: track.duration_secs.map(f64::from).unwrap_or_default(),
            ..Self::default()
        };
        if track.id.trim().is_empty() {
            return;
        }
        let mut play = checkpoint.unwrap_or_else(|| ActiveDiscoveryPlay {
            play_id: String::new(),
            song_id: track.id.clone(),
            discovery_track_id: None,
            started_at_ms: 0,
            expected_server: String::new(),
            expected_user_id: String::new(),
            generation: None,
            is_preview: None,
            listened_ms: 0,
            submitted: false,
        });
        if play.is_preview == Some(false) && !play.submitted {
            play.is_preview = None;
        }
        if track.is_discovery {
            play.is_preview = Some(true);
            play.discovery_track_id = play
                .discovery_track_id
                .or_else(|| track.discovery_track_id.clone());
        }
        self.elapsed = Duration::from_millis(play.listened_ms);
        self.play = Some(play);
    }

    pub(super) fn active_for(&self, song: Option<&str>) -> Option<ActiveDiscoveryPlay> {
        self.play.as_ref().filter(|p| p.matches_song(song)).cloned()
    }

    fn classify(&mut self, preview: bool, row_id: Option<String>) {
        if let Some(play) = &mut self.play {
            if play.submitted || play.is_preview == Some(true) && !preview {
                return;
            }
            play.is_preview = Some(preview);
            if preview && play.discovery_track_id.is_none() {
                play.discovery_track_id = row_id;
            }
        }
    }

    fn revoke(&mut self) {
        if let Some(p) = self.play.as_mut().filter(|p| !p.submitted) {
            p.generation = None;
        }
    }

    fn authorized(play: &ActiveDiscoveryPlay, policy: &DiscoveryHistory) -> bool {
        policy.enabled
            && play.generation == Some(policy.generation)
            && play.expected_user_id == policy.user_id
            && play.expected_server == policy.server
    }

    fn can_count(&self, policy: Option<&DiscoveryHistory>) -> Option<bool> {
        let play = self
            .play
            .as_ref()
            .filter(|p| p.is_preview == Some(true) && !p.play_id.is_empty())?;
        Some(
            play.submitted
                || ((self.duration_secs == 0.0 || self.duration_secs >= 30.0)
                    && policy.is_some_and(|p| Self::authorized(play, p))),
        )
    }

    fn scrobble_threshold_secs(duration: f64) -> Option<f64> {
        (duration.is_finite() && duration >= 30.0).then(|| (duration * 0.5).clamp(30.0, 240.0))
    }

    fn tick(
        &mut self,
        now: Instant,
        playing: bool,
        duration_secs: f64,
        policy: Option<&DiscoveryHistory>,
    ) -> Option<Report> {
        let play = self.play.as_mut()?;
        if play.submitted || (!playing && self.last_tick.is_none()) {
            return None;
        }
        if duration_secs.is_finite() && duration_secs > 0.0 {
            self.duration_secs = duration_secs;
        }
        // Only a playing event begins a new occurrence. A seek never earns listening time.
        if play.play_id.is_empty() {
            play.play_id = Uuid::new_v4().to_string();
            play.started_at_ms = Utc::now().timestamp_millis();
            if let Some(policy) = policy {
                play.expected_server.clone_from(&policy.server);
                play.expected_user_id.clone_from(&policy.user_id);
                if policy.enabled && !self.restored {
                    play.generation = Some(policy.generation);
                }
            }
        }
        if let Some(previous) = self.last_tick.take() {
            let delta = now.saturating_duration_since(previous);
            if delta <= Duration::from_secs(5) {
                self.elapsed = self.elapsed.saturating_add(delta);
                play.listened_ms = self.elapsed.as_millis().min(u64::MAX as u128) as u64;
            }
        }
        self.last_tick = playing.then_some(now);
        let preview = play.is_preview?;
        let qualified = Self::scrobble_threshold_secs(self.duration_secs)
            .is_some_and(|threshold| self.elapsed.as_secs_f64() >= threshold);
        if !qualified {
            if !playing || preview || self.announced {
                return None;
            }
            self.announced = true;
        }
        let report = if preview {
            let policy = policy.filter(|p| Self::authorized(play, p))?;
            Report::Preview(DiscoveryPlay {
                play_id: play.play_id.clone(),
                song_id: play.song_id.clone(),
                discovery_track_id: play.discovery_track_id.clone(),
                started_at_ms: play.started_at_ms,
                generation: policy.generation,
                expected_server: policy.server.clone(),
                expected_user_id: policy.user_id.clone(),
                expected_session_id: policy.session_id.clone(),
            })
        } else {
            Report::Library(OutboxMutation::Scrobble {
                song_id: play.song_id.clone(),
                submission: qualified,
                played_at_unix: play.started_at_ms / 1000,
            })
        };
        play.submitted = qualified;
        Some(report)
    }
}

impl DesktopStudio {
    pub(super) fn reset_discovery_history(&mut self) {
        self.history_saving.set(false);
        self.history_fetch_failed.set(false);
        self.history_loaded.set(false);
        self.discovery_history.set(None);
        self.preview_can_count.set(None);
        self.scrobbler.set(ScrobbleTracker::default());
    }

    pub(super) fn adopt_history(&mut self, core: &Arc<SoulbeetCore>) {
        if self.is_current_core(core) && !*self.history_saving.peek() {
            let policy = core.discovery_history_sync();
            let can_count = self.scrobbler.peek().can_count(policy.as_ref());
            self.preview_can_count.set(can_count);
            self.discovery_history.set(policy);
            self.history_loaded.set(true);
        }
    }

    pub fn refresh_discovery_history(&self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if *self.history_saving.peek() || core.is_offline_only() || !self.has_soulbeet_server_peek()
        {
            return;
        }
        let mut studio = *self;
        studio.history_fetch_failed.set(false);
        AccountTasks::run(self.account_tasks, async move {
            let failed = core.refresh_discovery_history().await.is_err();
            if !*studio.history_saving.peek() {
                studio.history_fetch_failed.set(failed);
                studio.adopt_history(&core);
            }
        });
    }

    pub fn set_discovery_history(&self, enabled: bool) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let Some(expected) = self.discovery_history.peek().clone() else {
            return;
        };
        if *self.history_saving.peek() || enabled == expected.enabled || core.is_offline_only() {
            return;
        }
        let mut studio = *self;
        studio.history_saving.set(true);
        if !enabled {
            studio.scrobbler.write().revoke();
            let can_count = studio.scrobbler.peek().can_count(None);
            studio.preview_can_count.set(can_count);
        }
        AccountTasks::run(self.account_tasks, async move {
            if core.set_discovery_history(expected, enabled).await.is_err() {
                let failed = core.refresh_discovery_history().await.is_err();
                studio.history_fetch_failed.set(failed);
                studio.show_notice(studio.settings_translator().settings_history_save_failed());
            } else {
                studio.history_fetch_failed.set(false);
            }
            studio.history_saving.set(false);
            studio.adopt_history(&core);
        });
    }

    pub(super) fn resolve_play_origin(&self, player: PlayerContext) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let mut studio = *self;
        let (song_id, load_gen, lookup_id) = {
            let mut tracker = studio.scrobbler.write();
            let Some(play) = &tracker.play else { return };
            if play.submitted
                || (play.is_preview == Some(true) && play.discovery_track_id.is_some())
            {
                return;
            }
            let id = play.song_id.clone();
            tracker.lookup_id = tracker.lookup_id.wrapping_add(1);
            (id, tracker.load_gen, tracker.lookup_id)
        };
        AccountTasks::run(self.account_tasks, async move {
            let Ok(Some(preview)) = core.classify_discovery(&song_id).await else {
                return;
            };
            let row = if preview {
                sqlx::query_as::<_, LocalDiscoveryTrack>(
                    "SELECT * FROM discovery_tracks
                     WHERE song_id = ? AND LOWER(status) = 'pending'
                     ORDER BY updated_at DESC LIMIT 1",
                )
                .bind(&song_id)
                .fetch_optional(core.pool())
                .await
                .ok()
                .flatten()
            } else {
                None
            };
            let mut tracker = studio.scrobbler.write();
            if tracker.load_gen != load_gen
                || tracker.lookup_id != lookup_id
                || tracker.play.as_ref().is_none_or(|p| p.song_id != song_id)
            {
                return;
            }
            let newly_identified = preview
                && tracker
                    .play
                    .as_ref()
                    .is_some_and(|p| p.is_preview != Some(true));
            tracker.classify(preview, row.as_ref().map(|d| d.id.clone()));
            let playing = tracker.last_tick.is_some();
            drop(tracker);
            if studio.controlled_device_id.peek().is_some() {
                return;
            }
            if newly_identified
                && !studio.decisions.leaves_picks(std::slice::from_ref(&song_id))
                && !studio.pending_drops.peek().is_hidden(&song_id)
            {
                player.state_signal().write().restore_discovery_state(
                    &song_id,
                    row.as_ref().map(|d| d.id.as_str()),
                    row.as_ref()
                        .and_then(super::compute_discovery_days_remaining),
                    row.as_ref().is_some_and(|d| d.is_seasonal()),
                );
            }
            studio.tick_play(player, playing, 0.0);
        });
    }

    pub(super) fn playback_state(
        &mut self,
        player: PlayerContext,
        gen: u64,
        playing: bool,
        duration: f64,
    ) {
        if self.scrobbler.peek().load_gen == gen {
            self.tick_play(player, playing, duration);
        }
    }

    pub(super) fn playback_progress(
        &mut self,
        player: PlayerContext,
        playing: bool,
        duration: f64,
    ) {
        if self.scrobbler.peek().last_tick.is_some() {
            self.tick_play(player, playing, duration);
        }
    }

    pub(super) fn tick_play(&mut self, player: PlayerContext, playing: bool, duration: f64) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let (started, report, can_count) = {
            let policy = core.discovery_history_sync();
            let policy = policy.as_ref().filter(|_| !*self.history_saving.peek());
            let mut tracker = self.scrobbler.write();
            let started = playing && tracker.play.as_ref().is_some_and(|p| p.play_id.is_empty());
            let report = tracker.tick(Instant::now(), playing, duration, policy);
            (started, report, tracker.can_count(policy))
        };
        if *self.preview_can_count.peek() != can_count {
            self.preview_can_count.set(can_count);
        }
        let permanent = matches!(
            report,
            Some(
                Report::Preview(_)
                    | Report::Library(OutboxMutation::Scrobble {
                        submission: true,
                        ..
                    })
            )
        );
        if started || permanent {
            self.checkpoint_session(player, false);
        }
        let Some(report) = report else { return };
        let checkpoint =
            matches!(report, Report::Preview(_)).then(|| self.session_writes.peek().saved());
        let mut studio = *self;
        AccountTasks::run(self.account_tasks, async move {
            if let Some(save) = checkpoint {
                if !save.await {
                    return;
                }
            }
            match report {
                Report::Library(mutation) => {
                    let _ = core.enqueue_mutation(mutation).await;
                    if permanent && !core.is_offline_only() {
                        studio.send_outbox(&core).await;
                    }
                }
                Report::Preview(play) => {
                    if *studio.history_saving.peek() {
                        return;
                    }
                    if matches!(core.enqueue_discovery_play(play).await, Ok(true)) {
                        studio.drain_preview_history(core);
                    }
                }
            }
        });
    }

    pub(super) fn drain_preview_history(&self, core: Arc<SoulbeetCore>) {
        if core.is_offline_only() || *self.history_saving.peek() {
            return;
        }
        let mut studio = *self;
        let drain_id = self.history_drain_id.peek().wrapping_add(1);
        studio.history_drain_id.set(drain_id);
        AccountTasks::run(self.account_tasks, async move {
            while *studio.history_drain_id.peek() == drain_id
                && !core.is_offline_only()
                && !*studio.history_saving.peek()
            {
                let next_due = core.drain_discovery_plays().await;
                studio.adopt_history(&core);
                let Ok(Some(deadline)) = next_due else { break };
                let wait = deadline.saturating_sub(Utc::now().timestamp()).max(0);
                tokio::time::sleep(Duration::from_secs(wait as u64)).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::{
        build_connect_snapshot_from_state, core_snapshot_to_shared, shared_snapshot_to_core,
    };

    fn policy(generation: i64) -> DiscoveryHistory {
        DiscoveryHistory {
            server: "https://music.test".into(),
            user_id: "listener".into(),
            session_id: "local".into(),
            enabled: generation % 2 == 1,
            generation,
        }
    }

    fn track(preview: bool) -> PlayerTrack {
        PlayerTrack {
            id: "song".into(),
            duration_secs: Some(200),
            is_discovery: preview,
            discovery_track_id: preview.then(|| "row".into()),
            ..Default::default()
        }
    }

    fn play(
        start: Instant,
        tracker: &mut ScrobbleTracker,
        seconds: u64,
        consent: Option<&DiscoveryHistory>,
    ) -> Vec<Report> {
        (0..=seconds)
            .filter_map(|s| tracker.tick(start + Duration::from_secs(s), true, 0.0, consent))
            .collect()
    }

    #[test]
    fn only_a_single_history_revision_can_skip_library_sync() {
        let history = Some("scrobble_discovery_previews");
        assert!(history_only(StateDomain::Settings, 4, 5, history));
        assert!(!history_only(StateDomain::Settings, 4, 6, history));
        assert!(!history_only(StateDomain::Settings, 4, 5, None));
        assert!(!history_only(StateDomain::Curation, 4, 5, history));
    }

    #[test]
    fn scrobble_tracker_enforces_opensubsonic_duration_and_monotonic_time() {
        let start = Instant::now();
        let mut tracker = ScrobbleTracker::default();
        assert_eq!(ScrobbleTracker::scrobble_threshold_secs(200.0), Some(100.0));
        assert_eq!(ScrobbleTracker::scrobble_threshold_secs(900.0), Some(240.0));
        assert_eq!(ScrobbleTracker::scrobble_threshold_secs(45.0), Some(30.0));
        assert_eq!(ScrobbleTracker::scrobble_threshold_secs(29.0), None);
        tracker.prepare(&track(false), 1, false, None);
        tracker.classify(false, None);
        assert!(tracker.tick(start, false, 200.0, None).is_none());
        assert!(tracker.active_for(Some("song")).is_none());
        let reports = play(start, &mut tracker, 40, None);
        assert!(matches!(
            reports.as_slice(),
            [Report::Library(OutboxMutation::Scrobble {
                submission: false,
                ..
            })]
        ));
        assert!(tracker
            .tick(start + Duration::from_secs(40), false, 0.0, None)
            .is_none());
        assert!(play(start + Duration::from_secs(340), &mut tracker, 59, None).is_empty());
        assert!(matches!(
            tracker.tick(start + Duration::from_secs(400), false, 0.0, None),
            Some(Report::Library(OutboxMutation::Scrobble {
                submission: true,
                ..
            }))
        ));
        assert!(play(start + Duration::from_secs(500), &mut tracker, 140, None).is_empty());
    }

    #[test]
    fn discovery_previews_require_consent_at_start_and_at_submission() {
        let mut tracker = ScrobbleTracker::default();
        let start = Instant::now();
        let on = policy(1);
        let mut other = on.clone();
        other.user_id = "other".into();
        let mut other_server = on.clone();
        other_server.server = "https://other.test".into();
        for (initial, latest) in [
            (None, Some(&on)),
            (Some(&policy(0)), Some(&on)),
            (Some(&on), Some(&policy(2))),
            (Some(&on), Some(&policy(3))),
            (Some(&on), Some(&other)),
            (Some(&on), Some(&other_server)),
            (Some(&on), None),
        ] {
            tracker.prepare(&track(true), 1, false, None);
            assert!(play(start, &mut tracker, 50, initial).is_empty());
            assert!(play(start + Duration::from_secs(50), &mut tracker, 200, latest).is_empty());
        }
        tracker.prepare(&track(true), 1, true, None);
        assert!(play(start, &mut tracker, 250, Some(&on)).is_empty());
        tracker.prepare(&track(true), 1, false, None);
        assert!(play(start, &mut tracker, 99, Some(&on)).is_empty());
        tracker.revoke();
        assert!(play(
            start + Duration::from_secs(99),
            &mut tracker,
            151,
            Some(&on)
        )
        .is_empty());
    }

    #[test]
    fn late_preview_resolution_keep_and_handoff_preserve_one_occurrence() {
        let start = Instant::now();
        let mut tracker = ScrobbleTracker::default();
        let on = policy(1);
        tracker.prepare(&track(false), 1, false, None);
        assert!(play(start, &mut tracker, 60, Some(&on)).is_empty());
        tracker.classify(true, Some("seasonal".into()));
        tracker.classify(false, None);
        let mut wire = build_connect_snapshot_from_state(&ui::PlayerState::default(), 0.0, 0.0, 0);
        wire.song_id = Some("song".into());
        wire.active_play = tracker.active_for(Some("song"));
        let handoff = shared_snapshot_to_core(&core_snapshot_to_shared(&wire));
        assert_eq!(handoff.active_play, wire.active_play);
        let occurrence = handoff.active_play.unwrap();
        assert_eq!(occurrence.listened_ms, 60_000);
        assert_eq!(occurrence.is_preview, Some(true));
        tracker.prepare(&track(false), 2, true, Some(occurrence.clone()));
        let mut receiving = on.clone();
        receiving.session_id = "other-device".into();
        assert!(play(start, &mut tracker, 39, Some(&receiving)).is_empty());
        let Some(Report::Preview(report)) = tracker.tick(
            start + Duration::from_secs(40),
            false,
            0.0,
            Some(&receiving),
        ) else {
            panic!("expected exactly one permanent preview report");
        };
        assert_eq!(report.play_id, occurrence.play_id);
        assert_eq!(report.started_at_ms, occurrence.started_at_ms);
        assert_eq!(report.expected_session_id, receiving.session_id);
        assert_eq!(report.discovery_track_id.as_deref(), Some("seasonal"));
        let saved = tracker.active_for(Some("song"));
        tracker.prepare(&track(false), 3, true, saved);
        assert!(play(start, &mut tracker, 240, Some(&on)).is_empty());
        tracker.prepare(&track(false), 4, false, None);
        tracker.classify(false, None);
        assert_eq!(play(start, &mut tracker, 240, Some(&on)).len(), 2);
        assert_ne!(
            tracker.active_for(Some("song")).unwrap().play_id,
            occurrence.play_id
        );
    }

    #[test]
    fn short_and_unclassified_previews_never_announce() {
        let mut tracker = ScrobbleTracker::default();
        let on = policy(1);
        let start = Instant::now();
        let mut short = track(true);
        short.duration_secs = Some(29);
        tracker.prepare(&short, 1, false, None);
        assert!(play(start, &mut tracker, 60, Some(&on)).is_empty());
        assert_eq!(tracker.can_count(Some(&on)), Some(false));
        tracker.prepare(&track(false), 2, false, None);
        assert!(play(start, &mut tracker, 115, Some(&on)).is_empty());
        tracker.classify(true, None);
        assert!(matches!(
            tracker.tick(start + Duration::from_secs(116), true, 0.0, Some(&on)),
            Some(Report::Preview(_))
        ));
        assert!(play(
            start + Duration::from_secs(116),
            &mut tracker,
            120,
            Some(&on)
        )
        .is_empty());
    }
}
