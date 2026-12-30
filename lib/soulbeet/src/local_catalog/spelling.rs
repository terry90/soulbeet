//! What a mistyped word may have been meant to be.

use std::collections::{HashMap, HashSet};

use shared::search_norm::is_han_or_kana;
use sqlx::SqliteConnection;

use super::rows::json_list;

/// Tried for one word.
const MEANT: usize = 3;
/// From this length on, a word may have two mistakes.
const TWO_MISTAKES: usize = 8;
/// Letters that a mistake is taken to leave alone when there are two of them.
const KEPT_START: usize = 2;
/// A mistake is as unlikely as a word that is this much rarer, as a natural logarithm.
const MISTAKE: f64 = 4.0;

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
pub async fn weights(
    db: &mut SqliteConnection,
    words: &[&str],
) -> sqlx::Result<HashMap<String, i64>> {
    let sql = "SELECT term, weight FROM json_each(?) j CROSS JOIN word w ON w.term = j.value";
    let rows = sqlx::query_as::<_, (String, i64)>(sql).bind(json_list(words));
    Ok(rows.fetch_all(db).await?.into_iter().collect())
}

/// What `word` may have been meant to be, the most likely first, each with how likely.
pub async fn meant(db: &mut SqliteConnection, word: &str) -> sqlx::Result<Vec<(String, f64)>> {
    let letters: Vec<char> = word.chars().collect();
    let near: Vec<String> = one_mistake_away(word).into_iter().collect();
    let near: Vec<&str> = near.iter().map(String::as_str).collect();
    let mut found: HashMap<String, (usize, i64)> = weights(db, &near)
        .await?
        .into_iter()
        .map(|(term, weight)| (term, (1, weight)))
        .collect();
    if letters.len() >= TWO_MISTAKES {
        let start: String = letters[..KEPT_START].iter().collect();
        let sql = "SELECT term, weight FROM word
                    WHERE term >= ?1 AND term < ?1 || char(0x10FFFF)
                      AND length(term) BETWEEN ?2 - 2 AND ?2 + 2";
        let rows = sqlx::query_as::<_, (String, i64)>(sql)
            .bind(start)
            .bind(letters.len() as i64);
        for (term, weight) in rows.fetch_all(db).await? {
            let other: Vec<char> = term.chars().collect();
            if mistakes(&letters, &other) == 2 {
                found.insert(term, (2, weight));
            }
        }
    }
    let mut likely: Vec<(String, f64)> = found
        .into_iter()
        .map(|(term, (mistakes, weight))| (term, (weight as f64).ln() - MISTAKE * mistakes as f64))
        .collect();
    likely.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    likely.truncate(MEANT);
    Ok(likely)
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
