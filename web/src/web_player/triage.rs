//! What pressing play, Keep or Drop on a New pick does.

use ui::{PendingDropQueue, PlayerState, PlayerTrack};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TriagePress {
    /// The song has no id yet, so nothing can play and what plays now goes on.
    NotReady,
    Toggle,
    /// Plays the picks from this one on.
    Queue(usize),
    Alone,
}

/// `queue` holds the picks on screen that can play, `may_pause` lets a second press pause.
pub(super) fn triage_press(
    state: &PlayerState,
    queue: &[PlayerTrack],
    selected: &PlayerTrack,
    may_pause: bool,
) -> TriagePress {
    if selected.id.is_empty() {
        return TriagePress::NotReady;
    }
    let is_current = state.current_track.as_ref().is_some_and(|track| track.id == selected.id);
    if may_pause && is_current {
        let paused_among_picks = state.queue_index.is_some_and(|index| {
            let upcoming = state.queue.get(index..).unwrap_or(&[]);
            !upcoming.is_empty()
                && upcoming.iter().all(|next| queue.iter().any(|pick| pick.id == next.id))
                && (state.queue.len() > 1 || queue.len() <= 1)
        });
        if state.status.is_playing() || paused_among_picks {
            return TriagePress::Toggle;
        }
    }
    queue
        .iter()
        .position(|pick| pick.id == selected.id)
        .map_or(TriagePress::Alone, TriagePress::Queue)
}

/// Where the Drop of a pick stands when it is decided on again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum DropStanding {
    None,
    /// Undo still takes it back, by this key.
    Undoable(String),
    /// The server has been told.
    Sent,
}

pub(super) fn drop_standing(
    pending: &PendingDropQueue,
    is_open: impl Fn(&str) -> bool,
    track: &PlayerTrack,
) -> DropStanding {
    let dropped = pending
        .find(&track.id)
        .or_else(|| pending.find(track.discovery_track_id.as_deref()?));
    match dropped.map(ui::PendingDropItem::undo_key) {
        None => DropStanding::None,
        Some(key) if is_open(&key) => DropStanding::Undoable(key),
        Some(_) => DropStanding::Sent,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ui::{PendingDropItem, PlaybackStatus};

    fn pick(song: &str, discovery: &str) -> PlayerTrack {
        PlayerTrack {
            id: song.to_string(),
            discovery_track_id: Some(discovery.to_string()),
            is_discovery: true,
            ..Default::default()
        }
    }

    fn playing(queue: Vec<PlayerTrack>, index: usize) -> PlayerState {
        let mut state = PlayerState::default();
        state.current_track = queue.get(index).cloned();
        state.queue_index = Some(index);
        state.queue = queue;
        state.status = PlaybackStatus::Playing;
        state
    }

    #[test]
    fn a_pick_without_a_song_leaves_the_player_alone() {
        let state = playing(vec![pick("mine", "")], 0);
        let queue = [pick("a", "pick-a")];
        for may_pause in [true, false] {
            assert_eq!(
                triage_press(&state, &queue, &pick("", "pick-b"), may_pause),
                TriagePress::NotReady
            );
        }
        let idle = PlayerState::default();
        assert_eq!(triage_press(&idle, &[], &pick("", "pick-b"), true), TriagePress::NotReady);
    }

    #[test]
    fn a_ready_pick_plays_from_its_place_and_pauses_on_the_second_press() {
        let queue = vec![pick("a", "pick-a"), pick("b", "pick-b")];
        let idle = PlayerState::default();
        assert_eq!(triage_press(&idle, &queue, &queue[1], true), TriagePress::Queue(1));
        assert_eq!(triage_press(&idle, &queue, &pick("c", "pick-c"), true), TriagePress::Alone);

        let mut state = playing(queue.clone(), 1);
        assert_eq!(triage_press(&state, &queue, &queue[1], true), TriagePress::Toggle);
        assert_eq!(triage_press(&state, &queue, &queue[1], false), TriagePress::Queue(1));
        state.status = PlaybackStatus::Paused;
        assert_eq!(triage_press(&state, &queue, &queue[1], true), TriagePress::Toggle);

        let mut elsewhere = playing(vec![queue[1].clone(), pick("mine", "")], 0);
        elsewhere.status = PlaybackStatus::Paused;
        assert_eq!(triage_press(&elsewhere, &queue, &queue[1], true), TriagePress::Queue(1));
    }

    #[test]
    fn a_drop_is_known_by_its_pick_even_without_a_song() {
        let mut pending = PendingDropQueue::default();
        let silver = pick("", "pick-silver");
        let (open, over) = (|_: &str| true, |_: &str| false);
        assert_eq!(drop_standing(&pending, open, &silver), DropStanding::None);

        let dropped = PendingDropItem {
            song_id: String::new(),
            discovery_track_id: silver.discovery_track_id.clone(),
            title: "Silver".into(),
        };
        pending.hide(dropped.clone(), ui::Removal::Drop);
        assert_eq!(
            drop_standing(&pending, |key| key == dropped.undo_key(), &silver),
            DropStanding::Undoable(dropped.undo_key())
        );
        assert_eq!(drop_standing(&pending, open, &pick("", "pick-other")), DropStanding::None);
        assert_eq!(drop_standing(&pending, over, &silver), DropStanding::Sent);

        pending.show(&dropped);
        assert_eq!(drop_standing(&pending, open, &silver), DropStanding::None);
    }
}
