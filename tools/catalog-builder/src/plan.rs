//! What of the export goes into the snapshot, and in which order.

use std::cmp::Reverse;
use std::collections::HashMap;

use shared::search_norm::{
    classify_track_variant, fold_search_text, is_compilation_album_title, is_live_album_title,
};
use soulbeet::local_catalog::schema::{RecordingFlags, STATUS_OFFICIAL};
use soulbeet::release_rules::{
    country_preference_rank, format_preference_rank, is_audio_recording, PrimaryType,
    ReleaseStanding,
};

use crate::compact::{map, Groups, NONE};
use crate::error::{BuildError, Result};
use crate::export::{Export, Names};
use crate::listeners::Listeners;
use crate::prominence;

/// Rows of one table that the export has, and why some of them are left out.
pub struct Tally {
    pub table: &'static str,
    pub read: usize,
    pub skipped: Vec<(&'static str, usize)>,
}

impl Tally {
    pub fn kept(&self) -> usize {
        self.read - self.skipped.iter().map(|(_, rows)| rows).sum::<usize>()
    }
}

/// Rows of the export in the order of their new ids, and the way back.
pub struct Order {
    pub rows: Vec<u32>,
    /// 0 for a row that is left out. The first id is 1.
    ids: Vec<u32>,
}

impl Order {
    fn new(rows: Vec<u32>, all: usize) -> Self {
        let mut ids = vec![0; all];
        for (at, row) in rows.iter().enumerate() {
            ids[*row as usize] = at as u32 + 1;
        }
        Self { rows, ids }
    }

    /// The best known first, in the order of the export among equals.
    fn by_score(scores: &[i32], is_kept: impl Fn(usize) -> bool) -> Self {
        let mut rows: Vec<u32> = (0..scores.len() as u32)
            .filter(|row| is_kept(*row as usize))
            .collect();
        rows.sort_unstable_by_key(|row| (Reverse(scores[*row as usize]), *row));
        Self::new(rows, scores.len())
    }

    pub fn id(&self, row: u32) -> Option<u32> {
        Some(self.ids[row as usize]).filter(|id| *id > 0)
    }
}

pub struct Plan {
    pub artists: Order,
    pub albums: Order,
    pub credits: Order,
    pub recordings: Order,
    /// Editions as they are written, each with the rows of its discs.
    pub editions: Vec<EditionPlan>,
    /// Where those of each album start, and the end.
    album_starts: Vec<usize>,
    /// Tracks as they are written. The id of one is its place, from 1 on.
    pub tracks: Order,
    /// The first of each edition and disc. 0 for one that is left out.
    pub first_track_of_edition: Vec<u32>,
    /// By recording: its home, 0 for none, and its flags.
    pub homes: Vec<u32>,
    pub flags: Vec<RecordingFlags>,
    pub tracks_of_recording: Groups,
    pub tallies: Vec<Tally>,
}

pub struct EditionPlan {
    pub row: u32,
    /// Rows of the discs, each with its tracks as places in `Plan::tracks`.
    pub discs: Vec<(u32, std::ops::Range<usize>)>,
}

impl EditionPlan {
    pub fn tracks(&self) -> usize {
        self.discs.iter().map(|(_, tracks)| tracks.len()).sum()
    }
}

impl Plan {
    /// Those of the `at`th album in the order of the snapshot, the main one first.
    pub fn editions_of_album(&self, at: usize) -> &[EditionPlan] {
        &self.editions[self.album_starts[at]..self.album_starts[at + 1]]
    }
}

fn number(names: &Names, wanted: &str) -> Result<u32> {
    let found = names.iter().find(|(_, name)| name == wanted);
    let missing = || BuildError::Export(format!("no type or status is called {wanted:?}"));
    found.map(|(id, _)| *id).ok_or_else(missing)
}

fn edition_title(export: &Export, edition: usize) -> &str {
    let album = export.editions.albums[edition] as usize;
    let own = export.editions.titles.get(edition);
    own.unwrap_or_else(|| export.albums.titles.get(album))
}

fn is_official(export: &Export, edition: usize) -> bool {
    i64::from(export.editions.statuses[edition]) == STATUS_OFFICIAL
}

/// Various Artists, and the ones in brackets like "[unknown]" and "[traditional]".
fn stands_for_nobody(name: &str) -> bool {
    name == "Various Artists" || name.starts_with('[') && name.ends_with(']')
}

fn count(rows: usize, is_so: impl Fn(usize) -> bool) -> usize {
    (0..rows).filter(|row| is_so(*row)).count()
}

/// The rows of the export that have songs, and what belongs to them.
struct Songs<'a> {
    export: &'a Export,
    tracks_of_medium: Groups,
    tracks_of_recording: Groups,
    media_of_edition: Groups,
    editions_of_album: Groups,
    /// Whether the recording is on any track, one of a video disc too.
    has_track: Vec<bool>,
}

