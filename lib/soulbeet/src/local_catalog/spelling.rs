//! What a mistyped word may have been meant to be.

use std::collections::{HashMap, HashSet};

use shared::search_norm::is_han_or_kana;
use sqlx::SqliteConnection;

use super::rows::json_list;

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

/// The number of songs with each of the words that the list has.
async fn weights(db: &mut SqliteConnection, words: &[&str]) -> sqlx::Result<HashMap<String, i64>> {
    let sql = "SELECT term, weight FROM json_each(?) j CROSS JOIN word w ON w.term = j.value";
    let rows = sqlx::query_as::<_, (String, i64)>(sql).bind(json_list(words));
    Ok(rows.fetch_all(db).await?.into_iter().collect())
}

/// The words with this start and the number of songs with each, the most common first.
pub async fn starting_with(
    db: &mut SqliteConnection,
    start: &str,
) -> sqlx::Result<Vec<(String, i64)>> {
    let sql = "SELECT term, weight FROM word WHERE term >= ?1 AND term < ?1 || char(0x10FFFF)
                ORDER BY weight DESC, term";
    sqlx::query_as(sql).bind(start).fetch_all(db).await
}

/// The more common words that `word` may be a misspelling of, the likeliest first, each with the
/// number of mistakes.
pub async fn near(db: &mut SqliteConnection, word: &str) -> sqlx::Result<Vec<(String, usize)>> {
    let letters: Vec<char> = word.chars().collect();
    let one_away: Vec<String> = one_mistake_away(word).into_iter().collect();
    let sought = one_away.iter().map(String::as_str).chain([word]);
    let mut found = weights(db, &sought.collect::<Vec<_>>()).await?;
    let own = found.remove(word).unwrap_or(0);
    let mut found: Vec<(String, usize, i64)> = found
        .into_iter()
        .map(|(term, weight)| (term, 1, weight))
        .collect();
    if letters.len() >= TWO_MISTAKES {
        // Much rarer words than one that is nearer are left out: they are thousands.
        let common = found.iter().map(|(.., weight)| *weight).max().unwrap_or(0);
        let least = own.max((common as f64 / RARER.exp()) as i64);
        let start: String = letters[..KEPT_START].iter().collect();
        let sql = "SELECT term, weight FROM word
                    WHERE term >= ?1 AND term < ?1 || char(0x10FFFF)
                      AND length(term) BETWEEN ?2 - 2 AND ?2 + 2 AND weight > ?3";
        let rows = sqlx::query_as::<_, (String, i64)>(sql);
        let rows = rows.bind(start).bind(letters.len() as i64).bind(least);
        for (term, weight) in rows.fetch_all(db).await? {
            let other: Vec<char> = term.chars().collect();
            if mistakes(&letters, &other) == 2 {
                found.push((term, 2, weight));
            }
        }
    }
    found.retain(|(.., weight)| *weight > own);
    let likely = |(_, mistakes, weight): &(String, usize, i64)| {
        (*weight as f64).ln() - RARER * *mistakes as f64
    };
    found.sort_by(|a, b| likely(b).total_cmp(&likely(a)).then_with(|| a.0.cmp(&b.0)));
    found.truncate(NEAR);
    let words = found.into_iter();
    Ok(words.map(|(term, mistakes, _)| (term, mistakes)).collect())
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
    fn numbers_short_words_and_pairs_of_kana_are_left_alone() {
        assert!(can_be_checked("nirvana") && can_be_checked("кино"));
        for word in ["u2", "of", "1979", "blink182", "丸の", "!!!"] {
            assert!(!can_be_checked(word), "{word}");
        }
    }
}
