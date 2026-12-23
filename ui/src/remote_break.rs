//! What this app does while it controls another device and that device is gone for a moment.

use dioxus::prelude::ReadableExt;

use crate::{PlayerCommand, PlayerContext, PlayerTrack};

/// Clients try again after 30 seconds at the latest, so a device that comes back is here in time.
pub const DEVICE_RETURNS_WITHIN_MS: u64 = 60_000;

/// Waits for the controlled device. Time without a connection of our own does not count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeviceBreak {
    missing_since: Option<u64>,
}

impl DeviceBreak {
    /// This app itself has no connection, or the device is here.
    pub fn reset(&mut self) {
        self.missing_since = None;
    }

    /// We are connected and the device is not. True when waiting is over.
    pub fn missing(&mut self, now_ms: u64) -> bool {
        let since = *self.missing_since.get_or_insert(now_ms);
        now_ms.saturating_sub(since) >= DEVICE_RETURNS_WITHIN_MS
    }
}

impl PlayerCommand {
    /// While another device is controlled this has to reach it. The rest stays in this app.
    pub fn goes_to_device(&self) -> bool {
        matches!(
            self,
            Self::PlayTrack(_)
                | Self::PlayQueue { .. }
                | Self::PlayCollection { .. }
                | Self::LoadQueue { .. }
                | Self::ReplaceUpcoming { .. }
                | Self::SelectQueueIndex(_)
                | Self::TogglePlayPause
                | Self::Next
                | Self::Previous
                | Self::Seek(_)
                | Self::SetVolume(_)
                | Self::ToggleMute
                | Self::ToggleShuffle
                | Self::CycleRepeat
                | Self::SetEndless(_)
                | Self::EnqueueNext(_)
                | Self::EnqueueLast(_)
                | Self::EnqueueNextBatch(_)
                | Self::EnqueueLastBatch(_)
                | Self::RemoveFromQueue(_)
                | Self::RemoveTrackFromQueue(_)
        )
    }
}

impl PlayerContext {
    /// The device this app waits for, if the song stands in its queue: nothing can be decided then.
    pub fn waits_for_device_of(&self, track: &PlayerTrack) -> Option<String> {
        let state = self.state_signal();
        let state = state.peek();
        let there = state.current_track.as_ref().is_some_and(|current| current.id == track.id)
            || !state.copies_of(&track.id).is_empty();
        (state.remote_away && there).then(|| state.remote_device_name.clone().unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_ends_only_after_the_device_stayed_away_while_this_app_was_connected() {
        let mut away = DeviceBreak::default();
        assert!(!away.missing(1_000));
        assert!(!away.missing(1_000 + DEVICE_RETURNS_WITHIN_MS - 1));

        // The app slept or lost its own connection for a long time.
        away.reset();
        assert!(!away.missing(900_000));
        assert!(!away.missing(900_000 + DEVICE_RETURNS_WITHIN_MS - 1));
        assert!(away.missing(900_000 + DEVICE_RETURNS_WITHIN_MS));
    }

    #[test]
    fn a_device_that_came_back_gets_its_whole_time_again() {
        let mut away = DeviceBreak::default();
        assert!(!away.missing(0));
        away.reset();
        assert!(!away.missing(DEVICE_RETURNS_WITHIN_MS));
    }
}
