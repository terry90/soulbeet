//! What of an artist is in the catalog, to ask MusicBrainz for the rest.

use super::reader::{unavailable, LocalCatalog};
use super::rows::mbid_text;
use super::schema::{CodeOf, Kind, STATUS_OFFICIAL};
use crate::MetadataError;

impl LocalCatalog {
    /// The release groups of the official albums, EPs and singles of the artist. None when the
    /// artist is not here or has more than `at_most`.
    pub async fn known_albums(
        &self,
        artist: &str,
        at_most: usize,
    ) -> Result<Option<Vec<String>>, MetadataError> {
        self.read_known(artist, at_most).await.map_err(unavailable)
    }

    async fn read_known(&self, artist: &str, at_most: usize) -> sqlx::Result<Option<Vec<String>>> {
        let mut lookup = self.lookup().await?;
        let own = lookup.files.ids_of(Kind::Artist, artist).await?;
        if own.is_empty() {
            return Ok(None);
        }
        let sql = "SELECT a.mbid FROM artist_album o JOIN album a ON a.id = o.album
                     JOIN edition e ON e.id = a.main_edition
                    WHERE o.artist = ? AND ifnull(e.status, ?2) = ?2
                      AND a.kind IN (SELECT id FROM code WHERE of = ?3
                                      AND name IN ('Album', 'EP', 'Single')) LIMIT ?4";
        let mut known = Vec::new();
        for artist in own {
            let rows = sqlx::query_scalar::<_, Vec<u8>>(sql).bind(artist.row);
            let rows = rows.bind(STATUS_OFFICIAL).bind(CodeOf::AlbumKind as i64);
            let rows = rows.bind(at_most as i64 + 1);
            known.extend(rows.fetch_all(lookup.files.of(artist.file)).await?);
        }
        let known = Some(known).filter(|known| known.len() <= at_most);
        Ok(known.map(|known| known.iter().map(|mbid| mbid_text(mbid)).collect()))
    }

    /// Whether one of these releases is here, also under an MBID that it had before.
    pub async fn has_any_release(&self, releases: &[String]) -> Result<bool, MetadataError> {
        let look = async {
            let mut lookup = self.lookup().await?;
            for release in releases {
                let found = lookup.files.ids_of(Kind::Edition, release).await?;
                if !found.is_empty() {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        look.await.map_err(unavailable)
    }
}
