//! Ids kept from catalogs that Soulbeet no longer reads, such as those of saved jobs, old web
//! addresses and apps that were not updated.

use shared::catalog_key::canonical_mbid;
use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};
use soulbeet::catalog_track::{DeezerId, LinkedToDeezer};
use soulbeet::known_facts::KnownFacts;
use soulbeet::MetadataError;

use super::catalog_readers::Readers;
use super::metadata::provider_failure;

/// The MBID of the release `id`. An old id counts only as the one release that it links to and
/// that agrees with everything `known` of it.
pub(super) async fn release_mbid(
    readers: &Readers,
    id: &str,
    known: KnownFacts<'_>,
) -> Result<String, Failure> {
    if let Some(mbid) = canonical_mbid(id) {
        return Ok(mbid);
    }
    let Some(old @ DeezerId::Album(_)) = DeezerId::parse(id) else {
        return Err(gone(known.title));
    };
    let LinkedToDeezer::Albums(mut albums) = linked(readers, old).await? else {
        return Err(gone(known.title));
    };
    albums.retain(|album| known.fit_album(album));
    let [album] = albums.as_slice() else {
        return Err(gone(known.title));
    };
    Ok(album.id.clone())
}

/// The MBID of the artist that the old id `id` links to, when `known` agrees with only one.
pub(super) async fn artist_mbid(
    readers: &Readers,
    id: DeezerId,
    known: KnownFacts<'_>,
) -> Result<String, Failure> {
    let LinkedToDeezer::Artists(mut artists) = linked(readers, id).await? else {
        return Err(gone(known.artist));
    };
    artists.retain(|artist| known.fit_artist(artist));
    let [artist] = artists.as_slice() else {
        return Err(gone(known.artist));
    };
    Ok(artist.id.clone())
}

/// What `id` links to, a list without rows of its kind when that is nothing.
pub(super) async fn linked(readers: &Readers, id: DeezerId) -> Result<LinkedToDeezer, Failure> {
    let found = readers
        .ask(
            |reader| reader.linked_to_deezer(id),
            |found| match found {
                LinkedToDeezer::Albums(rows) => !rows.is_empty(),
                LinkedToDeezer::Artists(rows) => !rows.is_empty(),
                LinkedToDeezer::Tracks(rows) => !rows.is_empty(),
            },
        )
        .await;
    match found {
        Err(MetadataError::NotFound { .. }) => Ok(match id {
            DeezerId::Album(_) => LinkedToDeezer::Albums(Vec::new()),
            DeezerId::Artist(_) => LinkedToDeezer::Artists(Vec::new()),
            DeezerId::Track(_) => LinkedToDeezer::Tracks(Vec::new()),
        }),
        found => found.map_err(|e| provider_failure(&e)),
    }
}

/// The id leads nowhere, and only the name is left to look for.
pub(super) fn gone(name: Option<&str>) -> Failure {
    let message = match name {
        Some(name) => format!("'{name}' can no longer be opened. Search for it by name."),
        None => "This can no longer be opened. Search for it by name.".to_string(),
    };
    Failure::new(
        FailureCode::MetadataNotFound,
        Stage::Metadata,
        RetryAdvice::OtherQuery,
        message,
    )
}
