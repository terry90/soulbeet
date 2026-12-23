//! Picking the right release for music the importer was not sure about: what a listener chose and
//! typed so far, and what each way to import would send. The same on every client.

use crate::download::{AsIsTagOverrides, ImportChoice, MatchCandidate, MatchChoices, MatchKind};

/// So many matches show at once.
const ALL_SHOWN_UP_TO: usize = 6;
/// So many show before a longer list is asked for whole.
const FIRST_SHOWN: usize = 5;

/// Names a match wherever it stands in the list.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MatchKey {
    pub data_source: String,
    pub id: String,
}

impl MatchCandidate {
    pub fn key(&self) -> MatchKey {
        MatchKey {
            data_source: self.data_source.clone(),
            id: self.id.clone(),
        }
    }
}

impl MatchChoices {
    /// Whether each of its files could be imported by itself: it is an album of more than one.
    pub fn can_separate(&self) -> bool {
        let files = self.files.or_else(|| {
            let fit = (self.candidates.iter()).find_map(|candidate| candidate.tracks)?;
            Some(fit.matched + fit.extra_files)
        });
        self.kind == MatchKind::Album && files != Some(1)
    }

    /// The tags to start from: those of the best match, else what the files are called.
    pub fn first_tags(&self, item: &str, batch_label: Option<&str>) -> AsIsTagOverrides {
        let Some(best) = self.candidates.first() else {
            let (artist, album) = named_artist_and_album(batch_label, item);
            return AsIsTagOverrides {
                artist,
                album: Some(album),
                ..Default::default()
            };
        };
        let (title, album) = match self.kind {
            MatchKind::Album => (String::new(), Some(best.title.clone())),
            MatchKind::Track => (best.title.clone(), best.album.clone()),
        };
        AsIsTagOverrides {
            artist: best.artist.clone(),
            title,
            album,
            year: best.year.map(|year| year.to_string()),
            ..Default::default()
        }
    }
}

/// The ways to import inside the picker. Each has a button of its own, and an answer belongs to
/// the button that asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportWay {
    /// One of the matches.
    Match,
    /// A MusicBrainz link.
    Link,
    /// Tags typed by hand.
    Tags,
    /// Every track of an album by itself.
    Separately,
}

impl ImportWay {
    /// None for what the row around the picker asks for.
    pub fn of(choice: &ImportChoice) -> Option<Self> {
        match choice {
            ImportChoice::Candidate { .. } => Some(Self::Match),
            ImportChoice::MusicBrainz(_) => Some(Self::Link),
            ImportChoice::AsIsWithTags(_) => Some(Self::Tags),
            ImportChoice::AsSingletons => Some(Self::Separately),
            ImportChoice::Auto | ImportChoice::AsIs => None,
        }
    }
}

/// What a listener has in front of them for one kept import. It is theirs: loading the matches
/// again, a refusal or closing the picker takes nothing of it away. It ends with its import: the
/// songs of an album that was split have the names of its files, and nothing was chosen for them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MatchDraft {
    pub found: Option<MatchChoices>,
    pub picked: Option<MatchKey>,
    pub link: String,
    pub tags: AsIsTagOverrides,
    /// Whether a long list shows whole.
    pub shows_all: bool,
    /// Whether the other ways to import show.
    pub ways_open: bool,
    /// The one of them that is open.
    pub open_way: Option<ImportWay>,
    /// The way the last answer is about. None when the row around the picker asked.
    pub asked: Option<ImportWay>,
    /// The server took an import of it. What it finds next is for another one.
    pub is_sent: bool,
}