impl<'a> Songs<'a> {
    fn new(export: &'a Export) -> Self {
        let Export {
            albums,
            editions,
            media,
            recordings,
            tracks,
            ..
        } = export;
        let tracks_of = |owner: &[u32], owners| {
            Groups::new(owners, tracks.mbids.len(), |track| {
                let is_song = is_on_audio_disc(export, track)
                    && is_song(export, tracks.recordings[track] as usize);
                if is_song {
                    owner[track]
                } else {
                    NONE
                }
            })
        };
        let owner_if = |has_any: &[u32], owner| if has_any.is_empty() { NONE } else { owner };
        let tracks_of_medium = tracks_of(&tracks.media, media.editions.len());
        let media_of_edition = Groups::new(editions.mbids.len(), media.editions.len(), |medium| {
            owner_if(tracks_of_medium.of(medium), media.editions[medium])
        });
        let editions_of_album = Groups::new(albums.mbids.len(), editions.mbids.len(), |edition| {
            owner_if(media_of_edition.of(edition), editions.albums[edition])
        });
        let mut has_track = vec![false; recordings.mbids.len()];
        for recording in &tracks.recordings {
            has_track[*recording as usize] = true;
        }
        Self {
            export,
            tracks_of_recording: tracks_of(&tracks.recordings, recordings.mbids.len()),
            tracks_of_medium,
            media_of_edition,
            editions_of_album,
            has_track,
        }
    }

    fn has_album(&self, album: usize) -> bool {
        !self.editions_of_album.of(album).is_empty()
    }

    fn has_edition(&self, edition: usize) -> bool {
        !self.media_of_edition.of(edition).is_empty()
    }

    fn has_medium(&self, medium: usize) -> bool {
        !self.tracks_of_medium.of(medium).is_empty()
    }

    /// One that was only ever on video discs was never out as a song.
    fn is_only_on_video(&self, recording: usize) -> bool {
        self.has_track[recording] && self.tracks_of_recording.of(recording).is_empty()
    }

    fn has_recording(&self, recording: usize) -> bool {
        is_song(self.export, recording) && !self.is_only_on_video(recording)
    }

    /// Whether each credit is that of something in the snapshot.
    fn used_credits(&self) -> Vec<bool> {
        let Export {
            albums,
            editions,
            media,
            recordings,
            tracks,
            ..
        } = self.export;
        let mut is_used = vec![false; self.export.credits.len()];
        let mut mark = |credit: u32| {
            if credit != NONE {
                is_used[credit as usize] = true;
            }
        };
        (0..albums.mbids.len())
            .filter(|album| self.has_album(*album))
            .for_each(|album| mark(albums.credits[album]));
        (0..editions.mbids.len())
            .filter(|edition| self.has_edition(*edition))
            .for_each(|edition| mark(editions.credits[edition]));
        (0..recordings.mbids.len())
            .filter(|recording| self.has_recording(*recording))
            .for_each(|recording| mark(recordings.credits[recording]));
        (0..media.editions.len())
            .flat_map(|medium| self.tracks_of_medium.of(medium))
            .for_each(|track| mark(tracks.credits[*track as usize]));
        is_used
    }

    fn tallies(&self, has_music: &[bool]) -> Vec<Tally> {
        let Export {
            artists,
            albums,
            editions,
            media,
            recordings,
            tracks,
            ..
        } = self.export;
        let tally = |table, read, skipped| Tally {
            table,
            read,
            skipped,
        };
        let on_audio = |track: usize| is_on_audio_disc(self.export, track);
        let is_video = |row: usize| !is_song(self.export, row);
        let artist_rows = artists.mbids.len();
        let album_rows = albums.mbids.len();
        let edition_rows = editions.mbids.len();
        let medium_rows = media.editions.len();
        let track_rows = tracks.mbids.len();
        let recording_rows = recordings.mbids.len();
        vec![
            tally(
                "artist",
                artist_rows,
                vec![("without_music", count(artist_rows, |row| !has_music[row]))],
            ),
            tally(
                "album",
                album_rows,
                vec![(
                    "without_editions",
                    count(album_rows, |row| !self.has_album(row)),
                )],
            ),
            tally(
                "edition",
                edition_rows,
                vec![(
                    "without_songs",
                    count(edition_rows, |row| !self.has_edition(row)),
                )],
            ),
            tally(
                "medium",
                medium_rows,
                vec![
                    ("video", count(medium_rows, |row| !media.is_audio[row])),
                    (
                        "without_songs",
                        count(medium_rows, |row| {
                            media.is_audio[row] && !self.has_medium(row)
                        }),
                    ),
                ],
            ),
            tally(
                "track",
                track_rows,
                vec![
                    ("on_video_disc", count(track_rows, |row| !on_audio(row))),
                    (
                        "video",
                        count(track_rows, |row| {
                            on_audio(row) && is_video(tracks.recordings[row] as usize)
                        }),
                    ),
                ],
            ),
            tally(
                "recording",
                recording_rows,
                vec![
                    ("video", count(recording_rows, is_video)),
                    (
                        "only_on_video_discs",
                        count(recording_rows, |row| {
                            !is_video(row) && self.is_only_on_video(row)
                        }),
                    ),
                ],
            ),
        ]
    }
}

