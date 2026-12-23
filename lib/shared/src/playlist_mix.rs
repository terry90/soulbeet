//! Which playlist belongs to a mix. The web, the server and the apps share this one rule, and a
//! name never decides: a listener may call a playlist "Drive Mix" and keep it as their own.

use crate::recommendation::{ContextualMixKind, ContextualMixSummary, DiscoveryProfile};

/// The mix a playlist belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaylistMix {
    pub kind: ContextualMixKind,
    pub slug: String,
}

/// The mix that the server fills this playlist with. `mix:<slug>` is the copy an app keeps of a
/// mix that has no playlist of its own.
pub fn listed_mix<'a>(
    playlist_id: &str,
    listed: &'a [ContextualMixSummary],
) -> Option<&'a ContextualMixSummary> {
    listed.iter().find(|mix| {
        (mix.navidrome_playlist_id.as_deref()).is_some_and(|id| !id.is_empty() && id == playlist_id)
            || playlist_id.strip_prefix("mix:") == Some(mix.slug.as_str())
    })
}

/// The id of a listed mix decides. On a playlist of the listener the mark in the comment counts
/// only for a mix that is not listed: out of season, switched off, or the server gave no answer.
/// The mixes of another listener are never listed, so there the mark always counts.
pub fn playlist_mix(
    playlist_id: &str,
    comment: Option<&str>,
    of_another: bool,
    listed: &[ContextualMixSummary],
) -> Option<PlaylistMix> {
    if let Some(mix) = listed_mix(playlist_id, listed) {
        return Some(PlaylistMix { kind: mix.kind, slug: mix.slug.clone() });
    }
    mix_mark(comment?).filter(|mark| of_another || !listed.iter().any(|mix| mix.slug == mark.slug))
}

/// Whether a playlist is known to belong to another listener. Navidrome shows the public ones to
/// everybody and all of them to an admin, but only the owner can change them here.
pub fn is_of_another(owner: Option<&str>, listener: Option<&str>) -> bool {
    let known = |name: Option<&str>| name.map(|name| name.trim().to_lowercase()).filter(|name| !name.is_empty());
    matches!((known(owner), known(listener)), (Some(owner), Some(listener)) if owner != listener)
}

/// Reads the mark of a mix. The mark is the whole comment, so that a listener can write about
/// Soulbeet. "Auto-managed by" and "Soulful" are from the first releases.
pub fn mix_mark(comment: &str) -> Option<PlaylistMix> {
    let comment = comment.trim().to_ascii_lowercase();
    if let Some(slug) = comment.strip_prefix("soulbeet:contextual:") {
        let slug = slug.strip_suffix(" offline_priority").unwrap_or(slug);
        let valid = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        return (!slug.is_empty() && slug.chars().all(valid)).then(|| PlaylistMix {
            kind: if is_moment(slug) { ContextualMixKind::Moment } else { ContextualMixKind::Seasonal },
            slug: slug.to_string(),
        });
    }
    let rolling = comment.strip_prefix("auto-managed by ").unwrap_or(&comment);
    let profile = rolling
        .strip_prefix("soulbeet discovery (")
        .or_else(|| rolling.strip_prefix("soulful discovery ("))?
        .strip_suffix(')')?;
    DiscoveryProfile::NAMES.iter().any(|name| name.eq_ignore_ascii_case(profile)).then(|| PlaylistMix {
        kind: ContextualMixKind::Rolling,
        slug: profile.to_string(),
    })
}

/// Navidrome does not tell whether a playlist is smart, so its comment does.
pub fn is_smart_comment(comment: &str) -> bool {
    let comment = comment.trim().to_ascii_lowercase();
    comment.contains("smart playlist") || comment.starts_with("smart:") || comment.contains("[smart]")
}

