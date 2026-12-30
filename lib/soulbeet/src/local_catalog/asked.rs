//! What someone typed, in the words of the index.

use std::collections::HashMap;

use itertools::Itertools;
use shared::search_norm::{is_han_or_kana, search_text, QueryVariantIntent};

use crate::edition_words::{edition_tokens_match, is_edition_word};

const MAX_CHARS: usize = 256;
const MAX_WORDS: usize = 16;

/// Join names and titles in what people type, but not in what the index holds.
const GLUE: [&str; 6] = ["and", "by", "feat", "featuring", "ft", "vs"];
/// A name or a title is complete without them.
const SMALL: [&str; 9] = [
    "the",
    "a",
    "an",
    "and",
    "feat",
    "featuring",
    "ft",
    "n",
    "vs",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asked {
    /// In order, with repeats.
    pub words: Vec<String>,
    /// The last word may go on.
    pub is_open: bool,
}

fn is_glue(word: &str) -> bool {
    GLUE.contains(&word)
}

/// A word like "live" or "remix".
pub fn names_version(word: &str) -> bool {
    QueryVariantIntent::from_query(word) != QueryVariantIntent::default()
}

/// A word like "live" or "deluxe", which a song or an album is also found without.
pub fn is_version_word(word: &str) -> bool {
    word == "version" || names_version(word) || is_edition_word(word)
}

/// Parts a word where the tokenizer of the index does, which has no phrases to look up.
fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(u32::from(c),
            0xAD | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x8E2 | 0x180E | 0x200B..=0x200F
            | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xFFF9..=0xFFFB | 0x110BD | 0x110CD
            | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3 | 0x1D173..=0x1D17A | 0xE0001..=0xE007F)
}

pub fn quoted(word: &str) -> String {
    format!("\"{}\"", word.replace('"', "\"\""))
}

/// Too few letters to look up what starts with them. Two signs of Han or kana are few enough rows.
pub fn is_short(word: &str) -> bool {
    word.chars().count() < 3 && !word.chars().all(is_han_or_kana)
}

/// The FTS5 expression for the rows with every one of `words`.
pub fn all_of<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    words.into_iter().map(quoted).join(" ")
}

/// The FTS5 expression for the rows with one of `words`.
pub fn any_of<'a>(words: impl IntoIterator<Item = &'a str>) -> String {
    format!("({})", words.into_iter().map(quoted).join(" OR "))
}

/// The FTS5 expression for the rows with a word that starts with `start`.
pub fn start_of(start: &str) -> String {
    format!("{}*", quoted(start))
}

/// Other words that each typed one may stand for, the likeliest first, and with how many mistakes.
pub type Near<'a> = HashMap<&'a str, Vec<(String, usize)>>;

impl Asked {
    /// None when there is no word to look for.
    pub fn new(query: &str) -> Option<Self> {
        let query: String = (query.trim_start().chars().take(MAX_CHARS))
            .map(|c| if is_invisible(c) { ' ' } else { c })
            .collect();
        let prepared = search_text(&query);
        let words = prepared.split_whitespace().take(MAX_WORDS);
        let words: Vec<String> = words.map(str::to_string).collect();
        let is_open = !query.ends_with(char::is_whitespace);
        (!words.is_empty()).then_some(Self { words, is_open })
    }

    pub fn text(&self) -> String {
        self.words.join(" ")
    }

    /// Each word to look for once.
    pub fn sought(&self) -> Vec<&str> {
        let words = self.words.iter().map(String::as_str).unique();
        let sought: Vec<&str> = words.clone().filter(|word| !is_glue(word)).collect();
        if sought.is_empty() {
            words.collect()
        } else {
            sought
        }
    }

    /// The words that say which song or album it is, None when all or none of them do.
    pub fn without_version(&self) -> Option<Vec<&str>> {
        let sought = self.sought();
        let core = sought.iter().filter(|word| !is_version_word(word));
        let core: Vec<&str> = core.copied().collect();
        (!core.is_empty() && core.len() < sought.len()).then_some(core)
    }

    /// Whether `title` was typed word for word, but for the small ones.
    pub fn has_in_order(&self, title: &str) -> bool {
        let last = self.words.len() - 1;
        let is_open = |at: usize| self.is_open && at == last;
        let typed: Vec<(usize, &String)> = (self.words.iter().enumerate())
            .filter(|(at, word)| is_open(*at) || !SMALL.contains(&word.as_str()))
            .collect();
        let title = title.split(' ').filter(|word| !SMALL.contains(word));
        let title: Vec<&str> = title.collect();
        let is_at = |start: usize| {
            title.iter().zip(start..).all(|(word, nth)| {
                typed.get(nth).is_some_and(|(at, own)| {
                    edition_tokens_match(own, word) || is_open(*at) && word.starts_with(*own)
                })
            })
        };
        (0..=typed.len()).any(is_at)
    }

