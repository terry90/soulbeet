use dioxus::prelude::*;
use shared::endless::{
    EndlessRequest, EndlessResponse, SonicControlAction, SonicIndexStatus, SonicNeighborsResponse,
};

#[cfg(feature = "server")]
use crate::server_fns::failure_error;
#[cfg(feature = "server")]
use crate::{AdminSession, AuthSession};

/// Returns the next batch of Endless continuation tracks for the authenticated user.
#[post("/api/endless/next", auth: AuthSession)]
pub async fn endless_next(req: EndlessRequest) -> Result<EndlessResponse, ServerFnError> {
    crate::core::endless::next_tracks(&auth.0, req)
        .await
        .map_err(failure_error)
}

/// Exports the precomputed top-K sonic nearest-neighbor graph for offline/client Endless,
/// strictly scoped to songs accessible by the authenticated user.
#[get("/api/client/sonic-neighbors?since_version", auth: AuthSession)]
pub async fn get_sonic_neighbors(
    since_version: Option<u64>,
) -> Result<SonicNeighborsResponse, ServerFnError> {
    if !crate::core::sonic::SONIC.has_embeddings() {
        return Ok(SonicNeighborsResponse {
            version: 0,
            available: false,
            entries: Vec::new(),
        });
    }
    let (allowed_song_ids, id3_bpms) =
        crate::core::endless::allowed_songs_and_bpms_for_user(&auth.0)
            .await
            .map_err(failure_error)?;
    Ok(crate::core::sonic::SONIC
        .export_neighbors_for_user(
            &auth.0.user_id,
            &allowed_song_ids,
            &id3_bpms,
            since_version,
        )
        .await)
}

/// Returns the live status of the background sonic audio indexer.
/// Non-admin users receive redacted status (`last_error: None`).
#[get("/api/system/sonic", auth: AuthSession)]
pub async fn get_sonic_status() -> Result<SonicIndexStatus, ServerFnError> {
    let mut status = crate::core::sonic::SONIC.status();
    if !auth.0.role.is_admin() {
        status.last_error = None;
    }
    Ok(status)
}

/// Admin control endpoint to pause, resume, rescan, or adjust worker count of the sonic indexer.
#[post("/api/system/sonic/control", _: AdminSession)]
pub async fn control_sonic_indexer(
    action: SonicControlAction,
) -> Result<SonicIndexStatus, ServerFnError> {
    crate::core::sonic::SONIC
        .control_in(&crate::db::DB, action)
        .await
        .map_err(failure_error)
}
