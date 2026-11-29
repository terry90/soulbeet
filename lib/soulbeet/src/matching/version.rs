//! Versions of a recording that are not the one wanted: a live take, a remix, a cover.

use super::path::{release_folder, remote_folder};
use super::text::strip_benign_edition_suffixes;
use std::path::Path;

/// Words that name another version, matched as whole words in any case.
const WORD_MARKERS: &[&str] = &[
    "live",
    "remix",
    "remixes",
    "sped up",
    "speed up",
    "slowed",
    "reverb",
    "nightcore",
    "8d",
    "instrumental",
    "instrumentals",
    "karaoke",
    "cover",
    "covers",
    "tribute",
    "acapella",
    "a cappella",
    "unplugged",
    "acoustic",
    "demo",
    "demos",
    "bootleg",
    "mashup",
    "edit",
    "mix",
    "version",
];

/// Chinese markers of another version, matched anywhere: the language has no spaces between
/// words.
const TEXT_MARKERS: &[&str] = &["伴奏", "原唱", "翻唱", "钢琴版", "女声版", "纯音乐"];

/// Canonicalize plural/spelling variants to a single marker family so e.g. querying `"remix"`
/// permits `"remixes"` and querying `"acapella"` permits `"a cappella"`.
fn canonical_marker(marker: &'static str) -> &'static str {
    match marker {
        "remixes" => "remix",
        "instrumentals" => "instrumental",
        "covers" => "cover",
        "demos" => "demo",
        "a cappella" => "acapella",
        "speed up" => "sped up",
        other => other,
    }
}

/// The lowercase words of `title`, split at every character that is not a letter or a digit.
fn words(title: &str) -> Vec<String> {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Whether `words` holds `marker`'s words one after another.
fn has_words(words: &[String], marker: &str) -> bool {
    let marker: Vec<&str> = marker.split(' ').collect();
    words
        .windows(marker.len())
        .any(|run| run.iter().zip(&marker).all(|(w, m)| w == m))
}

/// The canonical markers `title` holds.
fn markers(title: &str) -> Vec<&'static str> {
    let words = words(title);
    let worded = WORD_MARKERS
        .iter()
        .filter(|m| has_words(&words, m))
        .map(|m| canonical_marker(m));
    let texted = TEXT_MARKERS
        .iter()
        .filter(|m| title.contains(*m))
        .copied();
    let mut out = Vec::new();
    for m in worded.chain(texted) {
        if !out.contains(&m) {
            out.push(m);
        }
    }
    out
}

/// Markers explicitly requested by `wanted_title`, including implied families (e.g. searching for
/// `"MTV Unplugged"` permits `"live"` and `"acoustic"` recordings).
fn allowed_markers(wanted_title: &str) -> Vec<&'static str> {
    let mut allowed = markers(wanted_title);
    if allowed.contains(&"unplugged") {
        for implied in ["live", "acoustic"] {
            if !allowed.contains(&implied) {
                allowed.push(implied);
            }
        }
    }
    allowed
}

/// Whether `candidate_title` names a version `wanted_title` does not: a candidate that is a
/// remix, live or a cover of the wanted recording is none of it, whatever else matches.
pub fn version_veto(candidate_title: &str, wanted_title: &str) -> bool {
    let wanted = allowed_markers(wanted_title);
    markers(candidate_title)
        .iter()
        .any(|marker| !wanted.contains(marker))
}

/// Last path segment of a folder path using either `\` or `/` separators.
fn folder_basename(folder: &str) -> &str {
    folder
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
}

/// Joins non-empty wanted context fragments (artist, track, album, tracks) for version checks.
fn join_wanted_context<'a>(parts: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::new();
    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(trimmed);
    }
    out
}

