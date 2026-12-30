//! The one address of a release's cover on the Soulbeet server.

use crate::catalog_key::canonical_mbid;

/// What every address starts with, before the release.
pub const CATALOG_COVER_PREFIX: &str = "/api/catalog/cover/";

/// The front cover of `release`, else of its `release_group`. None for anything that is not a
/// release MBID.
pub fn catalog_cover_path(release: &str, release_group: Option<&str>) -> Option<String> {
    let release = canonical_mbid(release)?;
    let group = release_group.and_then(canonical_mbid);
    let group = group
        .map(|group| format!("?group={group}"))
        .unwrap_or_default();
    Some(format!("{CATALOG_COVER_PREFIX}{release}{group}"))
}

/// The release and group of an address [`catalog_cover_path`] made.
pub fn catalog_cover_of(address: &str) -> Option<(&str, Option<&str>)> {
    let rest = address.strip_prefix(CATALOG_COVER_PREFIX)?;
    let (release, group) = match rest.split_once("?group=") {
        Some((release, group)) => (release, Some(group)),
        None => (rest, None),
    };
    let is_mbid = |id: &str| canonical_mbid(id).as_deref() == Some(id);
    (is_mbid(release) && group.is_none_or(is_mbid)).then_some((release, group))
}

#[cfg(test)]
mod tests {
    use super::*;

    const RELEASE: &str = "49cb7f86-ab04-4108-a527-3b73e2961584";
    const GROUP: &str = "1b022e01-4da6-387b-8658-8678046e4cef";

    #[test]
    fn every_spelling_of_a_release_has_one_address() {
        let plain = format!("/api/catalog/cover/{RELEASE}");
        let grouped = format!("{plain}?group={GROUP}");
        assert_eq!(catalog_cover_path(RELEASE, None), Some(plain.clone()));
        assert_eq!(
            catalog_cover_path(&RELEASE.to_uppercase(), Some(&format!(" {GROUP}"))),
            Some(grouped.clone())
        );
        assert_eq!(catalog_cover_path(RELEASE, Some("not one")), Some(plain));
    }

    #[test]
    fn nothing_but_a_release_has_an_address() {
        for id in [
            "",
            "12",
            "deezer:album:3",
            "../../etc/passwd",
            GROUP.get(1..).unwrap(),
        ] {
            assert_eq!(catalog_cover_path(id, Some(GROUP)), None, "{id:?}");
        }
    }

    #[test]
    fn an_address_reads_back_as_what_it_was_made_of() {
        for (release, group) in [(RELEASE, None), (RELEASE, Some(GROUP))] {
            let path = catalog_cover_path(release, group).unwrap();
            assert_eq!(catalog_cover_of(&path), Some((release, group)));
        }
        for path in [
            "/api/catalog/cover/",
            "/api/catalog/cover/12",
            "/api/cover-art/al-1",
            &format!("/api/catalog/cover/{RELEASE}/more"),
        ] {
            assert_eq!(catalog_cover_of(path), None, "{path}");
        }
    }
}
