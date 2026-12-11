use dioxus::prelude::*;
use shared::recommendation::ContextualMixDefinition;
use shared::vibe::{
    SaveVibeMixRequest, TrackSoundProfile, VibeCapabilities, VibePreviewRequest,
    VibePreviewResponse, YourSoundPortrait,
};

#[cfg(feature = "server")]
use crate::AuthSession;
#[cfg(feature = "server")]
use crate::server_fns::failure_error;

/// Returns Play a Mood capabilities, library style/decade facets, and curated 1-tap presets.
#[get("/api/vibe/capabilities", auth: AuthSession)]
pub async fn get_vibe_capabilities() -> Result<VibeCapabilities, ServerFnError> {
    crate::core::vibe::vibe_capabilities_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        &auth.0,
    )
    .await
    .map_err(failure_error)
}

/// Evaluates a Play a Mood filter in-memory and returns the exact match count + preview/playable tracks.
#[post("/api/vibe/preview", auth: AuthSession)]
pub async fn preview_vibe_mix(
    req: VibePreviewRequest,
) -> Result<VibePreviewResponse, ServerFnError> {
    crate::core::vibe::preview_vibe_mix_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        &auth.0,
        req,
        chrono::Utc::now(),
    )
    .await
    .map_err(failure_error)
}

/// Saves a Play a Mood filter as a personal Living Mix.
#[post("/api/vibe/save-mix", auth: AuthSession)]
pub async fn save_vibe_as_living_mix(
    req: SaveVibeMixRequest,
) -> Result<ContextualMixDefinition, ServerFnError> {
    crate::core::vibe::save_vibe_as_living_mix_in(&crate::db::DB, &auth.0, req)
        .await
        .map_err(failure_error)
}

/// Returns human-translated sound traits and playable similar library tracks for `song_id`.
#[get("/api/vibe/track-profile/{song_id}?limit", auth: AuthSession)]
pub async fn get_track_sound_profile(
    song_id: String,
    limit: Option<usize>,
) -> Result<TrackSoundProfile, ServerFnError> {
    crate::core::vibe::track_sound_profile_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        &auth.0,
        &song_id,
        limit,
    )
    .await
    .map_err(failure_error)
}

/// Returns the cached, library-first Your Sound listening portrait for the signed-in user.
#[get("/api/vibe/your-sound", auth: AuthSession)]
pub async fn get_your_sound_portrait() -> Result<YourSoundPortrait, ServerFnError> {
    crate::core::vibe::your_sound_portrait_in(
        &crate::db::DB,
        &crate::core::index::ServerNavidrome,
        &auth.0,
        chrono::Utc::now(),
    )
    .await
    .map_err(failure_error)
}
