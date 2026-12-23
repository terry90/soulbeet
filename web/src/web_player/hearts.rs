//! The presses on hearts that the server has not settled yet.
//!
//! A press shows at once. One request is under way for a song at most, and presses that come in
//! the meantime only change what is asked for next, so however often a heart is pressed, nothing
//! is sent that the server already has.
//!
//! Open presses are written down, so neither a closed tab nor a lost connection loses one.

use serde::{Deserialize, Serialize};
use ui::PlayerTrack;

use super::session::{now_epoch_ms, PersistedPlayerTrack};

/// Undo stands for five seconds. The page that has it sends the heart right after that.
const HELD_MS: i64 = ui::UNDO_MS as i64 + 2_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Heart {
    /// The song as the server has it.
    pub track: PlayerTrack,
    /// What the listener wants.
    pub wished: bool,
    /// Where the song stood among the favorites.
    pub place: Option<usize>,
    under_way: bool,
    /// The server may have it already, although its answer never came.
    asked: bool,
    /// Undo can still take it back, so it is not sent yet.
    held: bool,
    /// When Undo is over at the latest, for the other pages of this browser.
    held_until_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hearts {
    open: Vec<Heart>,
    changes: u64,
}

/// Name of a song here: a Discovery song may not have a file in the library yet.
pub fn heart_key(track: &PlayerTrack) -> &str {
    if track.id.is_empty() {
        track.discovery_track_id.as_deref().unwrap_or_default()
    } else {
        &track.id
    }
}

/// How a song stands among the favorites, where the library has it as `id`.
pub fn favorite_of(track: &PlayerTrack, id: &str) -> PlayerTrack {
    PlayerTrack {
        id: id.to_string(),
        starred: true,
        is_discovery: false,
        discovery_track_id: None,
        days_remaining: None,
        ..track.clone()
    }
}

impl Hearts {
    fn at(&self, key: &str) -> Option<usize> {
        self.open
            .iter()
            .position(|heart| heart_key(&heart.track) == key)
    }

    pub fn get(&self, key: &str) -> Option<&Heart> {
        self.at(key).map(|nth| &self.open[nth])
    }

    /// Grows with every press and every answer, so a list asked for before is known to be old.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// A song became a favorite without a press on its heart.
    pub fn changed_elsewhere(&mut self) {
        self.changes += 1;
    }

    /// Remembers a press. False when nothing has to be asked now, because a request is under way
    /// or because the server was never asked for what the listener takes back.
    pub fn press(&mut self, track: &PlayerTrack, wished: bool, place: Option<usize>) -> bool {
        self.changes += 1;
        let Some(nth) = self.at(heart_key(track)) else {
            let mut track = track.clone();
            track.starred = !wished;
            self.open.push(Heart {
                track,
                wished,
                place,
                under_way: false,
                asked: false,
                held: false,
                held_until_ms: None,
            });
            return true;
        };
        let heart = &mut self.open[nth];
        heart.wished = wished;
        (heart.held, heart.held_until_ms) = (false, None);
        if !heart.asked && heart.track.starred == wished {
            self.open.remove(nth);
            return false;
        }
        !heart.under_way
    }

    /// Keeps the last press back until [`Self::release`] or the next press.
    pub fn hold(&mut self, key: &str, now_ms: i64) {
        if let Some(nth) = self.at(key) {
            self.open[nth].held = true;
            self.open[nth].held_until_ms = Some(now_ms + HELD_MS);
        }
    }

    /// Undo is over. None when nothing is left to ask.
    pub fn release(&mut self, key: &str) -> Option<&Heart> {
        let nth = self.at(key)?;
        (self.open[nth].held, self.open[nth].held_until_ms) = (false, None);
        Some(&self.open[nth])
    }

    /// What to ask for now. None while another request does, or when nothing is left to ask.
    pub fn send(&mut self, key: &str) -> Option<Heart> {
        let nth = self.at(key)?;
        let heart = &mut self.open[nth];
        if heart.under_way || heart.held {
            return None;
        }
        heart.under_way = true;
        heart.asked = true;
        Some(heart.clone())
    }

    /// The server has what `sent` asked for, under the name `id`. Returns the key to ask with
    /// again when the listener wants something else by now.
    pub fn answered(&mut self, sent: &Heart, id: &str) -> Option<String> {
        self.changes += 1;
        let nth = self.at(heart_key(&sent.track))?;
        let heart = &mut self.open[nth];
        if heart.wished == sent.wished {
            self.open.remove(nth);
            return None;
        }
        heart.under_way = false;
        heart.asked = false;
        heart.track.starred = sent.wished;
        if !id.is_empty() {
            heart.track.id = id.to_string();
            if sent.wished {
                // A heart keeps a Discovery song.
                heart.track.is_discovery = false;
                heart.track.discovery_track_id = None;
                heart.track.days_remaining = None;
            }
        }
        Some(heart_key(&heart.track).to_string())
    }

    /// The server does not do it. Returns what has to go back, if anything looks different.
    pub fn refused(&mut self, key: &str) -> Option<Heart> {
        self.changes += 1;
        let heart = self.open.remove(self.at(key)?);
        (heart.wished != heart.track.starred).then_some(heart)
    }

    /// The server was not reached, so the press waits.
    pub fn lost(&mut self, key: &str) {
        if let Some(nth) = self.at(key) {
            self.open[nth].under_way = false;
        }
    }

    /// The songs whose press waits for the server.
    pub fn waiting(&self) -> Vec<String> {
        (self.open.iter())
            .filter(|heart| !heart.under_way && !heart.held)
            .map(|heart| heart_key(&heart.track).to_string())
            .collect()
    }

    /// Puts the open presses into a list that the server just gave. `shown` is what stands there
    /// now. Returns the waiting ones the server turned out to have.
    pub fn keep_in(
        &mut self,
        favorites: &mut Vec<PlayerTrack>,
        shown: &[PlayerTrack],
    ) -> Vec<Heart> {
        let mut settled = Vec::new();
        self.open.retain(|heart| {
            let key = heart_key(&heart.track);
            let there = favorites.iter().any(|track| track.id == key);
            if there == heart.wished {
                if !heart.under_way {
                    settled.push(heart.clone());
                }
                return heart.under_way;
            }
            if !heart.wished {
                favorites.retain(|track| track.id != key);
            } else if let Some(track) = shown.iter().find(|track| track.id == key) {
                favorites.insert(0, track.clone());
            } else if !heart.track.id.is_empty() {
                favorites.insert(0, favorite_of(&heart.track, key));
            }
            true
        });
        settled
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredHeart {
    user_id: String,
    song: PersistedPlayerTrack,
    wished: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    held_until_ms: Option<i64>,
}

impl StoredHeart {
    /// How long another page still has Undo for it. With more time left than any page gives, the
    /// clock was put back and nobody holds it any more.
    fn held_for(&self, now_ms: i64) -> Option<u32> {
        let left = self.held_until_ms? - now_ms;
        (1..=HELD_MS).contains(&left).then_some(left as u32)
    }

    /// The library may have given a Discovery song its own id since.
    fn is_for(&self, user_id: &str, track: &PlayerTrack) -> bool {
        let discovery_id = |id: &Option<String>| id.clone().filter(|id| !id.is_empty());
        let of_discovery = discovery_id(&self.song.discovery_track_id);
        self.user_id == user_id
            && ((!track.id.is_empty() && self.song.id == track.id)
                || (of_discovery.is_some()
                    && of_discovery == discovery_id(&track.discovery_track_id)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct StoredHearts(Vec<StoredHeart>);

impl StoredHearts {
    /// Writes down what is open of a song. It may go by another id than when it was sent.
    fn keep(&mut self, user_id: &str, track: &PlayerTrack, open: Option<&Heart>) {
        self.forget(user_id, track);
        let Some(heart) = open else { return };
        self.forget(user_id, &heart.track);
        self.0.push(StoredHeart {
            user_id: user_id.to_string(),
            song: PersistedPlayerTrack::from(&heart.track),
            wished: heart.wished,
            held_until_ms: heart.held_until_ms,
        });
    }

    fn forget(&mut self, user_id: &str, track: &PlayerTrack) {
        self.0.retain(|stored| !stored.is_for(user_id, track));
    }

    /// The open presses of one listener, without those that another page still has Undo for, and
    /// how long the last of these stays so.
    fn of_listener(&self, user_id: &str, now_ms: i64) -> (Vec<(PlayerTrack, bool)>, Option<u32>) {
        let mut open = Vec::new();
        let mut held = None;
        for stored in self.0.iter().filter(|stored| stored.user_id == user_id) {
            match stored.held_for(now_ms) {
                None => open.push((stored.song.clone().into_player_track(), stored.wished)),
                left => held = held.max(left),
            }
        }
        (open, held)
    }
}

/// Writes the press down until it is settled. None when it is.
pub(super) fn store(user_id: &str, track: &PlayerTrack, open: Option<&Heart>) {
    let mut hearts = load();
    hearts.keep(user_id, track, open);
    save(&hearts);
}

/// What an earlier page of this listener left open, see [`StoredHearts::of_listener`].
pub(super) fn stored(user_id: &str) -> (Vec<(PlayerTrack, bool)>, Option<u32>) {
    load().of_listener(user_id, now_epoch_ms())
}

#[cfg(feature = "web")]
const STORAGE_KEY: &str = "soulbeet.waiting_hearts.v1";

#[cfg(feature = "web")]
fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok().flatten()
}

#[cfg(feature = "web")]
fn load() -> StoredHearts {
    storage()
        .and_then(|storage| storage.get_item(STORAGE_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

#[cfg(feature = "web")]
fn save(hearts: &StoredHearts) {
    let Some(storage) = storage() else { return };
    let _ = match serde_json::to_string(hearts) {
        Ok(json) if !hearts.0.is_empty() => storage.set_item(STORAGE_KEY, &json),
        _ => storage.remove_item(STORAGE_KEY),
    };
}

#[cfg(not(feature = "web"))]
fn load() -> StoredHearts {
    StoredHearts::default()
}

#[cfg(not(feature = "web"))]
fn save(_: &StoredHearts) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, starred: bool) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            title: id.into(),
            starred,
            ..PlayerTrack::default()
        }
    }

    fn ids(list: &[PlayerTrack]) -> Vec<&str> {
        list.iter().map(|track| track.id.as_str()).collect()
    }

    #[test]
    fn many_presses_ask_once_and_then_only_for_what_is_different() {
        let mut hearts = Hearts::default();
        let a = song("a", false);
        assert!(hearts.press(&a, true, None));
        let sent = hearts.send("a").unwrap();
        assert!(sent.wished);
        assert!(!hearts.press(&a, false, None), "a request is under way");
        assert!(!hearts.press(&a, true, None));
        assert_eq!(hearts.send("a"), None);
        assert_eq!(
            hearts.answered(&sent, "a"),
            None,
            "the server has what is wished"
        );
        assert_eq!(hearts.get("a"), None);

        assert!(hearts.press(&a, true, None));
        let sent = hearts.send("a").unwrap();
        hearts.press(&a, false, None);
        assert_eq!(
            hearts.answered(&sent, "a").as_deref(),
            Some("a"),
            "taken back meanwhile"
        );
        let sent = hearts.send("a").unwrap();
        assert!(!sent.wished);
        assert_eq!(hearts.answered(&sent, "a"), None);
    }

    #[test]
    fn a_press_taken_back_before_anything_was_sent_sends_nothing() {
        let mut hearts = Hearts::default();
        hearts.press(&song("a", false), true, None);
        assert!(!hearts.press(&song("a", true), false, None));
        assert!(hearts.waiting().is_empty());

        hearts.press(&song("a", false), true, None);
        hearts.send("a");
        hearts.lost("a");
        assert!(
            hearts.press(&song("a", true), false, None),
            "the first may have arrived"
        );
        assert_eq!(hearts.waiting(), ["a"]);
    }

    #[test]
    fn a_refused_press_goes_back_and_one_that_was_taken_back_already_does_not() {
        let mut hearts = Hearts::default();
        let a = song("a", true);
        hearts.press(&a, false, Some(4));
        hearts.send("a");
        let back = hearts.refused("a").unwrap();
        assert!(back.track.starred);
        assert_eq!(back.place, Some(4));

        hearts.press(&a, false, Some(4));
        hearts.send("a");
        hearts.press(&a, true, None);
        assert_eq!(hearts.refused("a"), None);
        assert_eq!(hearts.get("a"), None);
    }

    #[test]
    fn a_slow_list_neither_brings_a_song_back_nor_loses_a_new_one() {
        let mut hearts = Hearts::default();
        for (id, wished) in [("gone", false), ("new", true)] {
            hearts.press(&song(id, !wished), wished, None);
            hearts.send(id);
        }
        let shown = [song("new", true), song("a", true)];
        let mut read = vec![song("a", true), song("gone", true)];
        hearts.keep_in(&mut read, &shown);
        assert_eq!(ids(&read), ["new", "a"]);
        hearts.keep_in(&mut read, &shown);
        assert_eq!(ids(&read), ["new", "a"], "once");
    }

    #[test]
    fn a_waiting_press_the_server_has_already_is_not_sent_again() {
        let mut hearts = Hearts::default();
        for id in ["there", "missing"] {
            hearts.press(&song(id, false), true, None);
        }
        let settled = hearts.keep_in(&mut vec![song("there", true)], &[]);
        assert_eq!(settled.len(), 1);
        assert_eq!(settled[0].track.id, "there");
        assert_eq!(hearts.waiting(), ["missing"]);
    }

    #[test]
    fn a_discovery_song_goes_by_its_own_id_until_the_library_has_it() {
        let track = PlayerTrack {
            discovery_track_id: Some("d-1".into()),
            is_discovery: true,
            ..PlayerTrack::default()
        };
        let mut hearts = Hearts::default();
        hearts.press(&track, true, None);
        let sent = hearts.send("d-1").unwrap();
        hearts.press(&track, false, None);
        assert_eq!(hearts.answered(&sent, "song-1").as_deref(), Some("song-1"));
        let next = hearts.send("song-1").unwrap();
        assert!(!next.wished && !next.track.is_discovery, "a heart keeps it");
    }

    #[test]
    fn open_presses_are_kept_for_their_own_listener_with_the_last_wish() {
        let mut hearts = Hearts::default();
        let mut stored = StoredHearts::default();
        for wished in [true, false] {
            hearts.press(&song("a", !wished), wished, None);
            hearts.send("a");
            stored.keep("anna", &song("a", false), hearts.get("a"));
        }
        stored.keep("ben", &song("a", false), hearts.get("a"));
        let json = serde_json::to_string(&stored).unwrap();
        let mut stored: StoredHearts = serde_json::from_str(&json).unwrap();
        let found = stored.of_listener("anna", 0).0;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0.id.as_str(), found[0].1), ("a", false));

        stored.keep("anna", &song("a", false), None);
        assert!(stored.of_listener("anna", 0).0.is_empty());
        assert_eq!(stored.of_listener("ben", 0).0.len(), 1);
    }

    #[test]
    fn another_page_leaves_a_heart_alone_as_long_as_undo_can_take_it_back() {
        let mut hearts = Hearts::default();
        let mut stored = StoredHearts::default();
        let a = song("a", true);
        hearts.press(&a, false, None);
        hearts.hold("a", 10_000);
        stored.keep("anna", &a, hearts.get("a"));
        let json = serde_json::to_string(&stored).unwrap();
        let stored: StoredHearts = serde_json::from_str(&json).unwrap();
        let read = |now| {
            let (open, held) = stored.of_listener("anna", now);
            (open.len(), held)
        };
        assert_eq!(read(10_001), (0, Some(6_999)));
        assert_eq!(read(17_000), (1, None), "that page did not send it");
        for _look in 0..2 {
            assert_eq!(read(-90_000), (1, None), "the clock was put back");
        }
        assert_eq!(read(10_000), (0, Some(7_000)), "just pressed");
        assert_eq!(stored.of_listener("ben", 10_001), (Vec::new(), None));

        // The window closes before that, so the next page sends it.
        let mut stored = stored;
        hearts.release("a");
        stored.keep("anna", &a, hearts.get("a"));
        assert_eq!(stored.of_listener("anna", 10_001).0.len(), 1);
        // As pages before this one wrote it.
        let json = serde_json::to_string(&stored).unwrap();
        assert!(!json.contains("held"), "{json}");
        let old: StoredHearts = serde_json::from_str(&json).unwrap();
        assert_eq!(old, stored);
    }

    #[test]
    fn a_settled_press_on_a_discovery_song_leaves_nothing_behind() {
        for id in ["", "x"] {
            let found = PlayerTrack {
                discovery_track_id: Some("d".into()),
                is_discovery: true,
                ..song(id, false)
            };
            let mut hearts = Hearts::default();
            let mut stored = StoredHearts::default();
            let key = heart_key(&found).to_string();
            for wished in [true, false] {
                hearts.press(&found, wished, None);
                stored.keep("anna", &found, hearts.get(&key));
                if wished {
                    hearts.send(&key);
                }
            }
            let sent = Heart {
                wished: true,
                ..hearts.get(&key).cloned().unwrap()
            };
            let next = hearts.answered(&sent, "x").unwrap();
            stored.keep("anna", &sent.track, hearts.get(&next));
            assert_eq!(stored.0.len(), 1, "off is still to be sent");
            let sent = hearts.send(&next).unwrap();
            hearts.answered(&sent, "x");
            stored.keep("anna", &sent.track, None);
            assert_eq!(stored, StoredHearts::default(), "{id:?}");
        }
    }

    #[test]
    fn a_waiting_press_comes_back_as_a_whole_row() {
        let track = PlayerTrack {
            artist: "Static Harbor".into(),
            album: Some("Glass Atlas".into()),
            cover_art_id: Some("al-1".into()),
            duration_secs: Some(215),
            ..song("a", false)
        };
        let mut hearts = Hearts::default();
        hearts.press(&track, true, None);
        let mut stored = StoredHearts::default();
        stored.keep("anna", &track, hearts.get("a"));
        let json = serde_json::to_string(&stored).unwrap();
        let stored: StoredHearts = serde_json::from_str(&json).unwrap();

        let mut later = Hearts::default();
        let (found, wished) = stored.of_listener("anna", 0).0.remove(0);
        later.press(&found, wished, None);
        let mut favorites = vec![song("b", true)];
        later.keep_in(&mut favorites, &[]);
        assert_eq!(ids(&favorites), ["a", "b"]);
        let row = &favorites[0];
        assert_eq!((&row.artist, &row.album), (&track.artist, &track.album));
        assert_eq!(row.duration_secs, track.duration_secs);
        assert!(row.starred && row.cover_art_url.is_some());
    }

    #[test]
    fn a_press_that_undo_can_take_back_is_not_sent_before_it_is_over() {
        let mut hearts = Hearts::default();
        let a = song("a", true);
        hearts.press(&a, false, Some(4));
        hearts.hold("a", 0);
        assert!(hearts.waiting().is_empty());
        assert_eq!(hearts.send("a"), None);
        let mut read = vec![song("a", true), song("b", true)];
        hearts.keep_in(&mut read, &[]);
        assert_eq!(
            ids(&read),
            ["b"],
            "a list that arrives meanwhile leaves it out"
        );

        // Undo is a press as well, and nothing was asked for.
        assert!(!hearts.press(&a, true, None));
        assert_eq!(hearts.get("a"), None);

        hearts.press(&a, false, Some(4));
        hearts.hold("a", 0);
        assert!(!hearts.release("a").unwrap().wished);
        assert_eq!(hearts.waiting(), ["a"]);
        assert!(!hearts.send("a").unwrap().wished);
    }

    #[test]
    fn an_answer_does_not_send_what_still_waits_for_undo() {
        let mut hearts = Hearts::default();
        hearts.press(&song("a", false), true, None);
        let sent = hearts.send("a").unwrap();
        hearts.press(&song("a", true), false, None);
        hearts.hold("a", 0);
        assert_eq!(hearts.answered(&sent, "a").as_deref(), Some("a"));
        assert_eq!(hearts.send("a"), None);
        hearts.release("a");
        assert!(!hearts.send("a").unwrap().wished);
    }
}
