//! Desktop HTTP client calls for Play a Mood, Living Mixes Studio, Your Sound,
//! and Track Sound Profile, plus 100% offline fallback via `client-core`'s local
//! `track_sonic_meta` and `track_sonic_neighbors` SQLite tables.

use std::collections::{HashMap, HashSet};

use client_core::models::SoulbeetAuth;
use client_core::SoulbeetCore;
use serde::de::DeserializeOwned;
use shared::endless::QueueItemOrigin;
use shared::recommendation::{
    ContextualMixDefinition, ContextualMixPlaylist, ContextualMixTrack, SetMixEnabledRequest,
    UpsertContextualMixRequest,
};
use shared::vibe::{
    AudioAnalysisTier, SaveVibeMixRequest, SimilarLibraryTrack, TrackSoundProfile,
    VibeCapabilities, VibePreviewRequest, VibePreviewResponse, YourSoundPortrait,
};
use tracing::warn;
use ui::{percent_encode_param, NoAnswer, NotSaved, PlayerTrack};

use crate::desktop_state::desktop_cover_art_url;

fn apply_auth(
    req: reqwest::RequestBuilder,
    auth: Option<&SoulbeetAuth>,
) -> reqwest::RequestBuilder {
    if let Some(a) = auth {
        let (k, v) = a.header_name_and_value();
        req.header(k, v)
    } else {
        req
    }
}

fn friendly_http_error(status: u16, body: &str) -> String {
    let trimmed = body.trim();
    if trimmed.is_empty() || trimmed.starts_with('<') {
        return format!("Server request failed (HTTP {status})");
    }
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        for key in ["message", "error", "detail"] {
            if let Some(msg) = val.get(key).and_then(|v| v.as_str()) {
                let clean = msg.trim();
                if !clean.is_empty() {
                    return clean.to_string();
                }
            }
        }
    }
    let end = trimmed.floor_char_boundary(180);
    if end < trimmed.len() {
        format!("{}...", &trimmed[..end])
    } else {
        trimmed.to_string()
    }
}

/// How the server describes its own failure, in the body of a refusal.
fn failure_details(body: &str) -> Option<serde_json::Value> {
    let mut answer: serde_json::Value = serde_json::from_str(body).ok()?;
    Some(answer.pointer_mut("/data/ServerError/details")?.take())
}

/// For the log: the status and the server's code, without the text around them.
fn log_refusal(what: &str, status: reqwest::StatusCode, details: Option<&serde_json::Value>) {
    let code = details.and_then(|details| details.get("code")?.as_str()).unwrap_or("no code");
    warn!("{what}: HTTP {status}, {code}");
}

/// Sends a request about a mood. What went wrong is for the log, the listener gets own words.
async fn ask_about_mood<T: DeserializeOwned>(
    what: &str,
    request: reqwest::RequestBuilder,
) -> Result<T, NoAnswer> {
    let answer = request.send().await.map_err(|error| {
        warn!("{what}: no answer: {}", error.without_url());
        NoAnswer::Failed
    })?;
    let status = answer.status();
    if !status.is_success() {
        let details = failure_details(&answer.text().await.unwrap_or_default());
        log_refusal(what, status, details.as_ref());
        return Err(match status {
            reqwest::StatusCode::UNAUTHORIZED => NoAnswer::SignedOut,
            _ => NoAnswer::Failed,
        });
    }
    answer.json().await.map_err(|error| {
        warn!("{what}: unreadable answer: {}", error.without_url());
        NoAnswer::Failed
    })
}