fn is_song(export: &Export, recording: usize) -> bool {
    is_audio_recording(Some(export.recordings.is_video[recording]))
}

fn is_on_audio_disc(export: &Export, track: usize) -> bool {
    export.media.is_audio[export.tracks.media[track] as usize]
}

/// How well known artists and albums are.
struct Scores<'a> {
    export: &'a Export,
    artists: Vec<i32>,
    albums: Vec<i32>,
}

impl<'a> Scores<'a> {
    fn new(export: &'a Export, songs: &Songs, listeners: &Listeners) -> Self {
        let Export {
            artists,
            credits,
            albums,
            editions,
            ..
        } = export;
        let official_of_album = map(0..albums.mbids.len(), |album| {
            let editions = songs.editions_of_album.of(album).iter();
            let official = editions.filter(|edition| is_official(export, **edition as usize));
            official.count() as u32
        });
        let mut official_of_artist = vec![0; artists.mbids.len()];
        for (album, official) in official_of_album.iter().enumerate() {
            for artist in credits.artists_of(albums.credits[album]) {
                official_of_artist[artist as usize] += official;
            }
        }
        let mut scores = Self {
            export,
            artists: map(0..artists.mbids.len(), |artist| {
                if stands_for_nobody(artists.names.get(artist)) {
                    return 0;
                }
                let listeners = listeners.of(&artists.mbids[artist]);
                prominence::artist(official_of_artist[artist], artists.links[artist], listeners)
            }),
            albums: Vec::new(),
        };
        scores.albums = map(0..albums.mbids.len(), |album| {
            let editions_here = songs.editions_of_album.of(album).iter();
            let links = editions_here.map(|edition| u32::from(editions.links[*edition as usize]));
            prominence::album(
                official_of_album[album],
                links.sum::<u32>() + u32::from(albums.links[album]),
                albums.secondary_kinds[album] == 0,
                scores.of_credit(albums.credits[album]),
                listeners.of(&albums.mbids[album]),
            )
        });
        scores
    }

    /// That of its best known artist.
    fn of_credit(&self, credit: u32) -> i32 {
        let artists = self.export.credits.artists_of(credit);
        let scores = artists.map(|artist| self.artists[artist as usize]);
        scores.max().unwrap_or(0)
    }
}

/// Editions in the order of the snapshot with their tracks.
struct Layout {
    editions: Vec<EditionPlan>,
    album_starts: Vec<usize>,
    tracks: Order,
    first_track_of_edition: Vec<u32>,
}

impl Layout {
    fn new(export: &Export, songs: &Songs, albums: &Order) -> Self {
        let Export { media, tracks, .. } = export;
        let ranks = EditionRanks::new(export, songs);
        let mut editions = Vec::new();
        let mut album_starts = vec![0];
        let mut first_track_of_edition = vec![0; export.editions.mbids.len()];
        let mut rows = Vec::new();
        for album in &albums.rows {
            let mut own = songs.editions_of_album.of(*album as usize).to_vec();
            ranks.sort(&mut own);
            for edition in own {
                first_track_of_edition[edition as usize] = rows.len() as u32 + 1;
                let mut discs = songs.media_of_edition.of(edition as usize).to_vec();
                discs.sort_unstable_by_key(|medium| media.discs[*medium as usize]);
                let discs = discs.into_iter().map(|medium| {
                    let start = rows.len();
                    rows.extend_from_slice(songs.tracks_of_medium.of(medium as usize));
                    rows[start..].sort_unstable_by_key(|track| tracks.positions[*track as usize]);
                    (medium, start..rows.len())
                });
                editions.push(EditionPlan {
                    row: edition,
                    discs: discs.collect(),
                });
            }
            album_starts.push(editions.len());
        }
        Self {
            editions,
            album_starts,
            tracks: Order::new(rows, tracks.mbids.len()),
            first_track_of_edition,
        }
    }
}

