//! A member gets a view of one local player. Only the owner's devices join the room.

use std::time::{Duration, Instant};

use shared::member_remote::{MemberAction, MemberCommand, MemberPlayer};
use sqlx::SqlitePool;
use uuid::Uuid;

use super::{
    cap_chars, ConnectEnvelope, ConnectHub, ConnectServerEvent, DeviceEntry, PlaybackSnapshot,
    UserConnectRoom, UserId, MAX_QUEUE_ITEM_FIELD_CHARS,
};
use crate::models::member_remote::{lookup, SharedGrant};

// Allow one missed heartbeat (up to 30 seconds apart) without waiting for room cleanup.
const RECENT_SECS: i64 = 65;
const COMMAND_LIFETIME: Duration = Duration::from_secs(2);

pub(super) struct MemberSession {
    id: Uuid,
    volume: bool,
    reported: Instant,
    transport_sent: Option<Instant>,
}

#[derive(Clone, Debug)]
pub(crate) struct MemberIntent {
    conn_id: u64,
    member_id: String,
    grant_id: String,
    session: Uuid,
    action: MemberAction,
    queued: Instant,
}

impl MemberIntent {
    pub(crate) fn for_connection(&self, conn_id: u64) -> bool {
        self.conn_id == conn_id && self.queued.elapsed() <= COMMAND_LIFETIME
    }
}

impl DeviceEntry {
    pub(super) fn recently_seen(&self, now: i64) -> bool {
        now.saturating_sub(self.device.last_seen_unix) <= RECENT_SECS
    }

    pub(super) fn record_member_session(
        &mut self,
        snapshot: &PlaybackSnapshot,
        volume: Option<bool>,
        settled_move: bool,
    ) {
        let before = self.member_session.take();
        let Some(volume) = volume else { return };
        let Some(song) = snapshot.song_id.as_deref().filter(|s| !s.trim().is_empty()) else {
            return;
        };
        if snapshot.is_unanswered()
            || snapshot.moved_away
            || self.awaiting_pause_ack
            || (snapshot.duration_ms > 0 && snapshot.position_ms >= snapshot.duration_ms)
            || snapshot
                .queue_song_ids
                .get(snapshot.queue_index)
                .is_some_and(|id| id != song)
        {
            return;
        }
        let previous = self.device.snapshot.as_ref().filter(|old| {
            old.song_id == snapshot.song_id && old.true_queue_index() == snapshot.true_queue_index()
        });
        // A tab can become active by default just by registering with an old paused queue.
        let continues = previous.is_some() && (before.is_some() || settled_move);
        if !snapshot.is_playing && (!self.device.is_active || !continues) {
            return;
        }
        let same_play = previous.is_some_and(|old| {
            old.is_playing == snapshot.is_playing
                && old.position_ms <= snapshot.position_ms
                && old.active_play.as_ref().map(|p| &p.play_id)
                    == snapshot.active_play.as_ref().map(|p| &p.play_id)
        });
        let (id, transport_sent) = match before {
            Some(s) if same_play && s.volume == volume => (s.id, s.transport_sent),
            _ => (Uuid::new_v4(), None),
        };
        self.member_session = Some(MemberSession {
            id,
            volume,
            reported: Instant::now(),
            transport_sent,
        });
    }
}

struct Player<'a> {
    entry: &'a DeviceEntry,
    session: &'a MemberSession,
    snapshot: &'a PlaybackSnapshot,
    position_ms: u64,
}

impl UserConnectRoom {
    fn player(&self, device_id: &str) -> Option<Player<'_>> {
        let entry = self.devices.get(device_id)?;
        let session = entry.member_session.as_ref()?;
        let snapshot = entry.device.snapshot.as_ref()?;
        if self.active_device_id.as_deref() != Some(device_id)
            || !entry.recently_seen(ConnectHub::now_unix())
            || session
                .transport_sent
                .is_some_and(|sent| sent.elapsed() < COMMAND_LIFETIME)
            || self.open_moves.iter().any(|m| m.device_id == device_id)
            || entry.awaiting_pause_ack
            || snapshot.is_unanswered()
            || snapshot.moved_away
        {
            return None;
        }
        // Use server time since receipt. The two listeners' clocks can differ.
        let mut position_ms = snapshot.position_ms;
        if snapshot.is_playing {
            position_ms = position_ms.saturating_add(session.reported.elapsed().as_millis() as u64);
        }
        if snapshot.duration_ms > 0 && position_ms >= snapshot.duration_ms {
            return None;
        }
        Some(Player {
            entry,
            session,
            snapshot,
            position_ms,
        })
    }
}

