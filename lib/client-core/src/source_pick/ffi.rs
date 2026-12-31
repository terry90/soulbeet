//! The Download options page as Kotlin sees it.

use std::sync::{Arc, Mutex};

use shared::backends;
use shared::download::{DirectSearchScope, DownloadQuery, DownloadableGroup, DownloadableItem};
use shared::metadata::{Album, Track};
use shared::source_pick::{
    named_quality, AllQueued, AllTicked, BarAction, Doubt, HeadingKind, LeftOut, Missing, NoAnswer,
    PickBar, PickCard, PickResult, PickSong, PickView, Reason, ReasonKind, RefusalReason,
    SongAnswer, SongState, SourceSort,
};

use super::{locked, App, Controller};
use crate::ffi::{FfiAcquireChoiceCandidate, FfiError, FfiTransferProblem, SoulbeetCoreHandle};

/// What sources are looked for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickTarget {
    Album {
        id: String,
        title: String,
        artist: String,
    },
    Song {
        title: String,
        artist: String,
        album: Option<String>,
        recording_mbid: Option<String>,
        seconds: Option<u32>,
        /// Those of the row of the catalog the song was asked from.
        key: Option<String>,
        disc: Option<u32>,
        position: Option<u32>,
    },
    /// What a listener typed on the page of Direct search.
    Words {
        text: String,
        scope: FfiDirectScope,
        /// The only services to ask, or none for every one that can look for a text.
        services: Vec<String>,
    },
}

/// Whole folders, or files one by one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiDirectScope {
    Folders,
    Files,
}

impl From<FfiDirectScope> for DirectSearchScope {
    fn from(scope: FfiDirectScope) -> Self {
        match scope {
            FfiDirectScope::Folders => Self::Folders,
            FfiDirectScope::Files => Self::Files,
        }
    }
}

/// A service Direct search can ask.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiDirectService {
    pub id: String,
    pub name: String,
    /// It searches for one text after the other.
    pub is_slow: bool,
}

/// Those of the services that are on which can look for a text.
pub(super) fn direct_services(on: &[String]) -> Vec<FfiDirectService> {
    (on.iter().filter(|id| backends::supports_direct_search(id)))
        .map(|id| FfiDirectService {
            name: backends::name(id).to_string(),
            is_slow: id == shared::airdcpp::BACKEND_ID,
            id: id.clone(),
        })
        .collect()
}

/// What a search of the server on its own already found for it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPickFound {
    pub search_id: String,
    pub candidates: Vec<FfiAcquireChoiceCandidate>,
}

/// The server knows the songs of an album only by an id of one of its catalogs.
fn in_catalog(id: &str) -> bool {
    match id.strip_prefix("deezer:album:") {
        Some(number) => number.parse::<u64>().is_ok(),
        None => uuid::Uuid::try_parse(id).is_ok(),
    }
}

impl From<DownloadQuery> for FfiPickTarget {
    fn from(wanted: DownloadQuery) -> Self {
        let track = wanted.tracks.into_iter().next();
        match (wanted.album, track) {
            (Some(album), _) => Self::Album {
                id: album.id,
                title: album.title,
                artist: album.artist,
            },
            (None, track) => Self::Song {
                seconds: track.as_ref().and_then(|track| track.duration_secs()),
                title: track
                    .as_ref()
                    .map(|track| track.title.clone())
                    .unwrap_or_default(),
                artist: track
                    .as_ref()
                    .map(|track| track.artist.clone())
                    .unwrap_or_default(),
                album: track.as_ref().and_then(|track| track.album_title.clone()),
                disc: track.as_ref().and_then(|track| track.disc),
                position: track.as_ref().and_then(|track| track.position),
                key: track.as_ref().and_then(|track| track.key.clone()),
                recording_mbid: track.and_then(|track| track.mbid),
            },
        }
    }
}

