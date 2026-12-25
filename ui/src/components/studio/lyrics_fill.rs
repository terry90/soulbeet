//! How the line being sung fills with colour: word by word where the lyrics say when each word is
//! sung, else as a whole from top to bottom.

use dioxus::prelude::*;
use shared::client::TrackLyricWord;

use super::lyrics::NormalizedLyricLine;

/// When one word of a line is sung, relative to the start of the line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WordTiming {
    pub text: String,
    pub offset_ms: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LineFill {
    /// Each word fills from left to right as it is sung.
    Words(Vec<WordTiming>),
    /// Only the start of the line is known. Guessed times of its words would visibly miss the
    /// voice, so the whole line fills from top to bottom.
    Sweep { duration_ms: i64 },
}

/// How much of the time of a line a word is assumed to take.
fn word_weight(word: &str) -> i64 {
    let letters = word.chars().filter(|c| c.is_alphanumeric()).count() as i64;
    letters.max(1) + 1
}

fn word_fill(words: &[TrackLyricWord], start: i64, next_start_ms: Option<i64>) -> Vec<WordTiming> {
    words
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
        .collect()
}

/// The fill of a synced line, or `None` for untimed lines and pauses.
///
/// A sweep lasts as long as the line likely takes to sing (about a letter every 70 ms plus a
/// little per word), stretched towards the next line but never into it, and not across a long
/// instrumental gap.
pub(super) fn line_fill(
    line: &NormalizedLyricLine,
    next_start_ms: Option<i64>,
) -> Option<LineFill> {
    let start = line.start_ms?;
    if !line.words.is_empty() {
        return Some(LineFill::Words(word_fill(
            &line.words,
            start,
            next_start_ms,
        )));
    }
    let (words, weight) = line
        .text
        .split_whitespace()
        .fold((0, 0), |(n, sum), word| (n + 1, sum + word_weight(word)));
    if words == 0 {
        return None;
    }
    let natural = weight * 70 + words * 60;
    let duration_ms = match next_start_ms.map(|next| (next - start).max(0)) {
        Some(gap) => natural
            .max((gap * 6 / 10).min(natural * 17 / 10))
            .min((gap - 150).max(200)),
        None => natural,
    };
    Some(LineFill::Sweep {
        duration_ms: duration_ms.max(200),
    })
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

/// The line being sung, filling with colour.
#[component]
pub(super) fn SungLine(text: String, fill: LineFill, elapsed_ms: i64, playing: bool) -> Element {
    let play_state = if playing { "running" } else { "paused" };
    match fill {
        LineFill::Words(timings) => rsx! {
            for (i, word) in timings.iter().enumerate() {
                span {
                    key: "{i}",
                    class: "beet-sung-word",
                    style: "animation-duration: {word.duration_ms}ms; animation-delay: {word.offset_ms - elapsed_ms}ms; animation-play-state: {play_state};",
                    "{word.text}"
                }
            }
        },
        LineFill::Sweep { duration_ms } => rsx! {
            span {
                class: "beet-sung-line",
                style: "animation-duration: {duration_ms}ms; animation-delay: {-elapsed_ms}ms; animation-play-state: {play_state};",
                "{text}"
            }
        },
    }
}

#[cfg(test)]
mod tests {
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
            Some(LineFill::Words(words)) => words
                .iter()
                .map(|w| (w.offset_ms, w.duration_ms))
                .collect::<Vec<_>>(),
            other => panic!("expected words, got {other:?}"),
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
    fn lines_without_word_times_sweep_without_running_into_the_next() {
        let sweep = |text: &str, next| match line_fill(&line(Some(10_000), text), next) {
            Some(LineFill::Sweep { duration_ms }) => duration_ms,
            other => panic!("expected a sweep, got {other:?}"),
        };
        let words = "Cut my life into pieces";
        let natural = sweep(words, None);
        assert!((1_500..3_000).contains(&natural), "{natural}");
        assert_eq!(sweep(words, Some(11_000)), 850);
        assert!(
            sweep(words, Some(60_000)) <= natural * 17 / 10,
            "not across a solo"
        );
        assert_eq!(sweep(words, Some(10_000)), 200);
        assert_eq!(line_fill(&line(Some(1), "  "), None), None);
        assert_eq!(line_fill(&line(None, words), None), None);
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