impl MatchDraft {
    /// Takes the matches that were loaded. Returns whether the one picked is gone.
    pub fn fill(&mut self, found: MatchChoices, item: &str, batch_label: Option<&str>) -> bool {
        let is_another_kind = (self.found.as_ref()).is_some_and(|had| had.kind != found.kind);
        if self.is_sent || is_another_kind {
            *self = Self::default();
        }
        let is_first = self.found.is_none();
        if is_first {
            self.tags = found.first_tags(item, batch_label);
        }
        let has_untagged_matches = found.missing_tags && !found.candidates.is_empty();
        self.found = Some(found);
        if is_first && has_untagged_matches {
            self.show_way(ImportWay::Tags);
        }
        if self.open_way == Some(self.lead()) {
            self.open_way = None;
        }
        let index = self.picked.as_ref().map(|picked| {
            (self.candidates().iter()).position(|candidate| candidate.key() == *picked)
        });
        match index {
            Some(None) => {
                self.picked = None;
                self.asked = Some(ImportWay::Match);
            }
            // What is picked is never out of sight.
            Some(Some(index)) if index >= self.shown().len() => self.shows_all = true,
            _ => {}
        }
        index == Some(None)
    }

    fn candidates(&self) -> &[MatchCandidate] {
        (self.found.as_ref()).map_or(&[], |found| &found.candidates)
    }

    /// The matches in sight, in the order of the server.
    pub fn shown(&self) -> &[MatchCandidate] {
        let all = self.candidates();
        match self.shows_all || all.len() <= ALL_SHOWN_UP_TO {
            true => all,
            false => &all[..FIRST_SHOWN],
        }
    }

    /// Whether the matches come from more than one source, so each names its own.
    pub fn mixes_sources(&self) -> bool {
        (self.candidates().windows(2)).any(|pair| pair[0].data_source != pair[1].data_source)
    }

    /// The way the picker is about.
    pub fn lead(&self) -> ImportWay {
        match &self.found {
            Some(found) if !found.candidates.is_empty() => ImportWay::Match,
            Some(found) if found.missing_tags => ImportWay::Tags,
            _ => ImportWay::Link,
        }
    }

    /// The ways below it.
    pub fn other_ways(&self) -> Vec<ImportWay> {
        let lead = self.lead();
        let mut ways = vec![ImportWay::Link, ImportWay::Tags];
        ways.retain(|way| *way != lead);
        if self.found.as_ref().is_some_and(MatchChoices::can_separate) {
            ways.push(ImportWay::Separately);
        }
        ways
    }

    /// Whether the last answer is about a way that is not here any more, as the matches are gone.
    pub fn has_lost_way(&self) -> bool {
        (self.asked).is_some_and(|way| way != self.lead() && !self.other_ways().contains(&way))
    }

    /// The way whose button says that an import is on its way: the one that asked while it is in
    /// sight, else the one the picker is about.
    pub fn working_way(&self) -> ImportWay {
        let lead = self.lead();
        let is_below =
            |way| self.ways_open && (way == ImportWay::Separately || self.open_way == Some(way));
        (self.asked.filter(|way| is_below(*way))).unwrap_or(lead)
    }

    pub fn toggle_ways(&mut self) {
        self.ways_open = !self.ways_open;
    }

    pub fn toggle_way(&mut self, way: ImportWay) {
        self.open_way = (self.open_way != Some(way)).then_some(way);
    }

    /// Opens one of the other ways, unless the picker is about it already.
    pub fn show_way(&mut self, way: ImportWay) {
        if self.lead() != way {
            self.ways_open = true;
            self.open_way = Some(way);
        }
    }

    /// What this way would import, once it has what it needs.
    pub fn choice(&self, way: ImportWay) -> Option<ImportChoice> {
        match way {
            ImportWay::Match => {
                let picked = self.picked.as_ref()?;
                (self.candidates().iter())
                    .any(|candidate| candidate.key() == *picked)
                    .then(|| ImportChoice::Candidate {
                        data_source: picked.data_source.clone(),
                        id: picked.id.clone(),
                    })
            }
            ImportWay::Link => filled(&self.link).map(ImportChoice::MusicBrainz),
            ImportWay::Tags => tag_choice(self.found.as_ref()?.kind, &self.tags),
            ImportWay::Separately => Some(ImportChoice::AsSingletons),
        }
    }
}

fn filled(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn tag_choice(kind: MatchKind, tags: &AsIsTagOverrides) -> Option<ImportChoice> {
    let artist = filled(&tags.artist)?;
    let album = tags.album.as_deref().and_then(filled);
    let (title, album_artist) = match kind {
        MatchKind::Album => {
            album.as_ref()?;
            (String::new(), Some(artist.clone()))
        }
        MatchKind::Track => (filled(&tags.title)?, None),
    };
    Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
        artist,
        title,
        album,
        album_artist,
        year: tags.year.as_deref().and_then(filled),
    }))
}

