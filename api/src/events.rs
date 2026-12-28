use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, PoisonError};

use shared::download::DownloadEvent;
use shared::events::{CurationPatch, DomainRevisions, StateDomain};
use shared::navidrome::DiscoveryProgress;

use crate::auth::UserId;
use crate::globals::{send_user_event, send_user_event_now, USER_CHANNELS};

static SERVER_EPOCH: LazyLock<String> = LazyLock::new(|| uuid::Uuid::new_v4().to_string());

#[derive(Default)]
struct RevisionStore {
    global_offsets: DomainRevisions,
    per_user: HashMap<UserId, DomainRevisions>,
}

static REVISIONS: LazyLock<Mutex<RevisionStore>> =
    LazyLock::new(|| Mutex::new(RevisionStore::default()));

/// Ephemeral UUID unique to this server process lifetime. Clients compare it on reconnect to
/// detect server restarts where in-memory revision counters reset to zero.
pub fn server_epoch() -> &'static str {
    SERVER_EPOCH.as_str()
}

/// Returns the user's current monotonic revision vector (per-user revisions plus global offsets).
pub fn current_revisions(user: &UserId) -> DomainRevisions {
    let store = REVISIONS.lock().unwrap_or_else(PoisonError::into_inner);
    effective_revisions_locked(&store, user)
}

fn effective_revisions_locked(store: &RevisionStore, user: &UserId) -> DomainRevisions {
    let base = store.per_user.get(user).copied().unwrap_or_default();
    let mut out = DomainRevisions::default();
    for domain in StateDomain::ALL {
        out.set(
            domain,
            base.get(domain)
                .saturating_add(store.global_offsets.get(domain)),
        );
    }
    out
}

fn dedup_domains(domains: &[StateDomain]) -> Vec<StateDomain> {
    let mut unique = Vec::with_capacity(domains.len());
    for &domain in domains {
        if !unique.contains(&domain) {
            unique.push(domain);
        }
    }
    unique
}

fn should_invalidate_catalog_cache(domains: &[StateDomain]) -> bool {
    domains
        .iter()
        .any(|d| matches!(d, StateDomain::Library | StateDomain::Curation))
}

fn should_invalidate_mix_plan_cache(domains: &[StateDomain]) -> bool {
    domains.iter().any(|d| matches!(d, StateDomain::Mixes))
}

/// Atomically bumps `user`'s monotonic revisions for `domains`, invalidates any stale catalog or
/// mix-plan caches when Library/Curation/Mixes changed, and broadcasts
/// `DownloadEvent::DomainChanged` to all connected WebSockets for `user`.
pub fn notify_user(
    user: &UserId,
    domains: &[StateDomain],
    curation_patch: Option<CurationPatch>,
    resource_id: Option<String>,
) {
    let unique = dedup_domains(domains);
    if unique.is_empty() {
        return;
    }

    if unique.contains(&StateDomain::Library) {
        crate::core::soulseek_setup::library_changed();
    }
    if should_invalidate_catalog_cache(&unique) {
        crate::core::catalog::invalidate_user_catalog_cache(user.as_str());
    } else if should_invalidate_mix_plan_cache(&unique) {
        crate::core::contextual::invalidate_mix_plan_cache(user.as_str());
    }

    let updates: Vec<(StateDomain, u64)> = {
        let mut store = REVISIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let global_offsets = store.global_offsets;
        let entry = store.per_user.entry(user.clone()).or_default();
        unique
            .iter()
            .map(|&domain| {
                let local = entry.bump(domain);
                (domain, local.saturating_add(global_offsets.get(domain)))
            })
            .collect()
    };

    if let Some(patch) = curation_patch.as_ref().filter(|patch| patch.kept == Some(true)) {
        tell_devices_song_kept(user, &patch.song_id);
    }

    let has_curation_domain = unique.contains(&StateDomain::Curation);
    for (idx, (domain, rev)) in updates.into_iter().enumerate() {
        let patch = if domain == StateDomain::Curation || (!has_curation_domain && idx == 0) {
            curation_patch.clone()
        } else {
            None
        };
        let event = DownloadEvent::DomainChanged {
            domain,
            rev,
            curation_patch: patch,
            resource_id: resource_id.clone(),
        };
        send_user_event_now(user, event);
    }
}

/// The state of a device that plays the song is older than the Keep until the device hears of it.
fn tell_devices_song_kept(user: &UserId, song_id: &str) {
    if let Ok(runtime) = tokio::runtime::Handle::try_current() {
        let (user, song_id) = (user.clone(), song_id.to_string());
        runtime.spawn(async move {
            crate::core::connect::CONNECT_HUB.song_kept(&user, &song_id).await;
        });
    }
}

/// Convenience helper for notifying a deduplicated list of users (e.g. track sharing sender +
/// recipients).
pub fn notify_users(users: &[UserId], domains: &[StateDomain], resource_id: Option<String>) {
    let mut seen: Vec<&UserId> = Vec::with_capacity(users.len());
    for user in users {
        if !seen.contains(&user) {
            seen.push(user);
            notify_user(user, domains, None, resource_id.clone());
        }
    }
}

