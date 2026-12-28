//! When each word of the lyrics is sung: from Navidrome when the listener's own file says so,
//! else from the word timing people publish on LRCLIB.
//!
//! The listener's lyrics stay theirs. Published times are laid over the lines that say the same
//! at about the same moment; every other line keeps its text and its time.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::Deserialize;
use shared::client::{TrackLyricLine, TrackLyricWord, TrackLyrics};
use shared::recommendation::normalize_for_matching;
use soulbeet::navidrome::models::StructuredLyrics;
use tokio::sync::watch;
use tokio::time::Instant;

use super::extras::LiveExtrasFetcher;

/// How long lyrics that can already be shown wait for word times. A slower answer is kept for
/// the next time the song is opened.
pub(crate) const WAIT: Duration = Duration::from_secs(4);
/// How long an answer of LRCLIB, also "nothing there", stands before it is asked again.
const KEEP: Duration = Duration::from_secs(12 * 60 * 60);
/// As [`KEEP`] when LRCLIB could not be reached or asked for fewer requests.
const KEEP_FAILURE: Duration = Duration::from_secs(5 * 60);
/// Songs whose answer is kept.
const KEPT_SONGS: usize = 256;

/// Longest gap between two durations for them to be the same recording.
pub(super) const SAME_RECORDING_SECS: f64 = 2.0;
/// The published times belong to these lyrics when the typical line starts no further away.
const SAME_TIMING_MS: i64 = 1_500;
/// A line that says the same but starts further away is another one, such as the next chorus.
const SAME_LINE_MS: i64 = 5_000;

/// The lines of a Lyricsfile, the YAML in which LRCLIB keeps word times.
#[derive(Deserialize)]
struct Lyricsfile {
    #[serde(default)]
    metadata: Option<LyricsfileMetadata>,
    #[serde(default)]
    lines: Option<Vec<LyricsfileLine>>,
}

#[derive(Deserialize)]
struct LyricsfileMetadata {
    #[serde(default)]
    offset_ms: Option<i64>,
}

#[derive(Deserialize)]
struct LyricsfileLine {
    start_ms: i64,
    #[serde(default)]
    end_ms: Option<i64>,
    #[serde(default)]
    words: Option<Vec<LyricsfileWord>>,
}

#[derive(Deserialize)]
struct LyricsfileWord {
    text: String,
    start_ms: i64,
    #[serde(default)]
    end_ms: Option<i64>,
}

/// The lines of a Lyricsfile that have word times. Empty when there are none or it cannot be read.
pub(super) fn parse_lyricsfile(yaml: &str) -> Vec<TrackLyricLine> {
    let Ok(file) = serde_yaml_ng::from_str::<Lyricsfile>(yaml) else {
        return Vec::new();
    };
    let offset = file.metadata.and_then(|m| m.offset_ms).unwrap_or(0);
    let shift = |ms: i64| ms.saturating_sub(offset).max(0);
    file.lines
        .unwrap_or_default()
        .into_iter()
        .filter_map(|line| {
            let mut words: Vec<TrackLyricWord> = line
                .words?
                .into_iter()
                .map(|word| TrackLyricWord {
                    start_ms: shift(word.start_ms),
                    end_ms: word.end_ms.map(shift),
                    text: word.text.replace(['\r', '\n'], " "),
                })
                .collect();
            let last = words.last_mut()?;
            last.end_ms = last.end_ms.or(line.end_ms.map(shift));
            Some(timed_line(shift(line.start_ms), words))
        })
        .collect()
}

/// A line whose words only move forward, whatever the source says.
fn timed_line(start_ms: i64, mut words: Vec<TrackLyricWord>) -> TrackLyricLine {
    let mut at = start_ms;
    for word in &mut words {
        at = at.max(word.start_ms);
        word.start_ms = at;
        word.end_ms = word.end_ms.filter(|end| *end > at);
    }
    TrackLyricLine {
        start_ms: Some(start_ms),
        text: words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<String>()
            .trim()
            .to_string(),
        words,
    }
}

