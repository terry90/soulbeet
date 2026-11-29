//! Word-set similarity of names and titles.

use regex::Regex;
use shared::search_norm::fold_latin_ascii;
use std::{collections::HashSet, sync::LazyLock};

/// Leading disc-track prefix such as `1-01 Song`, `1-01 - Song`, `2-12. Song`, `01-03 Song`.
static RE_LEAD_DISC_TRACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*\d{1,2}\s*[-.]\s*\d{2,3}\s*(?:[\.\-\)]\s*|\s+)").unwrap());
/// Leading parenthesized or bracketed track number such as `(01) Song`, `[01] Song`, `01) Song`.
static RE_LEAD_BRACKET_TRACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[\(\[]\d{1,3}[\)\]]\s*[-.]?\s*|\d{1,3}\)\s*)").unwrap());
/// Leading separated track number such as `01 - Song`, `01. Song`, `A1 - Song`, `01.Song`,
/// `12. Song`, without clobbering decimal or hyphenated titles like `3.14` or `21-Gun Salute`.
static RE_LEAD_SEP_TRACK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?P<num>\d{1,3}|[A-Da-d]\d{1,2})(?P<pre>\s*)(?P<sep>[\.\-])(?P<post>\s*)(?P<rest>.+)$")
        .unwrap()
});
/// Leading zero-padded space-separated track number such as `01 Song`..`09 Song`.
static RE_LEAD_ZERO_PADDED_TRACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*0\d\s+").unwrap());
/// Leading 1-2 digit space-separated track number (used contextually in `title_scores` so
/// numeric song titles like `21 Guns` and `7 Rings` are never clobbered).
static RE_LEAD_SPACE_TRACK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(\d{1,2})\s+(.+)$").unwrap());
/// A standalone track number segment between ` - ` separators, such as `01`, `1-03`, `(01)`, `A1`.
static RE_PURE_TRACK_SEG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:\d{1,2}\s*[-.]\s*\d{2,3}|[\(\[]?\d{1,3}[\)\]]?|[A-Da-d]\d{1,2})$").unwrap()
});
static RE_TRAIL_BRACKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\[\s*[^\]]*\]\s*$").unwrap());
/// Only strips bracketed/parenthesized or dash-separated trailing years (`(1999)`, `[1999]`,
/// `- 1999`) so standalone numeric titles like `1979`, `1999`, or `Disco 2000` are preserved.
static RE_TRAIL_YEAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*(?:-\s*\d{4}|\(\s*\d{4}\s*\)|\[\s*\d{4}\s*\])\s*$").unwrap());

/// Version/variant words that must NEVER be stripped as benign edition suffixes.
const VARIANT_GUARD_WORDS: &[&str] = &[
    "live",
    "remix",
    "remixes",
    "rmx",
    "slowed",
    "reverb",
    "nightcore",
    "8d",
    "instrumental",
    "instrumentals",
    "karaoke",
    "cover",
    "covers",
    "acoustic",
    "demo",
    "demos",
    "edit",
    "mix",
    "mixes",
    "acapella",
    "cappella",
    "tribute",
    "unplugged",
    "bootleg",
    "mashup",
    "sped",
    "speed",
];

/// Normalize `s` into folded lowercase words for set similarity:
/// - folds accented Latin letters and ligatures to ASCII (`Café` -> `cafe`, `Björk` -> `bjork`)
/// - removes apostrophes/quotes without splitting words (`Don't` == `Dont` == `Don’t`)
/// - splits on all other non-alphanumeric punctuation and underscores.
fn tokenize(s: &str) -> HashSet<String> {
    let folded = fold_latin_ascii(s);
    let mut normalized = String::with_capacity(folded.len());
    for c in folded.chars() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{02BC}' | '\u{2032}' | '`' => {}
            '_' => normalized.push(' '),
            c if c.is_alphanumeric() => {
                for lc in c.to_lowercase() {
                    normalized.push(lc);
                }
            }
            _ => normalized.push(' '),
        }
    }
    normalized
        .split_whitespace()
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Benign media, regional, and reissue modifiers that, when paired with `version` or `edition`
/// (and absent any `VARIANT_GUARD_WORDS`), identify a studio edition rather than a distinct recording.
const BENIGN_EDITION_MODIFIERS: &[&str] = &[
    "album",
    "original",
    "lp",
    "cd",
    "vinyl",
    "digital",
    "japan",
    "japanese",
    "uk",
    "us",
    "international",
    "special",
    "european",
    "limited",
    "standard",
    "deluxe",
    "expanded",
    "collector",
    "collectors",
    "anniversary",
    "remastered",
    "remaster",
    "explicit",
    "clean",
    "bonus",
];

fn qualifier_words(raw: &str) -> Vec<String> {
    let folded = fold_latin_ascii(raw);
    let mut norm = String::with_capacity(folded.len());
    for c in folded.chars() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{02BC}' | '\u{2032}' | '`' => {}
            c if c.is_alphanumeric() => {
                for lc in c.to_lowercase() {
                    norm.push(lc);
                }
            }
            _ => norm.push(' '),
        }
    }
    norm.split_whitespace().map(str::to_string).collect()
}

