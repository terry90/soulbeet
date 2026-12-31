//! The search text of artists, albums and recordings.

use shared::search_norm::search_text;

use crate::compact::{map, Texts, NONE};
use crate::error::Result;
use crate::export::{Credited, Export};
use crate::plan::Plan;

/// Words that the other names of an artist add to each of his songs. Some have hundreds, which
/// only their own row holds.
const ALIAS_WORDS: usize = 24;
/// Albums that a song is found by.
const ALBUMS: usize = 3;
/// Other titles that a song has on its releases, often in another script.
const TRACK_TITLES: usize = 3;
/// Editions that an album is found by when they have a title or a note of their own.
const EDITIONS: usize = 8;

/// Words in the order they came, each once.
#[derive(Default)]
struct Words(Vec<String>);

impl Words {
    fn add(&mut self, prepared: &str) {
        for word in prepared.split(' ').filter(|word| !word.is_empty()) {
            if !self.0.iter().any(|known| known == word) {
                self.0.push(word.to_string());
            }
        }
    }

    fn text(self) -> String {
        self.0.join(" ")
    }
}

/// Texts that many rows share, prepared once.
pub struct Prepared<'a> {
    export: &'a Export,
    plan: &'a Plan,
    /// By artist: his name and the first of the others.
    artists: Texts,
    /// By album: its title.
    albums: Texts,
}

/// Every name that the artist can be looked up by, his own first.
pub fn names_of_artist(export: &Export, artist: usize) -> impl Iterator<Item = &str> {
    let artists = &export.artists;
    std::iter::once(artists.names.get(artist))
        .chain(artists.latin_names.get(artist))
        .chain(artists.aliases.of(artist))
}

pub fn of_artist(export: &Export, artist: usize) -> String {
    let mut words = Words::default();
    names_of_artist(export, artist).for_each(|name| words.add(&search_text(name)));
    words.text()
}

impl<'a> Prepared<'a> {
    pub fn new(export: &'a Export, plan: &'a Plan) -> Result<Self> {
        let artists = map(0..export.artists.mbids.len(), |artist| {
            let mut words = Words::default();
            if plan.artists.id(artist as u32).is_none() {
                return String::new();
            }
            words.add(&search_text(export.artists.names.get(artist)));
            let limit = words.0.len() + ALIAS_WORDS;
            for name in names_of_artist(export, artist).skip(1) {
                words.add(&search_text(name));
            }
            words.0.truncate(limit);
            words.text()
        });
        let albums = map(0..export.albums.mbids.len(), |album| {
            let is_there = plan.albums.id(album as u32).is_some();
            is_there.then(|| search_text(export.albums.titles.get(album)))
        });
        let albums = albums.into_iter().map(Option::unwrap_or_default).collect();
        Ok(Self {
            export,
            plan,
            artists: Texts::of(artists)?,
            albums: Texts::of(albums)?,
        })
    }

    fn add_credit(&self, words: &mut Words, credit: u32) {
        let names: &[Credited] = self.export.credits.of(credit as usize);
        for credited in names {
            words.add(&search_text(self.export.credits.name(credited)));
        }
        for credited in names.iter().filter(|credited| credited.artist != NONE) {
            words.add(self.artists.get(credited.artist as usize));
        }
    }

    pub fn of_album(&self, album: usize, editions: &[u32]) -> String {
        let Export {
            albums,
            editions: all,
            ..
        } = self.export;
        let mut words = Words::default();
        words.add(self.albums.get(album));
        self.add_credit(&mut words, albums.credits[album]);
        albums
            .aliases
            .of(album)
            .for_each(|name| words.add(&search_text(name)));
        for edition in editions
            .iter()
            .take(EDITIONS)
            .map(|edition| *edition as usize)
        {
            words.add(&search_text(all.titles.get(edition).unwrap_or_default()));
            words.add(&search_text(all.notes.get(edition)));
        }
        words.text()
    }

    pub fn of_recording(&self, recording: usize) -> String {
        let Export {
            recordings,
            tracks,
            media,
            editions,
            ..
        } = self.export;
        let mut words = Words::default();
        words.add(&search_text(recordings.titles.get(recording)));
        self.add_credit(&mut words, recordings.credits[recording]);

        // The one it is shown with, then the best known: ids of tracks follow their albums.
        let home = self.plan.homes[recording];
        let mut on: Vec<(bool, u32, u32)> = (self.plan.tracks_of_recording.of(recording).iter())
            .filter_map(|track| Some((*track, self.plan.tracks.id(*track)?)))
            .map(|(track, id)| (id != home, id, track))
            .collect();
        on.sort_unstable();
        let mut on_albums: Vec<u32> = Vec::new();
        for (_, _, track) in &on {
            let edition = media.editions[tracks.media[*track as usize] as usize];
            let album = editions.albums[edition as usize];
            if on_albums.len() < ALBUMS && !on_albums.contains(&album) {
                on_albums.push(album);
                words.add(self.albums.get(album as usize));
                let own_title = editions.titles.get(edition as usize);
                words.add(&search_text(own_title.unwrap_or_default()));
            }
        }
        let titles = on
            .iter()
            .filter_map(|(_, _, track)| tracks.titles.get(*track as usize));
        titles
            .take(TRACK_TITLES)
            .for_each(|title| words.add(&search_text(title)));
        recordings
            .aliases
            .of(recording)
            .for_each(|name| words.add(&search_text(name)));

        let variant = self.plan.flags[recording].variant;
        words.add(&search_text(variant.label().unwrap_or_default()));
        // The dates and numbers in a note are nothing to search by.
        let note = search_text(recordings.notes.get(recording));
        for word in note
            .split(' ')
            .filter(|word| !word.contains(|c: char| c.is_numeric()))
        {
            words.add(word);
        }
        words.text()
    }
}
