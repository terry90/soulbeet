//! The songs and albums that wait until their listener picks a source.

use super::*;
use shared::download::DownloadQuery;
use shared::metadata::{CatalogTrack, Track};
use shared::waiting::{FoundSources, WaitingRequest};

/// The sources that came with the news of a song that was asked for here.
#[derive(Debug, Clone, PartialEq)]
pub struct SongChoice {
    pub query: DownloadQuery,
    pub found: FoundSources,
}

/// News that no source was sure enough, until a notice tells of it.
#[derive(Debug, Clone, PartialEq)]
pub struct NoSureSource {
    pub title: String,
    pub choice: SongChoice,
}

pub fn song_query(remote: &RemoteCatalogTrack) -> DownloadQuery {
    DownloadQuery::from(CatalogTrack::from(remote.clone()).to_track())
}

pub(super) fn track_key(track: &Track) -> String {
    let (id, album) = (Some(track.id.as_str()), track.album_title.as_deref());
    remote_acquire_key(
        track.mbid.as_deref(),
        id,
        &track.artist,
        &track.title,
        album,
    )
}

/// The song of a request that waits, as it is asked for again.
pub(super) fn song_of(request: &WaitingRequest) -> Option<RemoteCatalogTrack> {
    let track = request
        .wanted
        .tracks
        .first()
        .filter(|_| !request.is_album())?;
    Some(RemoteCatalogTrack {
        id: track.id.clone(),
        mbid: track.mbid.clone().unwrap_or_default(),
        release_mbid: track.release_mbid.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        artist_id: None,
        album: track.album_title.clone().unwrap_or_default(),
        album_id: track.album_id.clone(),
        duration_secs: track.duration_secs().unwrap_or(0),
        year: None,
        cover_url: None,
        variant_label: None,
        provider: String::new(),
        key: track.key.clone(),
        disc: track.disc,
        position: track.position,
        release_group_mbid: None,
    })
}

/// A song has the key Search knows it by, so its row stays one when it is asked for again.
fn row_key(request: &WaitingRequest) -> String {
    match (&request.wanted.album, request.wanted.tracks.first()) {
        (None, Some(track)) => track_key(track),
        _ => format!("waiting:{}", request.job_id),
    }
}

/// Rows for those that wait. A song that was asked for again since has a row that says how it goes.
pub(super) fn waiting_rows(
    waiting: &[WaitingRequest],
    asked_again: &[&RemoteCatalogTrack],
) -> Vec<AcquireTransferRow> {
    let is_asked = |request: &WaitingRequest| {
        (asked_again.iter()).any(|remote| request.is_for(&song_query(remote)))
    };
    (waiting.iter())
        .filter(|request| !is_asked(request))
        .map(|request| AcquireTransferRow {
            key: row_key(request),
            title: request.title().to_string(),
            artist: request.artist().to_string(),
            stage: AcquireStage::NeedsSource,
            service: None,
            job_id: Some(request.job_id.clone()),
            is_album: request.is_album(),
        })
        .collect()
}

impl AskedSongs {
    /// The server lists `now` where it listed `before`. What waits there waits here too, also when
    /// its news was missed, and what was answered on another device needs no choice any more.
    pub(super) fn follow_waiting(
        mut self,
        mut choices: Signal<HashMap<String, SongChoice>>,
        before: &[WaitingRequest],
        now: &[WaitingRequest],
    ) {
        let waits = |song: &RefusedAcquire| {
            !song.is_asked
                && now
                    .iter()
                    .any(|request| song.jobs.contains(&request.job_id))
        };
        let known: Vec<String> = (self.refused.peek().iter())
            .filter(|(_, song)| waits(song))
            .map(|(key, _)| key.clone())
            .collect();
        for key in known {
            self.refused.write().remove(&key);
            let waits = AcquireStageBadge::NeedsManualChoice { message: None };
            self.badges.write().insert(key, waits);
        }
        let is_gone = |request: &&WaitingRequest| {
            !now.iter()
                .any(|other| other.job_id == request.job_id || other.is_for(&request.wanted))
        };
        let gone: Vec<&WaitingRequest> = before.iter().filter(is_gone).collect();
        if gone.is_empty() {
            return;
        }
        let answered: Vec<String> = (choices.peek().iter())
            .filter(|(_, choice)| gone.iter().any(|request| request.is_for(&choice.query)))
            .map(|(key, _)| key.clone())
            .chain(gone.iter().map(|request| row_key(request)))
            .collect();
        choices.write().retain(|key, _| !answered.contains(key));
        (self.badges.write()).retain(|key, badge| {
            !answered.contains(key) || !matches!(badge, AcquireStageBadge::NeedsManualChoice { .. })
        });
    }
}

