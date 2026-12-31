//! Previews of songs that are not in the library, for Android and iPhone. The rules are those of
//! `shared::clips`.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use shared::clips::{
    Clip, ClipAnswer, ClipAsk, ClipAttempts, ClipNext, ClipPhase, ClipReport, ClipRows, ClipStep,
    RowClip,
};

use super::{FfiError, SoulbeetCoreHandle};

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiClipAsk {
    pub keys: Vec<String>,
    pub region: Option<String>,
    pub words: Option<String>,
}

impl From<ClipAsk> for FfiClipAsk {
    fn from(v: ClipAsk) -> Self {
        Self {
            keys: v.keys,
            region: v.region,
            words: v.words,
        }
    }
}

impl From<FfiClipAsk> for ClipAsk {
    fn from(v: FfiClipAsk) -> Self {
        Self {
            keys: v.keys,
            region: v.region,
            words: v.words,
        }
    }
}

/// Only `FfiClipRows.answered` reads it.
#[derive(Debug, uniffi::Object)]
pub struct FfiClipAnswer(ClipAnswer);

/// An object and no record, because the apps write every field of a record into its text.
#[derive(Debug, uniffi::Object)]
pub struct FfiClip(Clip);

#[uniffi::export]
impl FfiClip {
    /// For the player alone. Never log it, never store it.
    pub fn address(&self) -> String {
        self.0.address.reveal().to_string()
    }

    pub fn seconds(&self) -> u32 {
        self.0.seconds
    }

    /// The album it is from, when that is another edition than the row shows. The listener is told.
    pub fn other_edition(&self) -> Option<String> {
        self.0.other_edition.clone()
    }
}

/// The state of the button of a row. Only `Ready` can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiRowClip {
    /// Nothing is known yet, or there is no connection.
    Waiting,
    Ready,
    None,
}

