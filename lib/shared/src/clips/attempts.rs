//! What a client does when a listener taps the button of a clip, and after each report of its
//! player. There is one per client, beside the queue and never part of it.
//!
//! `now_ms` is a clock that never jumps, the same one in every call. Do the steps of an answer in
//! their order. Call `tick` once `wake_in` is over.

/// A clip that does not sound this long after the tap never does.
pub const CLIP_DEADLINE_MS: u64 = 1_500;
/// From then on the button shows that something is on its way.
pub const CLIP_BUSY_MS: u64 = 180;
/// A clip that can be heard and stands still for this long is over.
pub const CLIP_STALL_MS: u64 = 1_500;
const MAX_CLIP_SECS: u32 = 30;

/// What the player says of an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipReport {
    /// It could sound at once and is silent. A player that starts by itself leaves this out.
    Ready,
    /// It can be heard.
    Sounding,
    Ended,
    Failed,
    /// The device took the sound away, or it goes to another output now.
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipStep {
    /// Silence this attempt and let go of its player. It can be gone already, and it must not
    /// touch a newer one.
    Stop { attempt: u64 },
    /// Load the clip of the tapped row.
    Start { attempt: u64 },
    /// Pause the music of this device.
    PauseMusic,
    /// Let the clip be heard. Without `Ready` it never comes.
    Sound { attempt: u64 },
    /// Go on with the music where it was paused.
    ResumeMusic,
}

/// What the button of a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipPhase {
    Idle,
    /// Tapped a moment ago. The button already stops it.
    Starting,
    /// The same, and it takes long enough to show it.
    Busy,
    Playing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Progress {
    Loading,
    /// It was told to sound.
    Released,
    Playing {
        since_ms: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Attempt {
    number: u64,
    key: String,
    tapped_ms: u64,
    length_ms: u64,
    progress: Progress,
    /// Music plays that has to stop for the clip.
    music_plays: bool,
    /// The music waits for the end of the clip.
    holds_music: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipAttempts {
    last_number: u64,
    live: Option<Attempt>,
}

impl ClipAttempts {
    /// `key` and `seconds` are those of a row that is ready. `music_plays` means the music of this
    /// device, also while it still loads.
    pub fn tap(
        &mut self,
        key: &str,
        seconds: u32,
        music_plays: bool,
        now_ms: u64,
    ) -> Vec<ClipStep> {
        if self.live.as_ref().is_some_and(|live| live.key == key) {
            return self.leave();
        }
        let before = self.live.take();
        self.last_number += 1;
        self.live = Some(Attempt {
            number: self.last_number,
            key: key.to_string(),
            tapped_ms: now_ms,
            length_ms: u64::from(seconds.min(MAX_CLIP_SECS)) * 1_000,
            progress: Progress::Loading,
            music_plays: music_plays || before.as_ref().is_some_and(|clip| clip.music_plays),
            holds_music: before.as_ref().is_some_and(|clip| clip.holds_music),
        });
        let stop = before.map(|clip| ClipStep::Stop {
            attempt: clip.number,
        });
        let start = ClipStep::Start {
            attempt: self.last_number,
        };
        stop.into_iter().chain([start]).collect()
    }

    pub fn report(&mut self, attempt: u64, report: ClipReport, now_ms: u64) -> Vec<ClipStep> {
        let live = self.live.as_mut().filter(|live| live.number == attempt);
        let Some(live) = live else {
            return match report {
                ClipReport::Ready | ClipReport::Sounding => vec![ClipStep::Stop { attempt }],
                ClipReport::Ended | ClipReport::Failed | ClipReport::Interrupted => Vec::new(),
            };
        };
        if live.is_over(now_ms) {
            return self.leave();
        }
        match (report, live.progress) {
            (ClipReport::Ready, Progress::Loading) => {
                live.progress = Progress::Released;
                let mut steps = live.pause_music();
                steps.push(ClipStep::Sound { attempt });
                steps
            }
            (ClipReport::Sounding, Progress::Loading | Progress::Released) => {
                live.progress = Progress::Playing { since_ms: now_ms };
                live.pause_music()
            }
            (ClipReport::Ready | ClipReport::Sounding, _) => Vec::new(),
            (ClipReport::Ended | ClipReport::Failed, _) => self.leave(),
            (ClipReport::Interrupted, _) => self.cut(),
        }
    }

    /// Time passed: a clip that did not start is given up, one that played long enough ends.
    pub fn tick(&mut self, now_ms: u64) -> Vec<ClipStep> {
        match &self.live {
            Some(live) if live.is_over(now_ms) => self.leave(),
            _ => Vec::new(),
        }
    }

    /// When to call `tick` and to look at `phase` again.
    pub fn wake_in(&self, now_ms: u64) -> Option<u64> {
        let live = self.live.as_ref()?;
        let busy_ms = live.tapped_ms + CLIP_BUSY_MS;
        let at_ms = match live.progress {
            Progress::Loading | Progress::Released if now_ms < busy_ms => busy_ms,
            _ => live.over_ms(),
        };
        Some(at_ms.saturating_sub(now_ms))
    }

    /// The listener left the page, went to Sources or put the app away. The music goes on.
    pub fn leave(&mut self) -> Vec<ClipStep> {
        let holds_music = self.live.as_ref().is_some_and(|live| live.holds_music);
        let mut steps = self.cut();
        if holds_music {
            steps.push(ClipStep::ResumeMusic);
        }
        steps
    }

    /// The listener touched the music, another device or app took over, the output or the account
    /// changed. The music stays as that left it. Not for the pause and the resume of these steps.
    pub fn cut(&mut self) -> Vec<ClipStep> {
        let ended = self.live.take();
        ended
            .map(|live| ClipStep::Stop {
                attempt: live.number,
            })
            .into_iter()
            .collect()
    }

    pub fn phase(&self, key: &str, now_ms: u64) -> ClipPhase {
        let Some(live) = self.live.as_ref().filter(|live| live.key == key) else {
            return ClipPhase::Idle;
        };
        match live.progress {
            Progress::Playing { .. } => ClipPhase::Playing,
            _ if now_ms < live.tapped_ms + CLIP_BUSY_MS => ClipPhase::Starting,
            _ => ClipPhase::Busy,
        }
    }
}

impl Attempt {
    /// The first moment in which it may not go on.
    fn over_ms(&self) -> u64 {
        match self.progress {
            Progress::Loading | Progress::Released => self.tapped_ms + CLIP_DEADLINE_MS + 1,
            Progress::Playing { since_ms } => since_ms + self.length_ms,
        }
    }

    fn is_over(&self, now_ms: u64) -> bool {
        now_ms >= self.over_ms()
    }

    fn pause_music(&mut self) -> Vec<ClipStep> {
        if !std::mem::take(&mut self.music_plays) {
            return Vec::new();
        }
        self.holds_music = true;
        vec![ClipStep::PauseMusic]
    }
}

#[cfg(test)]
mod tests;
