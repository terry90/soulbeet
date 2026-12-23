//! Where a song or an album of the catalog stands for its listener, worked out once for every
//! client: from the own request, the transfers and the library.

use std::collections::HashMap;

use crate::download::{AskedAlbum, DownloadProgress, DownloadState};
use crate::search_norm::fold_search_text;
use crate::transfers::{percent_of, problem, song_name, song_status, SongStatus, TransferProblem};

/// What its row, its page and its menu show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Standing {
    /// Nothing of it is here or on its way, or its listener stopped it.
    #[default]
    Free,
    /// On its way. How much of it has come is known once files are coming.
    Getting { percent: Option<u8> },
    /// Several sources were found and none is clearly the right one.
    Choose,
    /// Nothing of it came. Without a reason its own request knows why.
    Failed(Option<Why>),
    /// It can play. Transfers knows about songs of an album that did not come.
    Ready,
}

/// Why nothing of it came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    Problem(TransferProblem),
    /// It is downloaded and waits for its listener to say what it is.
    NeedsMatch,
}

/// How far the own request for it is. The text is the job of a song or the batch of an album.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Asked<'a> {
    #[default]
    No,
    /// The server has not said what becomes of it. Its answer names the job or the batch.
    Running(Option<&'a str>),
    /// The server has nothing more to say, so its files tell.
    Sent(Option<&'a str>),
    Choose(Option<&'a str>),
    Failed(Option<&'a str>),
}

impl<'a> Asked<'a> {
    fn id(self) -> Option<&'a str> {
        match self {
            Self::No => None,
            Self::Running(id) | Self::Sent(id) | Self::Choose(id) | Self::Failed(id) => id,
        }
    }
}

/// Whether the library has the whole album, and not only a song of it. A catalog that does not say
/// how many songs there are cannot tell the two apart.
pub fn has_whole_album(in_library: u32, in_catalog: Option<u32>) -> bool {
    in_library > 0 && in_catalog.is_none_or(|songs| in_library >= songs)
}

/// Artist and title of a song or an album, each as a whole. A name that only contains another one
/// is a different one, so the live version does not hold the song.
pub type NameKey = (String, String);

/// None when half of it is missing, because then it could be anything.
pub fn name_key(artist: &str, title: &str) -> Option<NameKey> {
    let (artist, title) = (fold_search_text(artist), fold_search_text(title));
    (!artist.is_empty() && !title.is_empty()).then_some((artist, title))
}

/// What the transfers say about the songs and albums of the catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnItsWay {
    /// By job, by batch, and by row for a file without a batch.
    pub requests: HashMap<String, Standing>,
    /// Whoever asked for it, and wherever. Only what is on its way.
    pub songs: HashMap<NameKey, Standing>,
    pub albums: HashMap<NameKey, Standing>,
}

impl OnItsWay {
    pub fn of<'a>(rows: impl IntoIterator<Item = &'a DownloadProgress>) -> Self {
        let mut jobs: HashMap<&str, Vec<&DownloadProgress>> = HashMap::new();
        let mut batches: HashMap<&str, Vec<&DownloadProgress>> = HashMap::new();
        let mut alone = Vec::new();
        for row in rows {
            if let Some(job) = row.job_id.as_deref() {
                jobs.entry(job).or_default().push(row);
            }
            match row.batch_id.as_deref() {
                Some(batch) => batches.entry(batch).or_default().push(row),
                None => alone.push(row),
            }
        }
        let mut found = Self::default();
        for rows in batches.values() {
            found.note_songs(rows);
            let standing = standing_of(rows);
            let album = rows.iter().find_map(|row| row.asked_album.as_ref());
            if let (Some(AskedAlbum { artist, title }), Standing::Getting { .. }) =
                (album, standing)
            {
                let key = name_key(artist, title);
                found.albums.extend(key.map(|key| (key, standing)));
            }
        }
        for row in alone {
            found.note_songs(&[row]);
            (found.requests).insert(row.item.clone(), standing_of(&[row]));
        }
        for (id, rows) in jobs.into_iter().chain(batches) {
            found.requests.insert(id.to_string(), standing_of(&rows));
        }
        found
    }

    fn note_songs(&mut self, batch: &[&DownloadProgress]) {
        for row in batch.iter().filter(|row| row.in_flight()) {
            let (artist, title) = song_name(row, batch.len() > 1);
            // The folders of a source do not always name the artist, the album that was asked for
            // does.
            let of_album = row.asked_album.as_ref().map(|album| album.artist.as_str());
            for artist in [Some(artist.as_str()), of_album].into_iter().flatten() {
                let key = name_key(artist, &title);
                self.songs.extend(key.map(|key| (key, standing_of(&[row]))));
            }
        }
    }

    /// Whether Transfers has anything to show for a song.
    pub fn lists_song(&self, asked: Asked, artist: &str, title: &str) -> bool {
        self.lists(asked, &self.songs, artist, title)
    }

    pub fn lists_album(&self, asked: Asked, artist: &str, title: &str) -> bool {
        self.lists(asked, &self.albums, artist, title)
    }

    fn lists(
        &self,
        asked: Asked,
        names: &HashMap<NameKey, Standing>,
        artist: &str,
        title: &str,
    ) -> bool {
        (asked.id()).is_some_and(|id| self.requests.contains_key(id))
            || name_key(artist, title).is_some_and(|key| names.contains_key(&key))
    }

    /// A song waits until its own request is over, because only that says when it can play.
    pub fn song(&self, asked: Asked, in_library: bool, artist: &str, title: &str) -> Standing {
        let own = (asked.id())
            .and_then(|job| self.requests.get(job).copied())
            .filter(|own| matches!(own, Standing::Getting { .. }));
        let named = || name_key(artist, title).and_then(|key| self.songs.get(&key).copied());
        decide(asked, own, named, in_library)
    }

    pub fn album(&self, asked: Asked, in_library: bool, artist: &str, title: &str) -> Standing {
        let own = asked
            .id()
            .and_then(|batch| self.requests.get(batch).copied());
        let named = || name_key(artist, title).and_then(|key| self.albums.get(&key).copied());
        decide(asked, own, named, in_library)
    }
}

