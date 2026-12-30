//! The Deezer pages that MusicBrainz links to.

use soulbeet::local_catalog::schema::Kind;

/// `row` is that of an artist, an edition or a recording of the export, as `kind` says.
pub struct DeezerLink {
    pub kind: Kind,
    pub number: i64,
    pub row: u32,
}

/// What is at `https://www.deezer.com/[<language>/]{album,artist,track}/<number>`.
pub fn parse_url(url: &str) -> Option<(Kind, i64)> {
    let (_, rest) = url.split_once("://")?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    if host != "deezer.com" && !host.ends_with(".deezer.com") {
        return None;
    }
    let path = path.split(['?', '#']).next()?;
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let mut kind = parts.next()?;
    // "fr" or "pt-br"
    if kind.len() == 2 || kind.as_bytes().get(2) == Some(&b'-') {
        kind = parts.next()?;
    }
    let kind = match kind {
        "album" => Kind::Edition,
        "artist" => Kind::Artist,
        "track" => Kind::Recording,
        _ => return None,
    };
    let number = parts.next()?;
    let is_number = number.bytes().all(|b| b.is_ascii_digit());
    let number = number.parse().ok().filter(|n| is_number && *n > 0)?;
    parts.next().is_none().then_some((kind, number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_of_deezer_are_told_apart_in_every_spelling() {
        for (url, page) in [
            (
                "https://www.deezer.com/album/302127",
                (Kind::Edition, 302127),
            ),
            ("http://www.deezer.com/en/artist/27/", (Kind::Artist, 27)),
            (
                "https://deezer.com/pt-br/track/3135553?utm=x",
                (Kind::Recording, 3135553),
            ),
            (
                "https://WWW.deezer.com/track/3135553#t",
                (Kind::Recording, 3135553),
            ),
        ] {
            assert_eq!(parse_url(url), Some(page), "{url}");
        }
    }

    #[test]
    fn other_pages_are_no_deezer_number() {
        for url in [
            "https://www.deezer.com/playlist/27",
            "https://www.deezer.com/album/",
            "https://www.deezer.com/album/0",
            "https://www.deezer.com/album/+27",
            "https://www.deezer.com/album/27x",
            "https://www.deezer.com/artist/27/top_track",
            "https://notdeezer.com/album/27",
            "https://example.org/www.deezer.com/album/27",
            "https://www.deezer.com",
            "deezer:album:27",
        ] {
            assert_eq!(parse_url(url), None, "{url}");
        }
    }
}
