//! What the current mood filters match. A count is only ever shown for the filters it was asked
//! for: every answer is kept with its filters, and an answer to an older question is dropped.

use std::future::Future;

use dioxus::prelude::*;
use shared::recommendation::ContextualMixTrack;
use shared::vibe::{VibeCapabilities, VibeFilter, VibePreviewRequest, VibePreviewResponse};

use crate::PlayerContext;

const SETTLE_MS: u32 = 140;
const SAMPLE_COUNT: u16 = 6;

/// The most songs one mix starts with.
pub const MOOD_PLAY_LIMIT: u16 = 50;

/// Where the songs of a mix come from, or why nobody can be asked for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoodSource {
    /// Names the library that answers.
    Library(String),
    OfflineOnly,
    /// A desktop app without a Soulbeet server.
    NoServer,
}

impl MoodSource {
    fn library(&self) -> Option<&String> {
        match self {
            Self::Library(name) => Some(name),
            Self::OfflineOnly | Self::NoServer => None,
        }
    }

    fn trouble(&self) -> Option<NoAnswer> {
        match self {
            Self::Library(_) => None,
            Self::OfflineOnly => Some(NoAnswer::OfflineOnly),
            Self::NoServer => Some(NoAnswer::NoServer),
        }
    }
}

/// Why the filters on screen have no answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    /// It was asked and nothing useful came back. Trying again can mend that.
    Failed,
    SignedOut,
    OfflineOnly,
    NoServer,
}

impl NoAnswer {
    /// Whether asking once more can bring an answer.
    pub const fn can_retry(self) -> bool {
        matches!(self, Self::Failed | Self::SignedOut)
    }
}

/// Everything the listener can be told about the mix they are shaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoodStage {
    /// Nothing is known yet.
    Checking,
    /// The very first answer did not arrive.
    FirstFailed(NoAnswer),
    /// The filters changed and their answer is on the way.
    Updating { last: u32 },
    /// The filters have no answer, only older ones had.
    Stale { last: u32, why: NoAnswer },
    Match { count: u32, total: u32 },
    NoMatch,
    /// There is no song to mix, whatever the filters say.
    EmptyLibrary,
}

impl MoodStage {
    /// Only a settled, positive count can be played, saved or sampled.
    pub const fn playable(self) -> bool {
        matches!(self, Self::Match { .. })
    }

    /// How many songs the words name, the older number while there is no new one.
    pub const fn count(self) -> u32 {
        match self {
            Self::Match { count, .. } => count,
            Self::Updating { last } | Self::Stale { last, .. } => last,
            Self::Checking | Self::FirstFailed(_) | Self::NoMatch | Self::EmptyLibrary => 0,
        }
    }

    /// Whether pressing play on a mood can start anything.
    pub const fn moods_can_start(self) -> bool {
        match self {
            Self::FirstFailed(why) | Self::Stale { why, .. } => why.can_retry(),
            Self::EmptyLibrary => false,
            Self::Checking | Self::Updating { .. } | Self::Match { .. } | Self::NoMatch => true,
        }
    }
}

/// The last answer, the filters it belongs to, and whether a newer one is on the way.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoodPreview {
    request: u64,
    pending: bool,
    outdated: bool,
    failed: Option<(VibeFilter, NoAnswer)>,
    last: Option<(VibeFilter, VibePreviewResponse)>,
}

impl MoodPreview {
    /// Starts a new question. Every earlier one is void from here on.
    pub fn ask(&mut self) -> u64 {
        self.request = self.request.wrapping_add(1);
        self.pending = true;
        self.failed = None;
        self.request
    }

    pub fn is_current(&self, request: u64) -> bool {
        self.pending && self.request == request
    }

    /// Takes the reply to `request`. Replies to older questions change nothing.
    pub fn settle(
        &mut self,
        request: u64,
        filter: VibeFilter,
        reply: Result<VibePreviewResponse, NoAnswer>,
    ) {
        if !self.is_current(request) {
            return;
        }
        self.pending = false;
        match reply {
            Ok(response) => {
                self.outdated = false;
                self.last = Some((filter, response));
            }
            Err(why) => self.failed = Some((filter, why)),
        }
    }

    /// The connection went away: nothing on the way counts any more, the last answer is history.
    pub fn interrupt(&mut self) {
        self.request = self.request.wrapping_add(1);
        self.pending = false;
        self.failed = None;
        self.outdated = true;
    }

    /// Another library answers from now on.
    pub fn forget(&mut self) {
        *self = Self {
            request: self.request.wrapping_add(1),
            ..Self::default()
        };
    }

