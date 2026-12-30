//! What one view knows of the clips of its rows, and when it asks the server for more.
//!
//! `now_ms` is a clock that never jumps, the same one in every call. After every call and once the
//! wait of `next` is over, call `next` and do what it says.

use std::collections::{HashMap, HashSet};

use super::{ClipAddress, ClipAnswer, ClipAsk, ClipOf, ClipState, MAX_CLIP_KEYS};

/// The words and the rows have to stand still for this long before the server is asked.
pub const CLIP_QUIET_MS: u64 = 400;
/// How long a server that gave no answer is left alone.
pub const CLIP_FAILED_MS: u64 = 30_000;
/// How long a client waits for an answer.
pub const CLIP_WAIT_SECS: u64 = 12;

/// The state of the button of a row. Only `Ready` can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowClip {
    /// Nothing is known yet, or there is no connection.
    Waiting,
    Ready,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub address: ClipAddress,
    pub seconds: u32,
    /// The album it is from, when that is another edition than the row shows. The listener is told.
    pub other_edition: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipNext {
    /// Send it now and give the answer to `answered` with the same number.
    Ask { number: u64, ask: ClipAsk },
    /// Call again after this time.
    Wait { ms: u64 },
    /// There is nothing to do until something changes.
    Rest,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Known {
    Ready(Clip),
    None,
    Later { at_ms: u64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Running {
    number: u64,
    search: u64,
    keys: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClipRows {
    region: Option<String>,
    words: Option<String>,
    is_settled: bool,
    is_offline: bool,
    seen: Vec<String>,
    /// When the words or the rows changed last.
    changed_ms: u64,
    /// The server gave no answer, so not before then.
    closed_until_ms: u64,
    known: HashMap<String, Known>,
    /// Another one for other words.
    search: u64,
    last_number: u64,
    running: Option<Running>,
}

impl ClipRows {
    /// `region` is that of the device, ISO 3166-1 alpha-2.
    pub fn new(region: Option<String>) -> Self {
        Self {
            region,
            ..Self::default()
        }
    }

    /// The listener types, or the page still loads: nothing is asked until `settle`.
    pub fn unsettle(&mut self) {
        self.is_settled = false;
    }

    /// The rows are those of `words`, or of a page without words. The first part of an answer is
    /// enough, because later parts only add rows.
    pub fn settle(&mut self, words: Option<&str>, now_ms: u64) {
        let words = words.map(str::trim).filter(|words| !words.is_empty());
        let is_other = self.words.as_deref() != words;
        if is_other {
            self.words = words.map(str::to_string);
            self.search += 1;
            self.known.clear();
        }
        if is_other || !self.is_settled {
            self.changed_ms = now_ms;
        }
        self.is_settled = true;
    }

    /// The catalog keys of all rows that can be seen now, without those the library has.
    pub fn see(&mut self, keys: Vec<String>, now_ms: u64) {
        let mut met = HashSet::new();
        let mut seen = keys;
        seen.retain(|key| met.insert(key.clone()));
        if seen != self.seen {
            self.seen = seen;
            self.changed_ms = now_ms;
        }
    }

    /// Another page lies over this one, and nobody waits for the answer to what runs. What is known
    /// stays for the way back.
    pub fn cover(&mut self) {
        self.seen.clear();
        self.running = None;
        self.is_settled = false;
    }

    pub fn set_offline(&mut self, is_offline: bool) {
        if self.is_offline && !is_offline {
            self.closed_until_ms = 0;
        }
        self.is_offline = is_offline;
    }

    pub fn next(&mut self, now_ms: u64) -> ClipNext {
        if !self.is_settled || self.is_offline || self.running.is_some() {
            return ClipNext::Rest;
        }
        let open = self
            .seen
            .iter()
            .filter_map(|key| Some((key, self.wanted_from(key)?)));
        let Some(first_ms) = open.clone().map(|(_, from_ms)| from_ms).min() else {
            return ClipNext::Rest;
        };
        let due_ms = first_ms
            .max(self.changed_ms + CLIP_QUIET_MS)
            .max(self.closed_until_ms);
        if due_ms > now_ms {
            return ClipNext::Wait {
                ms: due_ms - now_ms,
            };
        }
        let keys: Vec<_> = open
            .filter(|(_, from_ms)| *from_ms <= now_ms)
            .map(|(key, _)| key.clone())
            .take(MAX_CLIP_KEYS)
            .collect();
        self.last_number += 1;
        self.running = Some(Running {
            number: self.last_number,
            search: self.search,
            keys: keys.clone(),
        });
        ClipNext::Ask {
            number: self.last_number,
            ask: ClipAsk {
                keys,
                region: self.region.clone(),
                words: self.words.clone(),
            },
        }
    }

    /// From when the server may be asked about a row, None when it has said enough.
    fn wanted_from(&self, key: &str) -> Option<u64> {
        match self.known.get(key) {
            None => Some(0),
            Some(Known::Later { at_ms }) => Some(*at_ms),
            Some(Known::Ready(_) | Known::None) => None,
        }
    }

    /// `answer` is None when there was none, for whatever reason. Every question needs this call.
    pub fn answered(&mut self, number: u64, answer: Option<ClipAnswer>, now_ms: u64) {
        let Some(asked) = self.running.take_if(|asked| asked.number == number) else {
            return;
        };
        let Some(answer) = answer else {
            self.closed_until_ms = now_ms + CLIP_FAILED_MS;
            return;
        };
        if asked.search != self.search {
            return;
        }
        let mut said: HashMap<_, _> = answer
            .clips
            .into_iter()
            .map(|ClipOf { key, state }| (key, state))
            .collect();
        for key in asked.keys {
            if !self.seen.contains(&key) {
                continue;
            }
            let known = match said.remove(&key) {
                Some(ClipState::Ready {
                    address,
                    seconds,
                    other_edition,
                }) => Known::Ready(Clip {
                    address,
                    seconds,
                    other_edition: other_edition.as_deref().map(on_one_line),
                }),
                Some(ClipState::Later { retry_secs }) => Known::Later {
                    at_ms: now_ms + u64::from(retry_secs.max(1)) * 1_000,
                },
                Some(ClipState::None) | None => Known::None,
            };
            self.known.insert(key, known);
        }
    }

    /// `key` is None for a row that the catalog cannot name.
    pub fn state(&self, key: Option<&str>) -> RowClip {
        let Some(key) = key else {
            return RowClip::None;
        };
        match self.known.get(key) {
            Some(Known::None) => RowClip::None,
            Some(Known::Ready(_)) if !self.is_offline => RowClip::Ready,
            _ => RowClip::Waiting,
        }
    }

    /// What to play, for a row that is `Ready`.
    pub fn clip(&self, key: &str) -> Option<&Clip> {
        match self.known.get(key) {
            Some(Known::Ready(clip)) if !self.is_offline => Some(clip),
            _ => None,
        }
    }
}

/// A break in a name would cut the notice off where it stands.
fn on_one_line(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests;