/// Years after the first edition in which one still counts as of that time.
const SAME_TIME: u32 = 1;

/// Which edition of an album is its main one: official, titled like the album, as long as most
/// of them, of the time it came out, without a note, and only then by format, country and date.
struct EditionRanks<'a> {
    export: &'a Export,
    songs: &'a Songs<'a>,
    formats: Vec<(u32, u8)>,
}

impl<'a> EditionRanks<'a> {
    fn new(export: &'a Export, songs: &'a Songs) -> Self {
        let formats = export.formats.iter();
        Self {
            export,
            songs,
            formats: formats
                .map(|(id, name)| (*id, format_preference_rank(Some(name))))
                .collect(),
        }
    }

    fn of_format(&self, medium: u32) -> u8 {
        let format = self.export.media.formats[medium as usize];
        let ranked = self.formats.iter().find(|(id, _)| *id == format);
        ranked.map_or(format_preference_rank(None), |(_, rank)| *rank)
    }

    fn tracks_of(&self, edition: u32) -> usize {
        let discs = self.songs.media_of_edition.of(edition as usize).iter();
        discs
            .map(|medium| self.songs.tracks_of_medium.of(*medium as usize).len())
            .sum()
    }

    /// The editions of one album, the main one first.
    fn sort(&self, own: &mut [u32]) {
        let editions = &self.export.editions;
        let status = |row: usize| match editions.statuses[row] {
            _ if is_official(self.export, row) => 0,
            0 => 1,
            _ => 2,
        };
        // Bootlegs have no say when there are others.
        let best = own.iter().map(|edition| status(*edition as usize)).min();
        let of_best = own
            .iter()
            .filter(|edition| Some(status(**edition as usize)) == best);
        let mut lengths = HashMap::new();
        for edition in of_best.clone() {
            *lengths.entry(self.tracks_of(*edition)).or_insert(0) += 1;
        }
        let most = lengths.values().max().copied();
        let years = of_best.map(|edition| editions.events[*edition as usize].date.year());
        let same_time = years.min().unwrap_or(0) + SAME_TIME;

        own.sort_by_cached_key(|edition| {
            let row = *edition as usize;
            let event = editions.events[row];
            let discs = self.songs.media_of_edition.of(row).iter();
            (
                status(row),
                editions.titles.get(row).is_some(),
                lengths.get(&self.tracks_of(*edition)).copied() != most,
                event.date.year() > same_time,
                !editions.notes.get(row).is_empty(),
                discs.map(|medium| self.of_format(*medium)).max(),
                country_preference_rank(event.country()),
                event.date,
                *edition,
            )
        });
    }
}

/// What the rules for a recording ask of an edition.
#[derive(Clone, Copy)]
struct Standing {
    tier: u8,
    is_live: bool,
    is_compilation_title: bool,
}

fn standings(export: &Export) -> Result<Vec<Standing>> {
    if number(&export.statuses, "Official")? != STATUS_OFFICIAL as u32 {
        return Err(BuildError::Export("another status is official now".into()));
    }
    let primary = |name| number(&export.album_kinds, name);
    let (album, single, ep) = (primary("Album")?, primary("Single")?, primary("EP")?);
    let bit = |name| Ok::<_, BuildError>(1 << (number(&export.secondary_kinds, name)? - 1));
    let (soundtrack, compilation) = (bit("Soundtrack")?, bit("Compilation")?);
    let (live, remix) = (bit("Live")?, bit("Remix")? | bit("DJ-mix")?);

    Ok(map(0..export.editions.mbids.len(), |edition| {
        let group = export.editions.albums[edition] as usize;
        let kind = u32::from(export.albums.kinds[group]);
        let secondary: u32 = export.albums.secondary_kinds[group];
        let status = export.editions.statuses[edition];
        let standing = ReleaseStanding {
            is_official: (status != 0).then(|| is_official(export, edition)),
            primary: if kind == album {
                PrimaryType::Album
            } else if kind == single || kind == ep {
                PrimaryType::SingleOrEp
            } else {
                PrimaryType::Other
            },
            has_secondary_type: secondary != 0,
            is_soundtrack: secondary & soundtrack != 0,
            is_compilation: secondary & compilation != 0,
            is_live: secondary & live != 0,
            is_remix: secondary & remix != 0,
        };
        let title = edition_title(export, edition);
        Standing {
            tier: standing.tier(),
            is_live: standing.is_live || is_live_album_title(&fold_search_text(title)),
            is_compilation_title: is_compilation_album_title(title),
        }
    }))
}