fn contains_variant_guard_word(raw: &str) -> bool {
    qualifier_words(raw)
        .iter()
        .any(|w| VARIANT_GUARD_WORDS.contains(&w.as_str()))
}

/// Returns true when a qualifier inside `(...)`, `[...]`, or after a trailing ` - ` is purely a
/// benign edition, remaster, or audio-format tag that can be stripped for title/folder matching
/// without removing any semantic recording variant.
pub(crate) fn is_benign_edition_qualifier(raw: &str) -> bool {
    let words = qualifier_words(raw);
    if words.is_empty() {
        return true;
    }
    if words
        .iter()
        .any(|w| VARIANT_GUARD_WORDS.contains(&w.as_str()))
    {
        return false;
    }
    let has = |needle: &str| words.iter().any(|w| w == needle);
    let has_benign_modifier = words
        .iter()
        .any(|w| BENIGN_EDITION_MODIFIERS.contains(&w.as_str()));
    let paired_version_or_edition = (has("version") || has("edition")) && has_benign_modifier;
    let joined = words.join(" ");
    paired_version_or_edition
        || has("remaster")
        || has("remastered")
        || has("deluxe")
        || has("expanded")
        || has("anniversary")
        || has("reissue")
        || has("explicit")
        || has("clean")
        || has("mono")
        || has("stereo")
        || has("bonus")
        || has("flac")
        || has("mp3")
        || has("alac")
        || has("lossless")
        || has("320kbps")
        || has("24bit")
        || has("16bit")
        || joined == "album version"
        || joined == "original version"
        || joined == "standard version"
        || joined == "lp version"
        || joined == "special edition"
        || joined == "collectors edition"
        || joined == "collector edition"
        || joined == "web flac"
        || joined == "web"
        || joined == "cd"
        || joined == "vinyl"
        || joined.ends_with(" edition")
        || joined.ends_with(" remaster")
        || joined.ends_with(" remastered")
}