/// The lyrics of Navidrome, with word times where it has them.
pub(crate) fn from_navidrome(entry: StructuredLyrics) -> TrackLyrics {
    let mut words: HashMap<usize, Vec<TrackLyricWord>> = HashMap::new();
    let mut keep_whole = Vec::new();
    for cue_line in entry.cue_line {
        // Players show the cues in place of the line. Only one voice with the full text fits.
        if words.contains_key(&cue_line.index)
            || entry
                .line
                .get(cue_line.index)
                .is_none_or(|line| line.value != cue_line.value)
        {
            keep_whole.push(cue_line.index);
            continue;
        }
        let timed = cue_line.cue.iter().enumerate().map(|(i, cue)| {
            let from = if i == 0 { 0 } else { cue.byte_start };
            let to = cue_line
                .cue
                .get(i + 1)
                .map_or(cue_line.value.len(), |next| next.byte_start);
            Some(TrackLyricWord {
                start_ms: cue.start,
                end_ms: cue.end,
                text: cue_line.value.get(from..to)?.to_string(),
            })
        });
        if let Some(timed) = timed.collect::<Option<Vec<_>>>() {
            words.insert(cue_line.index, timed);
        }
    }
    for index in keep_whole {
        words.remove(&index);
    }
    TrackLyrics {
        display_artist: entry.display_artist,
        display_title: entry.display_title,
        lang: entry.lang,
        synced: entry.synced,
        offset_ms: entry.offset,
        lines: entry
            .line
            .into_iter()
            .enumerate()
            .map(|(index, line)| TrackLyricLine {
                words: line.start.and(words.remove(&index)).unwrap_or_default(),
                start_ms: line.start,
                text: line.value,
            })
            .collect(),
    }
}

/// Same words of two names; what stands in brackets, such as "(2017 Remaster)", does not count.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    let bare = |name: &str| {
        let mut depth = 0usize;
        let kept: String = name
            .chars()
            .filter(|c| {
                match c {
                    '(' | '[' => depth += 1,
                    ')' | ']' => {
                        depth = depth.saturating_sub(1);
                        return false;
                    }
                    _ => {}
                }
                depth == 0
            })
            .collect();
        normalize_for_matching(&kept)
    };
    let (a, b) = (bare(a), bare(b));
    !a.is_empty() && a == b
}

/// The entry the clients show, if published word times could add something to it: it follows the
/// song line by line, and nobody timed its words yet.
fn without_words(entries: &[TrackLyrics]) -> Option<usize> {
    let shown = entries
        .iter()
        .position(|e| e.synced && !e.lines.is_empty())?;
    let lines = &entries[shown].lines;
    (lines.iter().any(|line| line.start_ms.is_some())
        && lines.iter().all(|line| line.words.is_empty()))
    .then_some(shown)
}

/// Whether [`add_published_words`] would look for anything.
pub(crate) fn wants_words(entries: &[TrackLyrics]) -> bool {
    without_words(entries).is_some()
}

/// Split the listener's text at the same letters, keeping its punctuation and spacing.
fn local_words(
    text: &str,
    published: &[TrackLyricWord],
    offset: i64,
) -> Option<Vec<TrackLyricWord>> {
    let mut letters = text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .peekable();
    let mut from = 0;
    let mut words = Vec::with_capacity(published.len());
    for word in published {
        let count = word.text.chars().filter(|c| c.is_alphanumeric()).count();
        if count == 0 {
            continue;
        }
        letters.nth(count - 1)?;
        let to = letters.peek().map_or(text.len(), |&(i, _)| i);
        words.push(TrackLyricWord {
            start_ms: word.start_ms.checked_add(offset)?,
            end_ms: word.end_ms.and_then(|ms| ms.checked_add(offset)),
            text: text[from..to].to_string(),
        });
        from = to;
    }
    (from == text.len()).then_some(words)
}