/// Where a recording is best shown, what it is and how well known.
struct Described {
    score: i32,
    home: u32,
    flags: RecordingFlags,
}

fn describe(
    export: &Export,
    songs: &Songs,
    scores: &Scores,
    layout: &Layout,
    listeners: &Listeners,
) -> Result<Vec<Described>> {
    let Export {
        credits,
        editions,
        media,
        recordings,
        tracks,
        ..
    } = export;
    let standings = standings(export)?;
    let edition_of = |track: &u32| media.editions[tracks.media[*track as usize] as usize] as usize;
    Ok(map(0..recordings.mbids.len(), |recording| {
        let on = songs.tracks_of_recording.of(recording);
        let id_of = |track: &u32| layout.tracks.ids[*track as usize];
        let first = on.iter().min_by_key(|track| {
            let edition = edition_of(track);
            let standing = standings[edition];
            (
                standing.tier,
                standing.is_compilation_title,
                editions.events[edition].date,
                id_of(track),
            )
        });
        // The album is that of the first one. Its editions have their ids in the order of rank.
        let home = first.and_then(|first| {
            let album = editions.albums[edition_of(first)];
            let on_album = on
                .iter()
                .filter(|track| editions.albums[edition_of(track)] == album);
            on_album.min_by_key(|track| id_of(track))
        });
        let mut on_editions: Vec<usize> = on.iter().map(edition_of).collect();
        on_editions.sort_unstable();
        on_editions.dedup();
        let on_albums = on_editions.iter().map(|edition| editions.albums[*edition]);
        let mut on_albums: Vec<u32> = on_albums.collect();
        on_albums.sort_unstable();
        on_albums.dedup();
        let official = on_editions.iter().filter(|on| is_official(export, **on));
        let official = official.count() as u32;

        let credit = recordings.credits[recording];
        let note = recordings.notes.get(recording);
        let flags = RecordingFlags {
            variant: classify_track_variant(
                &credits.text(credit as usize),
                recordings.titles.get(recording),
                home.map(|track| edition_title(export, edition_of(track))),
                Some(note).filter(|note| !note.is_empty()),
                !on.is_empty() && on_editions.iter().all(|on| standings[*on].is_live),
            ),
            is_on_several_editions: on_editions.len() > 1,
            is_on_official_edition: official > 0,
        };
        Described {
            score: prominence::recording(&prominence::RecordingFacts {
                albums: on_albums.len() as u32,
                official_editions: official,
                links: recordings.links[recording],
                isrcs: recordings.isrcs_of(recording).count() as u32,
                variant: flags.variant,
                artist: scores.of_credit(credit),
                listeners: listeners.of(&recordings.mbids[recording]),
            }),
            home: home.map_or(0, id_of),
            flags,
        }
    }))
}

pub fn plan(export: &Export, listeners: &Listeners) -> Result<Plan> {
    let songs = Songs::new(export);
    let is_credit_used = songs.used_credits();
    let credits = (0..export.credits.len() as u32).filter(|row| is_credit_used[*row as usize]);
    let credits = Order::new(credits.collect(), export.credits.len());
    let mut has_music = vec![false; export.artists.mbids.len()];
    for credit in &credits.rows {
        for artist in export.credits.artists_of(*credit) {
            has_music[artist as usize] = true;
        }
    }

    let scores = Scores::new(export, &songs, listeners);
    let albums = Order::by_score(&scores.albums, |album| songs.has_album(album));
    let layout = Layout::new(export, &songs, &albums);
    let described = describe(export, &songs, &scores, &layout, listeners)?;
    let recording_scores: Vec<i32> = described.iter().map(|recording| recording.score).collect();
    Ok(Plan {
        artists: Order::by_score(&scores.artists, |artist| has_music[artist]),
        albums,
        credits,
        recordings: Order::by_score(&recording_scores, |row| songs.has_recording(row)),
        homes: described.iter().map(|recording| recording.home).collect(),
        flags: described.iter().map(|recording| recording.flags).collect(),
        tallies: songs.tallies(&has_music),
        tracks_of_recording: songs.tracks_of_recording,
        editions: layout.editions,
        album_starts: layout.album_starts,
        tracks: layout.tracks,
        first_track_of_edition: layout.first_track_of_edition,
    })
}