    /// Whatever at the start or the end of the words can be the name of an artist.
    pub fn possible_names(&self) -> Vec<String> {
        let starts = (1..=self.words.len()).map(|end| &self.words[..end]);
        let ends = (1..self.words.len()).map(|start| &self.words[start..]);
        starts.chain(ends).map(|words| words.join(" ")).collect()
    }

    /// The words before the last one when that may go on, and how the last one starts. A start
    /// too short to look up is left out, and None is for one that stands alone.
    pub fn unfinished(&self) -> Option<(Vec<&str>, Option<&str>)> {
        let last = self
            .words
            .last()
            .filter(|last| self.is_open && !is_glue(last))?;
        let mut sought = self.sought();
        sought.retain(|word| word != last);
        let start = Some(last.as_str()).filter(|last| !is_short(last));
        (start.is_some() || !sought.is_empty()).then_some((sought, start))
    }

    /// The words with those that `text` does not have put right, and the number of mistakes. One
    /// whose correction is not in `text` either is taken for the likeliest.
    pub fn respelled(&self, text: &str, near: &Near) -> (Self, usize) {
        let has = |word: &str| text.split(' ').any(|own| edition_tokens_match(word, own));
        let last = self.words.len() - 1;
        let mut mistakes = 0;
        let words = self.words.iter().enumerate().map(|(at, word)| {
            let is_open = self.is_open && at == last;
            let is_start = is_open && text.split(' ').any(|own| own.starts_with(word));
            let others = near.get(word.as_str()).filter(|_| !is_start && !has(word));
            let meant = others.and_then(|others| {
                let seen = others.iter().find(|(other, _)| has(other));
                seen.or(others.first())
            });
            mistakes += meant.map_or(0, |(_, mistakes)| *mistakes);
            meant.map_or(word, |(meant, _)| meant).clone()
        });
        let words = words.collect();
        let is_open = self.is_open;
        (Self { words, is_open }, mistakes)
    }

    pub fn left(&self) -> Left<'_> {
        let words: Vec<&str> = self.words.iter().map(String::as_str).collect();
        let open = words.last().copied().filter(|_| self.is_open);
        Left {
            words,
            open,
            is_completed: false,
        }
    }

    /// Those of the typed words that a row has not accounted for.
    pub fn left_of<'a>(&'a self, words: &'a [String]) -> Left<'a> {
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let open = self.left().open.filter(|open| words.last() == Some(open));
        Left {
            words,
            open,
            is_completed: false,
        }
    }
}

/// The typed words that nothing has accounted for yet.
#[derive(Debug, Clone)]
pub struct Left<'a> {
    pub words: Vec<&'a str>,
    /// The last word of all while it is here and may go on.
    open: Option<&'a str>,
    /// It was accounted for by a longer word.
    pub is_completed: bool,
}

/// How much of a name or a title was typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Typed {
    None,
    Partly,
    Whole,
}