impl From<FfiPickTarget> for DownloadQuery {
    fn from(target: FfiPickTarget) -> Self {
        match target {
            FfiPickTarget::Album { id, title, artist } if in_catalog(id.trim()) => {
                Self::new(Vec::new()).album(Album {
                    id: id.trim().to_string(),
                    title,
                    artist,
                    release_date: None,
                    mbid: None,
                    cover_url: None,
                    release_types: None,
                    first_release_date: None,
                })
            }
            FfiPickTarget::Album { title, artist, .. } => Self::direct(
                format!("{} {}", artist.trim(), title.trim()).trim(),
                DirectSearchScope::Folders,
            ),
            FfiPickTarget::Song {
                title,
                artist,
                album,
                recording_mbid,
                seconds,
                key,
                disc,
                position,
            } => {
                let mbid = recording_mbid.filter(|mbid| !mbid.trim().is_empty());
                Self::new(vec![Track {
                    id: mbid
                        .clone()
                        .unwrap_or_else(|| format!("manual:{artist}:{title}")),
                    title,
                    artist,
                    album_id: None,
                    album_title: album.filter(|album| !album.trim().is_empty()),
                    release_date: None,
                    duration: (seconds.filter(|&seconds| seconds > 0))
                        .map(|seconds| format!("{}:{:02}", seconds / 60, seconds % 60)),
                    mbid,
                    release_mbid: None,
                    key,
                    disc,
                    position,
                }])
            }
            FfiPickTarget::Words { text, scope, .. } => Self::direct(text.trim(), scope.into()),
        }
    }
}

fn group_of(found: FfiAcquireChoiceCandidate, items: Vec<DownloadableItem>) -> DownloadableGroup {
    DownloadableGroup {
        source: found.source,
        group_id: found.group_id,
        title: found.title,
        artist: found.artist,
        item_count: found.item_count as usize,
        expected_count: found.expected_count,
        total_size: found.total_size,
        quality: found.quality,
        score: found.score,
        items,
    }
}

/// A source whose files the server did not say.
fn earlier_card(found: FfiAcquireChoiceCandidate) -> FfiPickCard {
    let backend = found.backend.unwrap_or_default();
    FfiPickCard {
        key: format!("{} {}", found.source, found.group_id),
        title: found.title,
        artist: found.artist,
        service: backends::name(&backend).to_string(),
        credit: None,
        best: false,
        starts_lossy: false,
        quality: named_quality(&found.quality),
        tracks: found.item_count,
        expected: found.expected_count.filter(|&songs| songs > 1),
        bytes: found.total_size,
        speed: None,
        owner: None,
        free_slot: None,
        queue: None,
        page: None,
        open: false,
        all: FfiPickAll::NoBox,
        songs: Vec::new(),
    }
}

/// What is known of a target before it is searched for.
#[derive(Default)]
pub(super) struct Known {
    pub(super) sources: Option<(String, Vec<DownloadableGroup>)>,
    /// The services to look in, while there are no sources.
    pub(super) among: Vec<String>,
    /// What cannot be sent, as nobody said which files it has.
    pub(super) earlier: Vec<FfiPickCard>,
}

pub(super) fn known_from(found: Option<FfiPickFound>) -> Known {
    let Some(FfiPickFound {
        search_id,
        candidates,
    }) = found
    else {
        return Known::default();
    };
    let mut among: Vec<String> = Vec::new();
    for backend in candidates.iter().filter_map(|found| found.backend.as_ref()) {
        if !backend.is_empty() && !among.contains(backend) {
            among.push(backend.clone());
        }
    }
    let (mut groups, mut earlier) = (Vec::new(), Vec::new());
    for candidate in candidates {
        let items: Vec<DownloadableItem> = (candidate.raw_items_json.iter())
            .filter_map(|item| serde_json::from_str(item).ok())
            .collect();
        match items.is_empty() {
            true => earlier.push(earlier_card(candidate)),
            false => groups.push(group_of(candidate, items)),
        }
    }
    Known {
        sources: (!groups.is_empty()).then_some((search_id, groups)),
        among,
        earlier,
    }
}

/// Told from any thread. It may call the page back.
#[uniffi::export(callback_interface)]
pub trait SourcePickListener: Send + Sync {
    fn on_changed(&self);
    /// The server answered, or Transfers did. `queued` when no song is missing any more.
    fn on_answered(&self, queued: Option<FfiPickQueued>);
}

/// The state behind one Download options page. It goes on until it is let go of.
#[derive(uniffi::Object)]
pub struct SourcePickHandle {
    page: Arc<Controller>,
    earlier: Mutex<Vec<FfiPickCard>>,
}

