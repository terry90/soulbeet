use super::*;
use crate::{
    core::connect::tests::sample_snapshot,
    db::test_db,
    models::member_remote::{access, grant, revoke, shared_with},
};
use shared::{client::DevicePlatform, device_move::MoveReceipt};
use tokio::sync::broadcast::Receiver;

const TV: &str = "device-1";

struct House {
    db: SqlitePool,
    hub: ConnectHub,
    owner: UserId,
    grant: SharedGrant,
    conn: u64,
    inbox: Receiver<ConnectEnvelope>,
}

impl House {
    async fn new() -> Self {
        let db = test_db::migrated().await;
        sqlx::query(
            "INSERT INTO users (id, username, password_hash) VALUES
            ('a', 'Alice', 'x'), ('b', 'Bob', 'x')",
        )
        .execute(&db)
        .await
        .unwrap();
        let rev = access(&db, "a").await.unwrap().revision;
        grant(&db, "a", &rev, TV, "Kitchen", "Bob").await.unwrap();
        let grant = shared_with(&db, "b").await.unwrap().pop().unwrap();
        let hub = ConnectHub::new();
        let owner = UserId::new("a");
        let (conn, _, _, inbox) = hub
            .register(&owner, TV.into(), "Kitchen".into(), DevicePlatform::Android)
            .await;
        Self {
            db,
            hub,
            owner,
            grant,
            conn,
            inbox,
        }
    }

    async fn reports(&self, snapshot: PlaybackSnapshot, volume: Option<bool>) {
        self.hub
            .update_state_conn(
                &self.owner,
                TV,
                self.conn,
                "Kitchen",
                DevicePlatform::Android,
                snapshot,
                volume,
            )
            .await;
    }

    async fn player(&self) -> Option<MemberPlayer> {
        self.hub
            .member_players(&self.db, "b", vec![self.grant.clone()])
            .await
            .unwrap()
            .pop()
    }

    async fn request(&mut self, session: &str, action: MemberAction) -> MemberIntent {
        assert!(self.hub.control_member(&self.grant, session, action).await);
        loop {
            if let ConnectEnvelope::Member(intent) = self.inbox.try_recv().unwrap() {
                return intent;
            }
        }
    }

    async fn deliver(&self, intent: MemberIntent) -> Option<ConnectServerEvent> {
        self.hub
            .member_event(&self.db, &self.owner, TV, self.conn, intent)
            .await
    }
}

#[tokio::test]
async fn only_the_owner_socket_receives_a_command_and_never_joins_the_other_room() {
    let mut house = House::new().await;
    let member = UserId::new("b");
    let (_, _, _, mut guest) = house
        .hub
        .register(
            &member,
            TV.into(),
            "Kitchen".into(),
            DevicePlatform::Android,
        )
        .await;
    let (other, _, _, _other_inbox) = house
        .hub
        .register(
            &house.owner,
            "phone".into(),
            "Kitchen".into(),
            DevicePlatform::Android,
        )
        .await;
    let mut snap = sample_snapshot("private-id", true);
    snap.queue_window_start = 700;
    snap.rating = Some(5);
    snap.starred = Some(true);
    snap.is_pending_discovery = true;
    house.reports(snap, Some(true)).await;
    let player = house.player().await.unwrap();
    let json = serde_json::to_value(&player).unwrap();
    assert_eq!(json.as_object().unwrap().len(), 10);
    assert_eq!(player.owner, "Alice");
    assert_eq!(player.title, "La Femme d'Argent");
    assert_eq!(player.volume, Some(0.85));
    for private in [
        TV,
        "song-2",
        "private-id",
        "Moon Safari",
        "al-1",
        "rating",
        "starred",
        "discovery",
    ] {
        assert!(!json.to_string().contains(private));
    }
    let intent = house.request(&player.session, MemberAction::Next).await;
    let simultaneous = house.request(&player.session, MemberAction::Next).await;
    assert!(!intent.for_connection(other));
    assert_eq!(
        house.deliver(intent).await,
        Some(ConnectServerEvent::MemberCommand {
            command: MemberCommand {
                song_id: "private-id".into(),
                queue_index: 700,
                playing: true,
                action: MemberAction::Next,
            }
        })
    );
    assert!(house.deliver(simultaneous).await.is_none());
    assert!(guest.try_recv().is_err());
    let mine = house.hub.devices_for(&member).await;
    assert_eq!(mine.len(), 1);
    assert!(mine[0].snapshot.is_none());
    assert_eq!(house.hub.devices_for(&house.owner).await.len(), 2);
}

