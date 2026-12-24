//! Songs and albums for which no sure source was found. They wait until their listener picks one.

use serde::{Deserialize, Serialize};

use crate::download::{DownloadQuery, DownloadableGroup};
use crate::transfers::{TransferAction, TransferCard, TransferSection};

/// What the server still knows of a request that waits for a source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WaitingRequest {
    pub job_id: String,
    pub wanted: DownloadQuery,
    /// Its song belongs to an imported playlist.
    #[serde(default)]
    pub from_playlist: bool,
}

/// The sources the server found for a request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FoundSources {
    pub search_id: String,
    pub groups: Vec<DownloadableGroup>,
}

impl WaitingRequest {
    pub fn is_album(&self) -> bool {
        self.wanted.album.is_some()
    }

    /// Whether it was made for the song or the album of `wanted`.
    pub fn is_for(&self, wanted: &DownloadQuery) -> bool {
        let same = |a: &str, b: &str| a.trim().to_lowercase() == b.trim().to_lowercase();
        // An empty id names nothing.
        let same_id = |a: Option<&str>, b: Option<&str>| {
            let known = a
                .zip(b)
                .filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty());
            known.map(|(a, b)| same(a, b))
        };
        match (&self.wanted.album, &wanted.album) {
            (Some(own), Some(album)) => {
                same_id(Some(&own.id), Some(&album.id)).unwrap_or_else(|| {
                    same(&own.title, &album.title) && same(&own.artist, &album.artist)
                })
            }
            (None, None) => {
                let ([own], [track]) = (&self.wanted.tracks[..], &wanted.tracks[..]) else {
                    return false;
                };
                let same_album = (own.album_title.as_deref().zip(track.album_title.as_deref()))
                    .is_none_or(|(own, album)| same(own, album));
                same_id(own.mbid.as_deref(), track.mbid.as_deref()).unwrap_or_else(|| {
                    same_album && same(&own.title, &track.title) && same(&own.artist, &track.artist)
                })
            }
            _ => false,
        }
    }

    pub fn title(&self) -> &str {
        match (&self.wanted.album, self.wanted.tracks.first()) {
            (Some(album), _) => &album.title,
            (None, track) => track.map_or("", |track| &track.title),
        }
    }

    pub fn artist(&self) -> &str {
        match (&self.wanted.album, self.wanted.tracks.first()) {
            (Some(album), _) => &album.artist,
            (None, track) => track.map_or("", |track| &track.artist),
        }
    }
}

pub const WAITING_SECTION: TransferSection = TransferSection::NeedsSource;
pub const WAITING_MAIN: TransferAction = TransferAction::PickSource;
pub const WAITING_MENU: [TransferAction; 3] = [
    TransferAction::TryAgain,
    TransferAction::Details,
    TransferAction::RemoveFromList,
];

impl TransferCard {
    pub fn is_of_job(&self, job: &str) -> bool {
        self.rows
            .iter()
            .any(|row| row.job_id.as_deref() == Some(job))
    }

    /// Nothing came of `job` and nothing is left of it, so only its request can start over.
    pub fn came_to_nothing(&self, job: &str) -> bool {
        self.section() == TransferSection::Failed
            && self.kept().is_none()
            && (self.rows.iter()).all(|row| row.job_id.as_deref() == Some(job))
    }
}

