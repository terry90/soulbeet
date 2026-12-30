//! What of an artist is in the catalog, to ask MusicBrainz for the rest.

use super::reader::{unavailable, LocalCatalog};
use super::rows::{id_of, mbid_text};
use super::schema::{CodeOf, Kind, STATUS_OFFICIAL};
use crate::MetadataError;

impl LocalCatalog {
    /// The release groups of the official albums, EPs and singles of the artist. None when the
    /// artist is not here.
    pub async fn known_albums(&self, artist: &str) -> Result<Option<Vec<String>>, MetadataError> {
        self.read_known(artist).await.map_err(unavailable)
    }

    async fn read_known(&self, artist: &str) -> sqlx::Result<Option<Vec<String>>> {
        let mut lookup = self.lookup().await?;
        let db = &mut *lookup.db;
        let Some(artist) = id_of(db, Kind::Artist, artist).await? else {
            return Ok(None);
        };
        let sql = "SELECT a.mbid FROM artist_album o JOIN album a ON a.id = o.album
                     JOIN edition e ON e.id = a.main_edition
                    WHERE o.artist = ? AND ifnull(e.status, ?2) = ?2
                      AND a.kind IN (SELECT id FROM code WHERE of = ?3
                                      AND name IN ('Album', 'EP', 'Single'))";
        let rows = sqlx::query_scalar::<_, Vec<u8>>(sql).bind(artist);
        let rows = rows.bind(STATUS_OFFICIAL).bind(CodeOf::AlbumKind as i64);
        let known = rows.fetch_all(db).await?;
        Ok(Some(known.iter().map(|mbid| mbid_text(mbid)).collect()))
    }

    /// Whether one of these releases is here, also under an MBID that it had before.
    pub async fn has_any_release(&self, releases: &[String]) -> Result<bool, MetadataError> {
        let look = async {
            let mut lookup = self.lookup().await?;
            for release in releases {
                if id_of(&mut lookup.db, Kind::Edition, release)
                    .await?
                    .is_some()
                {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        look.await.map_err(unavailable)
    }
}
