//! Shared-batch deep-link route (`/shared/:batch_id?:..query`) and non-hijacking
//! `SharedBatchModal` preview dialog.
//!
//! Opening a notification or shared-batch link NEVER interrupts or replaces active audio.
//! Playback only changes when the user explicitly clicks Play Now / Play All, Play Next,
//! or Add to Queue.

use std::collections::HashMap;
use std::fmt::{self, Display, Formatter};

use dioxus::prelude::*;
use shared::notifications::{ShareBatchDetailDto, ShareBatchTrackDto, ShareBatchTrackStatus};
use ui::{
    friendly_error, use_player, web_cover_art_url, ArtFallbackKind, CoverImage, IconAlertTriangle,
    IconCheck, IconDisc3, IconListMusic, IconListPlus, IconLoader, IconMoreHorizontal, IconPlay,
    IconRefreshCw, Modal, PlayerTrack, TrackIndex,
};

use crate::auth::use_auth;
use crate::views::notifications_drawer::format_relative_timestamp;
use crate::web_player::{use_studio, SharedBatchModalRequest, WebStudioContext};
use crate::Route;

/// URL query parameters for `#[route("/shared/:batch_id?:..query")]`.
///
/// Mirrors [`crate::views::ShareCaptureQuery`] so Dioxus 0.7's single percent-decoding
/// pass and `AuthGuard` -> `/login/return?return_to=...` round-trips preserve `?notif=...`
/// cleanly without mangling or stripping query parameters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SharedBatchQuery {
    pub notif: Option<String>,
}

impl SharedBatchQuery {
    fn encode_component(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for b in raw.as_bytes() {
            if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'.' | b'_' | b'~') {
                out.push(*b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }
}

impl From<&str> for SharedBatchQuery {
    fn from(decoded_query: &str) -> Self {
        if decoded_query.trim().is_empty() {
            return Self::default();
        }
        let mut notif: Option<String> = None;
        for seg in decoded_query.split('&') {
            if let Some(rest) = seg.strip_prefix("notif=") {
                let trimmed = rest.trim();
                if !trimmed.is_empty() {
                    notif = Some(trimmed.to_string());
                }
            }
        }
        Self { notif }
    }
}

impl Display for SharedBatchQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        if let Some(notif) = self
            .notif
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            write!(f, "notif={}", Self::encode_component(notif))?;
        }
        Ok(())
    }
}

/// Deep-link landing route for `/shared/:batch_id?:..query`.
///
/// Opens `SharedBatchModal` immediately and replaces the route to `Route::HomePage {}`
/// without disturbing `PlayerState` or active audio.
#[component]
pub fn SharedBatchPage(batch_id: String, query: SharedBatchQuery) -> Element {
    let mut studio = use_studio();
    let nav = use_navigator();

    use_effect(use_reactive((&batch_id, &query), move |(bid, q)| {
        if !bid.trim().is_empty() {
            studio.open_shared_batch(bid, q.notif, None);
        }
        nav.replace(Route::HomePage {});
    }));

    rsx! {
        div { class: "py-16 flex items-center justify-center gap-2.5 text-[13px] text-beet-text-secondary",
            IconLoader { size: 16, class: "text-beet-accent-text animate-spin".to_string() }
            span { "Opening shared music..." }
        }
    }
}

fn format_duration_s(secs: u32) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

fn format_recipient_list(recipients: &[String]) -> String {
    let clean: Vec<&str> = recipients
        .iter()
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    match clean.as_slice() {
        [] => "your household".to_string(),
        [one] => (*one).to_string(),
        [a, b] => format!("{a} and {b}"),
        [a, b, rest @ ..] => {
            let n = rest.len();
            if n == 1 {
                format!("{a}, {b}, and 1 other")
            } else {
                format!("{a}, {b}, and {n} others")
            }
        }
    }
}

fn is_not_found_error(err: &ServerFnError) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("404")
        || msg.contains("not found")
        || msg.contains("no longer available")
}

fn build_fallback_player_track(
    studio: &WebStudioContext,
    dto: &ShareBatchTrackDto,
    batch_cover_art_id: Option<&str>,
) -> Option<PlayerTrack> {
    let song_id = dto.song_id.as_deref()?.trim();
    if song_id.is_empty() {
        return None;
    }
    let cover_id = dto
        .cover_art_id
        .as_deref()
        .or(batch_cover_art_id)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(song_id.to_string()));
    let cover_url = cover_id.as_deref().map(|cid| web_cover_art_url(cid, 256));
    let mut pt = PlayerTrack {
        id: song_id.to_string(),
        title: dto.title.clone(),
        artist: dto.artist.clone(),
        album: (!dto.album.trim().is_empty()).then(|| dto.album.clone()),
        duration_secs: dto.duration_s,
        cover_art_url: cover_url,
        cover_art_id: cover_id,
        ..Default::default()
    };
    studio.normalize_pending_discovery_track(&mut pt);
    studio.apply_curation_overrides(&mut pt);
    Some(pt)
}

