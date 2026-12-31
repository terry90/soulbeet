//! The words of a catalog, and what a mistyped one may have been meant to be.

use std::collections::HashSet;

use itertools::{EitherOrBoth, Itertools};
use shared::search_norm::is_han_or_kana;
use sqlx::SqliteConnection;

/// A word that is on fewer than one in so many songs is not kept.
const SONGS_FOR_ONE: i64 = 2_000_000;
/// Taken for one word.
const NEAR: usize = 8;
/// From this length on, a word may have two mistakes.
const TWO_MISTAKES: usize = 8;
/// Letters that a mistake is taken to leave alone when there are two of them.
const KEPT_START: usize = 2;
/// A mistake is as unlikely as a word that is this much rarer, as a natural logarithm.
const RARER: f64 = 4.0;

/// Whether the list of words would have it, common enough.
pub fn can_be_checked(word: &str) -> bool {
    word.chars().count() > 2 && word.chars().all(|c| c.is_lowercase() && !is_han_or_kana(c))
}

/// The letters of the script that the word is written in.
fn alphabet(word: &str) -> impl Iterator<Item = char> {
    let first = word.chars().next().unwrap_or('a');
    let (from, to) = match first {
        'α'..='ω' => ('α', 'ω'),
        'а'..='џ' => ('а', 'џ'),
        _ => ('a', 'z'),
    };
    from..=to
}

/// Every word that one mistake turns into `word`.
fn one_mistake_away(word: &str) -> HashSet<String> {
    let letters: Vec<char> = word.chars().collect();
    let mut found = HashSet::new();
    for at in 0..=letters.len() {
        let (start, end) = letters.split_at(at);
        let mut add = |middle: &[char], end: &[char]| {
            found.insert(start.iter().chain(middle).chain(end).collect::<String>());
        };
        if let [first, rest @ ..] = end {
            add(&[], rest);
            if let [second, rest @ ..] = rest {
                add(&[*second, *first], rest);
            }
        }
        for letter in alphabet(word) {
            add(&[letter], end);
            if let [_, rest @ ..] = end {
                add(&[letter], rest);
            }
        }
    }
    found.remove(word);
    found
}

/// Letters added, left out, changed or swapped with the next one between two words.
fn mistakes(one: &[char], other: &[char]) -> usize {
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=other.len()).collect();
    for i in 1..=one.len() {
        let mut row = vec![i];
        for j in 1..=other.len() {
            let changed = usize::from(one[i - 1] != other[j - 1]);
            let mut least = (last[j] + 1).min(row[j - 1] + 1).min(last[j - 1] + changed);
            let is_swap =
                i > 1 && j > 1 && one[i - 1] == other[j - 2] && one[i - 2] == other[j - 1];
            if is_swap {
                least = least.min(before[j - 2] + 1);
            }
            row.push(least);
        }
        before = std::mem::replace(&mut last, row);
    }
    last[other.len()]
}

/// The words that are on more than a few songs, some megabytes. On the disk each one that is
/// looked up would be in another place, and a mistyped word takes hundreds.
pub struct Words {
    /// A line for each word: the word, a space and the number of its songs.
    lines: String,
    /// Where each line starts. The words are in order.
    starts: Vec<u32>,
    /// No word that is kept is on fewer songs.
    least: i64,
}

/// A word that another may be a misspelling of.
#[derive(Debug, Clone, PartialEq)]
pub struct Near {
    pub word: String,
    pub mistakes: usize,
    /// So much more common that the other one is a slip and no word of its own.
    pub is_far_commoner: bool,
}

impl Words {
    pub async fn load(db: &mut SqliteConnection) -> sqlx::Result<Self> {
        let songs = "SELECT value FROM meta WHERE key = 'rows.recording'";
        let songs: i64 = sqlx::query_scalar(songs).fetch_one(&mut *db).await?;
        let least = songs / SONGS_FOR_ONE + 1;
        let sql = "SELECT ifnull(group_concat(term || ' ' || weight, char(10)), '')
                     FROM (SELECT term, weight FROM word WHERE weight >= ? ORDER BY term)";
        let lines: String = sqlx::query_scalar(sql).bind(least).fetch_one(db).await?;
        Ok(Self::new(lines, least))
    }

    fn new(lines: String, least: i64) -> Self {
        let ends = lines.match_indices('\n').map(|(at, _)| at as u32 + 1);
        let first = (!lines.is_empty()).then_some(0);
        let starts = first.into_iter().chain(ends).collect();
        Self {
            lines,
            starts,
            least,
        }
    }

    /// Adds the songs of `later`, but no word that is still on too few.
    pub fn with(&self, later: &Self) -> Self {
        let both = self.all().merge_join_by(later.all(), |a, b| a.0.cmp(b.0));
        let both = both.map(|word| match word {
            EitherOrBoth::Both((word, songs), (_, more)) => (word, songs + more),
            EitherOrBoth::Left(word) | EitherOrBoth::Right(word) => word,
        });
        let kept = both.filter(|(_, songs)| *songs >= self.least);
        let lines = kept
            .map(|(word, songs)| format!("{word} {songs}"))
            .join("\n");
        Self::new(lines, self.least)
    }

    fn all(&self) -> impl Iterator<Item = (&str, i64)> {
        self.starts.iter().map(|at| self.at(*at))
    }

    fn at(&self, start: u32) -> (&str, i64) {
        let line = self.lines[start as usize..].split('\n').next();
        let (word, songs) = line
            .and_then(|line| line.rsplit_once(' '))
            .unwrap_or(("", "0"));
        (word, songs.parse().unwrap_or(0))
    }