/// Bumps global revision offsets for `domains` so every user (connected or reconnecting later)
/// observes the state change, invalidates cached library snapshots when relevant, and broadcasts
/// `DownloadEvent::DomainChanged` to every currently connected user channel.
pub fn notify_all_users(domains: &[StateDomain], resource_id: Option<String>) {
    let unique = dedup_domains(domains);
    if unique.is_empty() {
        return;
    }

    if unique.contains(&StateDomain::Library) {
        crate::core::soulseek_setup::library_changed();
    }
    if should_invalidate_catalog_cache(&unique) {
        crate::core::catalog::invalidate_all_user_catalog_caches();
    } else if should_invalidate_mix_plan_cache(&unique) {
        crate::core::contextual::invalidate_all_mix_plan_caches();
    }

    let (global_offsets, per_user_snapshot): (DomainRevisions, HashMap<UserId, DomainRevisions>) = {
        let mut store = REVISIONS.lock().unwrap_or_else(PoisonError::into_inner);
        for &domain in &unique {
            store.global_offsets.bump(domain);
        }
        (store.global_offsets, store.per_user.clone())
    };

    match USER_CHANNELS.try_read() {
        Ok(channels) => {
            for (user, channel) in channels.iter() {
                if channel.sender.receiver_count() == 0 {
                    continue;
                }
                channel.touch();
                let base = per_user_snapshot.get(user).copied().unwrap_or_default();
                for &domain in &unique {
                    let rev = base
                        .get(domain)
                        .saturating_add(global_offsets.get(domain));
                    let _ = channel.sender.send(DownloadEvent::DomainChanged {
                        domain,
                        rev,
                        curation_patch: None,
                        resource_id: resource_id.clone(),
                    });
                }
            }
        }
        Err(_) => {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let users: Vec<UserId> = {
                        let channels = USER_CHANNELS.read().await;
                        channels
                            .iter()
                            .filter(|(_, ch)| ch.sender.receiver_count() > 0)
                            .map(|(u, _)| u.clone())
                            .collect()
                    };
                    for user in users {
                        let base = per_user_snapshot.get(&user).copied().unwrap_or_default();
                        for &domain in &unique {
                            let rev = base
                                .get(domain)
                                .saturating_add(global_offsets.get(domain));
                            send_user_event(
                                &user,
                                DownloadEvent::DomainChanged {
                                    domain,
                                    rev,
                                    curation_patch: None,
                                    resource_id: resource_id.clone(),
                                },
                            )
                            .await;
                        }
                    }
                });
            }
        }
    }
}

/// Pushes live discovery generation progress to all connected WebSockets for `user`.
pub fn broadcast_discovery_progress(user: &UserId, progress: DiscoveryProgress) {
    send_user_event_now(user, DownloadEvent::DiscoveryProgress(Box::new(progress)));
}

/// Pushes live Library Care backfill progress to all connected WebSockets for `user`.
pub fn broadcast_library_care_progress(
    user: &UserId,
    status: shared::library_care::BackfillJobStatus,
) {
    send_user_event_now(user, DownloadEvent::LibraryCareProgress(Box::new(status)));
}