async fn hydrate_ready_tracks(
    studio: WebStudioContext,
    dtos: Vec<ShareBatchTrackDto>,
    batch_cover_art_id: Option<String>,
    mut hydrated_cache: Signal<HashMap<String, PlayerTrack>>,
) -> Vec<PlayerTrack> {
    #[cfg(feature = "web")]
    {
        use futures::stream::{self, StreamExt};

        let nav_info = studio.navidrome_info();
        let existing_cache = hydrated_cache.peek().clone();
        let results: Vec<Option<(String, PlayerTrack)>> = stream::iter(dtos.into_iter().map(
            move |dto| {
                let nav_info = nav_info.clone();
                let batch_cover = batch_cover_art_id.clone();
                let cached = dto
                    .song_id
                    .as_deref()
                    .and_then(|sid| existing_cache.get(sid).cloned());
                async move {
                    if dto.status != ShareBatchTrackStatus::Ready {
                        return None;
                    }
                    let song_id = dto.song_id.as_deref()?.trim().to_string();
                    if song_id.is_empty() {
                        return None;
                    }
                    if let Some(mut pt) = cached {
                        studio.normalize_pending_discovery_track(&mut pt);
                        studio.apply_curation_overrides(&mut pt);
                        return Some((song_id, pt));
                    }
                    if let Some(ref info) = nav_info {
                        if let Ok(Some(mut pt)) =
                            crate::navidrome_web::fetch_song(info, &song_id).await
                        {
                            studio.normalize_pending_discovery_track(&mut pt);
                            studio.apply_curation_overrides(&mut pt);
                            return Some((song_id, pt));
                        }
                    }
                    build_fallback_player_track(&studio, &dto, batch_cover.as_deref())
                        .map(|pt| (song_id, pt))
                }
            },
        ))
        .buffered(6)
        .collect()
        .await;

        let mut tracks = Vec::with_capacity(results.len());
        {
            let mut cache = hydrated_cache.write();
            for item in results.into_iter().flatten() {
                cache.insert(item.0, item.1.clone());
                tracks.push(item.1);
            }
        }
        tracks
    }
    #[cfg(not(feature = "web"))]
    {
        let _ = &mut hydrated_cache;
        dtos.into_iter()
            .filter(|dto| dto.status == ShareBatchTrackStatus::Ready)
            .filter_map(|dto| {
                build_fallback_player_track(&studio, &dto, batch_cover_art_id.as_deref())
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
enum BatchLoadState {
    Loading,
    Loaded(ShareBatchDetailDto),
    NotFound,
    Error(String),
}

/// Non-hijacking preview dialog for a shared track or album batch.
///
/// Mounted once in `StudioShellContent` via `ui::Modal` (`<dialog>` Top Layer).
#[component]
pub fn SharedBatchModal(request: SharedBatchModalRequest, on_close: EventHandler<()>) -> Element {
    let auth = use_auth();
    let player = use_player();
    let mut studio = use_studio();
    let nav = use_navigator();

    let mut load_state = use_signal(|| BatchLoadState::Loading);
    let mut refreshing = use_signal(|| false);
    let mut action_busy = use_signal(|| false);
    let hydrated_cache = use_signal(HashMap::<String, PlayerTrack>::new);
    let mut marked_read = use_signal(|| false);
    let mut poll_count = use_signal(|| 0u32);
    let mut fetch_tick = use_signal(|| 0u64);
    let mut footer_feedback = use_signal(|| None::<String>);
    let mut footer_feedback_gen = use_signal(|| 0u64);
    let mut row_feedback = use_signal(|| None::<(String, String, u64)>);
    let mut open_row_menu = use_signal(|| None::<String>);

    let req_batch_id = request.batch_id.clone();
    let req_notif_id = request.notification_id.clone();
    let req_recipient_id = request.recipient_user_id.clone();

    let mut show_footer_feedback = move |msg: String| {
        let next_gen = footer_feedback_gen.peek().wrapping_add(1);
        footer_feedback_gen.set(next_gen);
        footer_feedback.set(Some(msg));
        spawn(async move {
            ui::sleep_ms(2600).await;
            if *footer_feedback_gen.peek() == next_gen {
                footer_feedback.set(None);
            }
        });
    };

    let mut show_row_feedback = move |share_id: String, label: &'static str| {
        let next_gen = row_feedback
            .peek()
            .as_ref()
            .map_or(1, |(_, _, g)| g.wrapping_add(1));
        row_feedback.set(Some((share_id, label.to_string(), next_gen)));
        spawn(async move {
            ui::sleep_ms(2400).await;
            if row_feedback.peek().as_ref().is_some_and(|(_, _, g)| *g == next_gen) {
                row_feedback.set(None);
            }
        });
    };

    // Fetch batch details (initial load + manual refresh + indexing poll ticks).
    let mut active_req_gen = use_signal(|| 0u64);
    use_effect(move || {
        let _tick = fetch_tick();
        let my_gen = active_req_gen.peek().wrapping_add(1);
        active_req_gen.set(my_gen);

        let batch_id = req_batch_id.clone();
        let recipient_id = req_recipient_id.clone();
        let is_refresh = matches!(*load_state.peek(), BatchLoadState::Loaded(_));
        if is_refresh {
            refreshing.set(true);
        } else {
            load_state.set(BatchLoadState::Loading);
        }

        spawn(async move {
            match auth.call(api::get_share_batch(batch_id.clone(), recipient_id)).await {
                Ok(detail) => {
                    if *active_req_gen.peek() != my_gen {
                        return;
                    }
                    refreshing.set(false);

                    // Pre-warm hydration for ready tracks so actions feel instant.
                    let ready_dtos: Vec<ShareBatchTrackDto> = detail
                        .tracks
                        .iter()
                        .filter(|t| t.status == ShareBatchTrackStatus::Ready && t.song_id.is_some())
                        .cloned()
                        .collect();
                    let batch_cover = detail.cover_art_id.clone();
                    if !ready_dtos.is_empty() {
                        spawn(async move {
                            let _ = hydrate_ready_tracks(
                                studio,
                                ready_dtos,
                                batch_cover,
                                hydrated_cache,
                            )
                            .await;
                        });
                    }

                    let still_indexing = detail.indexing_count > 0
                        || detail
                            .tracks
                            .iter()
                            .any(|t| t.status == ShareBatchTrackStatus::Indexing);
                    load_state.set(BatchLoadState::Loaded(detail));

                    // Auto-poll every 3s while indexing, capped at 30s (10 polls).
                    if still_indexing {
                        let count = *poll_count.peek();
                        if count < 10 {
                            poll_count.set(count + 1);
                            spawn(async move {
                                ui::sleep_ms(3000).await;
                                if *active_req_gen.peek() == my_gen {
                                    let next = fetch_tick.peek().wrapping_add(1);
                                    fetch_tick.set(next);
                                }
                            });
                        }
                    }
                }
                Err(err) => {
                    if *active_req_gen.peek() != my_gen {
                        return;
                    }
                    refreshing.set(false);
                    if is_not_found_error(&err) {
                        load_state.set(BatchLoadState::NotFound);
                    } else if !is_refresh {
                        load_state.set(BatchLoadState::Error(friendly_error(&err)));
                    }
                }
            }
        });
    });

    // Mark the matching unread notification read once for recipients.
    // On cold-start deep links without `?notif=`, wait until a matching notification ID is
    // found or `notifications_loaded` confirms the initial notification list has finished.
    let notif_id_for_read = req_notif_id.clone();
    use_effect(move || {
        if *marked_read.peek() {
            return;
        }
        let loaded_batch_id = match &*load_state.read() {
            BatchLoadState::Loaded(detail) if detail.is_recipient => Some(detail.batch_id.clone()),
            _ => None,
        };
        let Some(loaded_batch_id) = loaded_batch_id else {
            return;
        };

        let target_notif_id = notif_id_for_read.clone().or_else(|| {
            studio
                .notifications
                .read()
                .iter()
                .find(|n| {
                    n.is_unread()
                        && n.share_payload()
                            .is_some_and(|p| p.batch_id == loaded_batch_id)
                })
                .map(|n| n.id.clone())
        });

        if let Some(nid) = target_notif_id {
            marked_read.set(true);
            studio.mark_notification_read_local(&nid);
            let mut s = studio;
            spawn(async move {
                if let Ok(resp) = auth
                    .call(api::mark_notifications_read(vec![nid], false))
                    .await
                {
                    s.unread_notifications.set(resp.unread_count);
                }
            });
        } else if (studio.notifications_loaded)() {
            marked_read.set(true);
        }
    });

    let current_state = load_state.read().clone();

    let (header_el, body_el, footer_el) = match current_state {
        BatchLoadState::Loading => (
            rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight",
                        "Shared Music"
                    }
                    p { class: "text-[12px] text-beet-text-secondary mt-0.5",
                        "Loading details..."
                    }
                }
            },
            rsx! {
                div { class: "py-10 flex flex-col items-center justify-center gap-3 text-beet-text-secondary",
                    IconLoader { size: 22, class: "text-beet-accent-text animate-spin".to_string() }
                    p { class: "text-[13px]", "Preparing preview..." }
                }
            },
            None,
        ),

        BatchLoadState::NotFound => (
            rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight",
                        "Shared Music"
                    }
                }
            },
            rsx! {
                div { class: "py-8 flex flex-col items-center justify-center text-center space-y-3",
                    div { class: "w-11 h-11 rounded-2xl bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary flex items-center justify-center",
                        IconAlertTriangle { size: 20 }
                    }
                    p { class: "text-[14.5px] font-medium text-beet-text-primary",
                        "This shared item is no longer available"
                    }
                    p { class: "text-[12.5px] text-beet-text-secondary max-w-[34ch]",
                        "It may have been removed from the library or shared with a different account."
                    }
                }
            },
            Some(rsx! {
                div { class: "flex justify-end",
                    button {
                        r#type: "button",
                        class: "h-11 sm:h-10 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "Close"
                    }
                }
            }),
        ),

        BatchLoadState::Error(msg) => (
            rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight",
                        "Shared Music"
                    }
                }
            },
            rsx! {
                div { class: "py-8 flex flex-col items-center justify-center text-center space-y-3",
                    div { class: "w-11 h-11 rounded-2xl bg-beet-crimson-surface border border-beet-crimson-solid/35 text-beet-crimson-text flex items-center justify-center",
                        IconAlertTriangle { size: 20 }
                    }
                    p { class: "text-[14px] font-medium text-beet-text-primary",
                        "Could not load shared music"
                    }
                    p { class: "text-[12.5px] text-beet-text-secondary max-w-[36ch]",
                        "{msg}"
                    }
                }
            },
            Some(rsx! {
                div { class: "flex items-center justify-end gap-2",
                    button {
                        r#type: "button",
                        class: "h-11 sm:h-10 px-4 rounded-[10px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                        onclick: move |_| on_close.call(()),
                        "Close"
                    }
                    button {
                        r#type: "button",
                        class: "h-11 sm:h-10 px-4 rounded-[10px] bg-beet-accent-solid hover:brightness-110 text-[13px] font-semibold text-beet-text-primary transition-[filter] cursor-pointer inline-flex items-center gap-1.5",
                        onclick: move |_| {
                            poll_count.set(0);
                            let next = fetch_tick.peek().wrapping_add(1);
                            fetch_tick.set(next);
                        },
                        IconRefreshCw { size: 14 }
                        span { "Try Again" }
                    }
                }
            }),
        ),

        BatchLoadState::Loaded(detail) => {
            let is_multi = detail.is_album || detail.tracks.len() > 1;
            let lead_track = detail.tracks.first();
            let ready_tracks: Vec<ShareBatchTrackDto> = detail
                .tracks
                .iter()
                .filter(|t| t.status == ShareBatchTrackStatus::Ready && t.song_id.is_some())
                .cloned()
                .collect();
            let ready_count = ready_tracks.len();
            let still_indexing = detail.indexing_count > 0
                || detail
                    .tracks
                    .iter()
                    .any(|t| t.status == ShareBatchTrackStatus::Indexing);
            let all_removed = !detail.tracks.is_empty()
                && detail
                    .tracks
                    .iter()
                    .all(|t| t.status == ShareBatchTrackStatus::Removed);

            let sender = if detail.sender_username.trim().is_empty() {
                "Someone".to_string()
            } else {
                detail.sender_username.clone()
            };
            let eyebrow = if detail.is_recipient {
                format!("Shared by {sender}")
            } else {
                format!("Shared with {}", format_recipient_list(&detail.recipient_usernames))
            };
            let rel_time = format_relative_timestamp(&detail.created_at);

            let primary_title = if is_multi {
                detail
                    .album_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{} Shared Tracks", detail.tracks.len()))
            } else {
                lead_track
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| "Shared Track".to_string())
            };

            let primary_subtitle = if is_multi {
                let artist = lead_track
                    .map(|t| t.artist.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                let total_tracks = detail.tracks.len();
                let count_label = if total_tracks == 1 {
                    "1 track".to_string()
                } else {
                    format!("{total_tracks} tracks")
                };
                if artist.is_empty() {
                    count_label
                } else {
                    format!("{artist} · {count_label}")
                }
            } else {
                let artist = lead_track
                    .map(|t| t.artist.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                let album = lead_track
                    .map(|t| t.album.trim())
                    .filter(|s| !s.is_empty())
                    .unwrap_or("");
                let dur = lead_track.and_then(|t| t.duration_s).map(format_duration_s);
                let mut parts: Vec<String> = Vec::new();
                if !artist.is_empty() {
                    parts.push(artist.to_string());
                }
                if !album.is_empty() {
                    parts.push(album.to_string());
                }
                if let Some(d) = dur {
                    parts.push(d);
                }
                parts.join(" · ")
            };

            let cover_art_id = detail.cover_art_id.clone().or_else(|| {
                detail
                    .tracks
                    .iter()
                    .find_map(|t| t.cover_art_id.clone())
            });
            let cover_url = cover_art_id
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .map(|cid| web_cover_art_url(cid, 256));
            let fallback_kind = if detail.is_album {
                ArtFallbackKind::Album
            } else {
                ArtFallbackKind::Track
            };

            let partial_owned_note = if detail.already_owned_count > 0 {
                if detail.already_owned_count == 1 {
                    Some("1 track was already in your library".to_string())
                } else {
                    Some(format!(
                        "{} tracks were already in your library",
                        detail.already_owned_count
                    ))
                }
            } else {
                None
            };

            let play_primary_label = if !is_multi || ready_count <= 1 {
                "Play Now".to_string()
            } else if detail.already_owned_count > 0 {
                format!("Play {ready_count} New Tracks")
            } else {
                "Play All".to_string()
            };

            let ready_for_play = ready_tracks.clone();
            let ready_for_next = ready_tracks.clone();
            let ready_for_queue = ready_tracks.clone();
            let cover_for_play = cover_art_id.clone();
            let cover_for_next = cover_art_id.clone();
            let cover_for_queue = cover_art_id.clone();
            let album_id_opt = detail.album_id.clone();

            let header_title = if detail.is_album {
                "Shared Album"
            } else if is_multi {
                "Shared Tracks"
            } else {
                "Shared Track"
            };

            let header = rsx! {
                div { class: "min-w-0",
                    h2 { class: "text-[16px] font-semibold text-beet-text-primary leading-tight truncate",
                        "{header_title}"
                    }
                    div { class: "flex items-center gap-1.5 text-[12px] font-medium text-beet-accent-text mt-0.5 min-w-0",
                        span { class: "truncate", "{eyebrow}" }
                        if !rel_time.is_empty() {
                            span { class: "text-beet-text-tertiary shrink-0", "· {rel_time}" }
                        }
                    }
                }
            };

            let body = rsx! {
                div { class: "space-y-4",
                    // Hero metadata card
                    div { class: "flex items-center gap-3.5",
                        div { class: "w-[72px] h-[72px] sm:w-[80px] sm:h-[80px] rounded-[12px] overflow-hidden shrink-0 bg-beet-sunken border border-beet-border-subtle shadow-md",
                            CoverImage {
                                src: cover_url,
                                alt: primary_title.clone(),
                                kind: fallback_kind,
                                icon_size: 28,
                            }
                        }
                        div { class: "min-w-0 flex-1 space-y-1",
                            p { class: "text-[16px] font-semibold text-beet-text-primary leading-snug line-clamp-2",
                                "{primary_title}"
                            }
                            if !primary_subtitle.is_empty() {
                                p { class: "text-[13px] text-beet-text-secondary leading-snug line-clamp-2",
                                    "{primary_subtitle}"
                                }
                            }
                            if let Some(note) = partial_owned_note {
                                p { class: "text-[12px] text-beet-leaf-text font-medium pt-0.5",
                                    "{note}"
                                }
                            }
                        }
                    }

                    // Indexing status banner with manual refresh
                    if still_indexing {
                        div { class: "rounded-[10px] bg-beet-accent-surface/60 border border-beet-accent/35 px-3.5 py-2.5 flex items-center justify-between gap-3",
                            div { class: "flex items-center gap-2 min-w-0 text-[12.5px] text-beet-accent-text",
                                IconLoader { size: 14, class: "animate-spin shrink-0".to_string() }
                                span { class: "leading-snug", "Finishing up in your library..." }
                            }
                            button {
                                r#type: "button",
                                disabled: refreshing(),
                                class: "h-11 sm:h-9 px-3 sm:px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high transition-colors inline-flex items-center gap-1.5 cursor-pointer disabled:opacity-50 shrink-0",
                                onclick: move |_| {
                                    poll_count.set(0);
                                    let next = fetch_tick.peek().wrapping_add(1);
                                    fetch_tick.set(next);
                                },
                                IconRefreshCw { size: 12 }
                                span { "Refresh" }
                            }
                        }
                    } else if all_removed {
                        div { class: "rounded-[10px] bg-beet-surface border border-beet-border-subtle px-3.5 py-3 flex items-center gap-2.5 text-[13px] text-beet-text-secondary",
                            IconAlertTriangle { size: 16, class: "text-beet-text-tertiary shrink-0".to_string() }
                            span { "No longer in your library" }
                        }
                    }

                    // Multi-track scrollable tracklist
                    if is_multi && !detail.tracks.is_empty() {
                        div { class: "space-y-1.5",
                            div { class: "flex items-center justify-between px-1",
                                span { class: "tabular-nums-mono text-[10.5px] font-semibold uppercase tracking-[0.08em] text-beet-text-tertiary",
                                    "Shared Tracks"
                                }
                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                    "{ready_count} ready"
                                }
                            }
                            div { class: "rounded-[12px] border border-beet-border-subtle bg-beet-sunken/35 divide-y divide-beet-border-subtle overflow-hidden",
                                for (idx, track) in detail.tracks.iter().cloned().enumerate() {
                                    {
                                        let share_id = track.share_id.clone();
                                        let is_ready = track.status == ShareBatchTrackStatus::Ready
                                            && track.song_id.is_some();
                                        let row_badge = row_feedback()
                                            .and_then(|(sid, lbl, _)| (sid == share_id).then_some(lbl));
                                        let menu_is_open =
                                            open_row_menu().as_deref() == Some(share_id.as_str());
                                        let dur_label = track.duration_s.map(format_duration_s);

                                        let t_for_play = track.clone();
                                        let t_for_next = track.clone();
                                        let t_for_queue = track.clone();
                                        let t_for_next_mob = track.clone();
                                        let t_for_queue_mob = track.clone();
                                        let cover_row_play = cover_art_id.clone();
                                        let cover_row_next = cover_art_id.clone();
                                        let cover_row_queue = cover_art_id.clone();
                                        let cover_row_next_mob = cover_art_id.clone();
                                        let cover_row_queue_mob = cover_art_id.clone();
                                        let sid_toggle = share_id.clone();
                                        let sid_next = share_id.clone();
                                        let sid_queue = share_id.clone();
                                        let sid_next_mob = share_id.clone();
                                        let sid_queue_mob = share_id.clone();

                                        rsx! {
                                            div {
                                                key: "batch-track-{share_id}",
                                                class: "pl-2.5 pr-3 py-2.5 space-y-2",
                                                div { class: "flex items-center gap-2.5 min-w-0",
                                                    TrackIndex { number: (idx + 1) as u32 }

                                                    // Metadata (strictly min-w-0 flex-1)
                                                    div { class: "min-w-0 flex-1",
                                                        p { class: if is_ready {
                                                                "text-[13.5px] font-medium text-beet-text-primary leading-snug truncate"
                                                            } else {
                                                                "text-[13.5px] font-medium text-beet-text-tertiary leading-snug truncate"
                                                            },
                                                            "{track.title}"
                                                        }
                                                        div { class: "flex items-center gap-1.5 min-w-0 text-[12px] text-beet-text-secondary",
                                                            if !track.artist.trim().is_empty() {
                                                                span { class: "truncate", "{track.artist}" }
                                                            }
                                                            if let Some(ref d) = dur_label {
                                                                span { class: "tabular-nums-mono text-beet-text-tertiary shrink-0",
                                                                    "· {d}"
                                                                }
                                                            }
                                                        }
                                                        if let Some(ref badge) = row_badge {
                                                            div { class: "sm:hidden pt-0.5",
                                                                span { class: "px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text text-[10.5px] font-semibold inline-flex items-center gap-1 leading-none",
                                                                    IconCheck { size: 10 }
                                                                    "{badge}"
                                                                }
                                                            }
                                                        }
                                                    }

                                                    // Inline row status / feedback pill or actions
                                                    if let Some(ref badge) = row_badge {
                                                        span { class: "hidden sm:inline-flex px-2 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text text-[11px] font-semibold shrink-0 items-center gap-1",
                                                            IconCheck { size: 11 }
                                                            "{badge}"
                                                        }
                                                    } else if track.status == ShareBatchTrackStatus::Indexing {
                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text text-[11px] font-medium shrink-0",
                                                            "Finishing up"
                                                        }
                                                    } else if track.status == ShareBatchTrackStatus::Removed {
                                                        span { class: "px-2 py-0.5 rounded-full bg-beet-surface border border-beet-border-subtle text-beet-text-tertiary text-[11px] font-medium shrink-0",
                                                            "Unavailable"
                                                        }
                                                    }

                                                    if is_ready {
                                                        div { class: "flex items-center gap-1 shrink-0",
                                                            // Play single track
                                                            button {
                                                                r#type: "button",
                                                                disabled: action_busy(),
                                                                aria_label: format!("Play {}", track.title),
                                                                title: "Play Now",
                                                                class: "w-11 h-11 sm:w-9 sm:h-9 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-primary hover:bg-beet-accent-solid hover:border-beet-accent-solid transition-colors inline-flex items-center justify-center cursor-pointer disabled:opacity-50",
                                                                onclick: move |_| {
                                                                    let t = t_for_play.clone();
                                                                    let cov = cover_row_play.clone();
                                                                    action_busy.set(true);
                                                                    spawn(async move {
                                                                        let hydrated = hydrate_ready_tracks(
                                                                            studio,
                                                                            vec![t],
                                                                            cov,
                                                                            hydrated_cache,
                                                                        )
                                                                        .await;
                                                                        action_busy.set(false);
                                                                        if let Some(pt) = hydrated.into_iter().next() {
                                                                            player.play_track(pt);
                                                                            on_close.call(());
                                                                        }
                                                                    });
                                                                },
                                                                IconPlay { size: 13, filled: true }
                                                            }

                                                            // Desktop quick actions (sm+)
                                                            button {
                                                                r#type: "button",
                                                                disabled: action_busy(),
                                                                aria_label: format!("Play {} next", track.title),
                                                                title: "Play Next",
                                                                class: "hidden sm:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-50",
                                                                onclick: move |_| {
                                                                    let t = t_for_next.clone();
                                                                    let cov = cover_row_next.clone();
                                                                    let sid = sid_next.clone();
                                                                    action_busy.set(true);
                                                                    spawn(async move {
                                                                        let hydrated = hydrate_ready_tracks(
                                                                            studio,
                                                                            vec![t],
                                                                            cov,
                                                                            hydrated_cache,
                                                                        )
                                                                        .await;
                                                                        action_busy.set(false);
                                                                        if let Some(pt) = hydrated.into_iter().next() {
                                                                            player.enqueue_next(pt);
                                                                            show_row_feedback(sid, "Up next");
                                                                        }
                                                                    });
                                                                },
                                                                IconListMusic { size: 15 }
                                                            }
                                                            button {
                                                                r#type: "button",
                                                                disabled: action_busy(),
                                                                aria_label: format!("Add {} to queue", track.title),
                                                                title: "Add to Queue",
                                                                class: "hidden sm:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-50",
                                                                onclick: move |_| {
                                                                    let t = t_for_queue.clone();
                                                                    let cov = cover_row_queue.clone();
                                                                    let sid = sid_queue.clone();
                                                                    action_busy.set(true);
                                                                    spawn(async move {
                                                                        let hydrated = hydrate_ready_tracks(
                                                                            studio,
                                                                            vec![t],
                                                                            cov,
                                                                            hydrated_cache,
                                                                        )
                                                                        .await;
                                                                        action_busy.set(false);
                                                                        if let Some(pt) = hydrated.into_iter().next() {
                                                                            player.enqueue_last(pt);
                                                                            show_row_feedback(sid, "Queued");
                                                                        }
                                                                    });
                                                                },
                                                                IconListPlus { size: 15 }
                                                            }

                                                            // Mobile overflow toggle (< sm)
                                                            button {
                                                                r#type: "button",
                                                                aria_label: format!("More actions for {}", track.title),
                                                                aria_expanded: if menu_is_open { "true" } else { "false" },
                                                                class: "sm:hidden w-11 h-11 rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer",
                                                                onclick: move |_| {
                                                                    if open_row_menu.peek().as_deref() == Some(sid_toggle.as_str()) {
                                                                        open_row_menu.set(None);
                                                                    } else {
                                                                        open_row_menu.set(Some(sid_toggle.clone()));
                                                                    }
                                                                },
                                                                IconMoreHorizontal { size: 16 }
                                                            }
                                                        }
                                                    }
                                                }

                                                // Mobile expandable row actions strip
                                                if is_ready && menu_is_open {
                                                    div { class: "sm:hidden grid grid-cols-2 gap-2 pt-0.5",
                                                        button {
                                                            r#type: "button",
                                                            disabled: action_busy(),
                                                            class: "min-w-0 h-11 sm:h-9 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-50",
                                                            onclick: move |_| {
                                                                open_row_menu.set(None);
                                                                let t = t_for_next_mob.clone();
                                                                let cov = cover_row_next_mob.clone();
                                                                let sid = sid_next_mob.clone();
                                                                action_busy.set(true);
                                                                spawn(async move {
                                                                    let hydrated = hydrate_ready_tracks(
                                                                        studio,
                                                                        vec![t],
                                                                        cov,
                                                                        hydrated_cache,
                                                                    )
                                                                    .await;
                                                                    action_busy.set(false);
                                                                    if let Some(pt) = hydrated.into_iter().next() {
                                                                        player.enqueue_next(pt);
                                                                        show_row_feedback(sid, "Up next");
                                                                    }
                                                                });
                                                            },
                                                            IconListMusic { size: 13 }
                                                            span { class: "min-w-0 truncate", "Play Next" }
                                                        }
                                                        button {
                                                            r#type: "button",
                                                            disabled: action_busy(),
                                                            class: "min-w-0 h-11 sm:h-9 px-2.5 rounded-[8px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-primary hover:bg-beet-surface-high inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-50",
                                                            onclick: move |_| {
                                                                open_row_menu.set(None);
                                                                let t = t_for_queue_mob.clone();
                                                                let cov = cover_row_queue_mob.clone();
                                                                let sid = sid_queue_mob.clone();
                                                                action_busy.set(true);
                                                                spawn(async move {
                                                                    let hydrated = hydrate_ready_tracks(
                                                                        studio,
                                                                        vec![t],
                                                                        cov,
                                                                        hydrated_cache,
                                                                    )
                                                                    .await;
                                                                    action_busy.set(false);
                                                                    if let Some(pt) = hydrated.into_iter().next() {
                                                                        player.enqueue_last(pt);
                                                                        show_row_feedback(sid, "Queued");
                                                                    }
                                                                });
                                                            },
                                                            IconListPlus { size: 13 }
                                                            span { class: "min-w-0 truncate", "Add to Queue" }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            };

            let footer = if ready_count == 0 && !still_indexing {
                rsx! {
                    div { class: "flex justify-end",
                        button {
                            r#type: "button",
                            class: "w-full sm:w-auto h-11 sm:h-10 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[13px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                            onclick: move |_| on_close.call(()),
                            "Close"
                        }
                    }
                }
            } else {
                rsx! {
                    div { class: "space-y-2",
                        // Inline Top-Layer confirmation pill (visible inside `<dialog>` above page toasts)
                        if let Some(msg) = footer_feedback() {
                            div {
                                role: "status",
                                aria_live: "polite",
                                class: "px-3 py-1.5 rounded-[8px] bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text text-[12.5px] font-medium flex items-center justify-center gap-1.5",
                                IconCheck { size: 13 }
                                span { "{msg}" }
                            }
                        }

                        // Primary full-width Play Now / Play All
                        button {
                            r#type: "button",
                            disabled: ready_count == 0 || action_busy(),
                            class: "w-full h-11 px-4 rounded-[10px] bg-beet-leaf-solid enabled:hover:brightness-110 text-beet-leaf-ink text-[14px] font-semibold transition-[filter,color,background-color,border-color] inline-flex items-center justify-center gap-2 cursor-pointer disabled:bg-beet-surface-high disabled:text-beet-text-disabled disabled:border disabled:border-beet-border-subtle disabled:opacity-100 disabled:cursor-not-allowed",
                            onclick: move |_| {
                                let list = ready_for_play.clone();
                                let cov = cover_for_play.clone();
                                action_busy.set(true);
                                spawn(async move {
                                    let hydrated = hydrate_ready_tracks(
                                        studio,
                                        list,
                                        cov,
                                        hydrated_cache,
                                    )
                                    .await;
                                    action_busy.set(false);
                                    match hydrated.len() {
                                        0 => {}
                                        1 => {
                                            if let Some(pt) = hydrated.into_iter().next() {
                                                player.play_track(pt);
                                                on_close.call(());
                                            }
                                        }
                                        _ => {
                                            player.play_queue(hydrated, 0);
                                            on_close.call(());
                                        }
                                    }
                                });
                            },
                            if action_busy() {
                                IconLoader { size: 15, class: "animate-spin".to_string() }
                            } else {
                                IconPlay { size: 15, filled: true }
                            }
                            span { "{play_primary_label}" }
                        }

                        // 2-column secondary row: Play Next | Add to Queue
                        div { class: "grid grid-cols-2 gap-2",
                            button {
                                r#type: "button",
                                disabled: ready_count == 0 || action_busy(),
                                class: "min-w-0 h-11 sm:h-10 px-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-medium text-beet-text-primary transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                                onclick: move |_| {
                                    let list = ready_for_next.clone();
                                    let cov = cover_for_next.clone();
                                    action_busy.set(true);
                                    spawn(async move {
                                        let hydrated = hydrate_ready_tracks(
                                            studio,
                                            list,
                                            cov,
                                            hydrated_cache,
                                        )
                                        .await;
                                        action_busy.set(false);
                                        let n = hydrated.len();
                                        match n {
                                            0 => {}
                                            1 => {
                                                if let Some(pt) = hydrated.into_iter().next() {
                                                    player.enqueue_next(pt);
                                                    show_footer_feedback("Playing next".to_string());
                                                }
                                            }
                                            _ => {
                                                player.enqueue_next_batch(hydrated);
                                                show_footer_feedback(format!(
                                                    "Added {n} tracks up next"
                                                ));
                                            }
                                        }
                                    });
                                },
                                IconListMusic { size: 15 }
                                span { class: "min-w-0 truncate", "Play Next" }
                            }

                            button {
                                r#type: "button",
                                disabled: ready_count == 0 || action_busy(),
                                class: "min-w-0 h-11 sm:h-10 px-3 rounded-[10px] bg-beet-surface-high border border-beet-border-default hover:bg-beet-surface-highest text-[13px] font-medium text-beet-text-primary transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer disabled:opacity-45 disabled:cursor-not-allowed",
                                onclick: move |_| {
                                    let list = ready_for_queue.clone();
                                    let cov = cover_for_queue.clone();
                                    action_busy.set(true);
                                    spawn(async move {
                                        let hydrated = hydrate_ready_tracks(
                                            studio,
                                            list,
                                            cov,
                                            hydrated_cache,
                                        )
                                        .await;
                                        action_busy.set(false);
                                        let n = hydrated.len();
                                        match n {
                                            0 => {}
                                            1 => {
                                                if let Some(pt) = hydrated.into_iter().next() {
                                                    player.enqueue_last(pt);
                                                    show_footer_feedback("Added to queue".to_string());
                                                }
                                            }
                                            _ => {
                                                player.enqueue_last_batch(hydrated);
                                                show_footer_feedback(format!(
                                                    "Added {n} tracks to queue"
                                                ));
                                            }
                                        }
                                    });
                                },
                                IconListPlus { size: 15 }
                                span { class: "min-w-0 truncate", "Add to Queue" }
                            }
                        }

                        // Tertiary Open Album link (never touches playback)
                        if let Some(album_id) = album_id_opt {
                            button {
                                r#type: "button",
                                class: "w-full h-11 sm:h-9 px-3 rounded-[10px] text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors inline-flex items-center justify-center gap-1.5 cursor-pointer",
                                onclick: move |_| {
                                    on_close.call(());
                                    nav.push(Route::AlbumDetailPage {
                                        id: album_id.clone(),
                                    });
                                },
                                IconDisc3 { size: 15 }
                                span { "Open Album" }
                            }
                        }
                    }
                }
            };

            (header, body, Some(footer))
        }
    };

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            header: header_el,
            footer: footer_el,
            max_width_class: Some("max-w-lg".to_string()),
            {body_el}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_batch_query_round_trips_and_handles_empty() {
        assert_eq!(SharedBatchQuery::from(""), SharedBatchQuery { notif: None });
        assert_eq!(SharedBatchQuery::default().to_string(), "");

        let parsed = SharedBatchQuery::from("notif=notif_abc-123");
        assert_eq!(
            parsed,
            SharedBatchQuery {
                notif: Some("notif_abc-123".into()),
            }
        );
        assert_eq!(parsed.to_string(), "notif=notif_abc-123");

        let parsed_multi = SharedBatchQuery::from("foo=bar&notif=n-42&baz=1");
        assert_eq!(parsed_multi.notif.as_deref(), Some("n-42"));
    }

    #[test]
    fn format_recipient_list_handles_pluralization() {
        assert_eq!(format_recipient_list(&[]), "your household");
        assert_eq!(format_recipient_list(&["alice".into()]), "alice");
        assert_eq!(
            format_recipient_list(&["alice".into(), "bob".into()]),
            "alice and bob"
        );
        assert_eq!(
            format_recipient_list(&["alice".into(), "bob".into(), "carol".into()]),
            "alice, bob, and 1 other"
        );
        assert_eq!(
            format_recipient_list(&[
                "alice".into(),
                "bob".into(),
                "carol".into(),
                "dave".into()
            ]),
            "alice, bob, and 2 others"
        );
    }
}
