//! Pure, zero-I/O multilingual (EN/FR/DE/ES) content-domain classification and
//! near-duplicate work-key canonicalization.
//!
//! Used by both the adaptive Moment mix engine (`moment_mix.rs`) and Navidrome
//! listening-history seeding (`history/navidrome.rs`) so specialty content
//! (children's music, musicals/Disney, soundtracks, holiday albums, spoken word)
//! is classified consistently from a single source of truth.

use std::collections::HashMap;

use shared::recommendation::{canonical_album_name, without_marks};
use shared::search_norm::{base_song_title_key, canonical_artist_key, fold_latin_ascii};

use crate::sonic::SonicSemanticMeta;

/// Per-track soft domain membership scores in `[0.0, 1.0]`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DomainScores {
    pub kids: f32,
    pub musical: f32,
    pub ost: f32,
    pub holiday: f32,
    pub spoken: f32,
}

/// Counts of tracks crossing each domain threshold across a library.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DomainCounts {
    pub kids: usize,
    pub musical: usize,
    pub ost: usize,
    pub holiday: usize,
    pub spoken: usize,
}

impl DomainCounts {
    /// Returns true when `domain_count` represents at least 45% of `total`, indicating a
    /// specialist library (e.g. a kids-only or holiday-only collection) that should not be
    /// emptied by default specialty-domain suppression.
    pub fn has_specialist_escape(&self, total: usize, domain_count: usize) -> bool {
        total > 0 && (domain_count as f64 / total as f64) >= 0.45
    }
}

/// Borrowed track metadata view used for zero-allocation-copy domain scoring.
#[derive(Debug, Clone, Copy)]
pub struct DomainTrackRef<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub album_id: Option<&'a str>,
    pub genres: &'a [String],
    pub moods: &'a [String],
    pub groupings: &'a [String],
    pub path: &'a str,
    pub pack_slug: Option<&'a str>,
}

const KIDS_PHRASES: &[&[&str]] = &[
    &["children"],
    &["childrens"],
    &["kids"],
    &["nursery"],
    &["nursery", "rhyme"],
    &["lullaby"],
    &["comptine"],
    &["comptines"],
    &["berceuse"],
    &["mortelle", "adele"],
    &["petits", "enfants"],
    &["kinderlieder"],
    &["canciones", "infantiles"],
    &["musica", "infantil"],
    &["365", "jours", "pour", "etre", "sage"],
    &["la", "fabrique", "a", "comptines"],
];

const KIDS_ALBUM_OR_TAG_PHRASES: &[&[&str]] = &[&["kinder"]];

const MUSICAL_PHRASES: &[&[&str]] = &[
    &["disney"],
    &["broadway"],
    &["musical"],
    &["musicals"],
    &["showtunes"],
    &["show", "tunes"],
    &["cast", "recording"],
    &["comedie", "musicale"],
    &["greatest", "showman"],
    &["encanto"],
    &["moana"],
    &["aladdin"],
    &["la", "la", "land"],
    &["beauty", "and", "the", "beast"],
    &["lion", "king"],
    &["little", "mermaid"],
    &["mulan"],
    &["hercules"],
    &["tangled"],
    &["vaiana"],
    &["reine", "des", "neiges"],
];

const MUSICAL_ALBUM_OR_TAG_PHRASES: &[&[&str]] = &[
    &["wicked"],
    &["frozen"],
    &["hamilton"],
    &["tarzan"],
];

const OST_PHRASES: &[&[&str]] = &[
    &["soundtrack"],
    &["original", "soundtrack"],
    &["ost"],
    &["film", "score"],
    &["video", "game"],
    &["vgm"],
    &["original", "score"],
    &["motion", "picture"],
    &["bande", "originale"],
    &["filmmusik"],
    &["banda", "sonora"],
    &["clair", "obscur"],
    &["expedition", "33"],
    &["lorien", "testard"],
];

const HOLIDAY_GENERAL_PHRASES: &[&[&str]] = &[
    &["christmas"],
    &["xmas"],
    &["weihnacht"],
    &["weihnachten"],
    &["weihnachtslieder"],
    &["santa", "claus"],
    &["rudolph"],
    &["jingle", "bells"],
    &["silent", "night"],
    &["winter", "wonderland"],
    &["sleigh", "ride"],
    &["o", "tannenbaum"],
    &["white", "christmas"],
    &["charlie", "brown", "christmas"],
    &["feliz", "navidad"],
    &["navidad"],
    &["let", "it", "snow"],
    &["frosty", "the", "snowman"],
    &["papa", "noel"],
    &["vive", "le", "vent"],
    &["mon", "beau", "sapin"],
    &["douce", "nuit"],
    &["noche", "de", "paz"],
    &["stille", "nacht"],
    &["kerst"],
    &["kerstliedjes"],
    &["yuletide"],
];

