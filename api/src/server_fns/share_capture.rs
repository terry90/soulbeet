//! Server function for OS Share-Sheet / Web PWA share-target link resolution.

use dioxus::prelude::*;
use shared::playlist_import::ResolvedShareUrl;

#[cfg(feature = "server")]
use crate::{server_fns::failure_error, AuthSession};

/// Extracts and resolves a music link from free-form share text (Spotify, YouTube Music,
/// Deezer, ListenBrainz, or MusicBrainz), checking whether single tracks already exist in
/// the user's Navidrome library or returning an import preview for albums and playlists.
#[post("/api/share/resolve", auth: AuthSession)]
pub async fn resolve_share_url(raw_text: String) -> Result<ResolvedShareUrl, ServerFnError> {
    crate::core::playlists::import::resolve_share_text_for_user(
        &crate::core::index::ServerNavidrome,
        &auth.0,
        &raw_text,
    )
    .await
    .map_err(failure_error)
}