/// Strips benign edition/format suffixes in non-leading `(...)`/`[...]` groups or trailing ` - `
/// segments while keeping leading parentheticals (`(Don't Fear) The Reaper`) and keeping all
/// variant qualifiers (`(Live)`, `(Remix)`, `(Instrumental)`, etc.) intact.
pub fn strip_benign_edition_suffixes(text: &str) -> String {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<(usize, char)> = trimmed.char_indices().collect();
    let mut out = String::with_capacity(trimmed.len());
    let mut i = 0;
    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        let close = match ch {
            '(' => Some(')'),
            '[' => Some(']'),
            _ => None,
        };
        if let Some(close_ch) = close {
            let mut j = i + 1;
            while j < chars.len() && chars[j].1 != close_ch {
                j += 1;
            }
            if j < chars.len() {
                if byte_idx > 0 {
                    let inner = &trimmed[byte_idx + ch.len_utf8()..chars[j].0];
                    if is_benign_edition_qualifier(inner) {
                        i = j + 1;
                        continue;
                    }
                }
                out.push_str(&trimmed[byte_idx..chars[j].0 + close_ch.len_utf8()]);
                i = j + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }

    let mut res = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for sep in [" - ", " \u{2013} ", " \u{2014} "] {
        if let Some((head, tail)) = res.rsplit_once(sep) {
            if !head.trim().is_empty() && is_benign_edition_qualifier(tail) {
                res = head.trim().to_string();
                break;
            }
        }
    }

    if res.is_empty() {
        trimmed.to_string()
    } else {
        res
    }
}

/// Strips unambiguous leading track number prefixes (`01 - `, `01. `, `01 `, `1-01 `, `(01) `,
/// `A1 - `) without ever emptying a purely numeric title (`1979`, `505`, `1999`) or clobbering
/// titles that start with an unpadded number (`21 Guns`, `7 Rings`, `3.14`, `21-Gun Salute`).
pub fn strip_track_prefix(name: &str) -> (String, bool) {
    let trimmed = name.trim();
    for re in [&*RE_LEAD_DISC_TRACK, &*RE_LEAD_BRACKET_TRACK] {
        if let Some(m) = re.find(trimmed) {
            let rest = trimmed[m.end()..].trim();
            if !rest.is_empty() {
                return (rest.to_string(), true);
            }
        }
    }
    if let Some(caps) = RE_LEAD_SEP_TRACK.captures(trimmed) {
        let num = &caps["num"];
        let pre = &caps["pre"];
        let sep = &caps["sep"];
        let post = &caps["post"];
        let rest = caps["rest"].trim();
        let is_track_prefix = match sep {
            "." => {
                !post.is_empty()
                    || num.starts_with('0')
                    || !rest.starts_with(|c: char| c.is_ascii_digit())
            }
            "-" => {
                !pre.is_empty()
                    || !post.is_empty()
                    || num.starts_with('0')
                    || num.starts_with(|c: char| c.is_ascii_alphabetic())
            }
            _ => false,
        };
        if is_track_prefix && !rest.is_empty() {
            return (rest.to_string(), true);
        }
    }
    if let Some(m) = RE_LEAD_ZERO_PADDED_TRACK.find(trimmed) {
        let rest = trimmed[m.end()..].trim();
        if !rest.is_empty() {
            return (rest.to_string(), true);
        }
    }
    (trimmed.to_string(), false)
}

/// If `s` starts with a 1-2 digit space-separated track number followed by a non-empty title
/// (e.g. `"12 Song"`, `"16 21 Guns"`), returns `Some((digits, rest))`.
fn split_space_track_number(s: &str) -> Option<(&str, &str)> {
    let caps = RE_LEAD_SPACE_TRACK.captures(s.trim())?;
    let num = caps.get(1)?.as_str();
    let rest = caps.get(2)?.as_str().trim();
    if rest.is_empty() {
        None
    } else {
        Some((num, rest))
    }
}

/// A text and its lowercase folded words, for comparing it many times.
#[derive(Debug, Clone)]
pub struct CleanedText {
    pub original: String,
    words: HashSet<String>,
}

impl CleanedText {
    pub fn new(s: &str) -> Self {
        CleanedText {
            original: s.to_string(),
            words: tokenize(s),
        }
    }

    pub fn words(&self) -> &HashSet<String> {
        &self.words
    }
}

pub fn jaccard_sim(a: &CleanedText, b: &CleanedText) -> f64 {
    let inter = a.words().intersection(b.words()).count();
    let uni = a.words().len() + b.words().len() - inter;
    if uni == 0 {
        0.0
    } else {
        inter as f64 / uni as f64
    }
}

/// The share of `target`'s words that `candidate` has.
pub fn containment_sim(candidate: &CleanedText, target: &CleanedText) -> f64 {
    if target.words().is_empty() {
        return 0.0;
    }
    let inter = candidate.words().intersection(target.words()).count();
    inter as f64 / target.words().len() as f64
}

pub fn dice_sim(a: &CleanedText, b: &CleanedText) -> f64 {
    let inter = a.words().intersection(b.words()).count();
    let total = a.words().len() + b.words().len();
    if total == 0 {
        1.0
    } else {
        (2.0 * inter as f64) / total as f64
    }
}

/// Strips trailing `[...]` and trailing bracketed/dash year (`(1999)`, `[1999]`, `- 1999`)
/// only when a non-empty prefix remains.
fn strip_trailing_meta(name: &str) -> String {
    let mut cleaned = name.trim().to_string();
    loop {
        let before = cleaned.clone();
        if let Some(m) = RE_TRAIL_BRACKET.find(&cleaned) {
            let head = cleaned[..m.start()].trim();
            let bracket_text = m.as_str().trim();
            let inner = bracket_text
                .strip_prefix('[')
                .and_then(|s| s.strip_suffix(']'))
                .unwrap_or("");
            if !head.is_empty() && !contains_variant_guard_word(inner) {
                cleaned = head.to_string();
            }
        }
        if let Some(m) = RE_TRAIL_YEAR.find(&cleaned) {
            let head = cleaned[..m.start()].trim();
            if !head.is_empty() {
                cleaned = head.to_string();
            }
        }
        let stripped = strip_benign_edition_suffixes(&cleaned);
        if !stripped.is_empty() {
            cleaned = stripped;
        }
        if cleaned == before {
            break;
        }
    }
    cleaned
}

/// A file or folder name without its leading track number, trailing bracket, trailing year,
/// and benign edition/format suffixes.
pub fn clean_name(name: &str) -> String {
    let spaced = name.replace('_', " ");
    let (without_prefix, _) = strip_track_prefix(&spaced);
    strip_trailing_meta(&without_prefix)
}

/// The title part of a file stem, preserving `" - "` inside track titles (such as
/// `"01 - Song - Part 1"` and `"Artist - 01 - Song - Part 1"`).
pub fn extract_track_title(stem: &str) -> String {
    let spaced = stem.replace('_', " ");
    let (after_lead, had_lead_track) = strip_track_prefix(&spaced);
    if had_lead_track {
        return strip_trailing_meta(&after_lead);
    }

    let cleaned_full = strip_trailing_meta(&after_lead);
    if cleaned_full.contains(" - ") {
        let segments: Vec<&str> = cleaned_full.split(" - ").collect();
        // Look for an embedded track number segment: `Artist - 01 - Song - Part 1`
        // or `Artist - Album - 1-03 - Song - Part 1`.
        for (idx, seg) in segments.iter().enumerate() {
            let seg_trim = seg.trim();
            if idx + 1 < segments.len() && RE_PURE_TRACK_SEG.is_match(seg_trim) {
                let tail = segments[idx + 1..].join(" - ");
                let tail = strip_trailing_meta(&tail);
                if !tail.is_empty() {
                    return tail;
                }
            }
            if idx > 0 {
                let (stripped, had) = strip_track_prefix(seg_trim);
                if had {
                    let mut rest = vec![stripped];
                    rest.extend(segments[idx + 1..].iter().map(|s| s.trim().to_string()));
                    let joined = strip_trailing_meta(&rest.join(" - "));
                    if !joined.is_empty() {
                        return joined;
                    }
                }
            }
        }
        // Standard `Artist - Title` or `Artist - Title - Part 1`: drop leading artist segment.
        let tail = segments[1..].join(" - ");
        let tail = strip_trailing_meta(&tail);
        if !tail.is_empty() {
            return tail;
        }
    }
    cleaned_full
}

/// How well the folders or the stem name `target_artist`, and the text that names it best.
pub fn score_artist(
    folders: &[CleanedText],
    stem: &CleanedText,
    target_artist: &CleanedText,
) -> (f64, CleanedText) {
    let folder_candidate = folders
        .iter()
        .map(|folder| (containment_sim(folder, target_artist), folder.clone()))
        .max_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
        .unwrap_or((0.0, CleanedText::new("")));

    let (stem_without_lead, _) = strip_track_prefix(&stem.original.replace('_', " "));
    let stem_artist_part = if let Some(pos) = stem_without_lead.find(" - ") {
        clean_name(&stem_without_lead[..pos])
    } else {
        clean_name(&stem_without_lead)
    };
    let stem_candidate_c = CleanedText::new(&stem_artist_part);
    let stem_score = containment_sim(&stem_candidate_c, target_artist);

    if stem_score > folder_candidate.0 {
        return (stem_score, stem_candidate_c);
    }
    if folder_candidate.0 > stem_score {
        return folder_candidate;
    }

    if stem_score > 0.9 && stem_candidate_c.original.len() > folder_candidate.1.original.len() {
        return (stem_score, stem_candidate_c);
    }
    folder_candidate
}

fn pair_title_score(candidate: &CleanedText, expected: &CleanedText) -> f64 {
    (dice_sim(candidate, expected) * 0.6) + (containment_sim(candidate, expected) * 0.4)
}

/// How well the title in `stem` matches each of `expected_tracks`.
pub fn title_scores(stem: &CleanedText, expected_tracks: &[CleanedText]) -> Vec<f64> {
    let mut candidate_strings: Vec<String> = Vec::new();
    let mut push_unique = |s: String| {
        if !s.is_empty() && !candidate_strings.iter().any(|existing| existing == &s) {
            candidate_strings.push(s);
        }
    };

    let extracted = extract_track_title(&stem.original);
    let cleaned = clean_name(&stem.original);
    push_unique(extracted);
    push_unique(cleaned.clone());

    // Also include suffixes after ` - ` (handles `01 - Artist - Title` and
    // `Artist - Album - Title` without discarding multi-part titles like `Song - Part 1`).
    let mut rest = cleaned.as_str();
    while let Some((_, tail)) = rest.split_once(" - ") {
        let tail_clean = clean_name(tail);
        push_unique(tail_clean);
        rest = tail;
    }

    let candidates: Vec<(String, CleanedText)> = candidate_strings
        .into_iter()
        .map(|s| {
            let ct = CleanedText::new(&s);
            (s, ct)
        })
        .collect();

    expected_tracks
        .iter()
        .map(|expected| {
            let stripped_expected_str = strip_benign_edition_suffixes(&expected.original);
            let expected_stripped = if stripped_expected_str != expected.original {
                Some(CleanedText::new(&stripped_expected_str))
            } else {
                None
            };
            let score_against = |cand: &CleanedText| {
                let raw = pair_title_score(cand, expected);
                match &expected_stripped {
                    Some(exp_s) => raw.max(pair_title_score(cand, exp_s)),
                    None => raw,
                }
            };

            let mut best = 0.0_f64;
            for (raw_cand, cand_ct) in &candidates {
                best = best.max(score_against(cand_ct));
                // Contextually strip space-separated 1-2 digit track prefixes like `10 Track Ten`
                // or `16 21 Guns` without ever clobbering numeric titles like `21 Guns` or `7 Rings`.
                if let Some((num, tail)) = split_space_track_number(raw_cand) {
                    if !expected.words().contains(num) {
                        let tail_ct = CleanedText::new(tail);
                        best = best.max(score_against(&tail_ct));
                    }
                }
            }
            best
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score_one(stem: &str, expected: &str) -> f64 {
        title_scores(&CleanedText::new(stem), &[CleanedText::new(expected)])[0]
    }

    #[test]
    fn strips_track_prefixes_without_clobbering_numeric_titles() {
        assert_eq!(clean_name("01 Song"), "Song");
        assert_eq!(clean_name("01 - Song"), "Song");
        assert_eq!(clean_name("01. Song"), "Song");
        assert_eq!(clean_name("1-03 Song"), "Song");
        assert_eq!(clean_name("1-03 - Song"), "Song");
        assert_eq!(clean_name("2-12. Song"), "Song");
        assert_eq!(clean_name("(01) Song"), "Song");
        assert_eq!(clean_name("[04] Song"), "Song");
        assert_eq!(clean_name("01) Song"), "Song");

        // Numeric song titles must NEVER be erased or truncated.
        assert_eq!(clean_name("1979"), "1979");
        assert_eq!(clean_name("01 - 1979"), "1979");
        assert_eq!(clean_name("01 1979"), "1979");
        assert_eq!(clean_name("1999"), "1999");
        assert_eq!(clean_name("505"), "505");
        assert_eq!(clean_name("21 Guns"), "21 Guns");
        assert_eq!(clean_name("7 Rings"), "7 Rings");
        assert_eq!(clean_name("Disco 2000"), "Disco 2000");
        assert_eq!(clean_name("3.14"), "3.14");
        assert_eq!(clean_name("21-Gun Salute"), "21-Gun Salute");
        assert_eq!(clean_name("01.Song"), "Song");
        assert_eq!(clean_name("1. Song"), "Song");
        assert_eq!(clean_name("12. Song"), "Song");

        // Contextual matching for space-separated two-digit track numbers AND numeric titles.
        assert!((score_one("01 Song", "Song") - 1.0).abs() < 1e-12);
        assert!((score_one("12 Song", "Song") - 1.0).abs() < 1e-12);
        assert!((score_one("16 21 Guns", "21 Guns") - 1.0).abs() < 1e-12);
        assert!((score_one("21 Guns", "21 Guns") - 1.0).abs() < 1e-12);
        assert!((score_one("7 Rings", "7 Rings") - 1.0).abs() < 1e-12);
        assert!((score_one("12 505", "505") - 1.0).abs() < 1e-12);
        assert!((score_one("01 1979", "1979") - 1.0).abs() < 1e-12);
    }

    #[test]
    fn folds_diacritics_and_accents_to_ascii() {
        for (accented, plain) in [
            ("Café", "Cafe"),
            ("Björk", "Bjork"),
            ("Motörhead", "Motorhead"),
            ("Sigur Rós", "Sigur Ros"),
            ("Ágætis byrjun", "Agaetis byrjun"),
            ("Blue Öyster Cult", "Blue Oyster Cult"),
            ("Trompe-l'œil", "Trompe-l'oeil"),
        ] {
            let a = CleanedText::new(accented);
            let b = CleanedText::new(plain);
            assert_eq!(
                a.words(),
                b.words(),
                "expected {accented:?} and {plain:?} to fold identically"
            );
            assert!((score_one(&format!("01 {accented}"), plain) - 1.0).abs() < 1e-12);
        }
    }

    #[test]
    fn normalizes_apostrophes_and_quotes_consistently() {
        let a = CleanedText::new("Don't Stop");
        let b = CleanedText::new("Dont Stop");
        let c = CleanedText::new("Don\u{2019}t Stop");
        assert_eq!(a.words(), b.words());
        assert_eq!(a.words(), c.words());
        assert!((score_one("03 Don't Stop", "Dont Stop") - 1.0).abs() < 1e-12);
        assert!((score_one("03 Don\u{2019}t Stop", "Don't Stop") - 1.0).abs() < 1e-12);
    }

    #[test]
    fn handles_dash_inside_track_titles() {
        assert_eq!(extract_track_title("01 - Song - Part 1"), "Song - Part 1");
        assert_eq!(
            extract_track_title("Artist - 01 - Song - Part 1"),
            "Song - Part 1"
        );
        assert_eq!(
            extract_track_title("Artist - Album - 1-03 - Song - Part 1"),
            "Song - Part 1"
        );
        assert_eq!(extract_track_title("Artist - Song"), "Song");

        assert!((score_one("01 - Song - Part 1", "Song - Part 1") - 1.0).abs() < 1e-12);
        assert!((score_one("Artist - 01 - Song - Part 1", "Song - Part 1") - 1.0).abs() < 1e-12);
        assert!((score_one("01 - Artist - Song", "Song") - 1.0).abs() < 1e-12);
    }

    #[test]
    fn strips_benign_edition_suffixes_without_touching_variant_qualifiers() {
        assert_eq!(clean_name("Watermark (2009 Remaster)"), "Watermark");
        assert_eq!(clean_name("Winter Songs (Deluxe Edition)"), "Winter Songs");
        assert_eq!(clean_name("01 - Song - 2011 Remastered"), "Song");
        assert_eq!(
            clean_name("(Don't Fear) The Reaper (Remastered)"),
            "(Don't Fear) The Reaper"
        );
        // Variant qualifiers must stay untouched so version_veto and scoring see them.
        assert_eq!(
            clean_name("01 - Wake Up (Live at Wembley)"),
            "Wake Up (Live at Wembley)"
        );
        assert_eq!(
            clean_name("01 - Wake Up (Club Remix)"),
            "Wake Up (Club Remix)"
        );
        assert_eq!(
            clean_name("01 - Wake Up (Instrumental)"),
            "Wake Up (Instrumental)"
        );
        // Trailing bracketed variant tags must NOT be stripped either.
        assert_eq!(
            clean_name("01 - Wake Up [Club Remix]"),
            "Wake Up [Club Remix]"
        );
        assert_eq!(clean_name("01 - Wake Up [Live]"), "Wake Up [Live]");
        // Non-variant trailing metadata brackets still strip cleanly.
        assert_eq!(clean_name("01 - Wake Up [FLAC]"), "Wake Up");
        // Benign media/regional edition/version qualifiers strip cleanly.
        assert_eq!(clean_name("Album (Japan Version)"), "Album");
        assert_eq!(clean_name("Album (CD Version)"), "Album");
        assert_eq!(clean_name("Album (Japanese Bonus Version)"), "Album");
        assert_eq!(clean_name("Album (UK Limited Version)"), "Album");
        // Variant word inside regional/media qualifier prevents stripping.
        assert_eq!(
            clean_name("Album (Japan Live Version)"),
            "Album (Japan Live Version)"
        );
        // Matching against a remastered wanted title matches a clean peer file.
        assert!((score_one("01 Watermark", "Watermark (2009 Remaster)") - 1.0).abs() < 1e-12);
    }
}