pub async fn fetch_vibe_capabilities(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<VibeCapabilities, NoAnswer> {
    let url = format!("{}/api/vibe/capabilities", base.trim_end_matches('/'));
    ask_about_mood("The lists of Play a Mood", apply_auth(client.get(&url), auth)).await
}

pub async fn fetch_vibe_preview(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    req: &VibePreviewRequest,
) -> Result<VibePreviewResponse, NoAnswer> {
    let url = format!("{}/api/vibe/preview", base.trim_end_matches('/'));
    let request = client.post(&url).json(&serde_json::json!({ "req": req }));
    ask_about_mood("The songs of a mood", apply_auth(request, auth)).await
}

pub async fn save_vibe_as_living_mix(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    req: &SaveVibeMixRequest,
) -> Result<ContextualMixDefinition, NotSaved> {
    let what = "Saving a Living Mix";
    let url = format!("{}/api/vibe/save-mix", base.trim_end_matches('/'));
    let resp = apply_auth(client.post(&url).json(&serde_json::json!({ "req": req })), auth)
        .send()
        .await
        .map_err(|error| {
            warn!("{what}: no answer: {}", error.without_url());
            NotSaved::Failed
        })?;
    let status = resp.status();
    if !status.is_success() {
        let details = failure_details(&resp.text().await.unwrap_or_default());
        log_refusal(what, status, details.as_ref());
        return Err(NotSaved::from_details(details.as_ref()));
    }
    resp.json::<ContextualMixDefinition>().await.map_err(|error| {
        warn!("{what}: unreadable answer: {}", error.without_url());
        NotSaved::Failed
    })
}

pub async fn fetch_track_sound_profile(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    song_id: &str,
    limit: usize,
) -> Result<TrackSoundProfile, String> {
    let encoded = percent_encode_param(song_id);
    let url = format!(
        "{}/api/vibe/track-profile/{encoded}?limit={limit}",
        base.trim_end_matches('/')
    );
    let resp = apply_auth(client.get(&url), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<TrackSoundProfile>()
        .await
        .map_err(|e| format!("Could not read track sound profile: {e}"))
}

pub async fn fetch_your_sound_portrait(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<YourSoundPortrait, String> {
    let url = format!("{}/api/vibe/your-sound", base.trim_end_matches('/'));
    let resp = apply_auth(client.get(&url), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<YourSoundPortrait>()
        .await
        .map_err(|e| format!("Could not read Your Sound portrait: {e}"))
}

pub async fn fetch_mix_definitions(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
) -> Result<Vec<ContextualMixDefinition>, String> {
    let url = format!("{}/api/discovery/mix-definitions", base.trim_end_matches('/'));
    let resp = apply_auth(client.get(&url), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<Vec<ContextualMixDefinition>>()
        .await
        .map_err(|e| format!("Could not read Living Mixes: {e}"))
}

pub async fn upsert_mix_definition(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    req: &UpsertContextualMixRequest,
) -> Result<ContextualMixDefinition, String> {
    let url = format!("{}/api/discovery/mix-definitions", base.trim_end_matches('/'));
    let resp = apply_auth(client.post(&url).json(&serde_json::json!({ "req": req })), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<ContextualMixDefinition>()
        .await
        .map_err(|e| format!("Could not read saved Living Mix: {e}"))
}

pub async fn delete_mix_definition(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    slug: &str,
) -> Result<(), String> {
    let url = format!(
        "{}/api/discovery/mix-definitions/delete",
        base.trim_end_matches('/')
    );
    let resp = apply_auth(
        client.post(&url).json(&serde_json::json!({ "slug": slug })),
        auth,
    )
    .send()
    .await
    .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    Ok(())
}

pub async fn set_mix_enabled(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    req: &SetMixEnabledRequest,
) -> Result<ContextualMixDefinition, String> {
    let url = format!(
        "{}/api/discovery/mix-definitions/enabled",
        base.trim_end_matches('/')
    );
    let resp = apply_auth(client.post(&url).json(&serde_json::json!({ "req": req })), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<ContextualMixDefinition>()
        .await
        .map_err(|e| format!("Could not update Living Mix: {e}"))
}

pub async fn fetch_contextual_mix_playlist(
    client: &reqwest::Client,
    base: &str,
    auth: Option<&SoulbeetAuth>,
    slug: &str,
) -> Result<ContextualMixPlaylist, String> {
    let encoded = percent_encode_param(slug);
    let url = format!(
        "{}/api/discovery/contextual-mixes/playlist?slug={encoded}&sync=false",
        base.trim_end_matches('/')
    );
    let resp = apply_auth(client.get(&url), auth)
        .send()
        .await
        .map_err(|e| format!("Could not reach Soulbeet server: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(friendly_http_error(status.as_u16(), &body));
    }
    resp.json::<ContextualMixPlaylist>()
        .await
        .map_err(|e| format!("Could not load mix playlist: {e}"))
}

/// Converts a server `ContextualMixTrack` into a Desktop `PlayerTrack`.
pub fn contextual_track_to_desktop_player_track(
    t: &ContextualMixTrack,
    cached_ids: &HashSet<String>,
) -> PlayerTrack {
    PlayerTrack {
        id: t.song_id.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        cover_art_url: desktop_cover_art_url(Some(t.song_id.as_str())),
        cover_art_id: Some(t.song_id.clone()),
        duration_secs: t.duration_s,
        is_discovery: !t.owned && t.discovery_track_id.is_some(),
        is_seasonal: t.seasonal,
        discovery_track_id: t.discovery_track_id.clone(),
        starred: t.starred,
        rating: t.rating.unwrap_or(0).min(5),
        suffix: t.suffix.clone(),
        content_type: t.content_type.clone(),
        is_offline_cached: cached_ids.contains(&t.song_id),
        origin: QueueItemOrigin::Manual,
        ..Default::default()
    }
}

/// Converts a `SimilarLibraryTrack` into a Desktop `PlayerTrack`.
pub fn similar_track_to_desktop_player_track(
    t: &SimilarLibraryTrack,
    cached_ids: &HashSet<String>,
) -> PlayerTrack {
    let cover_id = t
        .cover_art_id
        .clone()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| t.song_id.clone());
    PlayerTrack {
        id: t.song_id.clone(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album: t.album.clone(),
        cover_art_url: desktop_cover_art_url(Some(cover_id.as_str())),
        cover_art_id: Some(cover_id),
        duration_secs: t.duration_s,
        starred: t.starred,
        rating: t.rating.unwrap_or(0).min(5),
        suffix: t.suffix.clone(),
        content_type: t.content_type.clone(),
        is_offline_cached: cached_ids.contains(&t.song_id),
        reason_label: Some(t.match_reason.clone()),
        origin: QueueItemOrigin::Manual,
        ..Default::default()
    }
}

fn camelot_to_musical_key(code: &str) -> Option<String> {
    let key = match code.trim().to_ascii_uppercase().as_str() {
        "1A" => "Ab minor",
        "2A" => "Eb minor",
        "3A" => "Bb minor",
        "4A" => "F minor",
        "5A" => "C minor",
        "6A" => "G minor",
        "7A" => "D minor",
        "8A" => "A minor",
        "9A" => "E minor",
        "10A" => "B minor",
        "11A" => "F# minor",
        "12A" => "C# minor",
        "1B" => "B major",
        "2B" => "F# major",
        "3B" => "Db major",
        "4B" => "Ab major",
        "5B" => "Eb major",
        "6B" => "Bb major",
        "7B" => "F major",
        "8B" => "C major",
        "9B" => "G major",
        "10B" => "D major",
        "11B" => "A major",
        "12B" => "E major",
        _ => return None,
    };
    Some(key.to_string())
}

fn energy_level_and_label(energy: f32) -> (u8, String) {
    let clamped = energy.clamp(0.0, 1.0);
    if clamped < 0.22 {
        (1, "Quiet".to_string())
    } else if clamped < 0.42 {
        (2, "Mellow".to_string())
    } else if clamped < 0.62 {
        (3, "Warm".to_string())
    } else if clamped < 0.80 {
        (4, "Lively".to_string())
    } else {
        (5, "Electric".to_string())
    }
}

fn similarity_match_label(sim: f32) -> String {
    if sim >= 0.88 {
        "Very close match".to_string()
    } else if sim >= 0.78 {
        "Close match".to_string()
    } else {
        "Similar feel".to_string()
    }
}

/// Builds a 100% offline `TrackSoundProfile` from `client-core`'s synced local SQLite
/// `track_sonic_meta` and `track_sonic_neighbors` tables, respecting `offline_only`.
pub async fn build_offline_track_sound_profile(
    core: &SoulbeetCore,
    song_id: &str,
    limit: usize,
    offline_only: bool,
) -> Result<TrackSoundProfile, String> {
    let clean_id = song_id.trim().to_string();
    if clean_id.is_empty() {
        return Err("No song selected.".to_string());
    }

    let lookup = vec![clean_id.clone()];
    let meta_map = client_core::db::get_sonic_meta_for_songs(core.pool(), &lookup)
        .await
        .unwrap_or_default();
    let neighbors_map = client_core::db::get_sonic_neighbors_for_songs(core.pool(), &lookup)
        .await
        .unwrap_or_default();

    let seed_meta = meta_map.get(&clean_id).cloned();
    let local_track = core.get_track(&clean_id).await.ok().flatten();

    let (energy_level, energy_label) = seed_meta
        .as_ref()
        .and_then(|(_, _, e)| *e)
        .filter(|e| e.is_finite())
        .map(energy_level_and_label)
        .map(|(lvl, lbl)| (Some(lvl), Some(lbl)))
        .unwrap_or((None, None));

    let pace_bpm = seed_meta
        .as_ref()
        .and_then(|(b, _, _)| *b)
        .and_then(shared::bpm::bpm_to_pace_u16);
    let pace_label = pace_bpm.map(|b| shared::bpm::tempo_label(b).to_string());

    let musical_key = seed_meta
        .as_ref()
        .and_then(|(_, k, _)| k.as_deref())
        .and_then(camelot_to_musical_key);

    let styles: Vec<String> = local_track
        .as_ref()
        .and_then(|t| t.genre.as_deref())
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(|g| vec![g.to_string()])
        .unwrap_or_default();

    let raw_neighbors = neighbors_map.get(&clean_id).cloned().unwrap_or_default();
    let neighbor_ids: Vec<String> = raw_neighbors
        .iter()
        .map(|(id, _)| id.clone())
        .collect();

    let tracks_by_id: HashMap<String, client_core::models::LocalTrack> = if neighbor_ids.is_empty()
    {
        HashMap::new()
    } else {
        core.get_tracks_by_ids(&neighbor_ids)
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|t| (t.id.clone(), t))
            .collect()
    };

    let cached_ids: HashSet<String> = if offline_only {
        core.list_offline_tracks()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|entry| entry.track_id)
            .collect()
    } else {
        HashSet::new()
    };

    let locally_dropped: HashSet<String> = sqlx::query_scalar::<_, String>(
        r#"
        SELECT song_id FROM mutation_outbox
        WHERE dead_letter = 0 AND kind = 'drop'
        UNION
        SELECT song_id FROM discovery_tracks
        WHERE song_id IS NOT NULL AND LOWER(status) IN ('removed', 'removing', 'expired')
        UNION
        SELECT song_id FROM dropped_song_tombstones
        "#,
    )
    .fetch_all(core.pool())
    .await
    .unwrap_or_default()
    .into_iter()
    .collect();

    let mut similar_tracks: Vec<SimilarLibraryTrack> = Vec::new();
    for (nid, sim) in raw_neighbors {
        if similar_tracks.len() >= limit {
            break;
        }
        if nid == clean_id || locally_dropped.contains(&nid) {
            continue;
        }
        if offline_only && !cached_ids.contains(&nid) {
            continue;
        }
        let Some(track) = tracks_by_id.get(&nid) else {
            continue;
        };
        if track.is_discovery || matches!(track.user_rating, 1 | 2) {
            continue;
        }
        similar_tracks.push(SimilarLibraryTrack {
            song_id: track.id.clone(),
            title: track.title.clone(),
            artist: track.artist_name.clone(),
            album: (!track.album_name.trim().is_empty()).then(|| track.album_name.clone()),
            cover_art_id: track.cover_art_id.clone(),
            duration_s: u32::try_from(track.duration_secs.max(0)).ok(),
            rating: (track.user_rating > 0).then(|| track.user_rating.clamp(1, 5) as u8),
            starred: track.starred,
            suffix: track.suffix.clone(),
            content_type: track.content_type.clone(),
            match_reason: similarity_match_label(sim),
        });
    }

    let has_audio_profile = energy_level.is_some() || pace_bpm.is_some() || !similar_tracks.is_empty();
    let tier = if has_audio_profile {
        AudioAnalysisTier::BasicAudio
    } else {
        AudioAnalysisTier::LibraryOnly
    };

    Ok(TrackSoundProfile {
        song_id: clean_id,
        tier,
        has_audio_profile,
        energy_level,
        energy_label,
        pace_bpm,
        pace_label,
        musical_key,
        character_tags: Vec::new(),
        styles,
        similar_tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A server that answers every request with `status` and `body`.
    async fn server(status: u16, body: serde_json::Value) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                let mut request = [0; 4096];
                let _ = client.read(&mut request).await;
                let body = body.to_string();
                let answer = format!(
                    "HTTP/1.1 {status} Answer\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = client.write_all(answer.as_bytes()).await;
            }
        });
        base
    }

    fn refusal(code: &str) -> serde_json::Value {
        serde_json::json!({
            "message": "error running server function",
            "code": 409,
            "data": { "ServerError": {
                "message": "for the log",
                "code": 409,
                "details": {
                    "code": code, "stage": "input", "message": "for the log", "cause": null,
                    "retry": "same_source_later", "retry_after_seconds": null, "user_action": null
                }
            }}
        })
    }

    #[tokio::test]
    async fn your_sound_shortens_long_errors_at_a_character_boundary() {
        let base = server(502, serde_json::json!({ "reason": "é".repeat(100) })).await;
        let client = client_core::api_http_client_builder().build().unwrap();
        let error = fetch_your_sound_portrait(&client, &base, None).await.unwrap_err();
        assert!(error.ends_with("é..."));
        assert_eq!(error.len(), 179 + "...".len());
    }

    #[tokio::test]
    async fn a_mood_without_an_answer_says_whether_the_session_ended() {
        let client = reqwest::Client::new();
        for (status, body, why) in [
            (401, serde_json::Value::Null, NoAnswer::SignedOut),
            (409, refusal("navidrome_unreachable"), NoAnswer::Failed),
            (502, serde_json::Value::Null, NoAnswer::Failed),
            (200, serde_json::json!({ "not": "a mood" }), NoAnswer::Failed),
        ] {
            let base = server(status, body).await;
            let lists = fetch_vibe_capabilities(&client, &base, None).await;
            assert_eq!(lists.unwrap_err(), why, "{status}");
            let any = VibePreviewRequest {
                filter: Default::default(),
                limit: Some(6),
                shuffle_seed: None,
            };
            let songs = fetch_vibe_preview(&client, &base, None, &any).await;
            assert_eq!(songs.unwrap_err(), why, "{status}");
        }
    }

    /// It cannot read the library and says so with zeros, where newer ones answer with a failure.
    #[tokio::test]
    async fn an_older_server_still_answers_about_a_mood() {
        let base = server(
            200,
            serde_json::json!({
                "matching_count": 0, "eligible_total": 0, "tier": "library_only", "summary": "", "tracks": []
            }),
        )
        .await;
        let any = VibePreviewRequest { filter: Default::default(), limit: Some(6), shuffle_seed: None };
        let songs = fetch_vibe_preview(&reqwest::Client::new(), &base, None, &any).await.unwrap();
        assert_eq!((songs.matching_count, songs.eligible_total), (0, 0));
        assert!(songs.tracks.is_empty());
    }

    #[tokio::test]
    async fn a_mix_the_server_does_not_take_is_told_apart_from_a_lost_connection() {
        let client = reqwest::Client::new();
        let mix: SaveVibeMixRequest =
            serde_json::from_value(serde_json::json!({ "title": "Sunday Slow", "filter": {} })).unwrap();
        for (code, why) in [
            ("invalid_input", NotSaved::Refused),
            ("settings_unreadable", NotSaved::Failed),
        ] {
            let base = server(409, refusal(code)).await;
            let saved = save_vibe_as_living_mix(&client, &base, None, &mix).await;
            assert_eq!(saved.unwrap_err(), why, "{code}");
        }
    }

    #[test]
    fn camelot_translation_produces_human_musical_keys() {
        assert_eq!(camelot_to_musical_key("8A").as_deref(), Some("A minor"));
        assert_eq!(camelot_to_musical_key("8B").as_deref(), Some("C major"));
        assert_eq!(camelot_to_musical_key("11a").as_deref(), Some("F# minor"));
        assert_eq!(camelot_to_musical_key("12A").as_deref(), Some("C# minor"));
        assert_eq!(camelot_to_musical_key("invalid"), None);
    }

    #[test]
    fn similarity_and_energy_labels_are_warm_and_jargon_free() {
        assert_eq!(similarity_match_label(0.92), "Very close match");
        assert_eq!(similarity_match_label(0.81), "Close match");
        assert_eq!(similarity_match_label(0.70), "Similar feel");
        assert_eq!(energy_level_and_label(0.15), (1, "Quiet".to_string()));
        assert_eq!(energy_level_and_label(0.90), (5, "Electric".to_string()));
    }

    #[tokio::test]
    async fn offline_track_sound_profile_excludes_disliked_and_locally_dropped_neighbors() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = client_core::models::ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: None,
            soulbeet_auth: None,
            navidrome: None,
            device_id: "desktop-test".into(),
            device_name: "Desktop Test".into(),
            platform: client_core::models::DevicePlatform::Desktop,
            offline_only: true,
            cache_policy: client_core::models::CachePolicy::default(),
        };
        let core = SoulbeetCore::init(cfg).await.unwrap();

        let make_track = |id: &str, title: &str, rating: i64| client_core::models::LocalTrack {
            id: id.into(),
            album_id: Some("alb-1".into()),
            artist_id: Some("art-1".into()),
            title: title.into(),
            artist_name: "Artist".into(),
            album_name: "Album".into(),
            track_number: Some(1),
            disc_number: Some(1),
            duration_secs: 200,
            bit_rate: None,
            suffix: Some("flac".into()),
            content_type: None,
            size_bytes: None,
            cover_art_id: None,
            genre: Some("Dream Pop".into()),
            year: Some(2020),
            starred: false,
            starred_at: None,
            user_rating: rating,
            play_count: 2,
            last_played_at: None,
            musicbrainz_id: None,
            path: Some(format!("Artist/Album/{title}.flac")),
            is_discovery: false,
            is_seasonal: false,
            created_at: None,
            rg_track_gain: None,
            rg_album_gain: None,
            rg_track_peak: None,
            rg_album_peak: None,
            updated_at: 1_700_000_000,
        };

        for tr in [
            make_track("seed", "Seed Track", 5),
            make_track("ok-neighbor", "Good Match", 0),
            make_track("disliked-1", "One Star", 1),
            make_track("disliked-2", "Two Star", 2),
            make_track("dropped-nb", "Dropped Track", 5),
        ] {
            client_core::db::upsert_track(core.pool(), &tr, false)
                .await
                .unwrap();
        }

        sqlx::query(
            "INSERT INTO track_sonic_meta (song_id, bpm, camelot_key, energy) VALUES ('seed', 102.0, '12A', 0.45)",
        )
        .execute(core.pool())
        .await
        .unwrap();

        for (nb, sim) in [
            ("disliked-1", 0.96f32),
            ("disliked-2", 0.95),
            ("dropped-nb", 0.94),
            ("ok-neighbor", 0.90),
        ] {
            sqlx::query(
                "INSERT INTO track_sonic_neighbors (song_id, neighbor_song_id, similarity) VALUES ('seed', ?, ?)",
            )
            .bind(nb)
            .bind(sim)
            .execute(core.pool())
            .await
            .unwrap();
        }

        sqlx::query(
            "INSERT INTO dropped_song_tombstones (song_id, dropped_at) VALUES ('dropped-nb', 1700000100)",
        )
        .execute(core.pool())
        .await
        .unwrap();

        let prof = build_offline_track_sound_profile(&core, "seed", 6, false)
            .await
            .unwrap();
        assert_eq!(prof.musical_key.as_deref(), Some("C# minor"));
        assert_eq!(prof.similar_tracks.len(), 1);
        assert_eq!(prof.similar_tracks[0].song_id, "ok-neighbor");
    }
}
