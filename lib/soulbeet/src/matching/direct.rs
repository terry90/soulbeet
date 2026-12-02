//! Free-text token matching for catalog-free direct source searches.

use shared::search_norm::fold_latin_ascii;
use std::collections::HashSet;

/// Tokenizes `input` into ASCII-folded lowercase alphanumeric words.
/// Drops apostrophes so `77` / `'77` and `Don't` / `Dont` match identically.
pub fn direct_tokens(input: &str) -> Vec<String> {
    let folded = fold_latin_ascii(input);
    let mut normalized = String::with_capacity(folded.len());
    for c in folded.chars() {
        match c {
            '\'' | '\u{2018}' | '\u{2019}' | '\u{02BC}' | '\u{2032}' | '`' => {}
            '_' | '\\' | '/' | '-' | '.' => normalized.push(' '),
            c if c.is_alphanumeric() => {
                for lc in c.to_lowercase() {
                    normalized.push(lc);
                }
            }
            _ => normalized.push(' '),
        }
    }
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for word in normalized.split_whitespace() {
        if !word.is_empty() && seen.insert(word.to_string()) {
            out.push(word.to_string());
        }
    }
    out
}

/// How well `candidate` (a remote folder path, filename, or release title) matches
/// the raw direct query `tokens`, on a `0.0..=1.0` scale.
///
/// Exact token matches score `1.0` per token; prefix/substring matches on tokens
/// of length >= 3 score `0.65` per token so concatenated scene names or filenames
/// still surface cleanly.
pub fn direct_text_score(tokens: &[String], candidate: &str) -> f64 {
    if tokens.is_empty() {
        return 0.0;
    }
    let cand_tokens = direct_tokens(candidate);
    if cand_tokens.is_empty() {
        return 0.0;
    }
    let cand_set: HashSet<&str> = cand_tokens.iter().map(String::as_str).collect();
    let cand_joined = cand_tokens.join(" ");

    let mut matched = 0.0_f64;
    for token in tokens {
        if cand_set.contains(token.as_str()) {
            matched += 1.0;
        } else if token.chars().count() >= 3
            && (cand_tokens
                .iter()
                .any(|c| c.contains(token.as_str()) || (c.chars().count() >= 4 && token.contains(c.as_str())))
                || cand_joined.contains(token.as_str()))
        {
            matched += 0.65;
        }
    }
    (matched / tokens.len() as f64).clamp(0.0, 1.0)
}

/// Scores a single file in `DirectSearchScope::Files` mode.
///
/// - When `container` (peer folder or archive.org item metadata) already explains some
///   but not all query tokens (`0 < container_score < 1`), the file must contribute at
///   least one additional match (`combined > container_score`) so artist-only folder hits
///   never dump unrelated album tracks.
/// - Otherwise (`container_score == 0` or `container_score >= 1`), the file's own name/title
///   (`file_text`) must match directly (`name_score > 0`).
pub fn direct_file_match(
    tokens: &[String],
    container: &str,
    file_text: &str,
    full_text: &str,
) -> Option<f64> {
    let name_score = direct_text_score(tokens, file_text);
    if name_score <= 0.0 {
        return None;
    }
    let container_score = direct_text_score(tokens, container);
    let combined = direct_text_score(tokens, full_text).max(name_score);
    if container_score > 0.0 && container_score < 1.0 - f64::EPSILON {
        (combined > container_score + 1e-6).then_some(combined)
    } else {
        Some(combined)
    }
}

/// Display name for a remote folder path: the last non-empty path segment.
pub fn folder_display_name(folder: &str) -> String {
    let trimmed = folder.trim_matches(|c| c == '/' || c == '\\');
    trimmed
        .rsplit(['/', '\\'])
        .find(|seg| !seg.trim().is_empty())
        .unwrap_or(trimmed)
        .trim()
        .to_string()
}

/// Display title for a remote file path: file stem (or basename if no stem).
pub fn file_display_name(path: &str) -> String {
    let base = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .trim();
    match base.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() && ext.len() <= 5 => {
            stem.trim().to_string()
        }
        _ => base.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_accents_and_apostrophes() {
        let tokens = direct_tokens("Les Rallizes Dénudés - '77 Live");
        assert_eq!(tokens, vec!["les", "rallizes", "denudes", "77", "live"]);
    }

    #[test]
    fn full_token_match_scores_one() {
        let tokens = direct_tokens("Les Rallizes Denudes 77 Live");
        let score = direct_text_score(
            &tokens,
            "Music/Les Rallizes Dénudés - '77 Live (1991 Rivista 2CD) [FLAC]",
        );
        assert!((score - 1.0).abs() < 1e-6, "got {score}");
    }

    #[test]
    fn unrelated_path_scores_zero() {
        let tokens = direct_tokens("Les Rallizes Denudes 77 Live");
        let score = direct_text_score(&tokens, "Pop/Taylor Swift - 1989/01 - Welcome.flac");
        assert_eq!(score, 0.0);
    }

    #[test]
    fn extracts_folder_and_file_names() {
        assert_eq!(
            folder_display_name("/Music/Japanese/Les Rallizes - 77 Live/"),
            "Les Rallizes - 77 Live"
        );
        assert_eq!(
            file_display_name(r"Music\Disc 1\01 - Enter the Mirror.flac"),
            "01 - Enter the Mirror"
        );
    }

    #[test]
    fn direct_file_match_prevents_artist_folder_leakage_and_allows_track_only_queries() {
        let tokens = direct_tokens("Duster Moon Age");
        // Track contributing new tokens passes
        assert!(
            direct_file_match(
                &tokens,
                "Duster - Stratosphere",
                "01 Moon Age",
                "Duster - Stratosphere/01 Moon Age.flac",
            )
            .is_some()
        );
        // Unrelated track whose only token overlaps artist ("Gold Dust" vs "Duster") is dropped
        assert_eq!(
            direct_file_match(
                &tokens,
                "Duster - Stratosphere",
                "03 Gold Dust",
                "Duster - Stratosphere/03 Gold Dust.flac",
            ),
            None
        );
        // Track-only query where container matches nothing still matches by filename
        let track_only = direct_tokens("Moon Age");
        assert!(
            direct_file_match(
                &track_only,
                "Duster - Stratosphere",
                "01 Moon Age",
                "Duster - Stratosphere/01 Moon Age.flac",
            )
            .is_some()
        );
        // Title-track query where container already scores 1.0 still keeps matching file
        let title_track = direct_tokens("Duster Stratosphere");
        assert!(
            direct_file_match(
                &title_track,
                "Duster - Stratosphere",
                "10 Stratosphere",
                "Duster - Stratosphere/10 Stratosphere.flac",
            )
            .is_some()
        );
    }
}