    /// `trouble` is what keeps everybody from being asked, if anything does.
    pub fn stage(&self, filter: &VibeFilter, trouble: Option<NoAnswer>) -> MoodStage {
        let failed = self.failed.as_ref().filter(|(asked, _)| !self.pending && asked == filter);
        let trouble = trouble.or(failed.map(|(_, why)| *why));
        let Some((asked, response)) = &self.last else {
            return trouble.map_or(MoodStage::Checking, MoodStage::FirstFailed);
        };
        let last = response.matching_count;
        if let Some(why) = trouble {
            MoodStage::Stale { last, why }
        } else if self.pending || self.outdated || asked != filter {
            MoodStage::Updating { last }
        } else if response.eligible_total == 0 {
            MoodStage::EmptyLibrary
        } else if last == 0 {
            MoodStage::NoMatch
        } else {
            MoodStage::Match { count: last, total: response.eligible_total }
        }
    }

    /// How many songs the library has, whatever the filters say. Nothing for an empty one, which can
    /// have songs by now.
    pub fn library_songs(&self) -> Option<u32> {
        self.last.as_ref().map(|(_, response)| response.eligible_total).filter(|songs| *songs > 0)
    }

    /// Songs of the last answer, for showing only. Playing them needs [`MoodStage::playable`].
    pub fn samples(&self) -> &[ContextualMixTrack] {
        self.last.as_ref().map_or(&[], |(_, response)| response.tracks.as_slice())
    }
}

/// One press of a play button, with the filters it was pressed for.
#[derive(Debug, Clone, PartialEq)]
pub struct MoodStart {
    pub filter: VibeFilter,
    source: MoodSource,
    press: u64,
    before: (u64, Option<String>),
}

impl MoodStart {
    pub fn request(&self, shuffle_seed: u64) -> VibePreviewRequest {
        VibePreviewRequest {
            filter: self.filter.clone(),
            limit: Some(MOOD_PLAY_LIMIT),
            shuffle_seed: Some(shuffle_seed),
        }
    }
}

/// What became of a press of a play button.
#[derive(Debug, Clone, PartialEq)]
pub enum MoodStartEnd {
    Play(Vec<ContextualMixTrack>),
    /// Nothing matches any more.
    Empty,
    Failed,
    /// The listener has moved on, so the player is left alone.
    Superseded,
}

/// The button a mix was started with. It is the one that works meanwhile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartedWith {
    PlayMix,
    MoodCard,
}

/// The filters, their preview and the start of a mix, the same on every client that uses it.
#[derive(Clone, Copy, PartialEq)]
pub struct MoodMixer {
    pub filter: Signal<VibeFilter>,
    preview: Signal<MoodPreview>,
    capabilities: Signal<Option<VibeCapabilities>>,
    capabilities_failed: Signal<Option<NoAnswer>>,
    source: Memo<MoodSource>,
    attempt: Signal<u64>,
    starting: Signal<Option<(VibeFilter, StartedWith)>>,
    press: Signal<u64>,
}

impl MoodMixer {
    pub fn capabilities(&self) -> Option<VibeCapabilities> {
        self.capabilities.read().clone()
    }

    /// Without the lists of the library there is nothing to choose from, whatever the preview says.
    pub fn stage(&self) -> MoodStage {
        let trouble = self.source.read().trouble();
        if self.capabilities.read().is_some() {
            self.preview.read().stage(&self.filter.read(), trouble)
        } else {
            trouble
                .or(*self.capabilities_failed.read())
                .map_or(MoodStage::Checking, MoodStage::FirstFailed)
        }
    }

    pub fn library_songs(&self) -> Option<u32> {
        self.preview.read().library_songs()
    }

    pub fn samples(&self) -> Vec<ContextualMixTrack> {
        self.preview.read().samples().to_vec()
    }

    /// The filters of a mix on its way, and the button it was started with.
    pub fn starting(&self) -> Option<(VibeFilter, StartedWith)> {
        self.starting.read().clone()
    }

    fn is_starting(&self, filter: &VibeFilter) -> bool {
        self.starting.peek().as_ref().is_some_and(|(mix, _)| mix == filter)
    }

    /// Asks again with the filters as they are now.
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    fn can_play_current(&self) -> bool {
        let trouble = self.source.peek().trouble();
        self.preview.peek().stage(&self.filter.peek(), trouble).playable()
    }

    /// Starts the mix on screen, unless it is not settled or already starting. It takes over from
    /// a mood with other filters.
    pub fn start_current(&mut self, player: PlayerContext) -> Option<MoodStart> {
        let filter = self.filter.peek().clone();
        if self.is_starting(&filter) || !self.can_play_current() {
            return None;
        }
        self.press_play(player, filter, StartedWith::PlayMix)
    }

    /// Starts a named mood and leaves the filters on the page alone. A second mood takes over from
    /// the first.
    pub fn start_mood(&mut self, player: PlayerContext, filter: VibeFilter) -> Option<MoodStart> {
        if self.is_starting(&filter) || self.source.peek().trouble().is_some() {
            return None;
        }
        self.press_play(player, filter, StartedWith::MoodCard)
    }

    fn press_play(
        &mut self,
        player: PlayerContext,
        filter: VibeFilter,
        with: StartedWith,
    ) -> Option<MoodStart> {
        self.press += 1;
        self.starting.set(Some((filter.clone(), with)));
        Some(MoodStart {
            filter,
            source: self.source.peek().clone(),
            press: *self.press.peek(),
            before: player.music_choice(),
        })
    }