#[uniffi::export]
impl SoulbeetCoreHandle {
    /// Looks for sources, unless `found` already names some.
    pub fn open_source_pick(
        &self,
        target: FfiPickTarget,
        found: Option<FfiPickFound>,
        listener: Box<dyn SourcePickListener>,
    ) -> Arc<SourcePickHandle> {
        let mut known = known_from(found);
        if let FfiPickTarget::Words { services, .. } = &target {
            known.among.clone_from(services);
        }
        let core = self.core();
        let app = App {
            server: core.sources().ok().cloned(),
            transfers: core.transfers_client().subscribe_snapshot(),
            session: self.source_picks.clone(),
            runtime: self.runtime_handle(),
        };
        let page = Controller::open(target.into(), known.sources, known.among, app, listener);
        Arc::new(SourcePickHandle {
            page,
            earlier: Mutex::new(known.earlier),
        })
    }

    /// The services Direct search can ask.
    pub async fn direct_search_services(&self) -> Result<Vec<FfiDirectService>, FfiError> {
        let core = self.core().clone();
        self.run_async(async move {
            let on = core.sources()?.services().await?;
            Ok(direct_services(&on))
        })
        .await
    }
}

#[uniffi::export]
impl SourcePickHandle {
    pub fn view(&self) -> FfiPickView {
        let mut view = FfiPickView::from(self.page.view());
        if view.sources == 0 && view.other_source.is_none() {
            view.earlier.clone_from(&locked(&self.earlier));
        }
        view
    }

    pub fn toggle_card(&self, card: String) {
        self.page
            .change(|pick, record| pick.toggle_card(record, &card));
    }

    pub fn toggle_song(&self, song: String) {
        self.page
            .change(|pick, record| pick.toggle_song(record, &song));
    }

    pub fn toggle_all(&self, card: String) {
        self.page
            .change(|pick, record| pick.toggle_all(record, &card));
    }

    pub fn set_sort(&self, sort: FfiPickSort) {
        self.page
            .change(|pick, record| pick.set_sort(record, sort.into()));
    }

    /// Shows the sources of one service, or of every one.
    pub fn set_service(&self, service: Option<String>) {
        self.page
            .change(|pick, record| pick.set_service(record, service));
    }

    /// Asks a service again that did not answer.
    pub fn ask_again(&self, service: String) {
        self.page.ask_again(service);
    }

    pub fn search_again(&self) {
        self.page.search_again();
    }

    /// Whether a press on the bar counts. Ask it of every press, also of one on a locked button.
    /// `held_ms` before now its finger or key went down.
    pub fn takes_press(&self, action: FfiPickAction, held_ms: u64) -> bool {
        self.page.takes_press(action.into(), held_ms)
    }

    /// The listener opens the page once more, maybe with what the server `found` since.
    pub fn opened_again(&self, found: Option<FfiPickFound>) {
        let known = found.map(|found| known_from(Some(found)));
        let sources = known.and_then(|known| {
            *locked(&self.earlier) = known.earlier;
            known.sources
        });
        self.page.opens_again(sources);
    }

    /// Its view is shown again, and nothing is searched for anew.
    pub fn came_into_sight(&self) {
        self.page.comes_into_sight(true);
    }

    /// Nobody sees it any more, so it need not know at once what fails.
    pub fn put_away(&self) {
        self.page.comes_into_sight(false);
    }

    pub fn download(&self) {
        self.page.download();
    }

    /// Sends the songs again that their source takes now.
    pub fn retry(&self) {
        self.page.retry();
    }

    pub fn choose_other_source(&self) {
        self.page.choose_other_source();
    }