impl DesktopStudio {
    /// The request of the server for this song or album, while it waits.
    pub fn waiting_for(&self, query: &DownloadQuery) -> Option<WaitingRequest> {
        let list = self.transfers_snapshot.read();
        list.waiting
            .iter()
            .find(|request| request.is_for(query))
            .cloned()
    }

    /// The sources that came with the news of this song.
    pub fn choice_for(&self, query: &DownloadQuery) -> Option<FoundSources> {
        let key = track_key(query.tracks.first()?);
        let choices = self.acquire_choices.peek();
        choices.get(&key).map(|choice| choice.found.clone())
    }

    /// What a row of the list was asked for, or none when it has gone.
    pub fn wanted_of(&self, key: &str) -> Option<DownloadQuery> {
        let list = self.transfers_snapshot.peek();
        let waiting = list.waiting.iter().find(|request| row_key(request) == key);
        waiting.map(|request| request.wanted.clone()).or_else(|| {
            let refused = self.refused_acquires.peek();
            refused.get(key).map(|song| song_query(&song.remote))
        })
    }

    /// Asks the server for the song of a row once more. It plays only when that was asked for since
    /// the app was started. False for an album, which is asked for elsewhere.
    pub fn ask_again(&mut self, player: PlayerContext, key: &str) -> bool {
        let refused = self
            .refused_acquires
            .peek()
            .get(key)
            .map(|song| song.remote.clone());
        let is_known = refused.is_some() || self.acquire_choices.peek().contains_key(key);
        let waiting = || {
            let list = self.transfers_snapshot.peek();
            let request = list.waiting.iter().find(|request| row_key(request) == key);
            request.and_then(song_of)
        };
        let Some(remote) = refused.or_else(waiting) else {
            return false;
        };
        let plays = is_known && !self.downloads_only.peek().contains(key);
        self.acquire_remote(player, remote, plays);
        true
    }