impl Left<'_> {
    /// Accounts for the words that `text`, prepared by `search_text`, has.
    pub fn take(&mut self, text: &str) -> Typed {
        let (mut found, mut missing) = (0, 0);
        for word in text.split(' ').filter(|word| !word.is_empty()) {
            let same = (self.words.iter()).position(|left| edition_tokens_match(left, word));
            let open = self.open.filter(|open| word.starts_with(open));
            let longer = open
                .map(|_| self.words.len() - 1)
                .filter(|_| same.is_none());
            self.is_completed |= longer.is_some();
            let at = same.or(longer);
            match at {
                Some(at) => {
                    if at + 1 == self.words.len() {
                        self.open = None;
                    }
                    self.words.remove(at);
                    found += 1;
                }
                None if SMALL.contains(&word) => {}
                None => missing += 1,
            }
        }
        match (found, missing) {
            (0, _) => Typed::None,
            (_, 0) => Typed::Whole,
            _ => Typed::Partly,
        }
    }

    /// Nothing has accounted for a last word of a letter or two.
    pub fn has_short_open(&self) -> bool {
        self.open
            .is_some_and(|open| is_short(open) && !is_glue(open))
    }

    pub fn intent(&self) -> QueryVariantIntent {
        QueryVariantIntent::from_query(&self.words.join(" "))
    }

    pub fn asks_for_version(&self) -> bool {
        self.intent() != QueryVariantIntent::default()
    }

    /// Accounts for all words that name a version: "piano" and "acoustic" can mean the same one.
    pub fn take_version(&mut self) {
        self.words.retain(|word| !names_version(word));
        self.open = self.open.filter(|open| !names_version(open));
    }

    /// Besides the words that only join others.
    pub fn count(&self) -> usize {
        self.words.iter().filter(|word| !is_glue(word)).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(query: &str) -> Asked {
        Asked::new(query).unwrap()
    }

    #[test]
    fn a_query_becomes_quoted_words_whatever_is_in_it() {
        for (query, expression) in [
            ("Get Lucky", r#""get" "lucky""#),
            (
                r#""Get" OR (Lucky*) NOT ^a"#,
                r#""get" "or" "lucky" "not" "a""#,
            ),
            ("Simon and Garfunkel", r#""simon" "garfunkel""#),
            ("And", r#""and""#),
            ("the the", r#""the""#),
            (r#"""#, r#""""""#),
            ("!!!", r#""!!!""#),
            ("丸の内", r#""丸の" "の内""#),
            ("a\0b\u{1}c", r#""a" "b" "c""#),
        ] {
            assert_eq!(all_of(asked(query).sought()), expression, "{query:?}");
        }
        for nothing in ["", "  \t", "\0\u{200b}"] {
            assert_eq!(Asked::new(nothing), None, "{nothing:?}");
        }
        let long = "word ".repeat(2000);
        assert!(asked(&long).words.len() <= MAX_WORDS);
    }

    #[test]
    fn only_a_last_word_without_a_space_behind_it_may_go_on() {
        for (query, unfinished) in [
            ("come as yo", Some((vec!["come", "as"], None))),
            ("smells lik", Some((vec!["smells"], Some("lik")))),
            ("nirv", Some((vec![], Some("nirv")))),
            ("丸", Some((vec![], Some("丸")))),
            ("u2", None),
            ("nirvana ", None),
        ] {
            assert_eq!(asked(query).unfinished(), unfinished, "{query:?}");
        }
    }

    #[test]
    fn a_row_says_which_words_were_misspelled() {
        let near = |word, others: &[(&str, usize)]| {
            let others = others.iter();
            let others = others.map(|(other, mistakes)| (other.to_string(), *mistakes));
            (word, others.collect())
        };
        let near = HashMap::from([
            near("jeen", &[("been", 1), ("jean", 1)]),
            near("mickael", &[("michael", 1)]),
            near("spirt", &[("spirit", 1)]),
        ]);
        for (query, text, meant, mistakes) in [
            ("mickael jeen", "billie jean michael", "michael jean", 2),
            ("jeen", "jeen", "jeen", 0),
            ("jeen", "ジーン", "been", 1),
            ("spirt", "the spirit", "spirit", 1),
            ("spirt", "spirto", "spirt", 0),
            ("spirt ", "spirto", "spirit ", 1),
        ] {
            let expected = (asked(meant), mistakes);
            assert_eq!(asked(query).respelled(text, &near), expected, "{query:?}");
        }
    }

    #[test]
    fn words_for_a_version_can_be_left_out_unless_they_are_all_there_is() {
        let core = asked("Get Lucky live");
        assert_eq!(core.without_version(), Some(vec!["get", "lucky"]));
        assert_eq!(
            asked("Nevermind deluxe 2011").without_version(),
            Some(vec!["nevermind"])
        );
        assert_eq!(asked("live 1994").without_version(), None);
        assert_eq!(asked("Get Lucky").without_version(), None);
    }

    #[test]
    fn the_order_of_a_title_shows_whatever_is_typed_around_it() {
        for (query, title, is_in_order) in [
            ("bjork one day", "one day", true),
            ("day one", "one day", false),
            ("come as you a", "come as you are", true),
            ("day you and i", "you i", true),
            ("guns roses", "guns n roses", true),
            ("one", "one day", false),
            ("anything", "the", true),
        ] {
            assert_eq!(
                asked(query).has_in_order(title),
                is_in_order,
                "{query}: {title}"
            );
        }
    }

    #[test]
    fn a_name_takes_each_typed_word_once() {
        let query = asked("the the this is the day");
        let mut left = query.left();
        assert_eq!(left.take("this is the day"), Typed::Whole);
        assert_eq!(left.words, ["the", "the"]);
        assert_eq!(left.take("the the"), Typed::Whole);
        assert_eq!(left.count(), 0);

        let query = asked("blue oyster rea");
        let mut left = query.left();
        assert_eq!(left.take("dont fear the reaper"), Typed::Partly);
        assert_eq!(left.words, ["blue", "oyster"]);
        assert_eq!(left.take("oysters"), Typed::None);
    }
}