    /// Back to the result. Gives the song to go back to.
    pub fn leave_other_source(&self) -> Option<String> {
        self.page
            .change(|pick, record| pick.leave_other_source(record))
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPickView {
    /// The songs another source is looked for, while it is.
    pub other_source: Option<FfiPickMissing>,
    /// Sources may still come in.
    pub searching: bool,
    /// The services answered, and have nothing.
    pub nothing_found: bool,
    /// Why there is no source, when that does not mean that there is none. It stays while they are
    /// asked again.
    pub no_answer: Option<FfiPickNoAnswer>,
    pub left_out: Option<FfiPickLeftOut>,
    /// How many sources were found, also those a filter hides.
    pub sources: u32,
    /// The services that did not answer.
    pub unavailable: Vec<FfiPickService>,
    /// The names of all services that were asked.
    pub asked: Vec<String>,
    pub sort: FfiPickSort,
    /// The id of the only service shown.
    pub service: Option<String>,
    /// The services that found something.
    pub services: Vec<FfiPickService>,
    /// How many filters are not as they were when the page opened.
    pub active_filters: u32,
    pub cards: Vec<FfiPickCard>,
    /// What was found before and cannot be sent, while there is nothing else.
    pub earlier: Vec<FfiPickCard>,
    /// An answer is awaited: nothing can be ticked or sent.
    pub sending: bool,
    /// It knows of songs that were sent and are not settled, so it must not be forgotten.
    pub has_open_songs: bool,
    pub bar: FfiPickBar,
}

impl From<PickView> for FfiPickView {
    fn from(v: PickView) -> Self {
        Self {
            other_source: v.other_source.map(Into::into),
            searching: v.searching,
            nothing_found: v.nothing_found,
            no_answer: v.no_answer.map(Into::into),
            left_out: v.left_out.map(Into::into),
            sources: count(v.sources),
            unavailable: (v.unavailable.into_iter())
                .map(|service| FfiPickService {
                    id: service.id,
                    name: service.name,
                    sources: 0,
                })
                .collect(),
            asked: v.asked,
            sort: v.filters.sort.into(),
            service: v.filters.service,
            services: (v.filters.services.into_iter())
                .map(|(service, sources)| FfiPickService {
                    id: service.id,
                    name: service.name,
                    sources: count(sources),
                })
                .collect(),
            active_filters: count(v.filters.active),
            cards: v.cards.into_iter().map(Into::into).collect(),
            earlier: Vec::new(),
            sending: v.sending,
            has_open_songs: v.has_open_songs,
            bar: v.bar.into(),
        }
    }
}

fn count(many: usize) -> u32 {
    u32::try_from(many).unwrap_or(u32::MAX)
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickMissing {
    /// The song, when it is only one.
    pub title: Option<String>,
    pub songs: u32,
    /// How many songs are queued besides, when it is all of the others.
    pub others_queued: u32,
}

impl From<Missing> for FfiPickMissing {
    fn from(v: Missing) -> Self {
        Self {
            title: v.title,
            songs: count(v.songs),
            others_queued: count(v.others_queued),
        }
    }
}

/// Why some services were not asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickLeftOut {
    /// They have lossy files only, which the listener never takes.
    Lossy,
    /// None of them can look for a text.
    NoDirectSearch,
    /// None is switched on.
    NoneOn,
}

impl From<LeftOut> for FfiPickLeftOut {
    fn from(v: LeftOut) -> Self {
        match v {
            LeftOut::Lossy => Self::Lossy,
            LeftOut::NoDirectSearch => Self::NoDirectSearch,
            LeftOut::NoneOn => Self::NoneOn,
        }
    }
}

/// Nobody looked, so nobody can say there is nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickNoAnswer {
    /// No service is switched on.
    NoneOn,
    /// None of those that are on can be asked this. `left_out` says why.
    NoneFits,
    /// All of them took too long.
    TimedOut,
    Failed,
}

impl From<NoAnswer> for FfiPickNoAnswer {
    fn from(v: NoAnswer) -> Self {
        match v {
            NoAnswer::NoneOn => Self::NoneOn,
            NoAnswer::NoneFits => Self::NoneFits,
            NoAnswer::TimedOut => Self::TimedOut,
            NoAnswer::Failed => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickService {
    pub id: String,
    pub name: String,
    pub sources: u32,
}

/// What the bar offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickAction {
    Download,
    SearchAgain,
    Cancel,
    Retry,
    OtherSource,
    ViewTransfers,
}

impl From<FfiPickAction> for BarAction {
    fn from(v: FfiPickAction) -> Self {
        match v {
            FfiPickAction::Download => Self::Download,
            FfiPickAction::SearchAgain => Self::SearchAgain,
            FfiPickAction::Cancel => Self::Cancel,
            FfiPickAction::Retry => Self::Retry,
            FfiPickAction::OtherSource => Self::OtherSource,
            FfiPickAction::ViewTransfers => Self::ViewTransfers,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickSort {
    BestMatch,
    Fastest,
    MostTracks,
    FreeSlot,
    Lossless,
}

impl From<SourceSort> for FfiPickSort {
    fn from(v: SourceSort) -> Self {
        match v {
            SourceSort::BestMatch => Self::BestMatch,
            SourceSort::Fastest => Self::Fastest,
            SourceSort::MostTracks => Self::MostTracks,
            SourceSort::FreeSlot => Self::FreeSlot,
            SourceSort::Lossless => Self::Lossless,
        }
    }
}

impl From<FfiPickSort> for SourceSort {
    fn from(v: FfiPickSort) -> Self {
        match v {
            FfiPickSort::BestMatch => Self::BestMatch,
            FfiPickSort::Fastest => Self::Fastest,
            FfiPickSort::MostTracks => Self::MostTracks,
            FfiPickSort::FreeSlot => Self::FreeSlot,
            FfiPickSort::Lossless => Self::Lossless,
        }
    }
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FfiPickCard {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub service: String,
    /// Who has to be credited for what the service found.
    pub credit: Option<String>,
    pub best: bool,
    /// The first card of a service that has lossy files only.
    pub starts_lossy: bool,
    pub quality: String,
    pub tracks: u32,
    /// How many songs were asked for, when there are more than one.
    pub expected: Option<u32>,
    pub bytes: u64,
    /// Bytes per second.
    pub speed: Option<u64>,
    pub owner: Option<String>,
    pub free_slot: Option<bool>,
    pub queue: Option<u64>,
    /// Its page on the service's site.
    pub page: Option<String>,
    pub open: bool,
    pub all: FfiPickAll,
    pub songs: Vec<FfiPickSong>,
}

impl From<PickCard> for FfiPickCard {
    fn from(v: PickCard) -> Self {
        Self {
            key: v.key,
            title: v.title,
            artist: v.artist,
            service: v.service.name,
            credit: v.credit.map(String::from),
            best: v.best,
            starts_lossy: v.starts_lossy,
            quality: v.quality,
            tracks: count(v.songs.len()),
            expected: v.expected,
            bytes: v.bytes,
            speed: v.speed,
            owner: v.owner,
            free_slot: v.free_slot,
            queue: v.queue,
            page: v.page,
            open: v.open,
            all: v.all.into(),
            songs: v.songs.into_iter().map(Into::into).collect(),
        }
    }
}

/// The box above the songs of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickAll {
    /// No song, or only one, is left to tick.
    NoBox,
    None,
    Some,
    All,
}

impl From<AllTicked> for FfiPickAll {
    fn from(v: AllTicked) -> Self {
        match v {
            AllTicked::NoBox => Self::NoBox,
            AllTicked::None => Self::None,
            AllTicked::Some => Self::Some,
            AllTicked::All => Self::All,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickSong {
    pub key: String,
    pub title: String,
    pub file: Option<String>,
    pub seconds: Option<u32>,
    pub bytes: Option<u64>,
    pub state: FfiPickSongState,
}

impl From<PickSong> for FfiPickSong {
    fn from(v: PickSong) -> Self {
        Self {
            key: v.key,
            title: v.title,
            file: v.file,
            seconds: v.seconds,
            bytes: v.bytes,
            state: v.state.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickSongState {
    Open,
    Ticked,
    /// From another page.
    Sending,
    Queued,
    AlreadyDownloading,
    NotConfirmed,
    NotShared,
    Busy,
    NotSent,
}

impl From<SongState> for FfiPickSongState {
    fn from(v: SongState) -> Self {
        match v {
            SongState::Box { ticked: false } => Self::Open,
            SongState::Box { ticked: true } => Self::Ticked,
            SongState::Sending => Self::Sending,
            SongState::Answered(SongAnswer::Queued) => Self::Queued,
            SongState::Answered(SongAnswer::AlreadyRunning) => Self::AlreadyDownloading,
            SongState::Answered(SongAnswer::Unconfirmed(
                Doubt::NoAnswer | Doubt::InFlight | Doubt::OtherListener,
            )) => Self::NotConfirmed,
            SongState::Answered(SongAnswer::Refused(refusal)) => match refusal.reason {
                RefusalReason::NotShared => Self::NotShared,
                RefusalReason::Busy => Self::Busy,
                RefusalReason::Problem(_)
                | RefusalReason::Code(_)
                | RefusalReason::NeverArrived => Self::NotSent,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickBar {
    Choose {
        /// How many songs Download sends.
        songs: u32,
        /// The services they come from.
        services: Vec<String>,
        /// The names say something the cards in sight do not.
        name_services: bool,
        /// Nothing can be sent before a music folder is set.
        folder_missing: bool,
    },
    Result {
        result: FfiPickResult,
    },
}

impl From<PickBar> for FfiPickBar {
    fn from(v: PickBar) -> Self {
        match v {
            PickBar::Choose {
                songs,
                services,
                name_services,
                folder_missing,
            } => Self::Choose {
                songs: count(songs),
                services,
                name_services,
                folder_missing,
            },
            PickBar::Result(result) => Self::Result {
                result: result.into(),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickResult {
    pub heading: FfiPickHeading,
    /// How many songs are new in the queue. None is said when it is 0.
    pub queued: u32,
    /// How many are not there.
    pub songs: u32,
    pub reasons: Vec<FfiPickReason>,
    /// How many songs Retry sends, now or once `wait` is over.
    pub retry: u32,
    /// Seconds until Retry can be pressed.
    pub wait: Option<u32>,
    /// How many songs need another source.
    pub other_source: u32,
    /// Whether Transfers has something to show for it.
    pub transfers: bool,
}

impl From<PickResult> for FfiPickResult {
    fn from(v: PickResult) -> Self {
        Self {
            heading: v.heading.kind.into(),
            queued: count(v.heading.queued),
            songs: count(v.heading.songs),
            reasons: v.reasons.into_iter().map(Into::into).collect(),
            retry: count(v.retry),
            wait: v.wait,
            other_source: count(v.other_source),
            transfers: v.transfers,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickHeading {
    NeedsSource,
    NotSent,
    NotConfirmed,
    NothingQueued,
}

impl From<HeadingKind> for FfiPickHeading {
    fn from(v: HeadingKind) -> Self {
        match v {
            HeadingKind::NeedsSource => Self::NeedsSource,
            HeadingKind::NotSent => Self::NotSent,
            HeadingKind::NotConfirmed => Self::NotConfirmed,
            HeadingKind::NothingQueued => Self::NothingQueued,
        }
    }
}

/// Why some songs are not in the queue.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickReason {
    pub why: FfiPickWhy,
    /// The song, when it is only one.
    pub title: Option<String>,
    pub songs: u32,
    /// Seconds until their source takes them again.
    pub wait: Option<u32>,
}

impl From<Reason> for FfiPickReason {
    fn from(v: Reason) -> Self {
        Self {
            why: v.kind.into(),
            title: v.title,
            songs: count(v.songs),
            wait: v.wait,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FfiPickWhy {
    NotShared,
    Busy,
    MayBeOnItsWay,
    /// Somebody else on this server downloads it.
    OtherListener,
    Problem {
        problem: FfiTransferProblem,
    },
    /// The wire name of a failure code.
    Code {
        code: String,
    },
    /// The server knows nothing of it.
    NeverArrived,
}

impl From<ReasonKind> for FfiPickWhy {
    fn from(v: ReasonKind) -> Self {
        match v {
            ReasonKind::NotShared => Self::NotShared,
            ReasonKind::Busy => Self::Busy,
            ReasonKind::MayBeOnItsWay => Self::MayBeOnItsWay,
            ReasonKind::OtherListener => Self::OtherListener,
            ReasonKind::Problem(problem) => Self::Problem {
                problem: problem.into(),
            },
            ReasonKind::Code(code) => Self::Code {
                code: code.as_str().to_string(),
            },
            ReasonKind::NeverArrived => Self::NeverArrived,
        }
    }
}

/// Every song asked for is queued or was already downloading.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FfiPickQueued {
    pub queued: u32,
    pub already_running: u32,
    /// The album all of the queued ones are from.
    pub album: Option<String>,
    /// The names of the services they come from.
    pub services: Vec<String>,
    /// What Transfers may call the songs of this page.
    pub transfers: Vec<String>,
}

impl FfiPickQueued {
    pub(super) fn new(v: AllQueued, transfers: Vec<String>) -> Self {
        Self {
            queued: count(v.queued),
            already_running: count(v.already_running),
            album: v.album,
            services: v.services,
            transfers,
        }
    }
}