    /// Takes a row without a download off the list.
    pub fn dismiss_asked(&mut self, key: &str) {
        self.asked_songs().dismiss(key);
        let list = self.transfers_snapshot.peek();
        let job = (list.waiting.iter().find(|request| row_key(request) == key))
            .map(|request| request.job_id.clone());
        let (Some(job), Some(core)) = (job, self.core.peek().clone()) else {
            return;
        };
        let (notices, t) = (self.notices, self.settings_translator());
        spawn_studio_task(self.transfers_snapshot, async move {
            if let Err(error) = core.dismiss_waiting(&job).await {
                notices.show(discard_error(t, &error));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_state::tests::{asked_songs, catalog_song};
    use serde_json::json;

    fn waiting(job: &str, title: &str) -> WaitingRequest {
        WaitingRequest {
            job_id: job.into(),
            wanted: song_query(&catalog_song(title)),
            from_playlist: false,
        }
    }

    fn found() -> FoundSources {
        FoundSources {
            search_id: "s1".into(),
            groups: vec![],
        }
    }

    fn rows(songs: AskedSongs, waiting: &[WaitingRequest]) -> Vec<(String, AcquireStage)> {
        let rows = acquire_rows(&songs.refused.peek(), vec![], &HashMap::new(), waiting);
        rows.into_iter().map(|row| (row.title, row.stage)).collect()
    }

    #[test]
    fn a_song_and_an_album_wait_after_a_restart_with_what_they_can_be_asked_by() {
        let mut album = waiting("j2", "Intro");
        let names = json!({ "id": "a1", "title": "Harbor", "artist": "Mira Vale" });
        album.wanted = album.wanted.album(serde_json::from_value(names).unwrap());
        let listed = [waiting("j1", "Low Water"), album];
        let rows = waiting_rows(&listed, &[]);
        let told: Vec<_> = (rows.iter())
            .map(|row| (row.title.as_str(), row.is_album, row.job_id.as_deref()))
            .collect();
        assert_eq!(
            told,
            [
                ("Low Water", false, Some("j1")),
                ("Harbor", true, Some("j2"))
            ]
        );
        assert!(rows
            .iter()
            .all(|row| row.stage == AcquireStage::NeedsSource));

        let again = song_of(&listed[0]).unwrap();
        assert_eq!(
            remote_track_acquire_key(&again),
            rows[0].key,
            "it stays one row"
        );
        assert_eq!(
            (again.title.as_str(), again.duration_secs),
            ("Low Water", 214)
        );
        assert_eq!(song_of(&listed[1]), None);
    }

    #[test]
    fn a_song_asked_for_again_has_one_row_and_can_still_have_its_source_picked() {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        let songs = asked_songs(&dom);
        let told = rows(songs, &[waiting("j1", "Low Water"), waiting("j2", "Amber")]);
        let titles: Vec<&str> = told.iter().map(|(title, _)| title.as_str()).collect();
        assert_eq!(titles, ["Amber", "Low Water"]);
        assert_eq!(told[0].1, AcquireStage::NeedsSource);
        let AcquireStage::Failed {
            can_pick_source, ..
        } = &told[1].1
        else {
            panic!("{:?}", told[1]);
        };
        assert!(can_pick_source);
    }

    #[test]
    fn a_missed_question_is_asked_after_all_and_goes_when_another_device_answers() {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        let mut songs = asked_songs(&dom);
        dom.in_scope(ScopeId::APP, || {
            let mut choices = Signal::new(HashMap::new());
            songs.refused.write().get_mut("low").unwrap().jobs = vec!["j1".into()];
            let listed = [waiting("j1", "Low Water")];
            songs.follow_waiting(choices, &[], &listed);
            assert!(songs.refused.peek().is_empty());
            let badge = songs.badges.peek().get("low").cloned();
            assert!(matches!(
                badge,
                Some(AcquireStageBadge::NeedsManualChoice { .. })
            ));
            assert_eq!(
                rows(songs, &listed),
                [("Low Water".into(), AcquireStage::NeedsSource)]
            );

            let query = listed[0].wanted.clone();
            choices.write().insert(
                "low".into(),
                SongChoice {
                    query,
                    found: found(),
                },
            );
            songs.follow_waiting(choices, &listed, &listed);
            assert_eq!(choices.peek().len(), 1);
            songs.follow_waiting(choices, &listed, &[]);
            assert!(choices.peek().is_empty() && songs.badges.peek().is_empty());
        });
    }

    #[test]
    fn a_new_try_is_not_taken_for_the_question_that_went() {
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        let mut songs = asked_songs(&dom);
        dom.in_scope(ScopeId::APP, || {
            let running = AcquireStageBadge::Importing;
            songs.badges.write().insert("low".into(), running.clone());
            let choices = Signal::new(HashMap::new());
            songs.follow_waiting(choices, &[waiting("j1", "Low Water")], &[]);
            assert_eq!(songs.badges.peek().get("low"), Some(&running));
            assert_eq!(songs.refused.peek().len(), 1);
        });
    }
}
