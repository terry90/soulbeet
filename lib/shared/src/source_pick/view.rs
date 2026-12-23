//! The page as a client draws it.

use super::{LeftOut, PickResult, SongAnswer, SourceSort};

#[derive(Debug, Clone, PartialEq)]
pub struct PickView {
    /// The songs another source is looked for, while it is.
    pub other_source: Option<Missing>,
    /// Sources may still come in.
    pub searching: bool,
    /// The services answered, and have nothing.
    pub nothing_found: bool,
    /// Why there is no source, when that does not mean that there is none. It stays while they are
    /// asked again.
    pub no_answer: Option<NoAnswer>,
    /// Why some services were not asked.
    pub left_out: Option<LeftOut>,
    /// How many sources were found, also those a filter hides.
    pub sources: usize,
    /// The names of the services this was asked of, so that room can be kept for any of them.
    pub asked: Vec<String>,
    pub unavailable: Vec<Service>,
    pub filters: Filters,
    pub cards: Vec<PickCard>,
    /// An answer is awaited: nothing can be ticked or sent.
    pub sending: bool,
    /// Songs were sent and are not all queued yet, or not told of. Such a page is kept when it is
    /// put away.
    pub has_open_songs: bool,
    pub bar: PickBar,
}

/// Nobody looked, so nobody can say there is nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoAnswer {
    /// No service is switched on.
    NoneOn,
    /// None of those that are on can be asked this. `left_out` says why.
    NoneFits,
    /// All of them took too long.
    TimedOut,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    /// The song, when it is only one.
    pub title: Option<String>,
    pub songs: usize,
    /// How many songs are queued besides, when it is all of the others.
    pub others_queued: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filters {
    pub sort: SourceSort,
    /// The id of the only service shown.
    pub service: Option<String>,
    /// The services that found something, and how many sources each found.
    pub services: Vec<(Service, usize)>,
    /// How many filters are not as they were when the page opened.
    pub active: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickCard {
    pub key: String,
    pub title: String,
    pub artist: Option<String>,
    pub service: Service,
    /// Who has to be credited for what the service found.
    pub credit: Option<&'static str>,
    pub best: bool,
    /// The first card of a service that has lossy files only.
    pub starts_lossy: bool,
    pub quality: String,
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
    pub all: AllTicked,
    pub songs: Vec<PickSong>,
}

/// The box above the songs of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AllTicked {
    /// No song, or only one, is left to tick.
    NoBox,
    None,
    Some,
    All,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PickSong {
    pub key: String,
    pub title: String,
    pub file: Option<String>,
    pub seconds: Option<u32>,
    pub bytes: Option<u64>,
    pub state: SongState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SongState {
    Box {
        ticked: bool,
    },
    /// Another page sends it.
    Sending,
    Answered(SongAnswer),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickBar {
    Choose {
        /// How many songs Download sends.
        songs: usize,
        /// The names of the services they come from.
        services: Vec<String>,
        /// The names say something the cards in sight do not.
        name_services: bool,
        /// Nothing can be sent before a music folder is set.
        folder_missing: bool,
    },
    Result(PickResult),
}