/// Whether a remote audio file path (its stem, its immediate parent/disc folder, or its release
/// folder) names a version that none of `wanted_artist`, `wanted_track`, or `wanted_album`
/// requested.
///
/// Benign edition/format qualifiers like `(Deluxe Version)` or `(2009 Remaster)` are stripped
/// before checking so studio deluxe editions are never falsely vetoed.
pub fn path_version_veto(
    filename: &str,
    wanted_artist: Option<&str>,
    wanted_track: &str,
    wanted_album: Option<&str>,
) -> bool {
    let wanted_context = join_wanted_context(
        wanted_artist
            .into_iter()
            .chain(std::iter::once(wanted_track))
            .chain(wanted_album),
    );
    let normalized = filename.replace('\\', "/");
    let stem = Path::new(&normalized)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    if version_veto(&strip_benign_edition_suffixes(stem), &wanted_context) {
        return true;
    }

    let parent_name = folder_basename(remote_folder(filename));
    if !parent_name.is_empty()
        && version_veto(&strip_benign_edition_suffixes(parent_name), &wanted_context)
    {
        return true;
    }

    let release_name = folder_basename(release_folder(filename));
    if !release_name.is_empty()
        && release_name != parent_name
        && version_veto(
            &strip_benign_edition_suffixes(release_name),
            &wanted_context,
        )
    {
        return true;
    }

    false
}