    /// Whether the reply to `start` may still take over the player: no newer press, the same
    /// connection, and the listener has left the music and the device alone meanwhile.
    fn still_wanted(&self, player: PlayerContext, start: &MoodStart) -> bool {
        *self.press.peek() == start.press
            && *self.source.peek() == start.source
            && player.music_choice() == start.before
    }

    /// Waits for the songs of `start` and says what to do with them.
    pub async fn finish_start(
        mut self,
        player: PlayerContext,
        start: MoodStart,
        reply: impl Future<Output = Result<VibePreviewResponse, NoAnswer>>,
    ) -> MoodStartEnd {
        let reply = reply.await;
        let wanted = self.still_wanted(player, &start);
        if *self.press.peek() == start.press {
            self.starting.set(None);
        }
        if !wanted {
            return MoodStartEnd::Superseded;
        }
        match reply {
            Ok(response) if !response.tracks.is_empty() => MoodStartEnd::Play(response.tracks),
            Ok(_) => {
                if *self.filter.peek() == start.filter {
                    self.retry();
                }
                MoodStartEnd::Empty
            }
            Err(_) => MoodStartEnd::Failed,
        }
    }
}

/// Keeps the preview in step with the filters.
pub fn use_mood_mixer<Load, Loading, Ask, Asking>(
    initial: impl FnOnce() -> VibeFilter,
    source: impl FnMut() -> MoodSource + 'static,
    load: Load,
    ask: Ask,
) -> MoodMixer
where
    Load: Fn() -> Loading + 'static,
    Loading: Future<Output = Result<VibeCapabilities, NoAnswer>> + 'static,
    Ask: Fn(VibePreviewRequest) -> Asking + Clone + 'static,
    Asking: Future<Output = Result<VibePreviewResponse, NoAnswer>> + 'static,
{
    let filter = use_signal(initial);
    let mut preview = use_signal(MoodPreview::default);
    let mut capabilities = use_signal(|| None::<VibeCapabilities>);
    let mut capabilities_failed = use_signal(|| None::<NoAnswer>);
    let source = use_memo(source);
    let attempt = use_signal(|| 0u64);
    let mut starting = use_signal(|| None::<(VibeFilter, StartedWith)>);
    let press = use_signal(|| 0u64);
    let mut library = use_signal(|| None::<String>);
    let mut loaded_from = use_signal(|| None::<String>);

    use_effect(move || {
        let _ = attempt();
        let MoodSource::Library(asked) = source() else { return };
        let known = loaded_from.peek().as_ref() == Some(&asked);
        // An empty library can have songs by now.
        if known && capabilities.peek().as_ref().is_some_and(|lists| lists.total_tracks > 0) {
            return;
        }
        if !known {
            loaded_from.set(None);
            capabilities.set(None);
        }
        capabilities_failed.set(None);
        let loading = load();
        spawn(async move {
            let loaded = loading.await;
            if source.peek().library() != Some(&asked) {
                return;
            }
            capabilities_failed.set(loaded.as_ref().err().copied());
            if let Ok(lists) = loaded {
                capabilities.set(Some(lists));
                loaded_from.set(Some(asked));
            }
        });
    });

    use_effect(move || {
        let wanted = filter();
        let _ = attempt();
        let MoodSource::Library(name) = source() else {
            starting.set(None);
            preview.write().interrupt();
            return;
        };
        if library.peek().as_ref().is_some_and(|before| *before != name) {
            starting.set(None);
            preview.write().forget();
        }
        if library.peek().as_ref() != Some(&name) {
            library.set(Some(name));
        }
        let request = preview.write().ask();
        let ask = ask.clone();
        spawn(async move {
            crate::sleep_ms(SETTLE_MS).await;
            if !preview.peek().is_current(request) {
                return;
            }
            let reply = ask(VibePreviewRequest {
                filter: wanted.clone(),
                limit: Some(SAMPLE_COUNT),
                shuffle_seed: None,
            })
            .await;
            preview.write().settle(request, wanted, reply);
        });
    });

    MoodMixer {
        filter,
        preview,
        capabilities,
        capabilities_failed,
        source,
        attempt,
        starting,
        press,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::time::Duration;

    use shared::vibe::{quick_moods, AudioAnalysisTier, VibeFeel};
    use tokio::sync::oneshot;

    use crate::components::simple::testing::{click, opening_tag, Buttons};
    use crate::{LocalPlayerProvider, PlayAMoodPanel, PlayerTrack};

    fn feels(feels: &[VibeFeel]) -> VibeFilter {
        VibeFilter {
            feels: feels.to_vec(),
            ..Default::default()
        }
    }

    fn answer(count: u32, songs: usize) -> VibePreviewResponse {
        let song = |index: usize| {
            serde_json::from_value(serde_json::json!({
                "song_id": format!("song-{index}"),
                "title": format!("Song {index}"),
                "artist": "Hollow Pines",
                "owned": true,
            }))
            .unwrap()
        };
        VibePreviewResponse {
            matching_count: count,
            eligible_total: 2_384,
            tier: AudioAnalysisTier::FullAudio,
            summary: String::new(),
            summary_tags: Vec::new(),
            generated_title: String::new(),
            tracks: (0..songs).map(song).collect(),
        }
    }

    #[test]
    fn a_count_is_only_shown_for_the_filters_it_was_asked_for() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut preview = MoodPreview::default();
        let first = preview.ask();
        preview.settle(first, calm.clone(), Ok(answer(142, 6)));
        assert_eq!(
            preview.stage(&calm, None),
            MoodStage::Match { count: 142, total: 2_384 }
        );
        assert_eq!(preview.stage(&warm, None), MoodStage::Updating { last: 142 });
        assert!(!preview.stage(&warm, None).playable());
    }

    #[test]
    fn replies_that_arrive_in_the_wrong_order_do_not_replace_the_newest() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut preview = MoodPreview::default();
        let older = preview.ask();
        let newer = preview.ask();
        preview.settle(newer, warm.clone(), Ok(answer(37, 6)));
        preview.settle(older, calm.clone(), Ok(answer(142, 6)));
        assert_eq!(
            preview.stage(&warm, None),
            MoodStage::Match { count: 37, total: 2_384 }
        );
        preview.settle(older, calm, Err(NoAnswer::Failed));
        assert!(preview.stage(&warm, None).playable());
    }

    #[test]
    fn a_failed_refresh_keeps_the_filters_and_names_the_last_count() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, calm, Ok(answer(142, 6)));
        let request = preview.ask();
        preview.settle(request, warm.clone(), Err(NoAnswer::Failed));
        assert_eq!(
            preview.stage(&warm, None),
            MoodStage::Stale { last: 142, why: NoAnswer::Failed }
        );
        preview.ask();
        assert_eq!(preview.stage(&warm, None), MoodStage::Updating { last: 142 });
    }

    #[test]
    fn the_first_load_shows_no_number_and_can_fail() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        assert_eq!(preview.stage(&any, None), MoodStage::Checking);
        let request = preview.ask();
        assert_eq!(preview.stage(&any, None), MoodStage::Checking);
        preview.settle(request, any.clone(), Err(NoAnswer::Failed));
        assert_eq!(preview.stage(&any, None), MoodStage::FirstFailed(NoAnswer::Failed));
        preview.ask();
        assert_eq!(preview.stage(&any, None), MoodStage::Checking);
    }

    #[test]
    fn a_lost_connection_turns_the_count_into_the_last_one() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, any.clone(), Ok(answer(142, 6)));
        preview.interrupt();
        assert_eq!(
            preview.stage(&any, Some(NoAnswer::OfflineOnly)),
            MoodStage::Stale { last: 142, why: NoAnswer::OfflineOnly }
        );
        assert_eq!(preview.stage(&any, None), MoodStage::Updating { last: 142 });
        assert_eq!(preview.samples().len(), 6);
    }

    #[test]
    fn nothing_matching_is_not_a_failure() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, any.clone(), Ok(answer(0, 0)));
        assert_eq!(preview.stage(&any, None), MoodStage::NoMatch);
        assert!(!preview.stage(&any, None).playable());
    }

    #[test]
    fn an_empty_library_is_not_a_filter_that_matches_nothing() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        let empty = VibePreviewResponse { eligible_total: 0, ..answer(0, 0) };
        preview.settle(request, any.clone(), Ok(empty));
        assert_eq!(preview.stage(&any, None), MoodStage::EmptyLibrary);
    }

    #[test]
    fn the_size_of_the_library_stays_known_whatever_happens_to_a_count() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        assert_eq!(preview.library_songs(), None);
        let request = preview.ask();
        assert_eq!(preview.library_songs(), None);
        preview.settle(request, any.clone(), Ok(answer(0, 0)));
        assert_eq!(preview.library_songs(), Some(2_384));
        let request = preview.ask();
        assert_eq!(preview.library_songs(), Some(2_384));
        preview.settle(request, any.clone(), Err(NoAnswer::Failed));
        assert_eq!(preview.library_songs(), Some(2_384));
        preview.interrupt();
        assert_eq!(preview.library_songs(), Some(2_384));
        let request = preview.ask();
        preview.settle(request, any, Ok(VibePreviewResponse { eligible_total: 0, ..answer(0, 0) }));
        assert_eq!(preview.library_songs(), None);
        preview.forget();
        assert_eq!(preview.library_songs(), None);
    }

    fn capabilities() -> VibeCapabilities {
        VibeCapabilities {
            tier: AudioAnalysisTier::FullAudio,
            analyzed_tracks: 2_384,
            full_profile_tracks: 2_384,
            total_tracks: 2_384,
            indexing_active: false,
            status_note: None,
            available_styles: Vec::new(),
            available_decades: Vec::new(),
            presets: Vec::new(),
        }
    }

    type Answer = Result<VibePreviewResponse, NoAnswer>;
    type Reply = oneshot::Sender<Answer>;

    #[derive(Default)]
    struct Bench {
        asked: Vec<(VibePreviewRequest, Option<Reply>)>,
        source: Option<Signal<MoodSource>>,
        songs: Option<Signal<u64>>,
        mixer: Option<(MoodMixer, PlayerContext)>,
        stage: Option<MoodStage>,
    }

    thread_local! {
        static BENCH: RefCell<Bench> = RefCell::default();
    }

    fn mixer() -> (MoodMixer, PlayerContext) {
        BENCH.with_borrow(|bench| bench.mixer.unwrap())
    }

    fn stage() -> MoodStage {
        BENCH.with_borrow(|bench| bench.stage.unwrap())
    }

    fn asked() -> usize {
        BENCH.with_borrow(|bench| bench.asked.len())
    }

    fn reply(index: usize, response: Answer) {
        let sender = BENCH.with_borrow_mut(|bench| bench.asked[index].1.take().unwrap());
        let _ = sender.send(response);
    }

    async fn ask(request: VibePreviewRequest) -> Answer {
        let (sender, receiver) = oneshot::channel();
        BENCH.with_borrow_mut(|bench| bench.asked.push((request, Some(sender))));
        receiver.await.unwrap_or(Err(NoAnswer::Failed))
    }

    /// Play a Mood as web and desktop put it together.
    #[component]
    fn Mixing() -> Element {
        let player = crate::use_player();
        let source = use_signal(|| MoodSource::Library("home".to_string()));
        let songs = use_signal(|| 2_384u64);
        let mut mixer = use_mood_mixer(
            VibeFilter::default,
            move || source.read().clone(),
            move || async move { Ok(VibeCapabilities { total_tracks: *songs.peek(), ..capabilities() }) },
            ask,
        );
        let play = move |start: Option<MoodStart>| {
            let Some(start) = start else { return };
            let (mood, reply) = (start.filter.clone(), ask(start.request(7)));
            spawn(async move {
                if let MoodStartEnd::Play(songs) = mixer.finish_start(player, start, reply).await {
                    let song = |song: &ContextualMixTrack| PlayerTrack {
                        id: song.song_id.clone(),
                        ..Default::default()
                    };
                    player.play_mood(songs.iter().map(song).collect(), mood);
                }
            });
        };
        let stage = mixer.stage();
        BENCH.with_borrow_mut(|bench| {
            bench.source = Some(source);
            bench.songs = Some(songs);
            bench.mixer = Some((mixer, player));
            bench.stage = Some(stage);
        });
        rsx! {
            PlayAMoodPanel {
                capabilities: mixer.capabilities(),
                filter: (mixer.filter)(),
                stage,
                library_songs: mixer.library_songs(),
                starting: mixer.starting(),
                samples: mixer.samples(),
                saving_mix: false,
                save_error: None,
                on_filter_change: move |next| mixer.filter.set(next),
                on_play: move |()| play(mixer.start_current(player)),
                on_play_mood: move |mood| play(mixer.start_mood(player, mood)),
                on_play_sample: |_| {},
                on_save_living_mix: |_| {},
                on_retry: move |()| mixer.retry(),
                on_go_online: |_| {},
                on_clear_editing_mix: |_| {},
            }
        }
    }

    fn bench() -> VirtualDom {
        bench_with_buttons().0
    }

    fn bench_with_buttons() -> (VirtualDom, Buttons) {
        BENCH.with_borrow_mut(|bench| *bench = Bench::default());
        let mut dom = VirtualDom::new(|| rsx! { LocalPlayerProvider { Mixing {} } });
        let buttons = Buttons::of(&mut dom);
        (dom, buttons)
    }

    /// Lets everything that is due happen, the pause after a changed filter included.
    async fn settle(dom: &mut VirtualDom) {
        let until = tokio::time::Instant::now() + Duration::from_millis(u64::from(SETTLE_MS) + 60);
        while tokio::time::timeout_at(until, dom.wait_for_work()).await.is_ok() {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
    }

    fn come_from(dom: &VirtualDom, next: MoodSource) {
        let mut source = BENCH.with_borrow(|bench| bench.source.unwrap());
        dom.in_scope(ScopeId::ROOT, || source.set(next));
    }

    fn change(dom: &VirtualDom, filter: VibeFilter) {
        dom.in_scope(ScopeId::ROOT, || mixer().0.filter.set(filter));
    }

    #[tokio::test]
    async fn an_older_preview_that_arrives_last_never_sets_the_count() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(2_384, 6)));
        settle(&mut dom).await;

        change(&dom, feels(&[VibeFeel::Chill]));
        settle(&mut dom).await;
        change(&dom, feels(&[VibeFeel::Warm]));
        settle(&mut dom).await;
        assert_eq!(asked(), 3);
        assert_eq!(stage(), MoodStage::Updating { last: 2_384 });

        reply(2, Ok(answer(37, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Match { count: 37, total: 2_384 });
        reply(1, Ok(answer(142, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Match { count: 37, total: 2_384 });
    }

    #[tokio::test]
    async fn quick_changes_ask_only_once() {
        let mut dom = bench();
        for feel in [VibeFeel::Chill, VibeFeel::Warm, VibeFeel::Party] {
            change(&dom, feels(&[feel]));
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
        settle(&mut dom).await;
        BENCH.with_borrow(|bench| {
            assert_eq!(bench.asked.len(), 1);
            assert_eq!(bench.asked[0].0.filter, feels(&[VibeFeel::Party]));
        });
    }

    #[tokio::test]
    async fn retry_asks_again_for_the_filters_on_screen() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Err(NoAnswer::Failed));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::FirstFailed(NoAnswer::Failed));
        dom.in_scope(ScopeId::ROOT, || mixer().0.retry());
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Checking);
        reply(1, Ok(answer(142, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
    }

    #[tokio::test]
    async fn another_library_starts_from_nothing_and_drops_the_reply_of_the_first() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(2_384, 6)));
        settle(&mut dom).await;
        change(&dom, feels(&[VibeFeel::Chill]));
        settle(&mut dom).await;
        come_from(&dom, MoodSource::Library("away".to_string()));
        settle(&mut dom).await;
        reply(1, Ok(answer(142, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Checking);
        reply(2, Ok(answer(9, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Match { count: 9, total: 2_384 });
    }

    #[tokio::test]
    async fn going_offline_voids_the_preview_and_coming_back_asks_again() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(2_384, 6)));
        settle(&mut dom).await;
        come_from(&dom, MoodSource::OfflineOnly);
        settle(&mut dom).await;
        assert_eq!(
            stage(),
            MoodStage::Stale { last: 2_384, why: NoAnswer::OfflineOnly }
        );
        come_from(&dom, MoodSource::Library("home".to_string()));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Updating { last: 2_384 });
        reply(1, Ok(answer(2_385, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
    }

    #[tokio::test]
    async fn every_reason_for_no_answer_is_told_apart_and_only_a_failure_lets_a_mood_start() {
        for (source, why) in [
            (MoodSource::OfflineOnly, NoAnswer::OfflineOnly),
            (MoodSource::NoServer, NoAnswer::NoServer),
        ] {
            let mut dom = bench();
            come_from(&dom, source);
            settle(&mut dom).await;
            assert_eq!(stage(), MoodStage::FirstFailed(why));
            assert!(!stage().moods_can_start());
            let (mut mixer, player) = mixer();
            let start = dom.in_scope(ScopeId::ROOT, || {
                mixer.start_mood(player, feels(&[VibeFeel::Chill]))
            });
            assert_eq!(start, None);
        }
        for why in [NoAnswer::Failed, NoAnswer::SignedOut] {
            let mut dom = bench();
            settle(&mut dom).await;
            reply(0, Err(why));
            settle(&mut dom).await;
            assert_eq!(stage(), MoodStage::FirstFailed(why));
            assert!(stage().moods_can_start());
        }
    }

    #[tokio::test]
    async fn retry_loads_the_lists_of_a_library_that_was_empty() {
        let mut dom = bench();
        let mut songs = BENCH.with_borrow(|bench| bench.songs.unwrap());
        dom.in_scope(ScopeId::ROOT, || songs.set(0));
        settle(&mut dom).await;
        reply(0, Ok(VibePreviewResponse { eligible_total: 0, ..answer(0, 0) }));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::EmptyLibrary);
        dom.in_scope(ScopeId::ROOT, || {
            songs.set(2_384);
            mixer().0.retry();
        });
        settle(&mut dom).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert_eq!(mixer().0.capabilities().unwrap().total_tracks, 2_384);
        });
        reply(1, Ok(answer(142, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
    }

    async fn end_of(
        dom: &mut VirtualDom,
        start: MoodStart,
        response: Answer,
        meanwhile: impl FnOnce(MoodMixer, PlayerContext),
    ) -> MoodStartEnd {
        let (mixer, player) = mixer();
        dom.in_scope(ScopeId::ROOT, || meanwhile(mixer, player));
        let end = std::rc::Rc::new(RefCell::new(None));
        let slot = end.clone();
        dom.in_scope(ScopeId::APP, || {
            spawn(async move {
                let ended = mixer.finish_start(player, start, async move { response }).await;
                *slot.borrow_mut() = Some(ended);
            });
        });
        settle(dom).await;
        let ended = end.borrow_mut().take();
        ended.unwrap()
    }

    #[tokio::test]
    async fn a_mix_starts_once_and_only_for_a_settled_count() {
        let mut dom = bench();
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let start = |dom: &VirtualDom, mixer: &mut MoodMixer| {
            dom.in_scope(ScopeId::ROOT, || mixer.start_current(player))
        };
        assert_eq!(start(&dom, &mut mixer), None);
        reply(0, Ok(answer(142, 6)));
        settle(&mut dom).await;

        let started = start(&dom, &mut mixer).unwrap();
        assert_eq!(started.request(7).limit, Some(MOOD_PLAY_LIMIT));
        assert_eq!(start(&dom, &mut mixer), None);
        let end = end_of(&mut dom, started, Ok(answer(142, 50)), |_, _| {}).await;
        assert!(matches!(end, MoodStartEnd::Play(songs) if songs.len() == 50));
        assert!(start(&dom, &mut mixer).is_some());
    }

    #[tokio::test]
    async fn a_start_gives_way_to_a_newer_one_and_to_other_music() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(142, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let calm = feels(&[VibeFeel::Chill]);

        let first = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)).unwrap();
        let second = dom
            .in_scope(ScopeId::ROOT, || mixer.start_mood(player, calm.clone()))
            .unwrap();
        assert_eq!(
            dom.in_scope(ScopeId::ROOT, || mixer.start_mood(player, calm.clone())),
            None
        );
        let end = end_of(&mut dom, first, Ok(answer(142, 50)), |_, _| {}).await;
        assert_eq!(end, MoodStartEnd::Superseded);
        assert!(dom.in_scope(ScopeId::ROOT, || mixer.starting.peek().is_some()));

        let end = end_of(&mut dom, second, Ok(answer(142, 50)), |_, player| {
            player.play_track(PlayerTrack {
                id: "other".to_string(),
                ..Default::default()
            });
        })
        .await;
        assert_eq!(end, MoodStartEnd::Superseded);
        dom.in_scope(ScopeId::ROOT, || {
            assert!(mixer.starting.peek().is_none());
            assert_eq!(*mixer.filter.peek(), VibeFilter::default());
        });
    }

    #[tokio::test]
    async fn playing_a_mood_leaves_the_filters_on_the_page_and_their_count_alone() {
        let [calm, sunny] = [0, 1].map(|mood| quick_moods().remove(mood).filter);
        let count = MoodStage::Match { count: 37, total: 2_384 };
        for (chosen, is_sunny) in [(sunny, true), (feels(&[VibeFeel::Warm]), false)] {
            let (mut dom, buttons) = bench_with_buttons();
            change(&dom, chosen.clone());
            settle(&mut dom).await;
            reply(0, Ok(answer(37, 6)));
            settle(&mut dom).await;
            let stands = |dom: &VirtualDom, requests: &[&VibeFilter], play: [&str; 2]| {
                assert_eq!(stage(), count);
                assert_eq!(dom.in_scope(ScopeId::ROOT, || mixer().0.filter.peek().clone()), chosen);
                BENCH.with_borrow(|bench| {
                    let asked: Vec<_> = bench.asked.iter().map(|(request, _)| &request.filter).collect();
                    assert_eq!(asked, requests);
                });
                let html = dioxus_ssr::render(dom).replace("&#38;", "&");
                for (mood, selected) in [("Late Night Calm", false), ("Upbeat & Sunny", is_sunny)] {
                    let card = opening_tag(&html, &format!("aria-label=\"Select {mood}\""));
                    assert!(card.contains(&format!("aria-pressed=\"{selected}\"")), "{card}");
                }
                for label in play {
                    assert!(html.contains(&format!("aria-label=\"{label}\"")), "{label}: {html}");
                }
            };

            click(&mut dom, buttons.named("Play Late Night Calm"));
            settle(&mut dom).await;
            stands(&dom, &[&chosen, &calm], ["Play Late Night Calm", "Play Upbeat & Sunny"]);
            reply(1, Ok(answer(142, 50)));
            settle(&mut dom).await;
            stands(&dom, &[&chosen, &calm], ["Pause Late Night Calm", "Play Upbeat & Sunny"]);

            click(&mut dom, buttons.all("Play mix")[0]);
            settle(&mut dom).await;
            let sunny = if is_sunny { "Pause Upbeat & Sunny" } else { "Play Upbeat & Sunny" };
            reply(2, Ok(answer(37, 37)));
            settle(&mut dom).await;
            stands(&dom, &[&chosen, &calm, &chosen], ["Play Late Night Calm", sunny]);
        }
    }

    #[tokio::test]
    async fn play_mix_takes_over_from_a_mood_with_other_filters() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(2_384, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        change(&dom, calm.clone());
        settle(&mut dom).await;
        reply(1, Ok(answer(142, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
        let first = dom
            .in_scope(ScopeId::ROOT, || mixer.start_mood(player, calm.clone()))
            .unwrap();
        // The same mix is on its way already.
        assert_eq!(dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)), None);

        change(&dom, warm.clone());
        settle(&mut dom).await;
        assert_eq!(
            dom.in_scope(ScopeId::ROOT, || mixer.starting()),
            Some((calm, StartedWith::MoodCard))
        );
        reply(2, Ok(answer(37, 6)));
        settle(&mut dom).await;
        let second = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player));
        let second = second.expect("Play mix starts what is on the screen");
        assert_eq!(second.filter, warm);
        let end = end_of(&mut dom, first, Ok(answer(142, 50)), |_, _| {}).await;
        assert_eq!(end, MoodStartEnd::Superseded);
        let end = end_of(&mut dom, second, Ok(answer(37, 37)), |_, _| {}).await;
        assert!(matches!(end, MoodStartEnd::Play(songs) if songs.len() == 37));
    }

    /// What becomes of a mix whose songs arrive after `meanwhile`, with three songs in the queue.
    async fn late_mix(meanwhile: impl FnOnce(PlayerContext)) -> MoodStartEnd {
        let song = |id: &str| PlayerTrack {
            id: id.to_string(),
            ..Default::default()
        };
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(142, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let start = dom.in_scope(ScopeId::ROOT, || {
            player.play_queue(vec![song("a"), song("b"), song("c")], 1);
            mixer.start_current(player).unwrap()
        });
        end_of(&mut dom, start, Ok(answer(142, 50)), |_, player| meanwhile(player)).await
    }

    #[tokio::test]
    async fn a_late_mix_never_replaces_what_the_listener_did_meanwhile() {
        let song = || PlayerTrack {
            id: "added".to_string(),
            ..Default::default()
        };
        type Act = (&'static str, Box<dyn FnOnce(PlayerContext)>);
        let acts: Vec<Act> = vec![
            ("adds a song at the end", Box::new(move |p| p.enqueue_last(song()))),
            ("adds a song after this one", Box::new(move |p| p.enqueue_next(song()))),
            ("adds an album", Box::new(move |p| p.enqueue_last_batch(vec![song(), song()]))),
            ("chooses a song in the queue", Box::new(|p| p.select_queue_index(2))),
            ("presses Next", Box::new(|p| p.next())),
            ("presses Previous", Box::new(|p| p.previous())),
            ("removes a song", Box::new(|p| drop(p.remove_from_queue(2)))),
            ("drops a song", Box::new(|p| drop(p.remove_track_from_queue("c")))),
            ("moves a song", Box::new(|p| p.move_queue_item(2, 0))),
            ("clears what follows", Box::new(|p| drop(p.clear_up_next()))),
            ("starts a radio", Box::new(move |p| p.replace_upcoming(vec![song()]))),
            ("starts something else", Box::new(move |p| p.play_all(vec![song()]))),
            ("pauses the music", Box::new(|p| p.toggle_play_pause())),
            (
                "chooses another device",
                Box::new(|p| p.state_signal().write().remote_device_id = Some("kitchen".into())),
            ),
        ];
        for (act, meanwhile) in acts {
            assert_eq!(late_mix(meanwhile).await, MoodStartEnd::Superseded, "{act}");
        }
    }

    #[tokio::test]
    async fn a_late_mix_plays_when_only_the_music_went_on_by_itself() {
        type Act = (&'static str, fn(PlayerContext));
        let acts: [Act; 5] = [
            ("the song ended", |p| p.track_ended()),
            ("Endless added songs", |p| {
                let expected_generation = p.state_signal().peek().queue_generation;
                p.set_endless(true);
                p.dispatch(crate::PlayerCommand::AppendEndless {
                    tracks: vec![PlayerTrack {
                        id: "more".to_string(),
                        ..Default::default()
                    }],
                    expected_generation,
                });
                assert_eq!(p.state_signal().peek().queue.len(), 4);
            }),
            ("a call paused the music", |p| {
                p.state_signal().write().status = crate::PlaybackStatus::Paused;
            }),
            ("the volume changed", |p| p.set_volume(0.2)),
            ("the listener jumped inside the song", |p| p.seek(12.0)),
        ];
        for (act, meanwhile) in acts {
            let end = late_mix(meanwhile).await;
            assert!(matches!(end, MoodStartEnd::Play(_)), "{act}: {end:?}");
        }
    }

    #[tokio::test]
    async fn an_empty_or_failed_start_is_told_apart_from_songs() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Ok(answer(142, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let start = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)).unwrap();
        assert_eq!(end_of(&mut dom, start, Err(NoAnswer::Failed), |_, _| {}).await, MoodStartEnd::Failed);
        let calm = feels(&[VibeFeel::Chill]);
        let start = dom.in_scope(ScopeId::ROOT, || mixer.start_mood(player, calm)).unwrap();
        assert_eq!(end_of(&mut dom, start, Ok(answer(0, 0)), |_, _| {}).await, MoodStartEnd::Empty);
        assert!(stage().playable(), "the count is of other filters");
        let start = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)).unwrap();
        assert_eq!(
            end_of(&mut dom, start, Ok(answer(0, 0)), |_, _| {}).await,
            MoodStartEnd::Empty
        );
        assert_eq!(stage(), MoodStage::Updating { last: 142 });
    }
}