impl Player<'_> {
    fn accepts(&self, session: Uuid, action: &MemberAction) -> bool {
        self.session.id == session
            && action.allowed(
                self.snapshot.is_playing,
                self.snapshot.duration_ms,
                self.session.volume,
            )
    }

    fn view(&self, grant: SharedGrant) -> MemberPlayer {
        let text = |s: &Option<String>| {
            cap_chars(s.clone().unwrap_or_default(), MAX_QUEUE_ITEM_FIELD_CHARS)
        };
        let song = self.snapshot;
        let volume = if song.muted { 0.0 } else { song.volume };
        MemberPlayer {
            grant_id: grant.grant_id,
            session: self.session.id.to_string(),
            owner: grant.owner,
            device_name: self.entry.device.name.clone(),
            title: text(&song.title),
            artist: text(&song.artist),
            playing: song.is_playing,
            position_ms: self.position_ms,
            duration_ms: song.duration_ms,
            volume: (song.is_playing && self.session.volume).then_some(volume),
        }
    }
}

impl ConnectHub {
    pub(crate) async fn member_device(&self, owner: &UserId, device_id: &str) -> Option<String> {
        let rooms = self.rooms.read().await;
        let entry = rooms.get(owner)?.devices.get(device_id)?;
        entry
            .recently_seen(Self::now_unix())
            .then(|| entry.device.name.clone())
    }

    pub(crate) async fn member_players(
        &self,
        db: &SqlitePool,
        member: &str,
        grants: Vec<SharedGrant>,
    ) -> Result<Vec<MemberPlayer>, String> {
        let mut players: Vec<_> = {
            let rooms = self.rooms.read().await;
            grants
                .into_iter()
                .filter_map(|grant| {
                    let room = rooms.get(&UserId::new(&grant.owner_id))?;
                    Some(room.player(&grant.device_id)?.view(grant))
                })
                .collect()
        };
        // A revoke can race the first query. Recheck after copying the song without
        // holding the room lock across I/O. Re-granting always creates a new ID.
        if !players.is_empty() {
            let current: std::collections::HashSet<_> =
                crate::models::member_remote::shared_with(db, member)
                    .await?
                    .into_iter()
                    .map(|grant| grant.grant_id)
                    .collect();
            players.retain(|player| current.contains(&player.grant_id));
        }
        Ok(players)
    }

    pub(crate) async fn control_member(
        &self,
        grant: &SharedGrant,
        session: &str,
        action: MemberAction,
    ) -> bool {
        let Ok(session) = Uuid::parse_str(session) else {
            return false;
        };
        let rooms = self.rooms.read().await;
        let Some(room) = rooms.get(&UserId::new(&grant.owner_id)) else {
            return false;
        };
        let Some(player) = room.player(&grant.device_id) else {
            return false;
        };
        if !player.accepts(session, &action) {
            return false;
        }
        room.sender
            .send(ConnectEnvelope::Member(MemberIntent {
                conn_id: player.entry.conn_id,
                member_id: grant.member_id.clone(),
                grant_id: grant.grant_id.clone(),
                session,
                action,
                queued: Instant::now(),
            }))
            .is_ok()
    }

    /// Recheck the grant and the playback occurrence just before delivery, including after lag.
    pub(crate) async fn member_event(
        &self,
        db: &SqlitePool,
        owner: &UserId,
        device_id: &str,
        conn_id: u64,
        intent: MemberIntent,
    ) -> Option<ConnectServerEvent> {
        let grant = lookup(db, &intent.member_id, &intent.grant_id)
            .await
            .ok()??;
        if grant.owner_id != owner.as_str() || grant.device_id != device_id {
            return None;
        }
        let mut rooms = self.rooms.write().await;
        let room = rooms.get_mut(owner)?;
        let player = room.player(device_id)?;
        if !intent.for_connection(conn_id)
            || player.entry.conn_id != conn_id
            || !player.accepts(intent.session, &intent.action)
        {
            return None;
        }
        let command = MemberCommand {
            song_id: player.snapshot.song_id.clone()?,
            queue_index: player.snapshot.true_queue_index() as u64,
            playing: player.snapshot.is_playing,
            // Seeking a paused player to EOF can advance it to the next song.
            action: match intent.action {
                MemberAction::Seek { position_ms } if !player.snapshot.is_playing => {
                    MemberAction::Seek {
                        position_ms: position_ms.min(player.snapshot.duration_ms.saturating_sub(1)),
                    }
                }
                action => action,
            },
        };
        // Invalidate queued duplicates and wait for the player's answer before offering it again.
        if matches!(
            command.action,
            MemberAction::Play | MemberAction::Pause | MemberAction::Next | MemberAction::Previous
        ) {
            let session = room.devices.get_mut(device_id)?.member_session.as_mut()?;
            session.id = Uuid::new_v4();
            session.transport_sent = Some(Instant::now());
        }
        Some(ConnectServerEvent::MemberCommand { command })
    }
}

#[cfg(test)]
mod tests;