const HOLIDAY_NON_ARTIST_PHRASES: &[&[&str]] = &[&["noel"]];

const HOLIDAY_TAG_ONLY_PHRASES: &[&[&str]] = &[&["holiday"], &["holidays"]];

const SPOKEN_PHRASES: &[&[&str]] = &[
    &["spoken", "word"],
    &["comedy"],
    &["audiobook"],
    &["podcast"],
    &["stand", "up"],
    &["sketch"],
    &["monologue"],
    &["hoerspiel"],
    &["horspiel"],
    &["livre", "audio"],
];

/// Diacritic-folds `text` via `shared::recommendation::without_marks`, lowercases it,
/// and splits it into alphanumeric whole-word tokens.
fn fold_tokens(text: &str) -> Vec<String> {
    let folded = without_marks(text).to_lowercase();
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in folded.chars() {
        if ch.is_alphanumeric() {
            current.push(ch);
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Whole-word / contiguous-phrase match after diacritic folding and lowercasing.
///
/// Guarantees short tokens like `"ost"` never match `"ghost"`, `"lost"`, `"post"`, or `"frost"`.
pub fn whole_word_tag_match(haystack: &str, needle: &str) -> bool {
    let hay = fold_tokens(haystack);
    let nd = fold_tokens(needle);
    if hay.is_empty() || nd.is_empty() || nd.len() > hay.len() {
        return false;
    }
    hay.windows(nd.len()).any(|w| w == nd.as_slice())
}

fn tokens_match_any(tokens: &[String], phrases: &[&[&str]]) -> bool {
    if tokens.is_empty() {
        return false;
    }
    phrases.iter().any(|phrase| {
        let len = phrase.len();
        len > 0
            && len <= tokens.len()
            && tokens
                .windows(len)
                .any(|w| w.iter().zip(phrase.iter()).all(|(a, b)| a == b))
    })
}

fn any_slice_matches(token_lists: &[Vec<String>], phrases: &[&[&str]]) -> bool {
    token_lists.iter().any(|t| tokens_match_any(t, phrases))
}

/// Removes consecutive `"billie holiday"` token pairs so Billie Holiday tracks never
/// false-match holiday heuristics.
fn strip_billie_holiday(tokens: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        if i + 1 < tokens.len() && tokens[i] == "billie" && tokens[i + 1] == "holiday" {
            i += 2;
            continue;
        }
        out.push(tokens[i].clone());
        i += 1;
    }
    out
}

/// Classifies a single track across all five specialty domains.
pub fn score_track_domains(track: &DomainTrackRef<'_>) -> DomainScores {
    let title = fold_tokens(track.title);
    let artist = fold_tokens(track.artist);
    let album = fold_tokens(track.album);
    let path = fold_tokens(track.path);
    let genres: Vec<Vec<String>> = track.genres.iter().map(|s| fold_tokens(s)).collect();
    let moods: Vec<Vec<String>> = track.moods.iter().map(|s| fold_tokens(s)).collect();
    let groupings: Vec<Vec<String>> = track.groupings.iter().map(|s| fold_tokens(s)).collect();

    let matches_all_fields = |phrases: &[&[&str]]| -> bool {
        tokens_match_any(&title, phrases)
            || tokens_match_any(&artist, phrases)
            || tokens_match_any(&album, phrases)
            || tokens_match_any(&path, phrases)
            || any_slice_matches(&genres, phrases)
            || any_slice_matches(&moods, phrases)
            || any_slice_matches(&groupings, phrases)
    };

    let matches_album_or_tags = |phrases: &[&[&str]]| -> bool {
        tokens_match_any(&album, phrases)
            || any_slice_matches(&genres, phrases)
            || any_slice_matches(&groupings, phrases)
    };

    let kids = if matches_all_fields(KIDS_PHRASES)
        || matches_album_or_tags(KIDS_ALBUM_OR_TAG_PHRASES)
    {
        0.90
    } else {
        0.0
    };
    let musical = if matches_all_fields(MUSICAL_PHRASES)
        || matches_album_or_tags(MUSICAL_ALBUM_OR_TAG_PHRASES)
    {
        0.90
    } else {
        0.0
    };
    let ost = if matches_all_fields(OST_PHRASES) {
        0.85
    } else {
        0.0
    };
    let spoken = if matches_all_fields(SPOKEN_PHRASES) {
        0.90
    } else {
        0.0
    };

    let holiday = if track.pack_slug == Some("winter_holiday") {
        1.0
    } else {
        let title_h = strip_billie_holiday(&title);
        let artist_h = strip_billie_holiday(&artist);
        let album_h = strip_billie_holiday(&album);
        let path_h = strip_billie_holiday(&path);

        let general_hit = tokens_match_any(&title_h, HOLIDAY_GENERAL_PHRASES)
            || tokens_match_any(&artist_h, HOLIDAY_GENERAL_PHRASES)
            || tokens_match_any(&album_h, HOLIDAY_GENERAL_PHRASES)
            || tokens_match_any(&path_h, HOLIDAY_GENERAL_PHRASES)
            || any_slice_matches(&genres, HOLIDAY_GENERAL_PHRASES)
            || any_slice_matches(&moods, HOLIDAY_GENERAL_PHRASES)
            || any_slice_matches(&groupings, HOLIDAY_GENERAL_PHRASES);

        // "noel" matches title/album/genres/groupings ONLY (protects Noel Gallagher).
        let noel_hit = tokens_match_any(&title_h, HOLIDAY_NON_ARTIST_PHRASES)
            || tokens_match_any(&album_h, HOLIDAY_NON_ARTIST_PHRASES)
            || any_slice_matches(&genres, HOLIDAY_NON_ARTIST_PHRASES)
            || any_slice_matches(&groupings, HOLIDAY_NON_ARTIST_PHRASES);

        // Bare "holiday"/"holidays" matches genres/groupings ONLY (protects Billie Holiday,
        // Green Day "Holiday", Madonna "Holiday").
        let tag_only_hit = any_slice_matches(&genres, HOLIDAY_TAG_ONLY_PHRASES)
            || any_slice_matches(&groupings, HOLIDAY_TAG_ONLY_PHRASES);

        if general_hit || noel_hit || tag_only_hit {
            0.90
        } else {
            0.0
        }
    };

    DomainScores {
        kids,
        musical,
        ost,
        holiday,
        spoken,
    }
}

/// Scores every track in `tracks` and lifts album-wide `kids`, `musical`, `ost`, and `holiday`
/// scores to at least `0.85` when an album (with >= 2 tracks and a non-placeholder canonical
/// album name) has >= 60% of its tracks scoring >= 0.55 in that domain.
pub fn score_catalog_domains_with_album_propagation(
    tracks: &[DomainTrackRef<'_>],
) -> Vec<DomainScores> {
    #[derive(Hash, PartialEq, Eq)]
    enum AlbumGroupKey<'a> {
        Id(&'a str),
        ArtistAndName(String, String),
    }

    let mut scores: Vec<DomainScores> = tracks.iter().map(score_track_domains).collect();
    let mut by_album: HashMap<AlbumGroupKey<'_>, Vec<usize>> = HashMap::new();

    for (idx, track) in tracks.iter().enumerate() {
        if let Some(album_key) = canonical_album_name(track.album) {
            let group_key = match track.album_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(id) => AlbumGroupKey::Id(id),
                None => AlbumGroupKey::ArtistAndName(canonical_artist_key(track.artist), album_key),
            };
            by_album.entry(group_key).or_default().push(idx);
        }
    }

    for indices in by_album.values() {
        let len = indices.len();
        if len < 2 {
            continue;
        }
        let mut kids_hits = 0usize;
        let mut musical_hits = 0usize;
        let mut ost_hits = 0usize;
        let mut holiday_hits = 0usize;
        for &idx in indices {
            let s = scores[idx];
            if s.kids >= 0.55 {
                kids_hits += 1;
            }
            if s.musical >= 0.55 {
                musical_hits += 1;
            }
            if s.ost >= 0.55 {
                ost_hits += 1;
            }
            if s.holiday >= 0.55 {
                holiday_hits += 1;
            }
        }

        // Exact integer equivalent of (hits / len) >= 0.60.
        let lift_kids = kids_hits * 5 >= len * 3;
        let lift_musical = musical_hits * 5 >= len * 3;
        let lift_ost = ost_hits * 5 >= len * 3;
        let lift_holiday = holiday_hits * 5 >= len * 3;

        if lift_kids || lift_musical || lift_ost || lift_holiday {
            for &idx in indices {
                let s = &mut scores[idx];
                if lift_kids {
                    s.kids = s.kids.max(0.85);
                }
                if lift_musical {
                    s.musical = s.musical.max(0.85);
                }
                if lift_ost {
                    s.ost = s.ost.max(0.85);
                }
                if lift_holiday {
                    s.holiday = s.holiday.max(0.85);
                }
            }
        }
    }

    scores
}

/// Fuses metadata-derived domain scores with acoustically inferred Sonic v2 domain scores
/// using component-wise maximum, returning `meta` unchanged when `semantic` is absent.
pub fn fuse_sonic_domains(
    meta: DomainScores,
    semantic: Option<&SonicSemanticMeta>,
) -> DomainScores {
    let Some(sem) = semantic else {
        return meta;
    };
    let acoustic = sem.acoustic_domains();
    DomainScores {
        kids: meta.kids.max(acoustic.kids),
        musical: meta.musical.max(acoustic.musical),
        ost: meta.ost.max(acoustic.ost),
        holiday: meta.holiday.max(acoustic.holiday),
        spoken: meta.spoken.max(acoustic.spoken),
    }
}

/// Counts tracks crossing each domain threshold (`>= 0.55` for kids/musical/ost/holiday,
/// `>= 0.45` for spoken).
pub fn count_domains(scores: &[DomainScores]) -> DomainCounts {
    let mut counts = DomainCounts::default();
    for s in scores {
        if s.kids >= 0.55 {
            counts.kids += 1;
        }
        if s.musical >= 0.55 {
            counts.musical += 1;
        }
        if s.ost >= 0.55 {
            counts.ost += 1;
        }
        if s.holiday >= 0.55 {
            counts.holiday += 1;
        }
        if s.spoken >= 0.45 {
            counts.spoken += 1;
        }
    }
    counts
}

/// Canonical work key collapsing studio, live, acoustic, remaster, and radio-edit recordings
/// of the same song under a single `"artist_key:base_title_key"` identifier.
pub fn canonical_work_key(artist: &str, title: &str) -> String {
    let artist_folded = fold_latin_ascii(artist);
    let title_folded = fold_latin_ascii(title);
    let artist_key = canonical_artist_key(&artist_folded);
    let base_title_key = base_song_title_key(&title_folded);
    format!("{artist_key}:{base_title_key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track<'a>(
        title: &'a str,
        artist: &'a str,
        album: &'a str,
        genres: &'a [String],
        groupings: &'a [String],
    ) -> DomainTrackRef<'a> {
        DomainTrackRef {
            title,
            artist,
            album,
            album_id: None,
            genres,
            moods: &[],
            groupings,
            path: "",
            pack_slug: None,
        }
    }

    #[test]
    fn multilingual_domains_and_whole_word_ost_guards() {
        let fr_kids = score_track_domains(&track(
            "Au clair de la lune",
            "La Fabrique à Comptines",
            "365 jours pour être sage",
            &[],
            &[],
        ));
        assert!(fr_kids.kids >= 0.90);
        assert_eq!(fr_kids.holiday, 0.0);

        let de_kids = score_track_domains(&track(
            "Alle meine Entchen",
            "Kinderchor",
            "Die schönsten Kinderlieder",
            &[],
            &[],
        ));
        assert!(de_kids.kids >= 0.90);

        let es_kids = score_track_domains(&track(
            "La Vaca Lola",
            "Coro",
            "Canciones Infantiles",
            &[],
            &[],
        ));
        assert!(es_kids.kids >= 0.90);

        let fr_musical = score_track_domains(&track(
            "Libérée, délivrée",
            "Anaïs Delva",
            "La Reine des Neiges",
            &[],
            &[],
        ));
        assert!(fr_musical.musical >= 0.90);

        let ost_hit = score_track_domains(&track(
            "Lumière",
            "Lorien Testard",
            "Clair Obscur: Expedition 33 (Original Soundtrack)",
            &[],
            &[],
        ));
        assert!(ost_hit.ost >= 0.85);

        let ost_short_hit = score_track_domains(&track(
            "Main Theme (OST)",
            "Composer",
            "Game OST",
            &[],
            &[],
        ));
        assert!(ost_short_hit.ost >= 0.85);

        // Whole-word guard: "ost" must NEVER match ghost/lost/post/frost.
        for title in ["Ghost", "Lost in Space", "Post-Rock Anthem", "Frost"] {
            let genres = vec!["Post-Rock".to_string()];
            let s = score_track_domains(&track(title, "Frostbite", "Lost Ghosts", &genres, &[]));
            assert_eq!(s.ost, 0.0, "false-matched ost on {title}");
        }

        let de_spoken = score_track_domains(&track(
            "Kapitel 1",
            "Sprecher",
            "Ein Hörspiel",
            &[],
            &[],
        ));
        assert!(de_spoken.spoken >= 0.90);

        let fr_spoken = score_track_domains(&track(
            "Chapitre 1",
            "Auteur",
            "Livre Audio",
            &[],
            &[],
        ));
        assert!(fr_spoken.spoken >= 0.90);

        assert!(whole_word_tag_match("UK Post-Rock", "post-rock"));
        assert!(!whole_word_tag_match("Ghost", "ost"));
    }

    #[test]
    fn holiday_false_positive_guards_and_positive_matches() {
        // Billie Holiday must never match holiday even with path containing her name.
        let mut billie = track("Strange Fruit", "Billie Holiday", "Lady Sings the Blues", &[], &[]);
        billie.path = "Billie Holiday/Strange Fruit.flac";
        assert_eq!(score_track_domains(&billie).holiday, 0.0);

        // Green Day "Holiday" and Madonna "Holiday" must never match bare title.
        assert_eq!(
            score_track_domains(&track("Holiday", "Green Day", "American Idiot", &[], &[])).holiday,
            0.0
        );
        assert_eq!(
            score_track_domains(&track("Holiday", "Madonna", "Madonna", &[], &[])).holiday,
            0.0
        );

        // Noel Gallagher must never match "noel" via artist or path.
        let mut noel_g = track(
            "If I Had a Gun",
            "Noel Gallagher's High Flying Birds",
            "High Flying Birds",
            &[],
            &[],
        );
        noel_g.path = "Noel Gallagher/If I Had a Gun.flac";
        assert_eq!(score_track_domains(&noel_g).holiday, 0.0);

        // Bare "Winter" and Jul-like names must never trigger holiday.
        assert_eq!(
            score_track_domains(&track(
                "Julia in July",
                "Julian & Juliet",
                "Winter Songs",
                &[],
                &[]
            ))
            .holiday,
            0.0
        );

        // Positive matches: genre "Holiday", French "Noël" in album, German "Weihnachten",
        // Spanish "Navidad", and pack_slug == Some("winter_holiday").
        let holiday_genre = vec!["Holiday".to_string()];
        assert!(
            score_track_domains(&track("Sleigh Bells", "Various", "Mix", &holiday_genre, &[]))
                .holiday
                >= 0.90
        );
        assert!(
            score_track_domains(&track("Petit Papa", "Tino Rossi", "Chants de Noël", &[], &[]))
                .holiday
                >= 0.90
        );
        assert!(
            score_track_domains(&track("Stille Nacht", "Chor", "Weihnachten", &[], &[])).holiday
                >= 0.90
        );
        assert!(
            score_track_domains(&track("Feliz Navidad", "José Feliciano", "Navidad", &[], &[]))
                .holiday
                >= 0.90
        );

        let mut seasonal = track("Cozy Track", "Indie Band", "Regular Album", &[], &[]);
        seasonal.pack_slug = Some("winter_holiday");
        assert_eq!(score_track_domains(&seasonal).holiday, 1.0);
    }

    #[test]
    fn album_propagation_lifts_at_sixty_percent_and_skips_unknown_albums() {
        let holiday_genre = vec!["Holiday".to_string()];
        let tracks = vec![
            // Album "My Festive LP" has 3/5 (60%) holiday tracks -> lifts all 5 to >= 0.85.
            track("Jingle Bells", "A", "My Festive LP", &[], &[]),
            track("Silent Night", "A", "My Festive LP", &[], &[]),
            track("White Christmas", "A", "My Festive LP", &[], &[]),
            track("Untitled Interlude", "A", "My Festive LP", &[], &[]),
            track("Outro", "A", "My Festive LP", &[], &[]),
            // Album "Split LP" has only 1/2 (50%) -> must NOT lift the other track.
            track("Jingle Bells", "B", "Split LP", &[], &[]),
            track("Regular Song", "B", "Split LP", &[], &[]),
            // Blank / Unknown Album must NEVER propagate across unrelated tracks.
            track("Jingle Bells", "C", "", &holiday_genre, &[]),
            track("White Christmas", "C", "Unknown Album", &holiday_genre, &[]),
            track("Regular Song", "D", "", &[], &[]),
            track("Another Regular", "E", "Unknown Album", &[], &[]),
        ];

        let scores = score_catalog_domains_with_album_propagation(&tracks);
        for (i, s) in scores[0..5].iter().enumerate() {
            assert!(s.holiday >= 0.85, "track {i} on festive LP should lift");
        }
        assert!(scores[5].holiday >= 0.90);
        assert_eq!(scores[6].holiday, 0.0);
        assert_eq!(scores[9].holiday, 0.0);
        assert_eq!(scores[10].holiday, 0.0);

        let counts = count_domains(&scores);
        assert_eq!(counts.holiday, 8);
        assert!(counts.has_specialist_escape(11, counts.holiday));
        assert!(!counts.has_specialist_escape(100, counts.holiday));
    }

    #[test]
    fn canonical_work_key_collapses_variants_and_remasters() {
        let base = canonical_work_key("Pink Floyd", "Wish You Were Here");
        let remaster = canonical_work_key("Pink Floyd", "Wish You Were Here (2011 Remaster)");
        let live = canonical_work_key("Pink Floyd", "Wish You Were Here (Live at Wembley)");
        let acoustic = canonical_work_key("Pink Floyd", "Wish You Were Here - Acoustic");
        let radio = canonical_work_key("Pink Floyd", "Wish You Were Here (Radio Edit)");

        assert_eq!(base, remaster);
        assert_eq!(base, live);
        assert_eq!(base, acoustic);
        assert_eq!(base, radio);
        assert_ne!(
            base,
            canonical_work_key("Pink Floyd", "Shine On You Crazy Diamond")
        );
    }

    #[test]
    fn album_propagation_isolates_distinct_artists_and_shares_compilation_album_id() {
        // Two different artists sharing the album title "Greatest Hits":
        // kids artist (without album_id) must NOT contaminate rock artist (without album_id),
        // and distinct album_ids must also remain isolated.
        let mut kids_1 = track("Comptine 1", "Kids Band", "Greatest Hits", &[], &[]);
        let mut kids_2 = track("Comptine 2", "Kids Band", "Greatest Hits", &[], &[]);
        let mut kids_3 = track("Bonus Track", "Kids Band", "Greatest Hits", &[], &[]);
        let mut rock_1 = track("Thunder", "Rock Band", "Greatest Hits", &[], &[]);
        let mut rock_2 = track("Lightning", "Rock Band", "Greatest Hits", &[], &[]);

        // Without album_id: grouped by (artist, canonical_album_name).
        let scores_no_id = score_catalog_domains_with_album_propagation(&[
            kids_1, kids_2, kids_3, rock_1, rock_2,
        ]);
        assert!(scores_no_id[0].kids >= 0.90);
        assert!(scores_no_id[1].kids >= 0.90);
        assert!(scores_no_id[2].kids >= 0.85, "same-artist track should lift");
        assert_eq!(scores_no_id[3].kids, 0.0, "distinct artist must not be contaminated");
        assert_eq!(scores_no_id[4].kids, 0.0, "distinct artist must not be contaminated");

        // With distinct album_ids: still isolated.
        kids_1.album_id = Some("alb-kids");
        kids_2.album_id = Some("alb-kids");
        kids_3.album_id = Some("alb-kids");
        rock_1.album_id = Some("alb-rock");
        rock_2.album_id = Some("alb-rock");
        let scores_distinct_id = score_catalog_domains_with_album_propagation(&[
            kids_1, kids_2, kids_3, rock_1, rock_2,
        ]);
        assert!(scores_distinct_id[2].kids >= 0.85);
        assert_eq!(scores_distinct_id[3].kids, 0.0);
        assert_eq!(scores_distinct_id[4].kids, 0.0);

        // Multi-artist compilation sharing the same album_id DOES propagate across artists.
        let mut comp_1 = track("Jingle Bells", "Artist One", "Holiday Compilation", &[], &[]);
        comp_1.album_id = Some("alb-va-holiday");
        let mut comp_2 = track("Silent Night", "Artist Two", "Holiday Compilation", &[], &[]);
        comp_2.album_id = Some("alb-va-holiday");
        let mut comp_3 = track("Winter Interlude", "Artist Three", "Holiday Compilation", &[], &[]);
        comp_3.album_id = Some("alb-va-holiday");
        let comp_scores =
            score_catalog_domains_with_album_propagation(&[comp_1, comp_2, comp_3]);
        assert!(comp_scores[0].holiday >= 0.90);
        assert!(comp_scores[1].holiday >= 0.90);
        assert!(
            comp_scores[2].holiday >= 0.85,
            "compilation track sharing album_id must receive album propagation"
        );
    }

    #[test]
    fn ambiguous_single_words_never_ban_mainstream_song_titles() {
        // Mainstream tracks whose title/artist/path contains ambiguous words must score 0.0.
        let mut madonna = track("Frozen", "Madonna", "Ray of Light", &[], &[]);
        madonna.path = "Madonna/Ray of Light/Frozen.flac";
        assert_eq!(score_track_domains(&madonna).musical, 0.0);

        let mut isaak = track("Wicked Game", "Chris Isaak", "Heart Shaped World", &[], &[]);
        isaak.path = "Chris Isaak/Wicked Game.flac";
        assert_eq!(score_track_domains(&isaak).musical, 0.0);

        let mut baltimora = track(
            "Tarzan Boy",
            "Baltimora",
            "Living in the Background",
            &[],
            &[],
        );
        baltimora.path = "Baltimora/Tarzan Boy.flac";
        assert_eq!(score_track_domains(&baltimora).musical, 0.0);

        let mut de_rock = track(
            "Kinder der Nacht",
            "Subway to Sally",
            "Engelskrieger",
            &[],
            &[],
        );
        de_rock.path = "Subway to Sally/Kinder der Nacht.flac";
        assert_eq!(score_track_domains(&de_rock).kids, 0.0);

        // Album title and genre tags still classify accurately.
        let frozen_ost = track(
            "Let It Go",
            "Idina Menzel",
            "Frozen (Original Motion Picture Soundtrack)",
            &[],
            &[],
        );
        assert!(frozen_ost.album.contains("Frozen"));
        assert_eq!(score_track_domains(&frozen_ost).musical, 0.90);

        let kinderlieder_genre = vec!["Kinderlieder".to_string()];
        let de_kids_genre = track("Lied", "Sänger", "Album", &kinderlieder_genre, &[]);
        assert_eq!(score_track_domains(&de_kids_genre).kids, 0.90);

        let kinder_genre = vec!["Kinder".to_string()];
        let de_kinder_tag = track("Lied", "Sänger", "Album", &kinder_genre, &[]);
        assert_eq!(score_track_domains(&de_kinder_tag).kids, 0.90);
    }

    #[test]
    fn fuse_sonic_domains_combines_acoustic_heads_with_calibration_guards() {
        let meta = DomainScores {
            kids: 0.90,
            musical: 0.0,
            ost: 0.0,
            holiday: 0.0,
            spoken: 0.0,
        };
        assert_eq!(fuse_sonic_domains(meta, None), meta);

        // 1. Kids via Discogs 15..=17 (even when ranked outside top-12!) and MoodTheme 6.
        let mut many_tags: Vec<(u16, f32)> = (0..12).map(|i| (100 + i, 0.95 - (i as f32) * 0.01)).collect();
        many_tags.push((16, 0.72)); // 13th tag: Kids domain-pinned outside top-12.
        let kids_sem = SonicSemanticMeta::from_raw(&many_tags, &[], [None; 10]).unwrap();
        assert_eq!(kids_sem.discogs_prob(16), 0.0, "13th tag sits outside top-12");
        let kids_fused = fuse_sonic_domains(DomainScores::default(), Some(&kids_sem));
        assert!((kids_fused.kids - 0.72).abs() < 1e-3);

        let mt_kids_sem = SonicSemanticMeta::from_raw(&[], &[(6, 0.80)], [None; 10]).unwrap();
        let mt_kids_fused = fuse_sonic_domains(DomainScores::default(), Some(&mt_kids_sem));
        assert!((mt_kids_fused.kids - 0.60).abs() < 1e-3);

        // 2. Musical: Discogs 396 (Musical), 289 (Music Hall * 0.85), 27 (Opera * 0.75 * (1 - p_inst)).
        let vocal_opera = SonicSemanticMeta::from_raw(
            &[(27, 0.90)],
            &[],
            [Some(0.05), None, None, None, None, None, None, None, None, None],
        )
        .unwrap();
        let vocal_opera_fused = fuse_sonic_domains(DomainScores::default(), Some(&vocal_opera));
        assert!(
            vocal_opera_fused.musical >= 0.60,
            "vocal opera should trigger musical, got {}",
            vocal_opera_fused.musical
        );

        let inst_opera = SonicSemanticMeta::from_raw(
            &[(27, 0.90)],
            &[],
            [Some(0.90), None, None, None, None, None, None, None, None, None],
        )
        .unwrap();
        let inst_opera_fused = fuse_sonic_domains(DomainScores::default(), Some(&inst_opera));
        assert!(
            inst_opera_fused.musical < 0.10,
            "instrumental opera must be discounted, got {}",
            inst_opera_fused.musical
        );

        let music_hall = SonicSemanticMeta::from_raw(&[(289, 0.80)], &[], [None; 10]).unwrap();
        assert!((fuse_sonic_domains(DomainScores::default(), Some(&music_hall)).musical - 0.68).abs() < 1e-3);

        let broadway = SonicSemanticMeta::from_raw(&[(396, 0.82)], &[], [None; 10]).unwrap();
        assert!((fuse_sonic_domains(DomainScores::default(), Some(&broadway)).musical - 0.82).abs() < 1e-3);

        // 3. OST via Discogs 397..=399 and MoodTheme 21/24/36/52 * 0.65, component-wise max with meta.
        let ost_sem = SonicSemanticMeta::from_raw(&[(398, 0.78)], &[(24, 0.90)], [None; 10]).unwrap();
        let merged = fuse_sonic_domains(meta, Some(&ost_sem));
        assert!((merged.kids - 0.90).abs() < 1e-3);
        assert!((merged.ost - 0.78).abs() < 1e-3);

        let mt_ost_sem = SonicSemanticMeta::from_raw(&[], &[(36, 0.90)], [None; 10]).unwrap();
        assert!((fuse_sonic_domains(DomainScores::default(), Some(&mt_ost_sem)).ost - 0.585).abs() < 1e-3);

        // 4. Spoken: Field Recording (269) must NEVER trigger spoken; high p_inst discounts spoken.
        let field_rec = SonicSemanticMeta::from_raw(&[(269, 0.95)], &[], [None; 10]).unwrap();
        assert_eq!(
            fuse_sonic_domains(DomainScores::default(), Some(&field_rec)).spoken,
            0.0,
            "Discogs 269 (Field Recording) must not trigger spoken"
        );

        let spoken_vocal = SonicSemanticMeta::from_raw(
            &[(265, 0.85)],
            &[],
            [Some(0.10), None, None, None, None, None, None, None, None, None],
        )
        .unwrap();
        assert!((fuse_sonic_domains(DomainScores::default(), Some(&spoken_vocal)).spoken - 0.85).abs() < 1e-3);

        let spoken_inst = SonicSemanticMeta::from_raw(
            &[(265, 0.85)],
            &[],
            [Some(0.75), None, None, None, None, None, None, None, None, None],
        )
        .unwrap();
        assert!(
            fuse_sonic_domains(DomainScores::default(), Some(&spoken_inst)).spoken < 0.35,
            "high p_instrumental must discount acoustic spoken score"
        );

        // 5. Holiday calibrated ramp: 0.25 noise -> 0.0, 0.85 Christmas -> 0.75 (>= 0.55).
        let holiday_noise = SonicSemanticMeta::from_raw(&[], &[(7, 0.25)], [None; 10]).unwrap();
        assert_eq!(
            fuse_sonic_domains(DomainScores::default(), Some(&holiday_noise)).holiday,
            0.0
        );

        let holiday_xmas = SonicSemanticMeta::from_raw(&[], &[(7, 0.85)], [None; 10]).unwrap();
        let xmas_fused = fuse_sonic_domains(DomainScores::default(), Some(&holiday_xmas));
        assert!(
            xmas_fused.holiday >= 0.74,
            "untagged Christmas at 0.85 must hit calibrated ceiling 0.75, got {}",
            xmas_fused.holiday
        );
    }
}
