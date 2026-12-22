//! Keeps [`WaitingRemovals`] in the browser, so a closed tab or a lost connection loses no Drop and
//! hides no deletion that failed.

use ui::{PendingDropItem, Removal, WaitingRemovals};

use super::session::now_epoch_ms;

#[cfg(feature = "web")]
const STORAGE_KEY: &str = "soulbeet.waiting_drops.v1";

pub(super) fn remember(user_id: &str, item: &PendingDropItem, removal: Removal) {
    update(|waiting| waiting.remember(user_id, item, removal, now_epoch_ms()));
}

pub(super) fn forget(user_id: &str, item: &PendingDropItem) {
    update(|waiting| waiting.forget(user_id, item));
}

pub(super) fn take(user_id: &str) -> Vec<(PendingDropItem, Removal)> {
    update(|waiting| waiting.take(user_id))
}

pub(super) fn of_listener(user_id: &str) -> (Vec<(PendingDropItem, Removal)>, u32) {
    load().of_listener(user_id, now_epoch_ms())
}

fn update<T>(change: impl FnOnce(&mut WaitingRemovals) -> T) -> T {
    let mut waiting = load();
    let changed = change(&mut waiting);
    store(&waiting);
    changed
}

#[cfg(feature = "web")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(feature = "web")]
fn load() -> WaitingRemovals {
    storage()
        .and_then(|s| s.get_item(STORAGE_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

#[cfg(feature = "web")]
fn store(waiting: &WaitingRemovals) {
    let Some(storage) = storage() else { return };
    let _ = match serde_json::to_string(waiting) {
        Ok(json) if !waiting.is_empty() => storage.set_item(STORAGE_KEY, &json),
        _ => storage.remove_item(STORAGE_KEY),
    };
}

#[cfg(not(feature = "web"))]
fn load() -> WaitingRemovals {
    WaitingRemovals::default()
}

#[cfg(not(feature = "web"))]
fn store(_: &WaitingRemovals) {}