/// `own` is what the files of the own request say, `named` what anything of the same name does.
fn decide(
    asked: Asked,
    own: Option<Standing>,
    named: impl FnOnce() -> Option<Standing>,
    in_library: bool,
) -> Standing {
    let running = |standing: &Standing| matches!(standing, Standing::Getting { .. });
    if let Some(running) = own.filter(running).or_else(named) {
        return running;
    }
    match (asked, own) {
        (Asked::Running(_), None) => Standing::Getting { percent: None },
        _ if in_library || own == Some(Standing::Ready) => Standing::Ready,
        (Asked::Choose(_), _) => Standing::Choose,
        (Asked::Failed(_), _) => Standing::Failed(None),
        (_, own) => own.unwrap_or_default(),
    }
}

/// What the files of one request say together.
pub fn standing_of(rows: &[&DownloadProgress]) -> Standing {
    let rows = || rows.iter().copied();
    if rows().any(DownloadProgress::in_flight) {
        let coming = rows().any(|row| row.state == DownloadState::InProgress);
        let percent = coming.then(|| percent_of(rows()));
        return Standing::Getting { percent };
    }
    let is = |status: SongStatus| rows().any(|row| song_status(row) == status);
    if is(SongStatus::InLibrary) {
        return Standing::Ready;
    }
    if is(SongStatus::NeedsMatch) {
        return Standing::Failed(Some(Why::NeedsMatch));
    }
    let mut lost = rows().filter(|row| row.state != DownloadState::Cancelled);
    lost.next().map_or(Standing::Free, |row| {
        Standing::Failed(Some(Why::Problem(problem(row))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::{IndexState, SkipKind};
    use DownloadState::{Cancelled, ImportSkipped, Imported, InProgress, Queued};

    const FREE: Standing = Standing::Free;

    fn getting(percent: impl Into<Option<u8>>) -> Standing {
        Standing::Getting {
            percent: percent.into(),
        }
    }

    fn row(item: &str, state: DownloadState, percent: f64) -> DownloadProgress {
        DownloadProgress {
            percent,
            ..DownloadProgress::queued(item.into(), "peer".into(), item.into(), 100)
                .with_state(state)
        }
    }

    fn in_job(job: &str, row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            job_id: Some(job.into()),
            ..row
        }
    }

    /// Asked for as a whole album.
    fn of_album(batch: &str, artist: &str, title: &str, row: DownloadProgress) -> DownloadProgress {
        DownloadProgress {
            asked_album: Some(AskedAlbum {
                artist: artist.into(),
                title: title.into(),
            }),
            ..row.with_batch(batch.into(), title.into())
        }
    }

    fn song(rows: &[DownloadProgress], asked: Asked, title: &str) -> Standing {
        OnItsWay::of(rows).song(asked, false, "Static Harbor", title)
    }

    fn album(rows: &[DownloadProgress], asked: Asked, artist: &str) -> Standing {
        OnItsWay::of(rows).album(asked, false, artist, "Greatest Hits")
    }

    #[test]
    fn the_request_its_files_other_files_and_the_library_are_put_in_one_order() {
        let cases = include_str!("../tests/standing_cases.txt").lines();
        for case in cases.filter(|line| !line.starts_with('#')) {
            let [asked, own, named, library, stands] =
                case.split_whitespace().collect::<Vec<_>>()[..]
            else {
                panic!("{case}")
            };
            let asked = match asked {
                "running" => Asked::Running(None),
                "sent" => Asked::Sent(None),
                "choose" => Asked::Choose(None),
                "failed" => Asked::Failed(None),
                _ => Asked::No,
            };
            let own = match own {
                "free" => Some(FREE),
                "getting" => Some(getting(None)),
                "ready" => Some(Standing::Ready),
                "failed" => Some(Standing::Failed(Some(Why::NeedsMatch))),
                _ => None,
            };
            let named = || (named == "yes").then(|| getting(None));
            let found = match decide(asked, own, named, library == "yes") {
                Standing::Free => "free",
                Standing::Getting { .. } => "getting",
                Standing::Choose => "choose",
                Standing::Failed(_) => "failed",
                Standing::Ready => "ready",
            };
            assert_eq!(found, stands, "{case}");
        }
    }

    #[test]
    fn a_song_that_comes_marks_only_the_song_with_its_whole_name() {
        let coming = |item: &str| [row(item, InProgress, 42.0)];
        let rows = coming("Music/Static Harbor/Glass Atlas/01 - Northern Line.flac");
        assert_eq!(song(&rows, Asked::No, "Northern Line"), getting(42));
        assert_eq!(song(&rows, Asked::No, "northern line"), getting(42));
        for other in ["Glass Atlas", "Line", "Northern", "Northern Line (Live)"] {
            assert_eq!(song(&rows, Asked::No, other), FREE, "{other}");
        }
        let live = coming("Music/Static Harbor/Glass Atlas/01 - Northern Line (Live).flac");
        assert_eq!(song(&live, Asked::No, "Northern Line"), FREE);
        let other = coming("Music/Static Harbor Trio/Glass Atlas/01 - Northern Line.flac");
        assert_eq!(song(&other, Asked::No, "Northern Line"), FREE);
        // Nobody knows whose it is.
        assert_eq!(
            song(&coming("Northern Line.flac"), Asked::No, "Northern Line"),
            FREE
        );
    }

    #[test]
    fn a_song_of_an_album_is_known_by_the_artist_of_the_album() {
        let file = |name: &str| row(&format!("share/new/{name}"), Queued, 0.0);
        let rows = ["01 Tidal Memory.flac", "02 Glass Atlas.flac"]
            .map(|name| of_album("b1", "Static Harbor", "Driftwood Codes", file(name)));
        assert_eq!(song(&rows, Asked::No, "Glass Atlas"), getting(None));
        assert_eq!(song(&rows, Asked::No, "Driftwood Codes"), FREE);
    }

    #[test]
    fn a_song_waits_for_its_own_request_and_shows_its_own_share() {
        let rows = [
            in_job(
                "j1",
                row("a/Static Harbor/x/Tidal Memory.flac", InProgress, 80.0),
            ),
            in_job("j2", row("b/file.flac", InProgress, 30.0)),
            in_job("j3", row("c/file.flac", Imported, 100.0)),
        ];
        assert_eq!(
            song(&rows, Asked::Running(Some("j2")), "Tidal Memory"),
            getting(30)
        );
        assert_eq!(
            song(&rows, Asked::Running(None), "Driftwood"),
            getting(None)
        );
        // The library has the file, and the server still looks for its place there.
        assert_eq!(
            song(&rows, Asked::Running(Some("j3")), "Driftwood"),
            getting(None)
        );
        assert_eq!(
            song(&rows, Asked::Choose(None), "Driftwood"),
            Standing::Choose
        );
        assert_eq!(
            song(&rows, Asked::Failed(None), "Driftwood"),
            Standing::Failed(None)
        );
        let owned =
            OnItsWay::default().song(Asked::Failed(None), true, "Static Harbor", "Driftwood");
        assert_eq!(owned, Standing::Ready, "it came some other way");
    }

    #[test]
    fn an_album_that_comes_leaves_the_others_with_its_title_alone() {
        let rows = [
            of_album(
                "b1",
                "Static Harbor",
                "Greatest Hits",
                row("a/1.flac", InProgress, 50.0),
            ),
            of_album(
                "b1",
                "Static Harbor",
                "Greatest Hits",
                row("a/2.flac", Queued, 0.0),
            ),
        ];
        assert_eq!(album(&rows, Asked::No, "Static Harbor"), getting(25));
        assert_eq!(album(&rows, Asked::No, "Hollow Pines"), FREE);
        assert_eq!(album(&rows, Asked::No, ""), FREE);
        // An older server says only the title, and one song of an album is not the album.
        let unnamed = rows.clone().map(|row| DownloadProgress {
            asked_album: None,
            ..row
        });
        assert_eq!(album(&unnamed, Asked::No, "Static Harbor"), FREE);
    }

    #[test]
    fn the_files_of_an_album_say_how_far_it_is() {
        let of_batch = |state, percent: f64| {
            row("a/1.flac", state, percent).with_batch("b1".into(), "x".into())
        };
        let sent = Asked::Sent(Some("b1"));
        let running = Asked::Running(Some("b1"));
        let state = |rows: &[DownloadProgress], asked| album(rows, asked, "Static Harbor");
        assert_eq!(state(&[], running), getting(None));
        assert_eq!(state(&[], sent), FREE, "nothing is known of it any more");
        let half = [of_batch(InProgress, 50.0), of_batch(Imported, 100.0)];
        assert_eq!(state(&half, running), getting(75));
        // What has come can play.
        let lost = || of_batch(DownloadState::Failed("raw words".into()), 0.0);
        for part in [
            [of_batch(Imported, 100.0), lost()],
            [of_batch(Imported, 100.0), of_batch(Cancelled, 0.0)],
        ] {
            assert_eq!(state(&part, sent), Standing::Ready);
            assert_eq!(state(&part, running), Standing::Ready);
            assert_eq!(state(&part, Asked::Failed(Some("b1"))), Standing::Ready);
        }
        let problem = |problem| Standing::Failed(Some(Why::Problem(problem)));
        let failed = [of_batch(Cancelled, 0.0), lost()];
        assert_eq!(
            state(&failed, sent),
            problem(TransferProblem::DownloadFailed)
        );
        for asked in [sent, running] {
            assert_eq!(state(&[of_batch(Cancelled, 0.0)], asked), FREE, "stopped");
        }
        let skipped = |retryable, skip| DownloadProgress {
            retryable,
            skip,
            ..of_batch(ImportSkipped, 100.0)
        };
        let asks = [
            skipped(true, Some(SkipKind::NoMatch { candidates: None })),
            lost(),
        ];
        assert_eq!(state(&asks, sent), Standing::Failed(Some(Why::NeedsMatch)));
        assert_eq!(
            state(&[skipped(false, None)], sent),
            problem(TransferProblem::NotAdded)
        );
        let had = [skipped(false, Some(SkipKind::AlreadyInLibrary)), lost()];
        assert_eq!(state(&had, sent), Standing::Ready);
        let waits = DownloadProgress {
            index: Some(IndexState::Waiting),
            ..of_batch(Imported, 100.0)
        };
        assert_eq!(
            state(&[waits], sent),
            getting(None),
            "the library does not list it yet"
        );
    }

    #[test]
    fn an_album_of_which_the_library_has_one_song_can_still_be_had() {
        assert!(!has_whole_album(1, Some(10)));
        assert!(has_whole_album(10, Some(10)));
        assert!(has_whole_album(12, Some(10)), "with its bonus songs");
        assert!(has_whole_album(1, None));
        assert!(!has_whole_album(0, None));
        let known = OnItsWay::default();
        let state =
            |in_library| known.album(Asked::No, in_library, "Static Harbor", "Greatest Hits");
        assert_eq!((state(true), state(false)), (Standing::Ready, FREE));
    }
}