fn named_artist_and_album(batch_label: Option<&str>, item: &str) -> (String, String) {
    let both = |name: &str| {
        let (artist, album) = name.split_once(" - ")?;
        Some((filled(artist)?, filled(album)?))
    };
    if let Some(label) = batch_label.and_then(filled) {
        return both(&label).unwrap_or((String::new(), label));
    }
    let folders: Vec<&str> = (item.split(['/', '\\']).map(str::trim))
        .filter(|part| !part.is_empty())
        .collect();
    match folders[..] {
        [.., above, folder, _] => both(folder).unwrap_or((above.into(), folder.into())),
        [folder, _] => both(folder).unwrap_or((String::new(), folder.into())),
        _ => Default::default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::TrackFit;

    fn edition(source: &str, id: &str) -> MatchCandidate {
        MatchCandidate {
            data_source: source.into(),
            id: id.into(),
            artist: "Hollow Pines".into(),
            title: "Night Garden".into(),
            album: None,
            year: Some(2021),
            country: Some("US".into()),
            disambig: Some("Studio edition".into()),
            per_mille: 714,
            differs: vec!["album".into(), "missing tracks".into()],
            length_secs: None,
            tracks: Some(TrackFit {
                matched: 4,
                total: 5,
                extra_files: 0,
            }),
        }
    }

    fn found(kind: MatchKind, ids: &[&str]) -> MatchChoices {
        MatchChoices {
            kind,
            candidates: ids.iter().map(|id| edition("MusicBrainz", id)).collect(),
            missing_tags: false,
            job: None,
            files: None,
        }
    }

    fn untagged(kind: MatchKind, ids: &[&str]) -> MatchChoices {
        MatchChoices {
            missing_tags: true,
            ..found(kind, ids)
        }
    }

    fn filled(choices: MatchChoices) -> MatchDraft {
        let mut draft = MatchDraft::default();
        draft.fill(
            choices,
            "peer/Night Garden/01.flac",
            Some("Hollow Pines - Night Garden"),
        );
        draft
    }

    fn picked(id: &str) -> ImportChoice {
        ImportChoice::Candidate {
            data_source: "MusicBrainz".into(),
            id: id.into(),
        }
    }

    #[test]
    fn nothing_is_chosen_beforehand_not_even_a_single_match() {
        let draft = filled(found(MatchKind::Album, &["r1"]));
        assert_eq!(draft.picked, None);
        assert_eq!(draft.choice(ImportWay::Match), None);
    }

    #[test]
    fn only_an_album_of_more_than_one_file_is_split() {
        let of = |files, ids: &[&str]| MatchChoices {
            files,
            ..found(MatchKind::Album, ids)
        };
        assert!(!of(Some(1), &[]).can_separate());
        assert!(of(Some(2), &[]).can_separate());
        assert!(of(None, &[]).can_separate(), "an older server does not say");
        // What the server says goes before what a match has.
        assert!(!of(Some(1), &["r1"]).can_separate());
        assert!(!filled(of(Some(1), &[]))
            .other_ways()
            .contains(&ImportWay::Separately));
    }

    #[test]
    fn a_pick_is_kept_by_source_and_id_when_the_matches_load_in_another_order() {
        let mut draft = filled(found(MatchKind::Album, &["r1", "r2"]));
        draft.picked = Some(edition("MusicBrainz", "r2").key());
        assert!(!draft.fill(found(MatchKind::Album, &["r3", "r2", "r1"]), "", None));
        assert_eq!(draft.choice(ImportWay::Match), Some(picked("r2")));
    }

    #[test]
    fn a_pick_the_new_matches_do_not_have_is_dropped_and_said() {
        let mut draft = filled(found(MatchKind::Album, &["r1", "r2"]));
        draft.picked = Some(edition("MusicBrainz", "r2").key());
        assert!(draft.fill(found(MatchKind::Album, &["r1"]), "", None));
        assert_eq!(draft.picked, None);
        assert_eq!(draft.asked, Some(ImportWay::Match), "says so at its button");
        assert_eq!(draft.choice(ImportWay::Match), None);
        assert!(!draft.has_lost_way());
        assert!(!draft.fill(found(MatchKind::Album, &["r1"]), "", None));

        // Without any match there is no button left to say it at.
        for none in [
            found(MatchKind::Album, &[]),
            untagged(MatchKind::Album, &[]),
        ] {
            let mut draft = filled(found(MatchKind::Album, &["r1", "r2"]));
            draft.picked = Some(edition("MusicBrainz", "r2").key());
            assert!(draft.fill(none, "", None));
            assert!(draft.has_lost_way());
            draft.asked = Some(ImportWay::Link);
            assert!(!draft.has_lost_way());
        }
    }

    #[test]
    fn nothing_chosen_for_an_album_is_kept_for_a_song_of_the_same_name() {
        let song = || MatchChoices {
            candidates: vec![MatchCandidate {
                title: "Cold Frame".into(),
                album: Some("Night Garden".into()),
                artist: "Mira Vale".into(),
                ..edition("MusicBrainz", "s1")
            }],
            ..untagged(MatchKind::Track, &[])
        };
        let mut draft = filled(found(MatchKind::Album, &["r1", "r2"]));
        draft.picked = Some(edition("MusicBrainz", "r2").key());
        draft.link = "typed".into();
        draft.tags.artist = "Typed".into();
        draft.asked = Some(ImportWay::Separately);
        assert!(!draft.fill(song(), "", None), "nothing was chosen for it");
        assert_eq!(draft, filled(song()));
        assert_eq!(draft.tags.title, "Cold Frame");
        assert_eq!(draft.open_way, Some(ImportWay::Tags));
    }

    #[test]
    fn an_import_that_was_taken_leaves_nothing_for_the_next_one() {
        let mut draft = filled(found(MatchKind::Album, &["r1", "r2"]));
        draft.picked = Some(edition("MusicBrainz", "r2").key());
        draft.link = "typed".into();
        draft.is_sent = true;
        assert!(!draft.fill(found(MatchKind::Album, &["r1"]), "x", Some("Duo - Live")));
        assert_eq!((draft.picked, draft.link), (None, String::new()));
        assert!(!draft.is_sent);
    }

    #[test]
    fn the_same_id_of_another_source_is_another_match() {
        let mut draft = filled(found(MatchKind::Album, &["r1"]));
        draft.picked = Some(edition("Discogs", "r1").key());
        assert_eq!(draft.choice(ImportWay::Match), None);
    }

    #[test]
    fn up_to_six_matches_show_at_once_and_from_seven_on_the_first_five() {
        let shown = |count: usize| {
            let ids: Vec<String> = (0..count).map(|n| n.to_string()).collect();
            let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
            filled(found(MatchKind::Album, &ids)).shown().len()
        };
        assert_eq!([1, 5, 6, 7, 20].map(shown), [1, 5, 6, 5, 5]);
        let mut draft = filled(found(
            MatchKind::Album,
            &["1", "2", "3", "4", "5", "6", "7"],
        ));
        draft.shows_all = true;
        assert_eq!(draft.shown().len(), 7);
        draft.fill(
            found(MatchKind::Album, &["1", "2", "3", "4", "5", "6", "7"]),
            "",
            None,
        );
        assert_eq!(draft.shown().len(), 7, "stays open while the draft is kept");
    }

    #[test]
    fn a_pick_among_the_later_matches_is_never_out_of_sight() {
        let ids = ["1", "2", "3", "4", "5", "6", "7"];
        let mut draft = filled(found(MatchKind::Album, &ids[..6]));
        draft.picked = Some(edition("MusicBrainz", "6").key());
        draft.fill(found(MatchKind::Album, &ids), "", None);
        assert_eq!(draft.shown().len(), 7);
    }

    #[test]
    fn matches_lead_then_missing_tags_and_a_link_when_there_is_nothing_else() {
        use ImportWay::{Link, Match, Separately, Tags};
        let lead = |choices| filled(choices).lead();
        assert_eq!(lead(found(MatchKind::Album, &["r1"])), Match);
        assert_eq!(lead(found(MatchKind::Album, &[])), Link);
        assert_eq!(lead(untagged(MatchKind::Album, &[])), Tags);
        assert_eq!(lead(untagged(MatchKind::Album, &["r1"])), Match);

        let ways = |choices| filled(choices).other_ways();
        assert_eq!(
            ways(found(MatchKind::Album, &["r1"])),
            [Link, Tags, Separately]
        );
        assert_eq!(ways(found(MatchKind::Album, &[])), [Tags, Separately]);
        assert_eq!(ways(untagged(MatchKind::Album, &[])), [Link, Separately]);
        assert_eq!(ways(found(MatchKind::Track, &["r1"])), [Link, Tags]);
        assert_eq!(ways(found(MatchKind::Track, &[])), [Tags]);
    }

    #[test]
    fn an_album_of_one_file_has_no_tracks_to_separate() {
        let mut choices = found(MatchKind::Album, &["r1"]);
        choices.candidates[0].tracks = Some(TrackFit {
            matched: 1,
            total: 9,
            extra_files: 0,
        });
        assert_eq!(
            filled(choices).other_ways(),
            [ImportWay::Link, ImportWay::Tags]
        );
    }

    #[test]
    fn files_without_tags_that_have_matches_open_with_the_tags_below() {
        let mut draft = filled(untagged(MatchKind::Album, &["r1"]));
        assert_eq!(draft.open_way, Some(ImportWay::Tags));
        assert!(draft.ways_open);
        // Closed by its listener, it stays closed.
        draft.toggle_ways();
        draft.fill(untagged(MatchKind::Album, &["r1"]), "", None);
        assert!(!draft.ways_open);

        assert!(!filled(untagged(MatchKind::Album, &[])).ways_open);
        assert!(!filled(found(MatchKind::Album, &["r1"])).ways_open);
    }

    #[test]
    fn one_way_is_open_at_a_time() {
        let mut draft = filled(found(MatchKind::Album, &["r1"]));
        draft.toggle_ways();
        draft.toggle_way(ImportWay::Link);
        assert_eq!(draft.open_way, Some(ImportWay::Link));
        draft.toggle_way(ImportWay::Tags);
        assert_eq!(draft.open_way, Some(ImportWay::Tags));
        draft.toggle_way(ImportWay::Tags);
        assert_eq!(draft.open_way, None);
    }

    #[test]
    fn a_place_can_open_the_picker_on_its_tags() {
        let mut draft = filled(found(MatchKind::Track, &["r1"]));
        draft.show_way(ImportWay::Tags);
        assert!(draft.ways_open);
        assert_eq!(draft.open_way, Some(ImportWay::Tags));

        // Already in front, it is not under the other ways too.
        let mut draft = filled(untagged(MatchKind::Track, &[]));
        draft.show_way(ImportWay::Tags);
        assert!(!draft.ways_open);
    }

    #[test]
    fn a_way_that_came_to_the_front_is_not_open_below_as_well() {
        let mut draft = filled(found(MatchKind::Album, &["r1"]));
        draft.toggle_ways();
        draft.toggle_way(ImportWay::Link);
        draft.fill(found(MatchKind::Album, &[]), "", None);
        assert_eq!(draft.lead(), ImportWay::Link);
        assert_eq!(draft.open_way, None);
    }

    #[test]
    fn a_link_is_sent_trimmed_and_only_when_there_is_one() {
        let mut draft = filled(found(MatchKind::Album, &[]));
        draft.link = "  ".into();
        assert_eq!(draft.choice(ImportWay::Link), None);
        draft.link = " musicbrainz.org/release/6a ".into();
        assert_eq!(
            draft.choice(ImportWay::Link),
            Some(ImportChoice::MusicBrainz(
                "musicbrainz.org/release/6a".into()
            ))
        );
    }

    #[test]
    fn tags_need_an_artist_and_the_name_of_what_is_imported() {
        let mut draft = filled(untagged(MatchKind::Album, &[]));
        draft.tags = AsIsTagOverrides {
            artist: " Duo ".into(),
            title: " Solo ".into(),
            ..Default::default()
        };
        assert_eq!(draft.choice(ImportWay::Tags), None);
        draft.tags.album = Some(" Live ".into());
        draft.tags.year = Some(" ".into());
        assert_eq!(
            draft.choice(ImportWay::Tags),
            Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Duo".into(),
                album_artist: Some("Duo".into()),
                album: Some("Live".into()),
                ..Default::default()
            }))
        );

        let mut song = filled(untagged(MatchKind::Track, &[]));
        song.tags = draft.tags.clone();
        assert_eq!(
            song.choice(ImportWay::Tags),
            Some(ImportChoice::AsIsWithTags(AsIsTagOverrides {
                artist: "Duo".into(),
                title: "Solo".into(),
                album: Some("Live".into()),
                ..Default::default()
            }))
        );
        song.tags.artist = " ".into();
        assert_eq!(song.choice(ImportWay::Tags), None);
    }

    #[test]
    fn what_was_typed_stays_when_the_matches_load_again() {
        let mut draft = filled(found(MatchKind::Album, &["r1"]));
        assert_eq!(draft.tags.artist, "Hollow Pines");
        assert_eq!(draft.tags.album.as_deref(), Some("Night Garden"));
        assert_eq!(draft.tags.year.as_deref(), Some("2021"));
        draft.link = "typed".into();
        draft.tags.artist = "Typed".into();
        draft.fill(found(MatchKind::Album, &["r2"]), "", None);
        assert_eq!(draft.link, "typed");
        assert_eq!(draft.tags.artist, "Typed");
    }

    #[test]
    fn tags_start_with_what_the_label_or_the_folder_says() {
        let tags = |item: &str, label: Option<&str>| {
            let mut draft = MatchDraft::default();
            draft.fill(found(MatchKind::Album, &[]), item, label);
            (draft.tags.artist, draft.tags.album.unwrap_or_default())
        };
        let of = |artist: &str, album: &str| (artist.to_string(), album.to_string());
        assert_eq!(tags("x", Some("Duo - Live")), of("Duo", "Live"));
        assert_eq!(tags("x", Some("Live")), of("", "Live"));
        assert_eq!(tags(r"music\Duo - Live\1.mp3", None), of("Duo", "Live"));
        assert_eq!(tags("Duo/Live/1.mp3", None), of("Duo", "Live"));
        assert_eq!(tags("1.mp3", None), of("", ""));
    }

    #[test]
    fn every_import_belongs_to_the_place_it_is_asked_for_at() {
        let tags = ImportChoice::AsIsWithTags(AsIsTagOverrides::default());
        for (choice, way) in [
            (picked("r1"), Some(ImportWay::Match)),
            (ImportChoice::MusicBrainz("x".into()), Some(ImportWay::Link)),
            (tags, Some(ImportWay::Tags)),
            (ImportChoice::AsSingletons, Some(ImportWay::Separately)),
            (ImportChoice::Auto, None),
            (ImportChoice::AsIs, None),
        ] {
            assert_eq!(ImportWay::of(&choice), way, "{choice:?}");
        }
    }

    #[test]
    fn the_button_that_asked_says_that_it_works_while_it_is_in_sight() {
        let mut draft = filled(found(MatchKind::Album, &["r1"]));
        assert_eq!(draft.working_way(), ImportWay::Match, "asked from the row");
        draft.show_way(ImportWay::Link);
        draft.asked = Some(ImportWay::Link);
        assert_eq!(draft.working_way(), ImportWay::Link);
        draft.toggle_way(ImportWay::Link);
        assert_eq!(draft.working_way(), ImportWay::Match);
        draft.asked = Some(ImportWay::Separately);
        assert_eq!(draft.working_way(), ImportWay::Separately);
        draft.toggle_ways();
        assert_eq!(draft.working_way(), ImportWay::Match);
    }

    #[test]
    fn sources_are_named_only_when_the_matches_mix_them() {
        let mut choices = found(MatchKind::Album, &["r1", "r2"]);
        assert!(!filled(choices.clone()).mixes_sources());
        choices.candidates[1].data_source = "Discogs".into();
        assert!(filled(choices).mixes_sources());
    }
}