#[tokio::test]
async fn opt_in_requires_confirmed_local_playback_and_does_not_restore_after_a_break() {
    let house = House::new().await;
    house.reports(sample_snapshot("a", false), Some(true)).await;
    assert!(
        house.player().await.is_none(),
        "old paused queue at startup"
    );
    house.reports(sample_snapshot("a", true), None).await;
    assert!(house.player().await.is_none(), "older player");
    let mut snap = sample_snapshot("a", true);
    snap.receipt = Some(MoveReceipt {
        move_id: "pending".into(),
        settled: false,
    });
    house.reports(snap.clone(), Some(true)).await;
    assert!(house.player().await.is_none());
    snap.receipt = None;
    house.reports(snap.clone(), Some(false)).await;
    let seen = house.player().await.unwrap();
    assert_eq!(seen.volume, None);
    assert!(
        !house
            .hub
            .control_member(
                &house.grant,
                &seen.session,
                MemberAction::Volume { volume: 0.1 }
            )
            .await
    );
    snap.position_ms += 300;
    house.reports(snap.clone(), Some(false)).await;
    assert_eq!(house.player().await.unwrap().session, seen.session);
    snap.is_playing = false;
    house.reports(snap.clone(), Some(true)).await;
    let paused = house.player().await.unwrap();
    assert!(!paused.playing);
    assert_eq!(paused.volume, None);
    assert_ne!(seen.session, paused.session);
    assert!(
        !house
            .hub
            .control_member(&house.grant, &paused.session, MemberAction::Next)
            .await
    );
    assert!(
        house
            .hub
            .control_member(&house.grant, &paused.session, MemberAction::Play)
            .await
    );
    {
        let mut rooms = house.hub.rooms.write().await;
        let entry = rooms
            .get_mut(&house.owner)
            .unwrap()
            .devices
            .get_mut(TV)
            .unwrap();
        entry.device.last_seen_unix -= RECENT_SECS + 1;
    }
    assert!(house.player().await.is_none());
    assert!(house.hub.member_device(&house.owner, TV).await.is_none());
    house
        .hub
        .heartbeat_conn(
            &house.owner,
            TV,
            house.conn,
            "Kitchen",
            DevicePlatform::Android,
        )
        .await;
    assert!(
        house.player().await.is_none(),
        "a heartbeat cannot restore stale playback"
    );
    snap.is_playing = true;
    snap.position_ms = snap.duration_ms;
    house.reports(snap, Some(true)).await;
    assert!(house.player().await.is_none(), "song ended");
}

#[tokio::test]
async fn pending_actions_expire_on_repeat_move_and_socket_takeover() {
    let mut house = House::new().await;
    let mut snap = sample_snapshot("a", true);
    snap.queue_song_ids = vec!["a".into(), "a".into()];
    house.reports(snap.clone(), Some(true)).await;
    let session = house.player().await.unwrap().session;
    let seek = MemberAction::Seek {
        position_ms: 10_000,
    };
    let stale = house.request(&session, seek).await;
    let mut late = stale.clone();
    late.queued -= COMMAND_LIFETIME + Duration::from_secs(1);
    assert!(house.deliver(late).await.is_none());
    snap.queue_index = 1;
    house.reports(snap.clone(), Some(true)).await;
    assert!(house.deliver(stale).await.is_none());
    assert!(!house.hub.control_member(&house.grant, &session, seek).await);
    let active = house.player().await.unwrap().session;
    let moving = house.request(&active, MemberAction::Pause).await;
    let (phone, _, _, _inbox) = house
        .hub
        .register(
            &house.owner,
            "phone".into(),
            "Phone".into(),
            DevicePlatform::Android,
        )
        .await;
    house
        .hub
        .transfer_to_conn(
            &house.owner,
            TV,
            house.conn,
            "Kitchen",
            DevicePlatform::Android,
            "phone",
            snap.clone(),
            Some("move".into()),
        )
        .await;
    assert!(house.deliver(moving).await.is_none());
    assert!(house.player().await.is_none());
    house.hub.unregister(&house.owner, "phone", phone).await;
    assert!(
        house.player().await.is_none(),
        "active fallback must not revive the TV"
    );
    house.reports(sample_snapshot("a", false), Some(true)).await;
    house.reports(snap.clone(), Some(true)).await;
    let session = house.player().await.unwrap().session;
    let old = house.request(&session, MemberAction::Next).await;
    let (conn, _, _, _inbox) = house
        .hub
        .register(
            &house.owner,
            TV.into(),
            "Kitchen".into(),
            DevicePlatform::Android,
        )
        .await;
    assert!(house.player().await.is_none());
    house.conn = conn;
    house.reports(snap, Some(true)).await;
    assert_ne!(session, house.player().await.unwrap().session);
    assert!(house.deliver(old).await.is_none());
}

