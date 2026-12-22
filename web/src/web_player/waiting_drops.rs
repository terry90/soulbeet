//! Discovery Drops that have not reached the server yet.
//!
//! They are written down when the listener drops a song, so neither a closed tab nor a lost
//! connection loses one. The server treats a repeated Drop as done, so sending twice is harmless.

use serde::{Deserialize, Serialize};
use ui::PendingDropItem;

use super::session::now_epoch_ms;

#[cfg(feature = "web")]
const STORAGE_KEY: &str = "soulbeet.waiting_drops.v1";

/// Another tab may still show Undo for a Drop, and gets this long to send it itself.
const GRACE_MS: i64 = 3_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WaitingDrop {
    user_id: String,
    item: PendingDropItem,
    /// Wall clock, because it has to outlive the page.
    due_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct WaitingDrops(Vec<WaitingDrop>);

impl WaitingDrops {
    fn remember(&mut self, user_id: &str, item: &PendingDropItem, now: i64) {
        self.forget(user_id, item);
        self.0.push(WaitingDrop {
            user_id: user_id.to_string(),
            item: item.clone(),
            due_ms: now.saturating_add(ui::UNDO_MS as i64),
        });
    }

    fn forget(&mut self, user_id: &str, item: &PendingDropItem) {
        self.0.retain(|other| other.item != *item || other.user_id != user_id);
    }

    /// The Drops of one listener, and how long until none of them can be undone any more.
    fn of_listener(&self, user_id: &str, now: i64) -> (Vec<PendingDropItem>, u32) {
        let mine = || self.0.iter().filter(|drop| drop.user_id == user_id);
        let wait = mine()
            .map(|drop| drop.due_ms.saturating_sub(now).saturating_add(GRACE_MS))
            .max()
            .unwrap_or(0)
            .clamp(0, ui::UNDO_MS as i64 + GRACE_MS);
        (mine().map(|drop| drop.item.clone()).collect(), wait as u32)
    }
}

pub(super) fn remember(user_id: &str, item: &PendingDropItem) {
    update(|drops| drops.remember(user_id, item, now_epoch_ms()));
}

pub(super) fn forget(user_id: &str, item: &PendingDropItem) {
    update(|drops| drops.forget(user_id, item));
}

pub(super) fn waiting(user_id: &str) -> (Vec<PendingDropItem>, u32) {
    load().of_listener(user_id, now_epoch_ms())
}

fn update(change: impl FnOnce(&mut WaitingDrops)) {
    let mut drops = load();
    change(&mut drops);
    store(&drops);
}

#[cfg(feature = "web")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(feature = "web")]
fn load() -> WaitingDrops {
    storage()
        .and_then(|s| s.get_item(STORAGE_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

#[cfg(feature = "web")]
fn store(drops: &WaitingDrops) {
    let Some(storage) = storage() else { return };
    let _ = match serde_json::to_string(drops) {
        Ok(json) if !drops.0.is_empty() => storage.set_item(STORAGE_KEY, &json),
        _ => storage.remove_item(STORAGE_KEY),
    };
}

#[cfg(not(feature = "web"))]
fn load() -> WaitingDrops {
    WaitingDrops::default()
}

#[cfg(not(feature = "web"))]
fn store(_: &WaitingDrops) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str) -> PendingDropItem {
        PendingDropItem {
            song_id: id.into(),
            discovery_track_id: Some(format!("d-{id}")),
            title: id.into(),
        }
    }

    #[test]
    fn a_drop_waits_for_its_own_listener_until_it_was_sent() {
        let mut drops = WaitingDrops::default();
        drops.remember("anna", &item("a"), 1_000);
        drops.remember("ben", &item("a"), 1_000);
        drops.remember("anna", &item("b"), 2_000);

        let stored = serde_json::to_string(&drops).unwrap();
        let mut drops: WaitingDrops = serde_json::from_str(&stored).unwrap();
        assert_eq!(drops.of_listener("anna", 2_000), (vec![item("a"), item("b")], 8_000));
        assert_eq!(drops.of_listener("anna", 90_000), (vec![item("a"), item("b")], 0));

        drops.forget("anna", &item("a"));
        assert_eq!(drops.of_listener("anna", 90_000).0, [item("b")]);
        assert_eq!(drops.of_listener("ben", 90_000).0, [item("a")]);
        assert_eq!(drops.of_listener("clara", 0), (Vec::new(), 0));
    }

    #[test]
    fn dropping_again_after_undo_waits_once_and_a_wrong_clock_waits_no_longer() {
        let mut drops = WaitingDrops::default();
        drops.remember("anna", &item("a"), 1_000);
        drops.remember("anna", &item("a"), 9_000);
        assert_eq!(drops.of_listener("anna", 9_000), (vec![item("a")], 8_000));
        assert_eq!(drops.of_listener("anna", -900_000).1, 8_000);
    }
}
