//! Words that ask for one edition of an album.

use shared::search_norm::{canonical_album_key, fold_search_text};

/// Edition keywords a user can type to request a specific album pressing instead of
/// collapsing to the base album.
const EDITION_KEYWORDS: &[&str] = &[
    "deluxe",
    "remaster",
    "remastered",
    "anniversary",
    "expanded",
    "special",
    "collector",
    "collectors",
    "super",
    "bonus",
    "reissue",
    "mono",
    "stereo",
    "box",
    "boxset",
    "legacy",
    "complete",
    "extended",
    "platinum",
    "limited",
    "explicit",
    "clean",
    "instrumental",
    "acoustic",
    "unplugged",
    "demos",
    "demo",
    "sessions",
    "archive",
    "anthology",
];

/// `deluxe`, `remastered`, `1994` and the like, folded.
pub(crate) fn is_edition_word(word: &str) -> bool {
    EDITION_KEYWORDS.contains(&word) || is_edition_year_token(word)
}

fn is_edition_year_token(token: &str) -> bool {
    token.len() == 4
        && token.bytes().all(|b| b.is_ascii_digit())
        && token
            .parse::<u16>()
            .is_ok_and(|y| (1900..=2099).contains(&y))
}

pub(crate) fn edition_tokens_match(query_tok: &str, candidate_tok: &str) -> bool {
    if query_tok == candidate_tok {
        return true;
    }
    matches!(
        (query_tok, candidate_tok),
        ("remaster", "remastered")
            | ("remastered", "remaster")
            | ("collector", "collectors")
            | ("collectors", "collector")
            | ("demo", "demos")
            | ("demos", "demo")
            | ("session", "sessions")
            | ("sessions", "session")
            | ("box", "boxset")
            | ("boxset", "box")
    )
}

/// Extracts explicit edition keywords and 4-digit years from a user search query.
pub(crate) fn query_edition_tokens(query: &str) -> Vec<String> {
    let folded = fold_search_text(query);
    let mut out = Vec::new();
    for tok in folded.split_whitespace() {
        if is_edition_word(tok) && !out.iter().any(|existing| existing == tok) {
            out.push(tok.to_string());
        }
    }
    out
}

/// Counts how many `edition_tokens` explicitly match a candidate album's edition qualifier
/// (tokens present in `title` beyond `canonical_album_key(title)`, any edition keyword in
/// `title`, or any token in `disambiguation`).
///
/// Year tokens only match in the edition qualifier or `disambiguation` so searching an album
/// whose base title is a year (e.g. `"1989"`) does not explode unrelated Deluxe pressings.
pub(crate) fn album_edition_match_count(
    title: &str,
    disambiguation: Option<&str>,
    edition_tokens: &[String],
) -> usize {
    if edition_tokens.is_empty() {
        return 0;
    }
    let folded_title = fold_search_text(title);
    let canon_title = canonical_album_key(title);
    let canon_words: Vec<&str> = canon_title.split_whitespace().collect();
    let title_words: Vec<&str> = folded_title.split_whitespace().collect();

    // Words that belong to the edition suffix (present in folded_title beyond canon_title).
    let mut qualifier_words: Vec<&str> = Vec::new();
    for &w in &title_words {
        if !canon_words.contains(&w) {
            qualifier_words.push(w);
        }
    }

    let folded_disambig = disambiguation.map(fold_search_text).unwrap_or_default();
    let disambig_words: Vec<&str> = folded_disambig.split_whitespace().collect();

    let mut matched = 0usize;
    for qt in edition_tokens {
        let qt_str = qt.as_str();
        let in_qualifier = qualifier_words
            .iter()
            .any(|&w| edition_tokens_match(qt_str, w));
        let in_disambig = disambig_words
            .iter()
            .any(|&w| edition_tokens_match(qt_str, w));
        // Edition keywords (e.g. "deluxe", "remastered") can also appear unparenthesized in titles
        // like "Abbey Road Super Deluxe" where canonical_album_key keeps them intact.
        let in_title_keyword = !is_edition_year_token(qt_str)
            && title_words.iter().any(|&w| edition_tokens_match(qt_str, w));
        if in_qualifier || in_disambig || in_title_keyword {
            matched += 1;
        }
    }
    matched
}