#[tokio::test]
async fn revocation_also_cancels_an_accepted_command_even_after_regrant() {
    let mut house = House::new().await;
    house.reports(sample_snapshot("a", true), Some(true)).await;
    let session = house.player().await.unwrap().session;
    let intent = house.request(&session, MemberAction::Pause).await;
    let rev = access(&house.db, "a").await.unwrap().revision;
    let removed = revoke(&house.db, "a", &rev, &house.grant.grant_id)
        .await
        .unwrap();
    assert!(house.deliver(intent.clone()).await.is_none());
    grant(&house.db, "a", &removed.revision, TV, "Kitchen", "Bob")
        .await
        .unwrap();
    assert!(house.deliver(intent).await.is_none());
}

#[tokio::test]
async fn immediate_poll_after_a_skip_cannot_repeat_it_before_the_player_answers() {
    let mut house = House::new().await;
    house.reports(sample_snapshot("a", true), Some(true)).await;
    let session = house.player().await.unwrap().session;
    let skip = house.request(&session, MemberAction::Next).await;
    assert!(house.deliver(skip).await.is_some());
    if let Some(still_a) = house.player().await {
        assert!(
            !house
                .hub
                .control_member(&house.grant, &still_a.session, MemberAction::Next)
                .await,
            "a fresh poll offered a second skip of the same song"
        );
    }
    house.reports(sample_snapshot("a", true), Some(true)).await;
    assert!(
        house.player().await.is_none(),
        "progress on the old song is not an answer"
    );
    house.reports(sample_snapshot("b", false), None).await;
    assert!(
        house.player().await.is_none(),
        "loading must not expose old metadata"
    );
    house.reports(sample_snapshot("b", true), Some(true)).await;
    let next = house.player().await.unwrap();
    assert_ne!(session, next.session);
    let pause = house.request(&next.session, MemberAction::Pause).await;
    assert!(house.deliver(pause).await.is_some());
    assert!(house.player().await.is_none());
    house.reports(sample_snapshot("b", false), Some(true)).await;
    assert!(!house.player().await.unwrap().playing);
}

#[tokio::test]
async fn a_read_started_before_revocation_cannot_show_a_newer_song() {
    let house = House::new().await;
    house
        .reports(sample_snapshot("one", true), Some(true))
        .await;
    let pending = shared_with(&house.db, "b").await.unwrap();
    let access = access(&house.db, "a").await.unwrap();
    revoke(&house.db, "a", &access.revision, &house.grant.grant_id)
        .await
        .unwrap();
    let mut next = sample_snapshot("two", true);
    next.title = Some("After access ended".into());
    house.reports(next, Some(true)).await;
    assert!(house
        .hub
        .member_players(&house.db, "b", pending)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn paused_seek_at_the_end_stays_inside_the_song() {
    let mut house = House::new().await;
    house.reports(sample_snapshot("a", true), Some(true)).await;
    let paused = sample_snapshot("a", false);
    let end = paused.duration_ms;
    house.reports(paused, Some(true)).await;
    let session = house.player().await.unwrap().session;
    let seek = house
        .request(&session, MemberAction::Seek { position_ms: end })
        .await;
    let Some(ConnectServerEvent::MemberCommand { command }) = house.deliver(seek).await else {
        panic!("no seek delivered")
    };
    assert_eq!(
        command.action,
        MemberAction::Seek {
            position_ms: end - 1
        }
    );
}

#[tokio::test]
async fn a_stale_settled_receipt_cannot_offer_a_restored_paused_queue() {
    let house = House::new().await;
    let mut snap = sample_snapshot("unrelated", false);
    snap.receipt = Some(MoveReceipt {
        move_id: "older-move".into(),
        settled: true,
    });
    house.reports(snap, Some(true)).await;
    assert!(
        house.player().await.is_none(),
        "stale receipt must not offer a restored queue"
    );
}

#[tokio::test]
async fn a_settled_paused_move_only_offers_the_song_that_arrived() {
    let house = House::new().await;
    let (phone, _, _, _inbox) = house
        .hub
        .register(
            &house.owner,
            "phone".into(),
            "Phone".into(),
            DevicePlatform::Android,
        )
        .await;
    let mut snap = sample_snapshot("a", false);
    house
        .hub
        .transfer_to_conn(
            &house.owner,
            "phone",
            phone,
            "Phone",
            DevicePlatform::Android,
            TV,
            snap.clone(),
            Some("move".into()),
        )
        .await;
    assert!(house.player().await.is_none());
    let receipt = Some(MoveReceipt {
        move_id: "move".into(),
        settled: true,
    });
    snap.receipt = receipt.clone();
    house.reports(snap, Some(true)).await;
    assert!(!house.player().await.unwrap().playing);
    let mut next = sample_snapshot("other", false);
    next.receipt = receipt;
    house.reports(next, Some(true)).await;
    assert!(house.player().await.is_none());
}