    /// The words with this start, in order, and the number of songs with each.
    pub fn starting_with<'a>(&'a self, start: &'a str) -> impl Iterator<Item = (&'a str, i64)> {
        let from = self.starts.partition_point(|at| self.at(*at).0 < start);
        let words = self.starts[from..].iter().map(|at| self.at(*at));
        words.take_while(move |(word, _)| word.starts_with(start))
    }

    /// The number of songs with `word`, 0 for one that is not kept.
    pub fn songs_with(&self, word: &str) -> i64 {
        let first = self.starting_with(word).next();
        first
            .filter(|(own, _)| *own == word)
            .map_or(0, |(_, songs)| songs)
    }

    /// The more common words that `word` may be a misspelling of, the likeliest first.
    pub fn near(&self, word: &str) -> Vec<Near> {
        let own = self.songs_with(word);
        let one_away = one_mistake_away(word).into_iter();
        let one_away = one_away.map(|other| (self.songs_with(&other), other));
        let mut found: Vec<(String, usize, i64)> = one_away
            .filter(|(songs, _)| *songs > own)
            .map(|(songs, other)| (other, 1, songs))
            .collect();
        let letters: Vec<char> = word.chars().collect();
        if letters.len() >= TWO_MISTAKES {
            let start: String = letters[..KEPT_START].iter().collect();
            for (other, songs) in self.starting_with(&start).filter(|(_, songs)| *songs > own) {
                let other_letters: Vec<char> = other.chars().collect();
                if other_letters.len().abs_diff(letters.len()) <= 2
                    && mistakes(&letters, &other_letters) == 2
                {
                    found.push((other.to_string(), 2, songs));
                }
            }
        }
        let likely = |(_, mistakes, songs): &(String, usize, i64)| {
            (*songs as f64).ln() - RARER * *mistakes as f64
        };
        found.sort_by(|a, b| likely(b).total_cmp(&likely(a)).then_with(|| a.0.cmp(&b.0)));
        found.truncate(NEAR);
        let own = own.max(self.least) as f64;
        let near = found.into_iter().map(|(word, mistakes, songs)| Near {
            word,
            mistakes,
            is_far_commoner: (songs as f64 / own).ln() > RARER,
        });
        near.collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(one: &str, other: &str) -> usize {
        let letters = |word: &str| word.chars().collect::<Vec<_>>();
        mistakes(&letters(one), &letters(other))
    }

    #[test]
    fn a_slip_of_the_finger_counts_as_one_mistake() {
        for (typed, meant) in [
            ("nirvna", "nirvana"),
            ("nirvanna", "nirvana"),
            ("nirvona", "nirvana"),
            ("nirvaan", "nirvana"),
            ("кинп", "кино"),
        ] {
            assert_eq!(count(typed, meant), 1, "{typed}");
            assert!(one_mistake_away(typed).contains(meant), "{typed}");
        }
        assert_eq!(count("metalicca", "metallica"), 2);
        assert_eq!(count("nirvana", "nirvana"), 0);
        assert!(!one_mistake_away("nirvana").contains("nirvana"));
    }

    #[test]
    fn words_are_found_by_their_start_and_by_what_is_near_them() {
        let words = "bohemia 40\nbohemian 3676\nlive 90\nlives 7\nno 5\nécole 12";
        let words = Words::new(words.to_string(), 5);
        let started: Vec<_> = words.starting_with("live").collect();
        assert_eq!(started, [("live", 90), ("lives", 7)]);
        assert_eq!(words.starting_with("zz").count(), 0);
        for (word, songs) in [("live", 90), ("liv", 0), ("école", 12), ("a", 0), ("zz", 0)] {
            assert_eq!(words.songs_with(word), songs, "{word}");
        }
        let near = |word: &str| -> Vec<(String, usize, bool)> {
            let near = words.near(word).into_iter();
            near.map(|near| (near.word, near.mistakes, near.is_far_commoner))
                .collect()
        };
        assert_eq!(
            near("bohemain"),
            [
                ("bohemian".to_string(), 1, true),
                ("bohemia".to_string(), 2, false)
            ]
        );
        assert_eq!(near("lives"), [("live".to_string(), 1, false)]);
        assert_eq!(near("live"), []);
        let none = Words::new(String::new(), 1);
        assert_eq!((none.songs_with("live"), none.near("live")), (0, vec![]));
    }

    #[test]
    fn the_songs_of_a_later_file_count_for_the_words_of_both() {
        let [words, later] = [
            ("abba 40\nnirvana 90", 5),
            ("abbey 4\nnirvana 2\nquint 7", 1),
        ]
        .map(|(lines, least)| Words::new(lines.to_string(), least));
        let both = words.with(&later);
        let all: Vec<_> = both.starting_with("").collect();
        assert_eq!(all, [("abba", 40), ("nirvana", 92), ("quint", 7)]);
        let none = Words::new(String::new(), 1);
        assert_eq!(none.with(&later).songs_with("quint"), 7);
        assert_eq!(words.with(&none).songs_with("abba"), 40);
    }

    #[test]
    fn numbers_short_words_and_pairs_of_kana_are_left_alone() {
        assert!(can_be_checked("nirvana") && can_be_checked("кино"));
        for word in ["u2", "of", "1979", "blink182", "丸の", "!!!"] {
            assert!(!can_be_checked(word), "{word}");
        }
    }
}
