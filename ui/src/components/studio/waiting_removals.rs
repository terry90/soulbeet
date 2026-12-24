//! Drops and deletions the server has not confirmed, written down for the next start.
//!
//! A Drop goes out then, and the server treats a repeated one as done. A deletion is never carried
//! out from here: it is only written down so that the listener hears that it did not happen.

use serde::{Deserialize, Serialize};
use shared::client::DeleteGuardPreview;
use shared::failure::{Failure, FailureCode};

use super::{PendingDropItem, Removal};
use crate::{Translator, UNDO_MS};

/// Another window may still show Undo, and gets this long to send it itself.
const GRACE_MS: i64 = 3_000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct WaitingRemoval {
    user_id: String,
    item: PendingDropItem,
    /// Wall clock, because it has to outlive the app.
    due_ms: i64,
    /// Earlier versions only wrote Drops, without saying so.
    #[serde(default)]
    removal: Removal,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WaitingRemovals(Vec<WaitingRemoval>);

impl WaitingRemovals {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn remember(&mut self, user_id: &str, item: &PendingDropItem, removal: Removal, now: i64) {
        self.forget(user_id, item);
        self.0.push(WaitingRemoval {
            user_id: user_id.to_string(),
            item: item.clone(),
            due_ms: now.saturating_add(UNDO_MS as i64),
            removal,
        });
    }

    /// False if nothing was written down.
    pub fn forget(&mut self, user_id: &str, item: &PendingDropItem) -> bool {
        let before = self.0.len();
        self.0
            .retain(|other| other.item != *item || other.user_id != user_id);
        self.0.len() < before
    }

    /// What one listener left, and how long until none of it can be undone any more.
    pub fn of_listener(&self, user_id: &str, now: i64) -> (Vec<(PendingDropItem, Removal)>, u32) {
        let mine = || self.0.iter().filter(|waiting| waiting.user_id == user_id);
        let wait = mine()
            .map(|waiting| waiting.due_ms.saturating_sub(now).saturating_add(GRACE_MS))
            .max()
            .unwrap_or(0)
            .clamp(0, UNDO_MS as i64 + GRACE_MS);
        let found = mine().map(|waiting| (waiting.item.clone(), waiting.removal));
        (found.collect(), wait as u32)
    }
}

/// Whether the server still has a song, from its guard preview or the details of its refusal. A
/// deletion without an answer may have arrived all the same. None if the server cannot tell now.
pub fn still_in_library(
    answer: Result<&DeleteGuardPreview, Option<&serde_json::Value>>,
) -> Option<bool> {
    match answer {
        Ok(preview) => {
            (preview.can_delete || !preview.other_listeners.is_empty()).then_some(true)
        }
        Err(details) => Failure::deserialize(details?)
            .is_ok_and(|failure| failure.code == FailureCode::UnknownHandle)
            .then_some(false),
    }
}

/// Says which removals never reached the server.
pub fn not_removed_notice(t: Translator, unsent: &[(PendingDropItem, Removal)]) -> Option<String> {
    Some(match unsent {
        [] => return None,
        [(item, Removal::Drop)] => t.undo_not_dropped(&item.title),
        [(item, Removal::FromMix)] => t.undo_not_removed_from_mix(&item.title),
        [(item, Removal::Delete)] => t.undo_not_deleted(&item.title),
        [(item, Removal::Hide)] => t.undo_not_hidden(&item.title),
        several => t.undo_not_removed(several.len() as u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Locale;

    fn item(id: &str) -> PendingDropItem {
        PendingDropItem {
            song_id: id.into(),
            discovery_track_id: Some(format!("d-{id}")),
            title: id.into(),
        }
    }

    #[test]
    fn a_removal_waits_for_its_own_listener_until_it_was_sent() {
        let mut waiting = WaitingRemovals::default();
        waiting.remember("anna", &item("a"), Removal::Drop, 1_000);
        waiting.remember("ben", &item("a"), Removal::Drop, 1_000);
        waiting.remember("anna", &item("b"), Removal::Delete, 2_000);
        waiting.remember("dora", &item("c"), Removal::FromMix, 1_000);

        let stored = serde_json::to_string(&waiting).unwrap();
        let mut waiting: WaitingRemovals = serde_json::from_str(&stored).unwrap();
        let of_anna = vec![(item("a"), Removal::Drop), (item("b"), Removal::Delete)];
        assert_eq!(waiting.of_listener("anna", 2_000), (of_anna.clone(), 8_000));
        assert_eq!(waiting.of_listener("anna", 90_000), (of_anna.clone(), 0));
        assert_eq!(waiting.of_listener("clara", 0), (Vec::new(), 0));
        assert_eq!(waiting.of_listener("dora", 90_000).0, [(item("c"), Removal::FromMix)]);
        assert!(waiting.forget("dora", &item("c")));

        assert!(waiting.forget("anna", &item("a")) && !waiting.forget("anna", &item("a")));
        assert_eq!(waiting.of_listener("anna", 0).0, of_anna[1..]);
        assert!(waiting.forget("anna", &item("b")) && waiting.forget("ben", &item("a")));
        assert!(waiting.is_empty());
    }

    #[test]
    fn what_an_earlier_version_wrote_down_is_a_drop() {
        let stored = r#"[{"user_id":"anna","item":{"song_id":"a","discovery_track_id":"d-a","title":"a"},"due_ms":6000}]"#;
        let waiting: WaitingRemovals = serde_json::from_str(stored).unwrap();
        let drop = vec![(item("a"), Removal::Drop)];
        assert_eq!(waiting.of_listener("anna", 6_000), (drop, 3_000));
    }

    #[test]
    fn removing_again_after_undo_waits_once_and_a_wrong_clock_waits_no_longer() {
        let mut waiting = WaitingRemovals::default();
        waiting.remember("anna", &item("a"), Removal::Drop, 1_000);
        waiting.remember("anna", &item("a"), Removal::Drop, 9_000);
        let once = vec![(item("a"), Removal::Drop)];
        assert_eq!(waiting.of_listener("anna", 9_000), (once, 8_000));
        assert_eq!(waiting.of_listener("anna", -900_000).1, 8_000);
    }

    #[test]
    fn only_a_clear_answer_says_whether_the_song_is_still_there() {
        let mut preview = DeleteGuardPreview {
            song_id: "a".into(),
            is_pending_discovery: false,
            discovery_track_id: None,
            can_delete: true,
            sole_owner: true,
            other_listeners: Vec::new(),
            own_playlists: Vec::new(),
            block_reason: None,
        };
        assert_eq!(still_in_library(Ok(&preview)), Some(true));
        preview.can_delete = false;
        assert_eq!(still_in_library(Ok(&preview)), None);

        let refused = |code| {
            let stage = shared::failure::Stage::Input;
            let advice = shared::failure::RetryAdvice::NotRetryable;
            let failure = Failure::new(code, stage, advice, "Raw text");
            still_in_library(Err(Some(&serde_json::to_value(failure).unwrap())))
        };
        assert_eq!(refused(FailureCode::UnknownHandle), Some(false));
        assert_eq!(refused(FailureCode::NavidromeUnreachable), None);
        assert_eq!(still_in_library(Err(None)), None);
    }

    #[test]
    fn the_listener_hears_what_did_not_get_through() {
        let t = Translator(Locale::En);
        let one = |removal| not_removed_notice(t, &[(item("Song"), removal)]).unwrap();
        assert_eq!(one(Removal::Delete), "“Song” wasn’t deleted");
        assert_eq!(one(Removal::Drop), "“Song” wasn’t dropped");
        assert_eq!(one(Removal::FromMix), "“Song” wasn’t removed from the mix");
        let two = [(item("a"), Removal::Drop), (item("b"), Removal::Delete)];
        assert_eq!(not_removed_notice(t, &two).unwrap(), "2 songs weren’t removed");
        assert_eq!(not_removed_notice(t, &[]), None);
    }
}