/// Atomically bumps `StateDomain::Notifications` for `user` and broadcasts
/// `DownloadEvent::Notification { notification, rev }` over WebSocket.
pub fn notify_notification(
    user: &UserId,
    dto: shared::notifications::UserNotificationDto,
) -> u64 {
    let rev = {
        let mut store = REVISIONS.lock().unwrap_or_else(PoisonError::into_inner);
        let global_offset = store.global_offsets.get(StateDomain::Notifications);
        let entry = store.per_user.entry(user.clone()).or_default();
        let local = entry.bump(StateDomain::Notifications);
        local.saturating_add(global_offset)
    };
    send_user_event_now(
        user,
        DownloadEvent::Notification {
            notification: Box::new(dto),
            rev,
        },
    );
    rev
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn notify_user_bumps_revisions_dedups_domains_and_sends_ws_events() {
        let user = UserId::new(&format!("events-test-{}", uuid::Uuid::new_v4()));
        let sender = crate::globals::get_or_create_user_channel(&user).await;
        let mut rx = sender.subscribe();

        let before = current_revisions(&user);
        let patch = CurationPatch {
            song_id: "song-99".into(),
            starred: Some(true),
            rating: None,
            dropped: None,
            kept: None,
        };
        notify_user(
            &user,
            &[
                StateDomain::Curation,
                StateDomain::Mixes,
                StateDomain::Curation,
            ],
            Some(patch.clone()),
            Some("song-99".into()),
        );

        let after = current_revisions(&user);
        assert_eq!(after.curation, before.curation + 1);
        assert_eq!(after.mixes, before.mixes + 1);
        assert_eq!(after.library, before.library);

        let mut received = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            if matches!(
                &ev,
                DownloadEvent::DomainChanged {
                    resource_id: Some(rid),
                    ..
                } if rid == "song-99"
            ) {
                received.push(ev);
            }
        }
        assert_eq!(received.len(), 2, "duplicate domain should be deduped");
        let first = received.remove(0);
        let second = received.remove(0);

        match first {
            DownloadEvent::DomainChanged {
                domain,
                rev,
                curation_patch,
                resource_id,
            } => {
                assert_eq!(domain, StateDomain::Curation);
                assert_eq!(rev, after.curation);
                assert_eq!(curation_patch, Some(patch));
                assert_eq!(resource_id.as_deref(), Some("song-99"));
            }
            other => panic!("unexpected first event: {other:?}"),
        }
        match second {
            DownloadEvent::DomainChanged {
                domain,
                rev,
                curation_patch,
                resource_id,
            } => {
                assert_eq!(domain, StateDomain::Mixes);
                assert_eq!(rev, after.mixes);
                assert_eq!(curation_patch, None);
                assert_eq!(resource_id.as_deref(), Some("song-99"));
            }
            other => panic!("unexpected second event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_kept_song_stops_waiting_on_the_device_that_plays_it() {
        use shared::client::{DevicePlatform, PlaybackSnapshot};
        let hub = &crate::core::connect::CONNECT_HUB;
        let user = UserId::new(&format!("events-kept-{}", uuid::Uuid::new_v4()));
        let _ = hub.register(&user, "tv".into(), "TV".into(), DevicePlatform::Android).await;
        let playing: PlaybackSnapshot = serde_json::from_value(serde_json::json!({
            "song_id": "song-99", "is_playing": true, "position_ms": 0, "duration_ms": 1,
            "queue_index": 0, "volume": 1.0, "is_pending_discovery": true, "updated_at_unix": 0,
        }))
        .unwrap();
        hub.update_state(&user, "tv", playing).await;

        let waits_after = |kept| {
            let patch = CurationPatch {
                song_id: "song-99".into(),
                starred: None,
                rating: None,
                dropped: None,
                kept,
            };
            notify_user(&user, &[StateDomain::Curation], Some(patch), None);
            let user = user.clone();
            async move {
                for _ in 0..100 {
                    tokio::task::yield_now().await;
                }
                let tv = hub.devices_for(&user).await.remove(0);
                tv.snapshot.unwrap().is_pending_discovery
            }
        };
        assert!(waits_after(None).await);
        assert!(!waits_after(Some(true)).await);
    }

    #[tokio::test]
    async fn notify_all_users_advances_global_offset_for_connected_and_disconnected_users() {
        let connected = UserId::new(&format!("events-conn-{}", uuid::Uuid::new_v4()));
        let disconnected = UserId::new(&format!("events-disc-{}", uuid::Uuid::new_v4()));
        let sender = crate::globals::get_or_create_user_channel(&connected).await;
        let mut rx = sender.subscribe();

        let conn_before = current_revisions(&connected);
        let disc_before = current_revisions(&disconnected);

        notify_all_users(&[StateDomain::Settings], Some("global-config".into()));

        let conn_after = current_revisions(&connected);
        let disc_after = current_revisions(&disconnected);
        assert_eq!(conn_after.settings, conn_before.settings + 1);
        assert_eq!(disc_after.settings, disc_before.settings + 1);

        let ev = rx.recv().await.expect("broadcast event");
        match ev {
            DownloadEvent::DomainChanged {
                domain,
                rev,
                resource_id,
                ..
            } => {
                assert_eq!(domain, StateDomain::Settings);
                assert_eq!(rev, conn_after.settings);
                assert_eq!(resource_id.as_deref(), Some("global-config"));
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn notify_notification_bumps_notifications_domain_and_broadcasts_payload() {
        let user = UserId::new(&format!("events-notif-{}", uuid::Uuid::new_v4()));
        let sender = crate::globals::get_or_create_user_channel(&user).await;
        let mut rx = sender.subscribe();

        let before = current_revisions(&user);
        let dto = shared::notifications::UserNotificationDto {
            id: "notif-1".into(),
            kind: shared::notifications::NotificationKind::ShareReceived,
            title: "alice shared a track".into(),
            body: "Teardrop · Massive Attack".into(),
            payload: serde_json::json!({"batch_id": "b-1"}),
            created_at: "2026-12-12T12:00:00Z".into(),
            read_at: None,
        };
        let rev = notify_notification(&user, dto.clone());
        let after = current_revisions(&user);
        assert_eq!(rev, before.notifications + 1);
        assert_eq!(after.notifications, rev);

        match rx.recv().await.expect("notification event") {
            DownloadEvent::Notification {
                notification,
                rev: ev_rev,
            } => {
                assert_eq!(*notification, dto);
                assert_eq!(ev_rev, rev);
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }
}