/// The requests that wait, in the order of the list, and the downloads beside them. A request and
/// its download are one row: the download once it is on its way, the request after that failed.
pub fn beside_downloads(
    waiting: &[WaitingRequest],
    mut cards: Vec<TransferCard>,
) -> (Vec<WaitingRequest>, Vec<TransferCard>) {
    let waits = |request: &&WaitingRequest| {
        let job = request.job_id.as_str();
        (cards.iter()).all(|card| !card.is_of_job(job) || card.came_to_nothing(job))
    };
    let mut waiting: Vec<WaitingRequest> = waiting.iter().filter(waits).cloned().collect();
    waiting.sort_by(|a, b| (a.title(), &a.job_id).cmp(&(b.title(), &b.job_id)));
    cards.retain(|card| !(waiting.iter()).any(|request| card.is_of_job(&request.job_id)));
    (waiting, cards)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::{DownloadProgress, DownloadState};
    use crate::metadata::{Album, Track};
    use crate::transfers::transfer_cards;
    use serde_json::json;

    fn song(job: &str, title: &str) -> WaitingRequest {
        let track = json!({ "id": "", "title": title, "artist": "Nora Vance" });
        let track: Track = serde_json::from_value(track).unwrap();
        WaitingRequest {
            job_id: job.into(),
            wanted: DownloadQuery::new(vec![track]),
            from_playlist: false,
        }
    }

    fn cards(rows: &[(&str, &str, DownloadState)]) -> Vec<TransferCard> {
        let rows: Vec<DownloadProgress> = (rows.iter())
            .map(|(item, job, state)| DownloadProgress {
                job_id: Some(job.to_string()),
                ..DownloadProgress::queued(item.to_string(), "peer".into(), item.to_string(), 1)
                    .with_state(state.clone())
            })
            .collect();
        transfer_cards(&rows)
    }

    fn shown(waiting: &[WaitingRequest], listed: Vec<TransferCard>) -> (Vec<String>, usize) {
        let (waiting, cards) = beside_downloads(waiting, listed);
        let jobs = waiting.into_iter().map(|request| request.job_id);
        (jobs.collect(), cards.len())
    }

    #[test]
    fn a_request_leaves_the_list_once_a_source_is_on_its_way_and_comes_back_when_that_fails() {
        let waiting = [song("j1", "Salt Choir")];
        assert_eq!(shown(&waiting, vec![]), (vec!["j1".into()], 0));
        for state in [
            DownloadState::Queued,
            DownloadState::InProgress,
            DownloadState::Imported,
        ] {
            let listed = cards(&[("a.flac", "j1", state.clone())]);
            assert_eq!(shown(&waiting, listed), (vec![], 1), "{state:?}");
        }
        let failed = cards(&[("a.flac", "j1", DownloadState::Failed("gone".into()))]);
        assert_eq!(shown(&waiting, failed), (vec!["j1".into()], 0), "one row");
    }

    #[test]
    fn a_new_try_hides_the_request_while_an_earlier_failure_is_still_listed() {
        let waiting = [song("j1", "Salt Choir")];
        let failed = DownloadState::Failed("gone".into());
        let mut listed = cards(&[("a.flac", "j1", failed)]);
        listed.extend(cards(&[("b.flac", "j1", DownloadState::InProgress)]));
        assert_eq!(shown(&waiting, listed), (vec![], 2));
    }

    #[test]
    fn requests_keep_their_order_by_title_and_other_downloads_stay() {
        let waiting = [song("j1", "Slow Harbor"), song("j2", "Night Garden")];
        let failed = DownloadState::Failed("gone".into());
        let listed = cards(&[("a.flac", "other", failed)]);
        assert_eq!(shown(&waiting, listed), (vec!["j2".into(), "j1".into()], 1));
    }

    #[test]
    fn a_request_is_known_by_its_recording_or_else_by_its_names() {
        let of = |title: &str, album: Option<&str>, mbid: Option<&str>| {
            let mut wanted = song("j1", title).wanted;
            wanted.tracks[0].album_title = album.map(str::to_string);
            wanted.tracks[0].mbid = mbid.map(str::to_string);
            wanted
        };
        let mut request = song("j1", "Salt Choir");
        request.wanted = of("Salt Choir", Some("Harbor"), Some("m1"));
        for (wanted, is_same) in [
            (of("Another Name", None, Some("M1")), true),
            (of("Salt Choir", Some("Harbor"), Some("m2")), false),
            (of(" salt choir", None, None), true),
            (of("Salt Choir", Some("harbor"), Some("")), true),
            (of("Salt Choir", Some("Live at the Pier"), None), false),
            (of("Slow Harbor", None, None), false),
            (DownloadQuery::new(vec![]), false),
        ] {
            assert_eq!(request.is_for(&wanted), is_same, "{wanted:?}");
        }
    }

    #[test]
    fn an_album_is_named_by_itself_and_not_by_its_first_song() {
        let wanted = json!({ "id": "", "title": "Harbor Lights", "artist": "The Tides" });
        let wanted: Album = serde_json::from_value(wanted).unwrap();
        let mut album = song("j1", "Intro");
        album.wanted = album.wanted.album(wanted);
        assert!(album.is_album());
        assert_eq!(
            (album.title(), album.artist()),
            ("Harbor Lights", "The Tides")
        );
        assert!(!song("j1", "Intro").is_album());
    }
}