/// Whether a release folder path names an unwanted version when no track titles are checked yet.
pub fn folder_version_veto(
    folder_path: &str,
    wanted_artist: Option<&str>,
    wanted_album: Option<&str>,
    wanted_tracks: &[&str],
) -> bool {
    let wanted_context = join_wanted_context(
        wanted_artist
            .into_iter()
            .chain(wanted_album)
            .chain(wanted_tracks.iter().copied()),
    );
    let name = folder_basename(folder_path);
    !name.is_empty() && version_veto(&strip_benign_edition_suffixes(name), &wanted_context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_the_wanted_title_does_not_name_is_vetoed() {
        for (candidate, wanted, vetoed) in [
            ("Wake Up", "Wake Up", false),
            ("Wake Up (Live at Wembley)", "Wake Up", true),
            ("Wake Up (Live at Wembley)", "Wake Up - Live", false),
            ("Wake Up (Live at Wembley)", "Wake Up (MTV Unplugged)", false),
            ("Wake Up [Club Remix]", "Wake Up", true),
            ("Wake Up [Remixes]", "Wake Up (Remix)", false),
            (
                "Monkeys Spinning Monkeys (SPEED UP)",
                "Monkeys Spinning Monkeys",
                true,
            ),
            (
                "Monkeys Spinning Monkeys - sped up",
                "Monkeys Spinning Monkeys",
                true,
            ),
            ("Kowloon (slowed + reverb)", "Kowloon", true),
            ("Kowloon (Nightcore)", "Kowloon", true),
            ("Kowloon 8D Audio", "Kowloon", true),
            ("Kowloon (Instrumental)", "Kowloon", true),
            ("Kowloon (Karaoke Version)", "Kowloon", true),
            ("Kowloon (Acoustic)", "Kowloon", true),
            ("Kowloon (Demo)", "Kowloon", true),
            ("Kowloon (Radio Edit)", "Kowloon", true),
            ("Kowloon (Extended Mix)", "Kowloon", true),
            ("Kowloon (Cover)", "Kowloon", true),
            ("Kowloon (Acapella)", "Kowloon", true),
            ("Kowloon (A Cappella)", "Kowloon", true),
            ("Kowloon (Tribute)", "Kowloon", true),
            ("Kowloon (Unplugged)", "Kowloon", true),
            // Whole words only.
            ("Alive", "Alive", false),
            ("Alive", "Kowloon", false),
            ("The Edition", "Kowloon", false),
            ("Mixtape", "Kowloon", false),
            ("Discovery", "Kowloon", false),
            ("Live Forever", "Live Forever", false),
            ("Speed of Sound", "Speed of Sound", false),
            ("Up", "Speed Up", false),
            // Each marker the candidate names must be in the wanted title.
            ("Kowloon (Live Remix)", "Kowloon (Live)", true),
            ("晴天 (伴奏)", "晴天", true),
            ("晴天 翻唱", "晴天", true),
            ("晴天 (钢琴版)", "晴天", true),
            ("晴天 女声版", "晴天", true),
            ("晴天 纯音乐", "晴天", true),
            ("晴天 原唱", "晴天", true),
            ("晴天 (钢琴版)", "晴天 钢琴版", false),
            ("晴天", "晴天", false),
        ] {
            assert_eq!(
                version_veto(candidate, wanted),
                vetoed,
                "{candidate:?} for {wanted:?}"
            );
        }
    }

    #[test]
    fn path_version_veto_checks_stem_and_album_folder_without_vetoing_deluxe_editions() {
        // Studio query rejects Live/Remix/Karaoke in stem OR album folder.
        assert!(path_version_veto(
            "Music\\Kowloon\\Come Over (Live at Wembley)\\01 - Wake Up.flac",
            Some("Kowloon"),
            "Wake Up",
            Some("Come Over")
        ));
        assert!(path_version_veto(
            "Music\\Kowloon\\Come Over\\01 - Wake Up (Club Remix).flac",
            Some("Kowloon"),
            "Wake Up",
            Some("Come Over")
        ));
        assert!(path_version_veto(
            "Music\\Kowloon\\Come Over\\CD2 - Live\\01 - Wake Up.flac",
            Some("Kowloon"),
            "Wake Up",
            Some("Come Over")
        ));
        // Studio deluxe edition / deluxe version is NOT vetoed.
        assert!(!path_version_veto(
            "Music\\Marrow Choir\\Winter Songs (Deluxe Version)\\01 - O Holy Night.flac",
            Some("Marrow Choir"),
            "O Holy Night",
            Some("Winter Songs")
        ));
        // Query asking for MTV Unplugged allows Live/Acoustic/Unplugged.
        assert!(!path_version_veto(
            "Music\\Nirvana\\MTV Unplugged in New York (Live)\\01 - About a Girl.flac",
            Some("Nirvana"),
            "About a Girl",
            Some("MTV Unplugged in New York")
        ));
    }

    #[test]
    fn path_and_folder_veto_respect_wanted_artist_and_wanted_tracks() {
        // Band named "Live": studio album "Throwing Copper" / track "Lightning Crashes" is NOT vetoed.
        assert!(!path_version_veto(
            "Music\\Live\\Throwing Copper\\03 - Live - Lightning Crashes.flac",
            Some("Live"),
            "Lightning Crashes",
            Some("Throwing Copper"),
        ));
        assert!(!path_version_veto(
            "Live\\03 - Lightning Crashes.flac",
            Some("Live"),
            "Lightning Crashes",
            Some("Throwing Copper"),
        ));
        assert!(!folder_version_veto(
            "/Music/Live - Throwing Copper",
            Some("Live"),
            Some("Throwing Copper"),
            &["Lightning Crashes"],
        ));
        // Unrequested remix of the same band is still vetoed.
        assert!(path_version_veto(
            "Music\\Live\\Throwing Copper\\03 - Lightning Crashes (Club Remix).flac",
            Some("Live"),
            "Lightning Crashes",
            Some("Throwing Copper"),
        ));

        // AirDC++ single-track query "Wake Up (Live)" with album: None is NOT vetoed by folder_version_veto.
        assert!(!folder_version_veto(
            "/Music/Kowloon/Come Over (Live at Wembley)",
            Some("Kowloon"),
            None,
            &["Wake Up (Live)"],
        ));
        // Without "Live" in wanted tracks/album/artist, a live folder IS vetoed.
        assert!(folder_version_veto(
            "/Music/Kowloon/Come Over (Live at Wembley)",
            Some("Kowloon"),
            None,
            &["Wake Up"],
        ));
    }
}
