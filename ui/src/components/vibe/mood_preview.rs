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

/// Everything the listener can be told about the mix they are shaping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoodStage {
    /// Nothing is known yet.
    Checking,
    /// The very first answer did not arrive.
    FirstFailed,
    /// The filters changed and their answer is on the way.
    Updating { last: u32 },
    /// The filters have no answer: it failed, or there is no connection.
    Stale { last: u32 },
    Match { count: u32, total: u32 },
    NoMatch,
}

impl MoodStage {
    /// Only a settled, positive count can be played, saved or sampled.
    pub const fn playable(self) -> bool {
        matches!(self, Self::Match { .. })
    }
}

/// The last answer, the filters it belongs to, and whether a newer one is on the way.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MoodPreview {
    request: u64,
    pending: bool,
    outdated: bool,
    failed: Option<VibeFilter>,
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

    /// Takes the reply to `request`, `None` for a failure. Replies to older questions change nothing.
    pub fn settle(
        &mut self,
        request: u64,
        filter: VibeFilter,
        reply: Option<VibePreviewResponse>,
    ) {
        if !self.is_current(request) {
            return;
        }
        self.pending = false;
        match reply {
            Some(response) => {
                self.outdated = false;
                self.last = Some((filter, response));
            }
            None => self.failed = Some(filter),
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

    pub fn stage(&self, filter: &VibeFilter, online: bool) -> MoodStage {
        let Some((asked, response)) = &self.last else {
            return if !online || self.failed.as_ref() == Some(filter) {
                MoodStage::FirstFailed
            } else {
                MoodStage::Checking
            };
        };
        let last = response.matching_count;
        if !online || (!self.pending && self.failed.as_ref() == Some(filter)) {
            MoodStage::Stale { last }
        } else if self.pending || self.outdated || asked != filter {
            MoodStage::Updating { last }
        } else if last == 0 {
            MoodStage::NoMatch
        } else {
            MoodStage::Match { count: last, total: response.eligible_total }
        }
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
    library: Option<String>,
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

/// The filters, their preview and the start of a mix, the same on every client that uses it.
#[derive(Clone, Copy, PartialEq)]
pub struct MoodMixer {
    pub filter: Signal<VibeFilter>,
    preview: Signal<MoodPreview>,
    capabilities: Signal<Option<VibeCapabilities>>,
    capabilities_failed: Signal<bool>,
    source: Memo<Option<String>>,
    attempt: Signal<u64>,
    starting: Signal<Option<VibeFilter>>,
    press: Signal<u64>,
}

impl MoodMixer {
    pub fn capabilities(&self) -> Option<VibeCapabilities> {
        self.capabilities.read().clone()
    }

    /// Without the lists of the library there is nothing to choose from, whatever the preview says.
    pub fn stage(&self) -> MoodStage {
        let online = self.online();
        if self.capabilities.read().is_some() {
            self.preview.read().stage(&self.filter.read(), online)
        } else if online && !*self.capabilities_failed.read() {
            MoodStage::Checking
        } else {
            MoodStage::FirstFailed
        }
    }

    pub fn samples(&self) -> Vec<ContextualMixTrack> {
        self.preview.read().samples().to_vec()
    }

    pub fn online(&self) -> bool {
        self.source.read().is_some()
    }

    pub fn starting(&self) -> bool {
        self.starting.read().is_some()
    }

    /// Asks again with the filters as they are now.
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    fn can_play_current(&self) -> bool {
        let online = self.source.peek().is_some();
        self.preview.peek().stage(&self.filter.peek(), online).playable()
    }

    /// Starts the mix on screen, unless it is not settled or already starting.
    pub fn start_current(&mut self, player: PlayerContext) -> Option<MoodStart> {
        if self.starting.peek().is_some() || !self.can_play_current() {
            return None;
        }
        let filter = self.filter.peek().clone();
        self.press_play(player, filter)
    }

    /// Selects a named mood and starts it. A second mood takes over from the first.
    pub fn start_mood(&mut self, player: PlayerContext, filter: VibeFilter) -> Option<MoodStart> {
        if self.starting.peek().as_ref() == Some(&filter) || self.source.peek().is_none() {
            return None;
        }
        if *self.filter.peek() != filter {
            self.filter.set(filter.clone());
        }
        self.press_play(player, filter)
    }

    fn press_play(&mut self, player: PlayerContext, filter: VibeFilter) -> Option<MoodStart> {
        self.press += 1;
        self.starting.set(Some(filter.clone()));
        Some(MoodStart {
            filter,
            library: self.source.peek().clone(),
            press: *self.press.peek(),
            before: player.music_choice(),
        })
    }

    /// Whether the reply to `start` may still take over the player: no newer press, the same
    /// connection, and the listener has left the music and the device alone meanwhile.
    fn still_wanted(&self, player: PlayerContext, start: &MoodStart) -> bool {
        *self.press.peek() == start.press
            && *self.source.peek() == start.library
            && player.music_choice() == start.before
    }

    /// Waits for the songs of `start` and says what to do with them.
    pub async fn finish_start(
        mut self,
        player: PlayerContext,
        start: MoodStart,
        reply: impl Future<Output = Option<VibePreviewResponse>>,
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
            Some(response) if !response.tracks.is_empty() => MoodStartEnd::Play(response.tracks),
            Some(_) => {
                self.retry();
                MoodStartEnd::Empty
            }
            None => MoodStartEnd::Failed,
        }
    }
}

/// Keeps the preview in step with the filters. `source` names the library that answers, `None`
/// while there is no connection to it.
pub fn use_mood_mixer<Load, Loading, Ask, Asking>(
    initial: impl FnOnce() -> VibeFilter,
    source: impl FnMut() -> Option<String> + 'static,
    load: Load,
    ask: Ask,
) -> MoodMixer
where
    Load: Fn() -> Loading + 'static,
    Loading: Future<Output = Option<VibeCapabilities>> + 'static,
    Ask: Fn(VibePreviewRequest) -> Asking + Clone + 'static,
    Asking: Future<Output = Option<VibePreviewResponse>> + 'static,
{
    let filter = use_signal(initial);
    let mut preview = use_signal(MoodPreview::default);
    let mut capabilities = use_signal(|| None::<VibeCapabilities>);
    let mut capabilities_failed = use_signal(|| false);
    let source = use_memo(source);
    let attempt = use_signal(|| 0u64);
    let mut starting = use_signal(|| None::<VibeFilter>);
    let press = use_signal(|| 0u64);
    let mut library = use_signal(|| None::<String>);
    let mut loaded_from = use_signal(|| None::<String>);

    use_effect(move || {
        let _ = attempt();
        let Some(asked) = source() else { return };
        if loaded_from.peek().as_ref() == Some(&asked) {
            return;
        }
        loaded_from.set(None);
        capabilities.set(None);
        capabilities_failed.set(false);
        let loading = load();
        spawn(async move {
            let loaded = loading.await;
            if source.peek().as_ref() != Some(&asked) {
                return;
            }
            capabilities_failed.set(loaded.is_none());
            if loaded.is_some() {
                capabilities.set(loaded);
                loaded_from.set(Some(asked));
            }
        });
    });

    use_effect(move || {
        let wanted = filter();
        let _ = attempt();
        let Some(name) = source() else {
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

    use shared::vibe::{AudioAnalysisTier, VibeFeel};
    use tokio::sync::oneshot;

    use crate::{LocalPlayerProvider, PlayerTrack};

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
        preview.settle(first, calm.clone(), Some(answer(142, 6)));
        assert_eq!(
            preview.stage(&calm, true),
            MoodStage::Match { count: 142, total: 2_384 }
        );
        assert_eq!(preview.stage(&warm, true), MoodStage::Updating { last: 142 });
        assert!(!preview.stage(&warm, true).playable());
    }

    #[test]
    fn replies_that_arrive_in_the_wrong_order_do_not_replace_the_newest() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut preview = MoodPreview::default();
        let older = preview.ask();
        let newer = preview.ask();
        preview.settle(newer, warm.clone(), Some(answer(37, 6)));
        preview.settle(older, calm.clone(), Some(answer(142, 6)));
        assert_eq!(
            preview.stage(&warm, true),
            MoodStage::Match { count: 37, total: 2_384 }
        );
        preview.settle(older, calm, None);
        assert!(preview.stage(&warm, true).playable());
    }

    #[test]
    fn a_failed_refresh_keeps_the_filters_and_names_the_last_count() {
        let (calm, warm) = (feels(&[VibeFeel::Chill]), feels(&[VibeFeel::Warm]));
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, calm, Some(answer(142, 6)));
        let request = preview.ask();
        preview.settle(request, warm.clone(), None);
        assert_eq!(preview.stage(&warm, true), MoodStage::Stale { last: 142 });
        preview.ask();
        assert_eq!(preview.stage(&warm, true), MoodStage::Updating { last: 142 });
    }

    #[test]
    fn the_first_load_shows_no_number_and_can_fail() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        assert_eq!(preview.stage(&any, true), MoodStage::Checking);
        let request = preview.ask();
        assert_eq!(preview.stage(&any, true), MoodStage::Checking);
        preview.settle(request, any.clone(), None);
        assert_eq!(preview.stage(&any, true), MoodStage::FirstFailed);
        assert_eq!(MoodPreview::default().stage(&any, false), MoodStage::FirstFailed);
    }

    #[test]
    fn a_lost_connection_turns_the_count_into_the_last_one() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, any.clone(), Some(answer(142, 6)));
        preview.interrupt();
        assert_eq!(preview.stage(&any, false), MoodStage::Stale { last: 142 });
        assert_eq!(preview.stage(&any, true), MoodStage::Updating { last: 142 });
        assert_eq!(preview.samples().len(), 6);
    }

    #[test]
    fn nothing_matching_is_not_a_failure() {
        let any = VibeFilter::default();
        let mut preview = MoodPreview::default();
        let request = preview.ask();
        preview.settle(request, any.clone(), Some(answer(0, 0)));
        assert_eq!(preview.stage(&any, true), MoodStage::NoMatch);
        assert!(!preview.stage(&any, true).playable());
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

    type Reply = oneshot::Sender<Option<VibePreviewResponse>>;

    #[derive(Default)]
    struct Bench {
        asked: Vec<(VibeFilter, Option<Reply>)>,
        library: Option<Signal<Option<String>>>,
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

    fn reply(index: usize, response: Option<VibePreviewResponse>) {
        let sender = BENCH.with_borrow_mut(|bench| bench.asked[index].1.take().unwrap());
        let _ = sender.send(response);
    }

    #[component]
    fn Mixing() -> Element {
        let player = crate::use_player();
        let library = use_signal(|| Some("home".to_string()));
        let mixer = use_mood_mixer(
            VibeFilter::default,
            move || library.read().clone(),
            || async { Some(capabilities()) },
            |request| async move {
                let (sender, receiver) = oneshot::channel();
                BENCH.with_borrow_mut(|bench| bench.asked.push((request.filter, Some(sender))));
                receiver.await.ok().flatten()
            },
        );
        let stage = mixer.stage();
        BENCH.with_borrow_mut(|bench| {
            bench.library = Some(library);
            bench.mixer = Some((mixer, player));
            bench.stage = Some(stage);
        });
        rsx! {}
    }

    fn bench() -> VirtualDom {
        BENCH.with_borrow_mut(|bench| *bench = Bench::default());
        let mut dom = VirtualDom::new(|| rsx! { LocalPlayerProvider { Mixing {} } });
        dom.rebuild_in_place();
        dom
    }

    /// Lets everything that is due happen, the pause after a changed filter included.
    async fn settle(dom: &mut VirtualDom) {
        let until = tokio::time::Instant::now() + Duration::from_millis(u64::from(SETTLE_MS) + 60);
        while tokio::time::timeout_at(until, dom.wait_for_work()).await.is_ok() {
            dom.render_immediate(&mut dioxus::core::NoOpMutations);
        }
        dom.render_immediate(&mut dioxus::core::NoOpMutations);
    }

    fn change(dom: &VirtualDom, filter: VibeFilter) {
        dom.in_scope(ScopeId::ROOT, || mixer().0.filter.set(filter));
    }

    #[tokio::test]
    async fn an_older_preview_that_arrives_last_never_sets_the_count() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Some(answer(2_384, 6)));
        settle(&mut dom).await;

        change(&dom, feels(&[VibeFeel::Chill]));
        settle(&mut dom).await;
        change(&dom, feels(&[VibeFeel::Warm]));
        settle(&mut dom).await;
        assert_eq!(asked(), 3);
        assert_eq!(stage(), MoodStage::Updating { last: 2_384 });

        reply(2, Some(answer(37, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Match { count: 37, total: 2_384 });
        reply(1, Some(answer(142, 6)));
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
            assert_eq!(bench.asked[0].0, feels(&[VibeFeel::Party]));
        });
    }

    #[tokio::test]
    async fn retry_asks_again_for_the_filters_on_screen() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, None);
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::FirstFailed);
        dom.in_scope(ScopeId::ROOT, || mixer().0.retry());
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Checking);
        reply(1, Some(answer(142, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
    }

    #[tokio::test]
    async fn another_library_starts_from_nothing_and_drops_the_reply_of_the_first() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Some(answer(2_384, 6)));
        settle(&mut dom).await;
        change(&dom, feels(&[VibeFeel::Chill]));
        settle(&mut dom).await;
        let mut library = BENCH.with_borrow(|bench| bench.library.unwrap());
        dom.in_scope(ScopeId::ROOT, || library.set(Some("away".to_string())));
        settle(&mut dom).await;
        reply(1, Some(answer(142, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Checking);
        reply(2, Some(answer(9, 6)));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Match { count: 9, total: 2_384 });
    }

    #[tokio::test]
    async fn going_offline_voids_the_preview_and_coming_back_asks_again() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Some(answer(2_384, 6)));
        settle(&mut dom).await;
        let mut library = BENCH.with_borrow(|bench| bench.library.unwrap());
        dom.in_scope(ScopeId::ROOT, || library.set(None));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Stale { last: 2_384 });
        dom.in_scope(ScopeId::ROOT, || library.set(Some("home".to_string())));
        settle(&mut dom).await;
        assert_eq!(stage(), MoodStage::Updating { last: 2_384 });
        reply(1, Some(answer(2_385, 6)));
        settle(&mut dom).await;
        assert!(stage().playable());
    }

    async fn end_of(
        dom: &mut VirtualDom,
        start: MoodStart,
        response: Option<VibePreviewResponse>,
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
        reply(0, Some(answer(142, 6)));
        settle(&mut dom).await;

        let started = start(&dom, &mut mixer).unwrap();
        assert_eq!(started.request(7).limit, Some(MOOD_PLAY_LIMIT));
        assert_eq!(start(&dom, &mut mixer), None);
        let end = end_of(&mut dom, started, Some(answer(142, 50)), |_, _| {}).await;
        assert!(matches!(end, MoodStartEnd::Play(songs) if songs.len() == 50));
        assert!(start(&dom, &mut mixer).is_some());
    }

    #[tokio::test]
    async fn a_start_gives_way_to_a_newer_one_and_to_other_music() {
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Some(answer(142, 6)));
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
        let end = end_of(&mut dom, first, Some(answer(142, 50)), |_, _| {}).await;
        assert_eq!(end, MoodStartEnd::Superseded);
        assert!(dom.in_scope(ScopeId::ROOT, || mixer.starting.peek().is_some()));

        let end = end_of(&mut dom, second, Some(answer(142, 50)), |_, player| {
            player.play_track(PlayerTrack {
                id: "other".to_string(),
                ..Default::default()
            });
        })
        .await;
        assert_eq!(end, MoodStartEnd::Superseded);
        dom.in_scope(ScopeId::ROOT, || {
            assert!(mixer.starting.peek().is_none());
            assert_eq!(*mixer.filter.peek(), calm);
        });
    }

    /// What becomes of a mix whose songs arrive after `meanwhile`, with three songs in the queue.
    async fn late_mix(meanwhile: impl FnOnce(PlayerContext)) -> MoodStartEnd {
        let song = |id: &str| PlayerTrack {
            id: id.to_string(),
            ..Default::default()
        };
        let mut dom = bench();
        settle(&mut dom).await;
        reply(0, Some(answer(142, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let start = dom.in_scope(ScopeId::ROOT, || {
            player.play_queue(vec![song("a"), song("b"), song("c")], 1);
            mixer.start_current(player).unwrap()
        });
        end_of(&mut dom, start, Some(answer(142, 50)), |_, player| meanwhile(player)).await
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
            ("removes a song", Box::new(|p| p.remove_from_queue(2))),
            ("drops a song", Box::new(|p| p.remove_track_from_queue("c"))),
            ("moves a song", Box::new(|p| p.move_queue_item(2, 0))),
            ("clears the queue", Box::new(|p| p.clear_queue())),
            ("starts a radio", Box::new(move |p| p.replace_upcoming(vec![song()]))),
            ("starts something else", Box::new(move |p| p.play_all(vec![song()]))),
            ("pauses the music", Box::new(|p| p.toggle_play_pause())),
            ("takes a drop back", Box::new(move |p| p.insert_track_at(1, song()))),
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
        reply(0, Some(answer(142, 6)));
        settle(&mut dom).await;
        let (mut mixer, player) = mixer();
        let start = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)).unwrap();
        assert_eq!(end_of(&mut dom, start, None, |_, _| {}).await, MoodStartEnd::Failed);
        let start = dom.in_scope(ScopeId::ROOT, || mixer.start_current(player)).unwrap();
        assert_eq!(
            end_of(&mut dom, start, Some(answer(0, 0)), |_, _| {}).await,
            MoodStartEnd::Empty
        );
        assert_eq!(stage(), MoodStage::Updating { last: 142 });
    }
}