fn is_moment(slug: &str) -> bool {
    slug.starts_with("taste_island_")
        || slug.starts_with("decade_")
        || matches!(
            slug.replace('-', "_").as_str(),
            "drive"
                | "drive_mix"
                | "morning"
                | "morning_boost"
                | "focus"
                | "focus_flow"
                | "late_night"
                | "evening_unwind"
                | "friday_night"
                | "sunday_morning"
                | "dinner_groove"
                | "rainy_day"
                | "snow_day"
                | "storm_night"
                | "sunny_day"
                | "forgotten_gems"
                | "fresh_arrivals"
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mix(slug: &str, kind: ContextualMixKind, playlist: Option<&str>) -> ContextualMixSummary {
        serde_json::from_value(serde_json::json!({
            "slug": slug, "kind": kind, "i18n_key": "", "owned_pct": 100,
            "exclude_from_core_taste": false, "navidrome_playlist_id": playlist,
            "track_count": 1, "target_tracks": 1
        }))
        .unwrap()
    }

    fn found(id: &str, comment: Option<&str>, listed: &[ContextualMixSummary]) -> Option<(ContextualMixKind, String)> {
        playlist_mix(id, comment, false, listed).map(|mix| (mix.kind, mix.slug))
    }

    #[test]
    fn every_mark_of_a_release_is_read_and_nothing_else() {
        use ContextualMixKind::{Moment, Rolling, Seasonal};
        for (comment, kind, slug) in [
            ("soulbeet:contextual:winter_holiday", Seasonal, "winter_holiday"),
            ("Soulbeet:Contextual:Cozy_Winter ", Seasonal, "cozy_winter"),
            ("soulbeet:contextual:ctx_my-mix", Seasonal, "ctx_my-mix"),
            ("soulbeet:contextual:drive", Moment, "drive"),
            ("soulbeet:contextual:drive offline_priority", Moment, "drive"),
            ("soulbeet:contextual:taste_island_core_1", Moment, "taste_island_core_1"),
            ("soulbeet:contextual:taste_island_specialty_musical", Moment, "taste_island_specialty_musical"),
            ("soulbeet:contextual:decade_1990s", Moment, "decade_1990s"),
            ("soulbeet:contextual:forgotten_gems", Moment, "forgotten_gems"),
            ("Soulbeet discovery (Adventurous)", Rolling, "adventurous"),
            ("Auto-managed by Soulbeet discovery (Balanced)", Rolling, "balanced"),
            ("Auto-managed by Soulful discovery (Conservative)", Rolling, "conservative"),
        ] {
            let mark = mix_mark(comment).unwrap_or_else(|| panic!("{comment}"));
            assert_eq!((mark.kind, mark.slug.as_str()), (kind, slug), "{comment}");
        }
        for own in [
            "",
            "Soulbeet Discovery",
            "Soulbeet discovery (Balanced) is my favourite",
            "The best of Soulbeet discovery (Balanced)",
            "Soulbeet discovery (Rainy)",
            "soulbeet:contextual:",
            "soulbeet:contextual:drive is what this was",
            "Copied from soulbeet:contextual:drive",
            "seasonal: december",
            "moment: morning",
        ] {
            assert_eq!(mix_mark(own), None, "{own}");
        }
    }

    #[test]
    fn a_smart_playlist_says_so_in_its_comment() {
        for smart in ["Auto smart playlist", "smart: 4 stars", "Rotation [Smart]"] {
            assert!(is_smart_comment(smart), "{smart}");
        }
        for own in ["", "Favorite smart pop songs", "Soulbeet Discovery"] {
            assert!(!is_smart_comment(own), "{own}");
        }
    }

    #[test]
    fn the_id_decides_and_the_mark_only_for_a_mix_that_is_not_listed() {
        use ContextualMixKind::{Moment, Seasonal};
        let mark = Some("soulbeet:contextual:drive");
        let listed = [mix("drive", Moment, Some("nav-drive")), mix("focus", Moment, None)];
        let drive = Some((Moment, "drive".to_string()));

        assert_eq!(found("nav-drive", None, &listed), drive);
        assert_eq!(found("nav-drive", Some("For the car"), &listed), drive);
        assert_eq!(found("copy", mark, &listed), None);
        assert_eq!(found("copy", None, &listed), None);
        assert_eq!(found("copy", mark, &[]), drive);
        // Listed without a playlist: no playlist belongs to it, only the copy the app keeps.
        assert_eq!(found("old-focus", Some("soulbeet:contextual:focus"), &listed), None);
        assert_eq!(found("mix:focus", None, &listed), Some((Moment, "focus".to_string())));
        // Out of season, so not in the list.
        assert_eq!(
            found("nav-xmas", Some("soulbeet:contextual:winter_holiday"), &listed),
            Some((Seasonal, "winter_holiday".to_string()))
        );
        assert_eq!(found("", None, &[mix("drive", Moment, Some(""))]), None);
    }

    #[test]
    fn a_marked_playlist_of_another_listener_stays_a_mix() {
        let listed = [mix("drive", ContextualMixKind::Moment, Some("nav-drive"))];
        let mark = Some("soulbeet:contextual:drive");
        for (owner, listener, slug) in [
            (Some("Bob"), Some("alice"), Some("drive")),
            (Some(" Alice "), Some("alice"), None),
            (Some("bob"), None, None),
            (Some("bob"), Some(""), None),
            (Some(""), Some("alice"), None),
            (None, Some("alice"), None),
        ] {
            let of_another = is_of_another(owner, listener);
            assert_eq!(of_another, slug.is_some(), "{owner:?} {listener:?}");
            let found = playlist_mix("copy", mark, of_another, &listed).map(|mix| mix.slug);
            assert_eq!(found.as_deref(), slug, "{owner:?} {listener:?}");
        }
        assert_eq!(playlist_mix("theirs", Some("For the car"), true, &listed), None);
    }
}
