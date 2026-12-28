//! How the line being sung fills with colour, word by word, where the lyrics say when each word is
//! sung.

use dioxus::prelude::*;

use super::lyrics::NormalizedLyricLine;

/// When one word of a line is sung, relative to the start of the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WordTiming {
    pub text: String,
    pub offset_ms: i64,
    pub duration_ms: i64,
}

/// How much of the time of a line a word is assumed to take.
fn word_weight(word: &str) -> i64 {
    let letters = word.chars().filter(|c| c.is_alphanumeric()).count() as i64;
    letters.max(1) + 1
}

/// The words of a synced line, each filling from left to right as it is sung, or `None` where only
/// the line is timed. Guessed times of its words would visibly miss the voice, so that line is lit
/// as a whole.
pub(super) fn line_fill(
    line: &NormalizedLyricLine,
    next_start_ms: Option<i64>,
) -> Option<Vec<WordTiming>> {
    let start = line.start_ms?;
    if line.words.is_empty() {
        return None;
    }
    let words = &line.words;
    let fill = words
        .iter()
        .enumerate()
        .map(|(i, word)| {
            let begin = word.start_ms.max(start);
            let end = word
                .end_ms
                .or_else(|| words.get(i + 1).map(|next| next.start_ms))
                .unwrap_or_else(|| {
                    let natural = begin + 120 * word_weight(&word.text);
                    next_start_ms.map_or(natural, |next| natural.min(next))
                });
            WordTiming {
                text: word.text.clone(),
                offset_ms: begin - start,
                duration_ms: (end - begin).max(60),
            }
        })
        .collect();
    Some(fill)
}

/// The line that is lit and how far into it the song was at that moment.
///
/// The fills are CSS animations that start when the line lights up, so nothing renders while a
/// line is sung. A new `generation`, for a new line or after a seek, starts them again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct LitLine {
    pub idx: usize,
    pub elapsed_ms: i64,
    pub generation: u32,
}

impl LitLine {
    /// Lights `idx`. The fill of a line that is lit already runs on unless `restart`.
    pub(super) fn light(
        prev: Option<Self>,
        idx: Option<usize>,
        elapsed_ms: i64,
        restart: bool,
    ) -> Option<Self> {
        let idx = idx?;
        match prev {
            Some(line) if line.idx == idx && !restart => Some(line),
            _ => Some(Self {
                idx,
                elapsed_ms,
                generation: prev.map_or(0, |line| line.generation.wrapping_add(1)),
            }),
        }
    }
}

/// Whether the song went from `previous_ms` to `position_ms` in a way a running fill cannot follow.
pub(super) fn playback_jumped(previous_ms: i64, position_ms: i64) -> bool {
    position_ms > previous_ms.saturating_add(1_500) || position_ms.saturating_add(400) < previous_ms
}

/// The line being sung, filling with colour word by word.
#[component]
pub(super) fn SungLine(words: Vec<WordTiming>, elapsed_ms: i64, playing: bool) -> Element {
    let play_state = if playing { "running" } else { "paused" };
    rsx! {
        for (i, word) in words.iter().enumerate() {
            span {
                key: "{i}",
                class: "beet-sung-word",
                style: "animation-duration: {word.duration_ms}ms; animation-delay: {word.offset_ms - elapsed_ms}ms; animation-play-state: {play_state};",
                "{word.text}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use shared::client::TrackLyricWord;

    use super::*;

    fn line(start_ms: Option<i64>, text: &str) -> NormalizedLyricLine {
        NormalizedLyricLine {
            start_ms,
            text: text.into(),
            words: Vec::new(),
        }
    }

    fn word(start_ms: i64, end_ms: Option<i64>, text: &str) -> TrackLyricWord {
        TrackLyricWord {
            start_ms,
            end_ms,
            text: text.into(),
        }
    }

    #[test]
    fn words_fill_until_the_next_one_or_their_own_end() {
        let mut sung = line(Some(1_000), "Hold on now");
        sung.words = vec![
            word(900, None, "Hold "),
            word(1_400, Some(1_600), "on "),
            word(3_000, None, "now"),
        ];
        let spans = |next| match line_fill(&sung, next) {
            Some(words) => words
                .iter()
                .map(|w| (w.offset_ms, w.duration_ms))
                .collect::<Vec<_>>(),
            None => panic!("expected words"),
        };
        assert_eq!(spans(None), [(0, 400), (400, 200), (2_000, 480)]);
        assert_eq!(
            spans(Some(3_200))[2],
            (2_000, 200),
            "not into the next line"
        );
        assert_eq!(
            spans(Some(3_000))[2],
            (2_000, 60),
            "always long enough to see"
        );
    }

    #[test]
    fn lines_without_word_times_do_not_fill() {
        assert_eq!(line_fill(&line(Some(1_000), "Hold on"), Some(3_000)), None);
        assert_eq!(line_fill(&line(None, "Hold on"), None), None);
    }

    #[test]
    fn a_fill_restarts_only_on_a_new_line_or_a_jump() {
        let first = LitLine::light(None, Some(1), -140, false);
        assert_eq!(LitLine::light(first, Some(1), 300, false), first);
        let jumped = LitLine::light(first, Some(1), 900, true).unwrap();
        assert_eq!((jumped.elapsed_ms, jumped.generation), (900, 1));
        assert_eq!(
            LitLine::light(first, Some(2), 0, false).unwrap().generation,
            1
        );
        assert_eq!(LitLine::light(first, None, 0, false), None);

        assert!(!playback_jumped(5_000, 5_250));
        assert!(!playback_jumped(5_000, 4_800), "a late tick is no seek");
        assert!(playback_jumped(5_000, 8_000));
        assert!(playback_jumped(5_000, 1_000));
    }
}