impl From<RowClip> for FfiRowClip {
    fn from(v: RowClip) -> Self {
        match v {
            RowClip::Waiting => Self::Waiting,
            RowClip::Ready => Self::Ready,
            RowClip::None => Self::None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiClipNext {
    /// Give it to `find_clips` now, and what comes back to `answered` with the same number.
    Ask { number: u64, ask: FfiClipAsk },
    /// Call `next` again after this time.
    Wait { ms: u64 },
    /// There is nothing to do until something changes.
    Rest,
}

impl From<ClipNext> for FfiClipNext {
    fn from(v: ClipNext) -> Self {
        match v {
            ClipNext::Ask { number, ask } => Self::Ask {
                number,
                ask: ask.into(),
            },
            ClipNext::Wait { ms } => Self::Wait { ms },
            ClipNext::Rest => Self::Rest,
        }
    }
}

/// What one view knows of the clips of its rows, see `shared::clips::ClipRows`. `now_ms` is a
/// clock that never jumps, the same one in every call. After every call that changes something and
/// once a wait is over, call `next` and do what it says.
#[derive(uniffi::Object)]
pub struct FfiClipRows(Mutex<ClipRows>);

impl FfiClipRows {
    fn now(&self) -> MutexGuard<'_, ClipRows> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[uniffi::export]
impl FfiClipRows {
    /// `region` is that of the device, two letters.
    #[uniffi::constructor]
    pub fn new(region: Option<String>) -> Self {
        Self(Mutex::new(ClipRows::new(region)))
    }

    /// The listener types, or the page still loads: nothing is asked until `settle`.
    pub fn unsettle(&self) {
        self.now().unsettle();
    }

    /// The rows are those of `words`, or of a page without words. The first part of an answer is
    /// enough.
    pub fn settle(&self, words: Option<String>, now_ms: u64) {
        self.now().settle(words.as_deref(), now_ms);
    }

    /// The catalog keys of all rows that can be seen now, without those the library has.
    pub fn see(&self, keys: Vec<String>, now_ms: u64) {
        self.now().see(keys, now_ms);
    }

    pub fn set_offline(&self, offline: bool) {
        self.now().set_offline(offline);
    }

    pub fn next(&self, now_ms: u64) -> FfiClipNext {
        self.now().next(now_ms).into()
    }

    /// `answer` is None when there was none, for whatever reason. Every question needs this call.
    pub fn answered(&self, number: u64, answer: Option<Arc<FfiClipAnswer>>, now_ms: u64) {
        let answer = answer.map(|answer| answer.0.clone());
        self.now().answered(number, answer, now_ms);
    }

    /// `key` is None for a row that the catalog cannot name.
    pub fn state(&self, key: Option<String>) -> FfiRowClip {
        self.now().state(key.as_deref()).into()
    }

    /// What to play, for a row that is `Ready`.
    pub fn clip(&self, key: String) -> Option<Arc<FfiClip>> {
        let clip = self.now().clip(&key).cloned();
        clip.map(|clip| Arc::new(FfiClip(clip)))
    }
}

/// What the player says of an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiClipReport {
    /// It could sound at once and is silent. A player that starts by itself leaves this out.
    Ready,
    /// It can be heard.
    Sounding,
    Ended,
    Failed,
    /// The device took the sound away, or it goes to another output now.
    Interrupted,
}

impl From<FfiClipReport> for ClipReport {
    fn from(v: FfiClipReport) -> Self {
        match v {
            FfiClipReport::Ready => Self::Ready,
            FfiClipReport::Sounding => Self::Sounding,
            FfiClipReport::Ended => Self::Ended,
            FfiClipReport::Failed => Self::Failed,
            FfiClipReport::Interrupted => Self::Interrupted,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiClipStep {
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

impl From<ClipStep> for FfiClipStep {
    fn from(v: ClipStep) -> Self {
        match v {
            ClipStep::Stop { attempt } => Self::Stop { attempt },
            ClipStep::Start { attempt } => Self::Start { attempt },
            ClipStep::PauseMusic => Self::PauseMusic,
            ClipStep::Sound { attempt } => Self::Sound { attempt },
            ClipStep::ResumeMusic => Self::ResumeMusic,
        }
    }
}

/// What the button of a row shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiClipPhase {
    Idle,
    /// Tapped a moment ago. The button already stops it.
    Starting,
    /// The same, and it takes long enough to show it.
    Busy,
    Playing,
}

impl From<ClipPhase> for FfiClipPhase {
    fn from(v: ClipPhase) -> Self {
        match v {
            ClipPhase::Idle => Self::Idle,
            ClipPhase::Starting => Self::Starting,
            ClipPhase::Busy => Self::Busy,
            ClipPhase::Playing => Self::Playing,
        }
    }
}

/// The one clip of this device, see `shared::clips::ClipAttempts`. `now_ms` is a clock that never
/// jumps, the same one in every call. Do the steps of an answer in their order, and call `tick`
/// once `wake_in` is over.
#[derive(Default, uniffi::Object)]
pub struct FfiClipAttempts(Mutex<ClipAttempts>);

impl FfiClipAttempts {
    fn now(&self) -> MutexGuard<'_, ClipAttempts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn told(steps: Vec<ClipStep>) -> Vec<FfiClipStep> {
    steps.into_iter().map(Into::into).collect()
}

#[uniffi::export]
impl FfiClipAttempts {
    #[uniffi::constructor]
    pub fn new() -> Self {
        Self::default()
    }

    /// `key` and `seconds` are those of a row that is ready. `music_plays` means the music of this
    /// device, also while it still loads.
    pub fn tap(
        &self,
        key: String,
        seconds: u32,
        music_plays: bool,
        now_ms: u64,
    ) -> Vec<FfiClipStep> {
        told(self.now().tap(&key, seconds, music_plays, now_ms))
    }

    pub fn report(&self, attempt: u64, report: FfiClipReport, now_ms: u64) -> Vec<FfiClipStep> {
        told(self.now().report(attempt, report.into(), now_ms))
    }

    /// Time passed: a clip that did not start is given up, one that played long enough ends.
    pub fn tick(&self, now_ms: u64) -> Vec<FfiClipStep> {
        told(self.now().tick(now_ms))
    }

    /// When to call `tick` and to look at `phase` again, in milliseconds.
    pub fn wake_in(&self, now_ms: u64) -> Option<u64> {
        self.now().wake_in(now_ms)
    }

    /// The listener left the page, went to Sources or put the app away. The music goes on.
    pub fn leave(&self) -> Vec<FfiClipStep> {
        told(self.now().leave())
    }

    /// The listener touched the music, another device or app took over, the output or the account
    /// changed. The music stays as that left it. Not for the pause and the resume of these steps.
    pub fn cut(&self) -> Vec<FfiClipStep> {
        told(self.now().cut())
    }

    pub fn phase(&self, key: String, now_ms: u64) -> FfiClipPhase {
        self.now().phase(&key, now_ms).into()
    }
}

#[uniffi::export]
impl SoulbeetCoreHandle {
    /// Asks what `FfiClipRows.next` said to ask. Only for a server whose bootstrap says `clips`.
    pub async fn find_clips(&self, ask: FfiClipAsk) -> Result<Arc<FfiClipAnswer>, FfiError> {
        let core = self.core().clone();
        self.run_async(async move {
            let answer = core.find_clips(&ask.into()).await?;
            Ok(Arc::new(FfiClipAnswer(answer)))
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use shared::clips::{ClipAddress, ClipOf, ClipState, CLIP_QUIET_MS};

    use super::*;
    use crate::ffi::FfiClientBootstrap;
    use crate::models::ClientBootstrapDto;

    #[test]
    fn a_server_that_does_not_name_clips_has_none() {
        let said = |clips: Option<bool>| {
            let mut said = serde_json::json!({
                "user_id": "u", "username": "mira", "is_admin": false, "navidrome": null,
            });
            if let Some(clips) = clips {
                said["clips"] = clips.into();
            }
            let boot: ClientBootstrapDto = serde_json::from_value(said).unwrap();
            FfiClientBootstrap::from(boot).clips
        };
        assert_eq!(
            [None, Some(false), Some(true)].map(said),
            [false, false, true]
        );
    }

    #[test]
    fn a_row_leads_to_its_clip_and_no_text_shows_the_address() {
        let rows = FfiClipRows::new(Some("FR".into()));
        rows.settle(Some("phuket".into()), 0);
        rows.see(vec!["a".into(), "b".into()], 0);
        assert_eq!(rows.next(0), FfiClipNext::Wait { ms: CLIP_QUIET_MS });
        let FfiClipNext::Ask { number, ask } = rows.next(CLIP_QUIET_MS) else {
            panic!("asks nothing");
        };
        assert_eq!(ask.keys, ["a", "b"]);
        assert_eq!(ask.words.as_deref(), Some("phuket"));

        let address = "https://example.invalid/clip.m4a";
        let answer = Arc::new(FfiClipAnswer(ClipAnswer {
            clips: vec![ClipOf {
                key: "a".into(),
                state: ClipState::Ready {
                    address: ClipAddress::new(address.into()),
                    seconds: 30,
                    other_edition: Some("Phuket (Deluxe)".into()),
                },
            }],
        }));
        rows.answered(number, Some(answer.clone()), CLIP_QUIET_MS);

        assert_eq!(rows.state(Some("a".into())), FfiRowClip::Ready);
        assert_eq!(rows.state(Some("b".into())), FfiRowClip::None);
        assert_eq!(rows.state(None), FfiRowClip::None);
        assert!(rows.clip("b".into()).is_none());
        let clip = rows.clip("a".into()).unwrap();
        assert_eq!((clip.address().as_str(), clip.seconds()), (address, 30));
        assert_eq!(clip.other_edition().as_deref(), Some("Phuket (Deluxe)"));
        assert!(!format!("{clip:?} {answer:?}").contains("example"));
    }

    #[test]
    fn an_attempt_goes_the_same_way_as_on_the_other_clients() {
        let clips = FfiClipAttempts::new();
        let start = [FfiClipStep::Start { attempt: 1 }];
        assert_eq!(clips.tap("a".into(), 30, true, 0), start);
        assert_eq!(clips.wake_in(0), Some(180));
        assert_eq!(clips.phase("a".into(), 180), FfiClipPhase::Busy);
        assert_eq!(
            clips.report(1, FfiClipReport::Ready, 200),
            [FfiClipStep::PauseMusic, FfiClipStep::Sound { attempt: 1 }]
        );
        clips.report(1, FfiClipReport::Sounding, 210);
        assert_eq!(clips.phase("a".into(), 210), FfiClipPhase::Playing);
        assert_eq!(
            clips.leave(),
            [FfiClipStep::Stop { attempt: 1 }, FfiClipStep::ResumeMusic]
        );
    }
}