/// Lays `published` word times over the lines of `lyrics` that say the same at about the same
/// moment. False, with nothing changed, when they are not the same lyrics at the same pace, for
/// example because the listener moved their lines to fit another recording.
fn lay_words(lyrics: &mut TrackLyrics, published: &[TrackLyricLine]) -> bool {
    let offset = lyrics.offset_ms.unwrap_or(0);
    let mut by_text: HashMap<String, Vec<(i64, &TrackLyricLine)>> = HashMap::new();
    for line in published {
        if let Some(start) = line.start_ms.and_then(|ms| ms.checked_add(offset)) {
            by_text
                .entry(normalize_for_matching(&line.text))
                .or_default()
                .push((start, line));
        }
    }

    let mut timed = lyrics
        .lines
        .iter_mut()
        .filter_map(|line| line.start_ms.map(|ms| (ms, line)))
        .peekable();
    let mut previous = None;
    let mut sung = 0;
    let mut found = Vec::new();
    let mut gaps = Vec::new();
    while let Some((start, line)) = timed.next() {
        let before = previous.replace(start);
        let after = timed.peek().map(|(next, _)| *next);
        let text = normalize_for_matching(&line.text);
        if text.is_empty() {
            continue;
        }
        sung += 1;
        let Some(same) = by_text.get(&text) else {
            continue;
        };
        let mut nearest = None;
        let mut gap = u64::MAX;
        for &(at, source) in same {
            let distance = at.abs_diff(start);
            if distance < gap {
                nearest = Some((at, source));
                gap = distance;
            } else if distance == gap {
                nearest = None;
            }
        }
        let Some((at, source)) = nearest else {
            continue;
        };
        // A timing must be closer to this line than to either neighbour, including blank lines.
        if gap > SAME_LINE_MS as u64
            || [before, after]
                .into_iter()
                .flatten()
                .any(|other| at.abs_diff(other) <= gap)
        {
            continue;
        }
        if let Some(words) = local_words(&line.text, &source.words, offset) {
            found.push((line, at, words));
            gaps.push(gap);
        }
    }
    gaps.sort_unstable();
    if found.len() * 2 < sung
        || gaps
            .get(gaps.len() / 2)
            .is_none_or(|gap| *gap > SAME_TIMING_MS as u64)
    {
        return false;
    }
    for (line, at, words) in found {
        line.start_ms = Some(at);
        line.words = words;
    }
    true
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct Song {
    artist: String,
    title: String,
    duration_s: u32,
}

impl Song {
    fn new(artist: &str, title: &str, duration_s: Option<u32>) -> Option<Self> {
        let duration_s = duration_s.filter(|s| *s > 0)?;
        let artist = artist.trim();
        let title = title.trim();
        if artist.is_empty() || title.is_empty() {
            return None;
        }
        Some(Self {
            artist: artist.into(),
            title: title.into(),
            duration_s,
        })
    }
}

type Published = Arc<Vec<TrackLyricLine>>;
type Answer = Option<(Instant, Published)>;
type Lookup = watch::Receiver<Answer>;

/// Pending queries share the same receiver as their eventual cached answer.
#[derive(Default)]
struct Kept(HashMap<Song, Lookup>);

impl Kept {
    fn get(&self, song: &Song) -> Option<Lookup> {
        let lookup = self.0.get(song)?;
        let current = match &*lookup.borrow() {
            Some((until, _)) => *until > Instant::now(),
            None => lookup.has_changed().is_ok(),
        };
        current.then(|| lookup.clone())
    }

    fn reserve(&mut self, song: Song) -> Option<(watch::Sender<Answer>, Lookup)> {
        self.0.remove(&song);
        if self.0.len() >= KEPT_SONGS {
            // Evict the earliest expiry, never a request still running.
            let first = self
                .0
                .iter()
                .filter_map(|(key, lookup)| {
                    let until = match &*lookup.borrow() {
                        Some((until, _)) => *until,
                        None if lookup.has_changed().is_err() => Instant::now(),
                        None => return None,
                    };
                    Some((key, until))
                })
                .min_by_key(|(_, until)| *until)?
                .0
                .clone();
            self.0.remove(&first);
        }
        let (send, receive) = watch::channel(None);
        self.0.insert(song, receive.clone());
        Some((send, receive))
    }

    fn lookup(
        &mut self,
        fetcher: Arc<LiveExtrasFetcher>,
        song: Song,
        exact_checked: bool,
    ) -> Option<Lookup> {
        if let Some(known) = self.get(&song) {
            return Some(known);
        }
        let (send, lookup) = self.reserve(song.clone())?;
        // A caller can time out while the published times finish loading for the next play.
        tokio::spawn(async move {
            let answer = if exact_checked {
                fetcher
                    .search_published_words(&song.artist, &song.title, song.duration_s)
                    .await
            } else {
                fetcher
                    .fetch_published_words(&song.artist, &song.title, song.duration_s)
                    .await
            };
            let (lines, keep) = match answer {
                Ok(lines) => (Arc::new(lines), KEEP),
                Err(e) => {
                    tracing::debug!("LRCLIB word times are not available: {e}");
                    (Published::default(), KEEP_FAILURE)
                }
            };
            send.send_replace(Some((Instant::now() + keep, lines)));
        });
        Some(lookup)
    }
}

static KEPT: LazyLock<Mutex<Kept>> = LazyLock::new(Mutex::default);

/// Keep the timing from a successful fallback for later plays after Navidrome
/// indexes the line-only sidecar. Unrelated or unusable results never enter the cache.
pub(crate) fn apply_lyricsfile(
    lyrics: &mut TrackLyrics,
    file: Option<&str>,
    duration_s: Option<u32>,
) -> bool {
    let Some(file) = file else { return false };
    let lines = parse_lyricsfile(file);
    if !lay_words(lyrics, &lines) {
        return false;
    }
    if let Some(song) = Song::new(
        lyrics.display_artist.as_deref().unwrap_or_default(),
        lyrics.display_title.as_deref().unwrap_or_default(),
        duration_s,
    ) {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((send, _)) = kept.reserve(song) {
            send.send_replace(Some((Instant::now() + KEEP, Arc::new(lines))));
        }
    }
    true
}

pub(crate) async fn add_published_words(
    fetcher: &Arc<LiveExtrasFetcher>,
    entries: &mut [TrackLyrics],
    artist: &str,
    title: &str,
    duration_s: Option<u32>,
    exact_checked: bool,
) {
    let Some(shown) = without_words(entries) else {
        return;
    };
    let Some(song) = Song::new(artist, title, duration_s) else {
        return;
    };
    let lookup =
        KEPT.lock()
            .unwrap_or_else(|e| e.into_inner())
            .lookup(fetcher.clone(), song, exact_checked);
    let Some(mut lookup) = lookup else { return };
    if let Ok(answer) = lookup.wait_for(Option::is_some).await {
        if let Some((_, published)) = answer.as_ref() {
            lay_words(&mut entries[shown], published);
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONG: &str = "metadata:\n  title: Song\nlines:\n- text: Hold on 1999\n  start_ms: 61550\n  end_ms: 63000\n  words:\n  - text: 'Hold '\n    start_ms: 61550\n  - text: 'on '\n    start_ms: 61900\n  - text: 1999\n    start_ms: 62100\n- text: No words here\n  start_ms: 64000\n- text: Hold on 1999\n  start_ms: 90000\n  words:\n  - text: 'Hold '\n    start_ms: 90000\n  - text: 'on '\n    start_ms: 89000\n  - text: '1999'\n    start_ms: 91000\n";

    fn line(start_ms: i64, text: &str) -> TrackLyricLine {
        TrackLyricLine {
            start_ms: Some(start_ms),
            text: text.into(),
            words: Vec::new(),
        }
    }

    fn lyrics(offset_ms: Option<i64>, lines: Vec<TrackLyricLine>) -> TrackLyrics {
        TrackLyrics {
            display_artist: None,
            display_title: None,
            lang: "und".into(),
            synced: true,
            offset_ms,
            lines,
        }
    }

    fn starts(line: &TrackLyricLine) -> Vec<i64> {
        line.words.iter().map(|w| w.start_ms).collect()
    }

    #[test]
    fn reads_the_lines_that_have_word_times() {
        let lines = parse_lyricsfile(SONG);
        assert_eq!(lines.len(), 2, "a line without words is not one of them");
        assert_eq!(lines[0].text, "Hold on 1999");
        assert_eq!(starts(&lines[0]), [61_550, 61_900, 62_100]);
        assert_eq!(lines[0].words[2].end_ms, Some(63_000));
        assert_eq!(
            starts(&lines[1]),
            [90_000, 90_000, 91_000],
            "never backwards"
        );

        let shifted = parse_lyricsfile(&SONG.replace("  title: Song", "  offset_ms: 550"));
        assert_eq!(shifted[0].start_ms, Some(61_000));
        for broken in ["", "lines: [", "lines: null", "plain: Only text"] {
            assert!(parse_lyricsfile(broken).is_empty(), "{broken}");
        }
    }

    #[test]
    fn lays_words_over_the_same_lines_and_keeps_every_other_one() {
        let mut own = lyrics(
            None,
            vec![
                line(61_000, "Hold on, 1999!"),
                line(64_000, "A line of my own"),
                line(90_400, "Hold on 1999"),
                line(95_000, ""),
            ],
        );
        assert!(lay_words(&mut own, &parse_lyricsfile(SONG)));
        assert_eq!(starts(&own.lines[0]), [61_550, 61_900, 62_100]);
        assert_eq!(own.lines[1], line(64_000, "A line of my own"));
        assert_eq!(
            own.lines[2].start_ms,
            Some(90_000),
            "the second one, not the first again"
        );
        assert_eq!(own.lines[3], line(95_000, ""));
    }

    #[test]
    fn leaves_other_lyrics_and_moved_lines_alone() {
        let published = parse_lyricsfile(SONG);
        for lines in [
            vec![
                line(61_000, "Something else"),
                line(70_000, "Entirely"),
                line(90_000, "Hold on 1999"),
            ],
            vec![line(64_550, "Hold on 1999"), line(93_000, "Hold on 1999")],
            vec![line(161_550, "Hold on 1999")],
        ] {
            let mut own = lyrics(None, lines);
            let before = own.clone();
            assert!(!lay_words(&mut own, &published));
            assert_eq!(own, before);
        }
        assert!(!lay_words(
            &mut lyrics(None, vec![line(1, "Hold on 1999")]),
            &[]
        ));
    }

    #[test]
    fn an_offset_moves_published_words_back_to_where_they_are_sung() {
        let mut own = lyrics(Some(500), vec![line(62_000, "Hold on 1999")]);
        assert!(lay_words(&mut own, &parse_lyricsfile(SONG)));
        assert_eq!(own.lines[0].start_ms.unwrap() - 500, 61_550);
        assert_eq!(own.lines[0].words[1].start_ms - 500, 61_900);
    }

    #[test]
    fn own_word_times_and_plain_lyrics_ask_for_nothing() {
        let mut own = [lyrics(None, vec![line(61_000, "Hold on 1999")])];
        assert!(wants_words(&own));
        own[0].lines[0].words = parse_lyricsfile(SONG)[0].words.clone();
        assert!(!wants_words(&own));
        own[0].lines[0].words.clear();
        own[0].synced = false;
        assert!(!wants_words(&own));
    }

    #[test]
    fn navidrome_word_times_keep_their_spaces_and_letters() {
        let entry: StructuredLyrics = serde_json::from_value(serde_json::json!({
            "lang": "xxx", "synced": true,
            "line": [{"start": 1000, "value": "Été à nous"}, {"start": 5000, "value": "Two (voices)"}, {"start": 9000, "value": "Whole"}],
            "cueLine": [
                {"index": 0, "start": 1000, "value": "Été à nous", "cue": [
                    {"start": 1000, "end": 1400, "byteStart": 0, "byteEnd": 4, "value": "Été"},
                    {"start": 1400, "end": 1600, "byteStart": 6, "byteEnd": 7, "value": "à"},
                    {"start": 1600, "byteStart": 9, "byteEnd": 12, "value": "nous"}]},
                {"index": 1, "start": 5000, "value": "Two", "agentId": "v1", "cue": [{"start": 5000, "byteStart": 0, "byteEnd": 2, "value": "Two"}]},
                {"index": 1, "start": 5000, "value": "(voices)", "agentId": "v2", "cue": [{"start": 5100, "byteStart": 0, "byteEnd": 7, "value": "(voices)"}]}
            ]
        }))
        .unwrap();
        let mapped = from_navidrome(entry);
        let texts: Vec<&str> = mapped.lines[0]
            .words
            .iter()
            .map(|w| w.text.as_str())
            .collect();
        assert_eq!(texts, ["Été ", "à ", "nous"]);
        assert_eq!(mapped.lines[0].words[0].end_ms, Some(1_400));
        assert!(mapped.lines[1].words.is_empty(), "two voices stay one line");
        assert!(mapped.lines[2].words.is_empty());
    }

    #[test]
    fn navidrome_cues_must_cover_the_same_line_in_one_voice() {
        let entry: StructuredLyrics = serde_json::from_value(serde_json::json!({
            "synced": true,
            "line": [
                {"start": 1000, "value": "Full line"},
                {"start": 2000, "value": "Both voices"}
            ],
            "cueLine": [
                {"index": 0, "value": "Full", "cue": [{"start": 1000, "byteStart": 0}]},
                {"index": 1, "value": "Both", "cue": [{"start": 2000, "byteStart": 0}]},
                {"index": 1, "value": "Both voices", "cue": [{"start": 2100, "byteStart": 0}]}
            ]
        }))
        .unwrap();
        let mapped = from_navidrome(entry);
        assert_eq!(mapped.lines[0], line(1000, "Full line"));
        assert_eq!(mapped.lines[1], line(2000, "Both voices"));
    }

    #[test]
    fn names_match_without_their_brackets_but_not_across_songs() {
        assert!(same_name("Last Resort (2020)", "last resort"));
        assert!(same_name("Кино", "КИНО"));
        assert!(!same_name("Part 1", "Part 2"));
        assert!(!same_name("(Intro)", "[Outro]"));
    }

    #[test]
    fn answers_are_kept_for_a_while_and_not_without_end() {
        let song = |n: usize| Song {
            artist: "A".into(),
            title: n.to_string(),
            duration_s: 1,
        };
        let mut kept = Kept::default();
        let publish = |kept: &mut Kept, key, keep| {
            let (send, _) = kept.reserve(key).unwrap();
            send.send_replace(Some((Instant::now() + keep, Published::default())));
        };
        publish(&mut kept, song(0), Duration::ZERO);
        assert!(kept.get(&song(0)).is_none());
        for n in 1..=KEPT_SONGS + 5 {
            publish(&mut kept, song(n), KEEP);
        }
        assert_eq!(kept.0.len(), KEPT_SONGS);
        assert!(kept.get(&song(KEPT_SONGS + 5)).is_some());
    }
}

#[cfg(test)]
mod alignment_tests {
    use super::super::extras::parse_lrc;
    use super::*;

    fn sung(start: i64, parts: &[&str]) -> TrackLyricLine {
        timed_line(
            start,
            parts
                .iter()
                .enumerate()
                .map(|(i, part)| TrackLyricWord {
                    start_ms: start + 100 * i as i64,
                    end_ms: None,
                    text: part.to_string(),
                })
                .collect(),
        )
    }

    #[test]
    fn word_times_follow_local_spelling_spacing_and_punctuation() {
        let local = "«Été»,  à nous !";
        let mut own = parse_lrc(&format!("[00:01.00]{local}"), true, None, None);
        let published = sung(1_000, &["é", "té ", "à ", "nous"]);
        assert!(lay_words(&mut own, &[published]));
        let line = &own.lines[0];
        assert_eq!(line.text, local);
        let words: Vec<_> = line.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(words, ["«É", "té»,  ", "à ", "nous !"]);
        assert_eq!(words.concat(), local);
    }

    #[test]
    fn different_word_boundaries_never_match() {
        let mut own = parse_lrc("[00:01.00]A part", true, None, None);
        let before = own.clone();
        assert!(!lay_words(&mut own, &[sung(1_000, &["Apart"])]));
        assert_eq!(own, before);
    }

    #[test]
    fn a_published_line_cannot_cross_or_hide_a_local_line() {
        for start in [2_000, 2_200] {
            let mut own = parse_lrc(
                "[00:01.00]First\n[00:02.00]Second\n[00:03.00]Third\n[00:04.00]Fourth",
                true,
                None,
                None,
            );
            let before = own.clone();
            let published = [
                sung(start, &["First"]),
                sung(3_000, &["Third"]),
                sung(4_000, &["Fourth"]),
            ];
            assert!(lay_words(&mut own, &published));
            assert_eq!(own.lines[..2], before.lines[..2]);
            assert_eq!(own.lines[2..], published[1..]);
        }
    }

    #[test]
    fn two_equally_close_recorded_repeats_are_ambiguous() {
        let mut own = parse_lrc("[00:02.00]Again", true, None, None);
        let before = own.clone();
        let published = [sung(1_500, &["Again"]), sung(2_500, &["Again"])];
        assert!(!lay_words(&mut own, &published));
        assert_eq!(own, before);
    }

    #[test]
    fn a_missing_repeat_does_not_take_the_next_ones_timing() {
        let mut own = parse_lrc(
            "[offset:-250]\n[00:01.00]Again\n[00:02.00]Again",
            true,
            None,
            None,
        );
        let before = own.clone();
        assert!(!lay_words(&mut own, &[sung(1_750, &["Again"])]));
        assert_eq!(own, before);
        assert!(lay_words(&mut own, &[sung(2_200, &["Again"])]));
        assert_eq!(own.lines[0], before.lines[0]);
        assert_eq!(own.lines[1], sung(1_950, &["Again"]));
    }
}
