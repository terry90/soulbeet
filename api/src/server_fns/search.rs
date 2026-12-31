use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use shared::{
    download::{DownloadQuery, SearchResult as DownloadSearchResult},
    metadata::{
        AlbumEdition, AlbumWithTracks, ArtistCatalog, CatalogAlbumDetail, CatalogProvider,
        Discography, SearchResult, UnifiedCatalogSearch,
    },
};

#[cfg(feature = "server")]
use crate::core::metadata::{self, SearchKind};
#[cfg(feature = "server")]
use crate::core::sources;
#[cfg(feature = "server")]
use crate::{hang_up::OptionalClient, server_fns::failure_error, AuthSession};
#[cfg(feature = "server")]
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
#[cfg(feature = "server")]
use soulbeet::known_facts::KnownFacts;
#[cfg(feature = "server")]
use soulbeet::musicbrainz::ArtistAlbums;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchQuery {
    pub artist: Option<String>,
    pub query: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnifiedSearchQuery {
    pub query: String,
    #[serde(default)]
    pub provider: Option<CatalogProvider>,
    #[serde(default)]
    pub limit: Option<usize>,
    /// The `stage` the asker already shows, 0 for none, to be answered as soon as there is more.
    /// Without it the answer comes once, when it is complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u32>,
}

/// An artist-only search: the artist's name, and the MBID of the one of that
/// name to list when it is not the first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiscographyQuery {
    pub artist: String,
    pub mbid: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtistCatalogQuery {
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// As in `UnifiedSearchQuery`, but without it the first stage comes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumQuery {
    pub id: String,
    /// What the asker knows of the album, to check an id of another catalog against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[cfg(feature = "server")]
impl AlbumQuery {
    fn known(&self) -> KnownFacts<'_> {
        KnownFacts::named(self.artist.as_deref(), self.title.as_deref())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AlbumEditionsQuery {
    /// MusicBrainz release MBID or release-group MBID, when available.
    #[serde(default)]
    pub id: Option<String>,
    /// Optional artist name fallback (for Deezer or local Navidrome albums without an MBID).
    #[serde(default)]
    pub artist: Option<String>,
    /// Optional album title fallback (for Deezer or local Navidrome albums without an MBID).
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PollQuery {
    pub search_id: String,
}

#[post("/api/metadata/search/unified", _: AuthSession, client: OptionalClient)]
pub async fn search_unified(
    input: UnifiedSearchQuery,
) -> Result<UnifiedCatalogSearch, ServerFnError> {
    let answer = metadata::search_unified(
        &input.query,
        input.provider,
        input.limit.unwrap_or(metadata::UNIFIED_SEARCH_LIMIT),
        input.seen,
    );
    match client.wait_for(answer).await {
        Some(found) => found.map_err(failure_error),
        None => Err(ServerFnError::new("The client hung up.")),
    }
}

#[post("/api/metadata/album/detail", _: AuthSession)]
pub async fn find_catalog_album(input: AlbumQuery) -> Result<CatalogAlbumDetail, ServerFnError> {
    metadata::album_detail(&input.id, input.known())
        .await
        .map_err(failure_error)
}

#[post("/api/metadata/artist", _: AuthSession)]
pub async fn find_catalog_artist(
    input: ArtistCatalogQuery,
) -> Result<Option<ArtistCatalog>, ServerFnError> {
    metadata::artist_catalog(&input.id, input.name.as_deref(), input.seen)
        .await
        .map_err(failure_error)
}

#[post("/api/metadata/search/album", _: AuthSession)]
pub async fn search_album(input: SearchQuery) -> Result<Vec<SearchResult>, ServerFnError> {
    metadata::search(
        SearchKind::Albums,
        input.artist.as_deref(),
        &input.query,
        metadata::SEARCH_LIMIT,
    )
    .await
    .map_err(failure_error)
}

#[post("/api/metadata/search/track", _: AuthSession)]
pub async fn search_track(input: SearchQuery) -> Result<Vec<SearchResult>, ServerFnError> {
    metadata::search(
        SearchKind::Tracks,
        input.artist.as_deref(),
        &input.query,
        metadata::SEARCH_LIMIT,
    )
    .await
    .map_err(failure_error)
}

/// The page's answer to an artist-only search: None when no artist carries
/// the name. A picked artist MusicBrainz no longer finds under the name is
/// refused, so the page says so instead of listing another.
#[cfg(feature = "server")]
fn discography_answer(found: ArtistAlbums) -> Result<Option<Discography>, Failure> {
    match found {
        ArtistAlbums::NoArtist => Ok(None),
        ArtistAlbums::Found(discography) => Ok(Some(discography)),
        ArtistAlbums::NotAmong(_) => Err(Failure::new(
            FailureCode::InvalidInput,
            Stage::Input,
            RetryAdvice::NotRetryable,
            "MusicBrainz no longer finds the artist picked under this name. Search again to pick one.",
        )),
    }
}

#[post("/api/metadata/discography", _: AuthSession)]
pub async fn artist_discography(
    input: DiscographyQuery,
) -> Result<Option<Discography>, ServerFnError> {
    metadata::discography(
        &input.artist,
        input.mbid.as_deref(),
        metadata::DISCOGRAPHY_LIMIT,
    )
    .await
    .and_then(discography_answer)
    .map_err(failure_error)
}

#[post("/api/metadata/album", _: AuthSession)]
pub async fn find_album(input: AlbumQuery) -> Result<AlbumWithTracks, ServerFnError> {
    metadata::album(&input.id, input.known())
        .await
        .map_err(failure_error)
}

#[post("/api/metadata/editions", _: AuthSession)]
pub async fn find_album_editions(
    input: AlbumEditionsQuery,
) -> Result<Vec<AlbumEdition>, ServerFnError> {
    metadata::editions(
        input.id.as_deref(),
        input.artist.as_deref(),
        input.title.as_deref(),
    )
    .await
    .map_err(failure_error)
}

#[post("/api/download/search/start", auth: AuthSession)]
pub async fn start_download_search(data: DownloadQuery) -> Result<String, ServerFnError> {
    sources::start(&auth.0, data).await.map_err(failure_error)
}

#[post("/api/download/search/poll", auth: AuthSession)]
pub async fn poll_download_search(input: PollQuery) -> Result<DownloadSearchResult, ServerFnError> {
    sources::poll(&auth.0, &input.search_id)
        .await
        .map_err(failure_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tab opened before the upgrade still sends `provider`.
    #[test]
    fn a_request_from_a_tab_opened_before_the_upgrade_still_reads() {
        let q: SearchQuery = serde_json::from_value(
            serde_json::json!({"artist": null, "query": "Winter Songs", "provider": "lastfm"}),
        )
        .unwrap();
        assert_eq!(
            q,
            SearchQuery {
                artist: None,
                query: "Winter Songs".into()
            }
        );
        let a: AlbumQuery = serde_json::from_value(
            serde_json::json!({"id": "8c1e2b5d-0f3a-4e6b-9d7c-2a1b3c4d5e6f", "provider": "lastfm"}),
        )
        .unwrap();
        assert_eq!(
            a,
            AlbumQuery {
                id: "8c1e2b5d-0f3a-4e6b-9d7c-2a1b3c4d5e6f".into(),
                artist: None,
                title: None,
            }
        );
    }

    #[test]
    fn unified_search_and_artist_catalog_queries_deserialize_with_defaults() {
        let minimal: UnifiedSearchQuery =
            serde_json::from_value(serde_json::json!({"query": "daft punk"})).unwrap();
        assert_eq!(
            minimal,
            UnifiedSearchQuery {
                query: "daft punk".into(),
                provider: None,
                limit: None,
                seen: None,
            }
        );

        let full: UnifiedSearchQuery = serde_json::from_value(serde_json::json!({
            "query": "daft punk",
            "provider": "musicbrainz",
            "limit": 12
        }))
        .unwrap();
        assert_eq!(
            full,
            UnifiedSearchQuery {
                query: "daft punk".into(),
                provider: Some(CatalogProvider::Musicbrainz),
                limit: Some(12),
                seen: None,
            }
        );

        let artist_id_only: ArtistCatalogQuery =
            serde_json::from_value(serde_json::json!({"id": "deezer:artist:27"})).unwrap();
        assert_eq!(
            artist_id_only,
            ArtistCatalogQuery {
                id: "deezer:artist:27".into(),
                name: None,
                seen: None,
            }
        );

        let artist_with_name: ArtistCatalogQuery = serde_json::from_value(serde_json::json!({
            "id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
            "name": "Nirvana"
        }))
        .unwrap();
        assert_eq!(
            artist_with_name,
            ArtistCatalogQuery {
                id: "5b11f4ce-a62d-471e-81fc-a69a8278c7da".into(),
                name: Some("Nirvana".into()),
                seen: None,
            }
        );
    }

    #[cfg(feature = "server")]
    #[test]
    fn a_picked_artist_no_longer_found_is_refused() {
        use shared::metadata::ArtistSummary;
        assert_eq!(discography_answer(ArtistAlbums::NoArtist), Ok(None));
        let nirvana = ArtistSummary {
            mbid: "5b11f4ce-a62d-471e-81fc-a69a8278c7da".into(),
            name: "Nirvana".into(),
            disambiguation: None,
        };
        let found = Discography {
            artist: nirvana.clone(),
            others: vec![],
            albums: vec![],
            albums_complete: true,
            singles_complete: true,
        };
        assert_eq!(
            discography_answer(ArtistAlbums::Found(found.clone())),
            Ok(Some(found))
        );
        let refused = discography_answer(ArtistAlbums::NotAmong(vec![nirvana])).unwrap_err();
        assert_eq!(
            (refused.code, refused.message.as_str()),
            (
                FailureCode::InvalidInput,
                "MusicBrainz no longer finds the artist picked under this name. Search again to pick one."
            )
        );
    }

    #[test]
    fn metadata_editions_query_deserializes_with_optional_fields() {
        let by_id: AlbumEditionsQuery = serde_json::from_value(serde_json::json!({
            "id": "11111111-2222-4333-8444-555555555555"
        }))
        .unwrap();
        assert_eq!(
            by_id,
            AlbumEditionsQuery {
                id: Some("11111111-2222-4333-8444-555555555555".into()),
                artist: None,
                title: None,
            }
        );

        let by_name: AlbumEditionsQuery = serde_json::from_value(serde_json::json!({
            "artist": "The Beatles",
            "title": "Abbey Road"
        }))
        .unwrap();
        assert_eq!(
            by_name,
            AlbumEditionsQuery {
                id: None,
                artist: Some("The Beatles".into()),
                title: Some("Abbey Road".into()),
            }
        );
    }
}
