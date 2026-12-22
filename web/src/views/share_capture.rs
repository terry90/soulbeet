//! Web PWA Share Target view (`/share-capture`).
//!
//! Captures shared links from Spotify, YouTube Music, Deezer, ListenBrainz, or
//! MusicBrainz via the PWA manifest `share_target` (or direct paste), resolves
//! them through `POST /api/share/resolve`, and offers 1-tap `Play Now`,
//! `Add to Library`, or `Import as Playlist`.

use std::fmt::{self, Display, Formatter};

use dioxus::prelude::*;
use shared::download::AcquireAndPlayRequest;
use shared::playlist_import::{
    CommitPlaylistImportRequest, CommitPlaylistImportTrack, ImportMatchStatus,
    PlaylistImportPreview, PlaylistImportTarget, ResolvedShareUrl, ShareCollectionKind,
};
use shared::transfers::ListedSongs;
use soulbeet_i18n::use_i18n;
use ui::{
    friendly_error, use_player, web_cover_art_url, AcquireStageBadge, ArtFallbackKind, CoverImage,
    IconAlertTriangle, IconCheck, IconDownload, IconListMusic, IconListPlus, IconLoader, IconPlay,
    IconRefreshCw, IconSearch, Logo, PlayerTrack,
};

use crate::auth::use_auth;
use crate::views::SearchRouteQuery;
use crate::web_player::{acquire_key, use_studio};
use crate::Route;

/// URL query parameters for `#[route("/share-capture?:..query")]`.
///
/// Handles Dioxus 0.7's single percent-decoding pass across the query string so
/// shared URLs containing `&`, `=`, `?`, `+`, `%`, or Unicode survive intact
/// (including round-tripping through `AuthGuard` -> `/login/return?return_to=...`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ShareCaptureQuery {
    pub title: Option<String>,
    pub text: Option<String>,
    pub url: Option<String>,
}

impl ShareCaptureQuery {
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

    fn normalize_plus_spaces(raw: &str) -> String {
        if raw.contains(' ') || !raw.contains('+') {
            return raw.to_string();
        }
        let lower = raw.trim().to_ascii_lowercase();
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("spotify:")
        {
            return raw.to_string();
        }
        raw.replace('+', " ")
    }

    /// Combines `url`, `text`, and `title` into a single string for `POST /api/share/resolve`.
    pub fn combined_raw_text(&self) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        for field in [&self.url, &self.text, &self.title] {
            if let Some(val) = field.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if !parts.contains(&val) {
                    parts.push(val);
                }
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" "))
        }
    }

    /// Extracts human-readable non-URL text to prefill the "Search in Soulbeet" fallback.
    pub fn search_fallback_query(&self) -> String {
        if let Some(title) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with("http://") && !s.starts_with("https://"))
        {
            return title.to_string();
        }
        if let Some(text) = self.text.as_deref() {
            let cleaned: Vec<&str> = text
                .split_whitespace()
                .filter(|tok| {
                    let lower = tok.to_ascii_lowercase();
                    !lower.starts_with("http://")
                        && !lower.starts_with("https://")
                        && !lower.starts_with("spotify:")
                })
                .collect();
            let joined = cleaned.join(" ");
            if !joined.is_empty() {
                return joined;
            }
        }
        String::new()
    }
}

impl From<&str> for ShareCaptureQuery {
    fn from(decoded_query: &str) -> Self {
        #[derive(Clone, Copy)]
        enum Field {
            Title,
            Text,
            Url,
        }

        let mut title_parts: Vec<&str> = Vec::new();
        let mut text_parts: Vec<&str> = Vec::new();
        let mut url_parts: Vec<&str> = Vec::new();
        let mut current: Option<Field> = None;

        if decoded_query.trim().is_empty() {
            return Self::default();
        }

        for seg in decoded_query.split('&') {
            if let Some(rest) = seg.strip_prefix("title=") {
                current = Some(Field::Title);
                title_parts.push(rest);
            } else if let Some(rest) = seg.strip_prefix("text=") {
                current = Some(Field::Text);
                text_parts.push(rest);
            } else if let Some(rest) = seg.strip_prefix("url=") {
                current = Some(Field::Url);
                url_parts.push(rest);
            } else if let Some(field) = current {
                match field {
                    Field::Title => title_parts.push(seg),
                    Field::Text => text_parts.push(seg),
                    Field::Url => url_parts.push(seg),
                }
            }
        }

        let finalize = |parts: Vec<&str>, decode_plus: bool| -> Option<String> {
            if parts.is_empty() {
                return None;
            }
            let joined = parts.join("&");
            let normalized = if decode_plus {
                Self::normalize_plus_spaces(&joined)
            } else {
                joined
            };
            let trimmed = normalized.trim().to_string();
            (!trimmed.is_empty()).then_some(trimmed)
        };

        Self {
            title: finalize(title_parts, true),
            text: finalize(text_parts, true),
            url: finalize(url_parts, false),
        }
    }
}

impl Display for ShareCaptureQuery {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut first = true;
        let mut push_pair = |k: &str, v: &str, f: &mut Formatter<'_>| -> fmt::Result {
            if !first {
                f.write_str("&")?;
            }
            first = false;
            let encoded = Self::encode_component(v);
            write!(f, "{k}={encoded}")
        };
        if let Some(title) = self
            .title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            push_pair("title", title, f)?;
        }
        if let Some(text) = self.text.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            push_pair("text", text, f)?;
        }
        if let Some(url) = self.url.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            push_pair("url", url, f)?;
        }
        Ok(())
    }
}

#[derive(Clone, PartialEq)]
enum CapturePhase {
    Empty,
    Resolving,
    Resolved(ResolvedShareUrl),
    Error(String),
}

fn format_duration(secs: u32) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}

fn build_owned_player_track(
    song_id: &str,
    title: &str,
    artist: &str,
    album: Option<String>,
    duration_s: Option<u32>,
    has_navidrome: bool,
) -> PlayerTrack {
    let cover = has_navidrome.then(|| web_cover_art_url(song_id, 256));
    PlayerTrack {
        id: song_id.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        album,
        cover_art_url: cover,
        cover_art_id: Some(song_id.to_string()),
        duration_secs: duration_s,
        ..Default::default()
    }
}

fn collection_counts(preview: &PlaylistImportPreview) -> (usize, usize) {
    let owned = preview
        .tracks
        .iter()
        .filter(|t| matches!(t.match_status, ImportMatchStatus::InLibrary))
        .count();
    let missing = preview.tracks.len().saturating_sub(owned);
    (owned, missing)
}

#[component]
pub fn ShareCapturePage(query: ShareCaptureQuery) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut studio = use_studio();
    let player = use_player();
    let nav = use_navigator();

    let initial_raw = query.combined_raw_text().unwrap_or_default();
    let mut raw_input = use_signal(move || initial_raw);
    let mut phase = use_signal(|| CapturePhase::Empty);
    let mut resolve_gen = use_signal(|| 0u64);
    let mut playlist_name = use_signal(String::new);
    let mut importing = use_signal(|| false);
    let mut import_error = use_signal(|| None::<String>);
    let mut library_queued = use_signal(|| false);
    let mut playing_owned = use_signal(|| false);

    let run_resolve = use_callback(move |raw: String| {
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            phase.set(CapturePhase::Empty);
            return;
        }
        let next_gen = resolve_gen.peek().wrapping_add(1);
        resolve_gen.set(next_gen);
        import_error.set(None);
        library_queued.set(false);
        phase.set(CapturePhase::Resolving);

        spawn(async move {
            match auth.call(api::resolve_share_url(trimmed)).await {
                Ok(resolved) => {
                    if *resolve_gen.peek() != next_gen {
                        return;
                    }
                    if let ResolvedShareUrl::Collection { ref preview, .. } = resolved {
                        playlist_name.set(preview.title.clone());
                    }
                    phase.set(CapturePhase::Resolved(resolved));
                }
                Err(err) => {
                    if *resolve_gen.peek() == next_gen {
                        phase.set(CapturePhase::Error(friendly_error(&err)));
                    }
                }
            }
        });
    });

    // Trigger resolution whenever incoming share query parameters change.
    use_effect(use_reactive(&query, move |q| {
        if let Some(combined) = q.combined_raw_text() {
            raw_input.set(combined.clone());
            run_resolve.call(combined);
        } else {
            phase.set(CapturePhase::Empty);
        }
    }));

    let current = phase.read().clone();
    let platform_badge = match &current {
        CapturePhase::Resolved(ResolvedShareUrl::Track { platform, .. }) => {
            Some(platform.display_name().to_uppercase())
        }
        CapturePhase::Resolved(ResolvedShareUrl::Collection { preview, .. }) => {
            Some(preview.platform.display_name().to_uppercase())
        }
        _ => None,
    };

    let fallback_search_text = {
        let from_query = query.search_fallback_query();
        if !from_query.is_empty() {
            from_query
        } else {
            raw_input
                .read()
                .split_whitespace()
                .filter(|tok| {
                    let lower = tok.to_ascii_lowercase();
                    !lower.starts_with("http://")
                        && !lower.starts_with("https://")
                        && !lower.starts_with("spotify:")
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
    };

    let primary_btn_cls = "w-full inline-flex items-center justify-center gap-2 h-11 min-h-[44px] px-4 rounded-[12px] bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 active:scale-[0.99] transition-[filter,transform] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";
    let secondary_btn_cls = "w-full inline-flex items-center justify-center gap-2 h-11 min-h-[44px] px-4 rounded-[12px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[14px] font-semibold hover:bg-beet-surface-highest hover:border-beet-border-strong transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

    rsx! {
        div { class: "w-full max-w-lg mx-auto py-4 sm:py-8 space-y-5 text-beet-text-primary",
            div { class: "rounded-[18px] bg-beet-surface border border-beet-border-default p-5 sm:p-6 space-y-5 shadow-xl",
                // Header
                div { class: "flex items-start gap-2.5",
                    div { class: "pt-0.5 shrink-0",
                        Logo { size: 28 }
                    }
                    div { class: "min-w-0 flex-1 space-y-0.5",
                        div { class: "flex items-center justify-between gap-2 flex-wrap",
                            h1 { class: "text-[17px] font-bold tracking-[-0.015em] text-beet-text-primary font-display leading-tight",
                                "{t.share_capture_title()}"
                            }
                            if let Some(badge) = platform_badge {
                                span { class: "inline-flex items-center h-[24px] px-2.5 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-text-secondary shrink-0",
                                    "{badge}"
                                }
                            }
                        }
                        p { class: "text-[12px] leading-[1.4] text-beet-text-tertiary",
                            "{t.share_capture_subtitle()}"
                        }
                    }
                }

                // Body by phase
                match current {
                    CapturePhase::Empty => rsx! {
                        form {
                            class: "space-y-3",
                            onsubmit: move |evt: Event<FormData>| {
                                evt.prevent_default();
                                run_resolve.call(raw_input());
                            },
                            label { class: "block space-y-1.5",
                                span { class: "text-[12.5px] font-medium text-beet-text-secondary",
                                    "{t.share_capture_input_label()}"
                                }
                                input {
                                    r#type: "text",
                                    value: "{raw_input}",
                                    placeholder: "https://open.spotify.com/track/...",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                    class: "w-full h-11 px-3.5 rounded-[10px] bg-beet-sunken border border-beet-border-default text-[13.5px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                    oninput: move |evt| raw_input.set(evt.value()),
                                }
                            }
                            button {
                                r#type: "submit",
                                disabled: raw_input().trim().is_empty(),
                                class: "{primary_btn_cls}",
                                IconSearch { size: 16 }
                                span { "{t.share_capture_lookup_btn()}" }
                            }
                        }
                    },

                    CapturePhase::Resolving => rsx! {
                        div {
                            role: "status",
                            aria_live: "polite",
                            class: "py-10 flex flex-col items-center justify-center gap-3 text-center text-beet-text-secondary",
                            IconLoader { size: 22, class: "text-beet-leaf-text".to_string() }
                            p { class: "text-[13.5px]", "{t.share_capture_looking_up()}" }
                        }
                    },

                    CapturePhase::Error(message) => {
                        let search_q = fallback_search_text.clone();
                        rsx! {
                            div { class: "space-y-4",
                                div {
                                    role: "alert",
                                    class: "flex items-start gap-2.5 p-3.5 rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-solid/35 text-beet-crimson-text text-[13px] leading-[1.45]",
                                    IconAlertTriangle { size: 17, class: "mt-0.5 shrink-0".to_string() }
                                    div { class: "space-y-1 min-w-0",
                                        p { class: "font-semibold", "{t.share_capture_error_title()}" }
                                        p { class: "opacity-90", "{message}" }
                                    }
                                }
                                div { class: "space-y-2.5",
                                    button {
                                        r#type: "button",
                                        class: "{primary_btn_cls}",
                                        onclick: move |_| {
                                            nav.push(Route::SearchPage {
                                                query: SearchRouteQuery::with_query(search_q.clone()),
                                            });
                                        },
                                        IconSearch { size: 16 }
                                        span { "{t.share_capture_search_soulbeet()}" }
                                    }
                                    if !raw_input().trim().is_empty() {
                                        button {
                                            r#type: "button",
                                            class: "{secondary_btn_cls}",
                                            onclick: move |_| run_resolve.call(raw_input()),
                                            IconRefreshCw { size: 15 }
                                            span { "{t.modal_try_again()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    CapturePhase::Resolved(ResolvedShareUrl::Track {
                        artist,
                        title,
                        album,
                        duration_s,
                        cover_url,
                        recording_mbid,
                        already_owned_song_id,
                        ..
                    }) => {
                        let key = acquire_key(recording_mbid.as_deref(), None, &artist, &title);
                        let acquire_state = studio.acquire_states.read().get(&key).cloned();
                        let on_list = ListedSongs::of(studio.downloads.read().values())
                            .status(&artist, &title, album.as_deref())
                            .and_then(AcquireStageBadge::of_listed)
                            .filter(AcquireStageBadge::opens_transfers);
                        let is_owned = already_owned_song_id.is_some();
                        let display_cover = cover_url.clone().or_else(|| {
                            already_owned_song_id
                                .as_deref()
                                .filter(|_| studio.navidrome_info().is_some())
                                .map(|id| web_cover_art_url(id, 256))
                        });
                        let subtitle = match album.as_deref().filter(|a| !a.trim().is_empty()) {
                            Some(alb) => format!("{artist} · {alb}"),
                            None => artist.clone(),
                        };

                        let owned_id_for_play = already_owned_song_id.clone();
                        let owned_id_for_queue = already_owned_song_id.clone();
                        let artist_play = artist.clone();
                        let title_play = title.clone();
                        let album_play = album.clone();
                        let mbid_play = recording_mbid.clone();
                        let artist_add = artist.clone();
                        let title_add = title.clone();
                        let album_add = album.clone();
                        let mbid_add = recording_mbid.clone();
                        let artist_q = artist.clone();
                        let title_q = title.clone();
                        let album_q = album.clone();

                        let in_flight = acquire_state
                            .as_ref()
                            .is_some_and(|s| s.badge.is_in_flight());

                        rsx! {
                            div { class: "space-y-4",
                                // Track summary card
                                div { class: "flex items-center gap-3.5 p-3 rounded-[14px] bg-beet-surface-low border border-beet-border-subtle",
                                    div { class: "w-16 h-16 rounded-[10px] overflow-hidden shrink-0 border border-beet-border-subtle bg-beet-sunken",
                                        CoverImage {
                                            src: display_cover,
                                            alt: t.share_capture_cover_alt(&title),
                                            img_class: "w-16 h-16 object-cover".to_string(),
                                            kind: ArtFallbackKind::Track,
                                        }
                                    }
                                    div { class: "min-w-0 flex-1 space-y-1",
                                        div { class: "flex items-center gap-2 flex-wrap",
                                            if is_owned {
                                                span { class: "inline-flex items-center h-[20px] px-2 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-leaf-text",
                                                    "{t.share_capture_in_library()}"
                                                }
                                            } else {
                                                span { class: "inline-flex items-center h-[20px] px-2 rounded-full bg-beet-accent-surface border border-beet-accent-solid/35 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-accent-text",
                                                    "{t.share_capture_not_in_library()}"
                                                }
                                            }
                                            if let Some(dur) = duration_s.filter(|d| *d > 0) {
                                                span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                                    "{format_duration(dur)}"
                                                }
                                            }
                                        }
                                        p { class: "text-[16px] font-bold text-beet-text-primary leading-snug truncate",
                                            "{title}"
                                        }
                                        p { class: "text-[13px] text-beet-text-secondary truncate",
                                            "{subtitle}"
                                        }
                                    }
                                }

                                // Live acquisition status strip (when acquiring a non-owned track)
                                if let Some(badge) = &on_list {
                                    p {
                                        role: "status",
                                        class: "px-3.5 py-2.5 rounded-[10px] bg-beet-sunken border border-beet-border-default text-[12.5px] font-medium text-beet-text-primary",
                                        "{badge.badge_label_localized(t)}"
                                    }
                                } else if let Some(ref st) = acquire_state {
                                    div {
                                        role: "status",
                                        aria_live: "polite",
                                        class: "px-3.5 py-2.5 rounded-[10px] bg-beet-sunken border border-beet-border-default flex flex-wrap items-center justify-between gap-3",
                                        div { class: "flex items-center gap-2 min-w-0",
                                            if st.badge.is_in_flight() {
                                                IconLoader { size: 15, class: "text-beet-accent-text shrink-0".to_string() }
                                            }
                                            span { class: "text-[12.5px] font-medium text-beet-text-primary leading-[1.4] break-words",
                                                match &st.badge {
                                                    AcquireStageBadge::Acquiring { label: Some(lbl) } => lbl.clone(),
                                                    AcquireStageBadge::Acquiring { label: None } => t.share_capture_finding_match().to_string(),
                                                    AcquireStageBadge::Importing => t.share_capture_adding_library().to_string(),
                                                    AcquireStageBadge::Indexing => t.share_capture_finishing_library().to_string(),
                                                    AcquireStageBadge::NeedsManualChoice { message } => {
                                                        message.clone().unwrap_or_else(|| t.share_capture_choose_continue().to_string())
                                                    }
                                                    AcquireStageBadge::Failed { message } => {
                                                        message.clone().unwrap_or_else(|| t.share_capture_download_failed().to_string())
                                                    }
                                                    other => other.badge_label_localized(t),
                                                }
                                            }
                                        }
                                        if st.manual_choice.is_some() {
                                            button {
                                                r#type: "button",
                                                class: "min-h-[44px] sm:min-h-[36px] sm:h-9 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold shrink-0 cursor-pointer",
                                                onclick: move |_| studio.open_acquire_picker(&key),
                                                "{t.share_capture_choose_version()}"
                                            }
                                        }
                                    }
                                } else if library_queued() {
                                    div {
                                        role: "status",
                                        class: "px-3.5 py-2.5 rounded-[10px] bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[12.5px] font-medium flex items-center gap-2",
                                        IconCheck { size: 15 }
                                        span { "{t.share_capture_added_downloads()}" }
                                    }
                                }

                                // Primary & Secondary CTAs
                                div { class: "space-y-2.5",
                                    if let Some(song_id) = owned_id_for_play {
                                        button {
                                            r#type: "button",
                                            disabled: playing_owned(),
                                            class: "{primary_btn_cls}",
                                            onclick: move |_| {
                                                let song_id = song_id.clone();
                                                let title = title_play.clone();
                                                let artist = artist_play.clone();
                                                let album = album_play.clone();
                                                let mut st = studio;
                                                playing_owned.set(true);
                                                spawn(async move {
                                                    let mut pt = resolve_owned_track(
                                                        st.navidrome_info().as_ref(),
                                                        &song_id,
                                                        &title,
                                                        &artist,
                                                        album,
                                                        duration_s,
                                                    )
                                                    .await;
                                                    st.apply_curation_overrides(&mut pt);
                                                    player.play_track(pt);
                                                    st.show_toast(t.share_capture_playing_toast(&title));
                                                    playing_owned.set(false);
                                                });
                                            },
                                            IconPlay { size: 16, filled: true }
                                            span { "{t.player_play_now()}" }
                                        }
                                        if let Some(song_id_q) = owned_id_for_queue {
                                            button {
                                                r#type: "button",
                                                disabled: playing_owned(),
                                                class: "{secondary_btn_cls}",
                                                onclick: move |_| {
                                                    let song_id = song_id_q.clone();
                                                    let title = title_q.clone();
                                                    let artist = artist_q.clone();
                                                    let album = album_q.clone();
                                                    let st = studio;
                                                    spawn(async move {
                                                        let mut pt = resolve_owned_track(
                                                            st.navidrome_info().as_ref(),
                                                            &song_id,
                                                            &title,
                                                            &artist,
                                                            album,
                                                            duration_s,
                                                        )
                                                        .await;
                                                        st.apply_curation_overrides(&mut pt);
                                                        player.enqueue_next(pt);
                                                    });
                                                },
                                                IconListPlus { size: 16 }
                                                span { "{t.player_add_to_queue()}" }
                                            }
                                        }
                                    } else if on_list.is_some() {
                                        button {
                                            r#type: "button",
                                            class: "{primary_btn_cls}",
                                            onclick: move |_| {
                                                nav.push(Route::ActivityPage { tab: None });
                                            },
                                            "{t.activity_tab_transfers()}"
                                        }
                                    } else {
                                        button {
                                            r#type: "button",
                                            disabled: in_flight,
                                            class: "{primary_btn_cls}",
                                            onclick: move |_| {
                                                library_queued.set(false);
                                                studio.trigger_acquire(
                                                    auth,
                                                    player,
                                                    AcquireAndPlayRequest {
                                                        artist: artist_play.clone(),
                                                        title: title_play.clone(),
                                                        album: album_play.clone(),
                                                        recording_mbid: mbid_play.clone(),
                                                        release_mbid: None,
                                                        duration_s,
                                                        prefer_fast: true,
                                                    },
                                                    None,
                                                    true,
                                                );
                                            },
                                            if in_flight {
                                                IconLoader { size: 16 }
                                                span { "{t.share_capture_preparing_track()}" }
                                            } else {
                                                IconPlay { size: 16, filled: true }
                                                span { "{t.player_play_now()}" }
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            disabled: in_flight,
                                            class: "{secondary_btn_cls}",
                                            onclick: move |_| {
                                                if !player.offline_only() {
                                                    library_queued.set(true);
                                                }
                                                studio.trigger_acquire(
                                                    auth,
                                                    player,
                                                    AcquireAndPlayRequest {
                                                        artist: artist_add.clone(),
                                                        title: title_add.clone(),
                                                        album: album_add.clone(),
                                                        recording_mbid: mbid_add.clone(),
                                                        release_mbid: None,
                                                        duration_s,
                                                        prefer_fast: false,
                                                    },
                                                    None,
                                                    false,
                                                );
                                            },
                                            IconDownload { size: 16 }
                                            span { "{t.share_capture_add_library()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    CapturePhase::Resolved(ResolvedShareUrl::Collection {
                        collection_kind,
                        preview,
                    }) => {
                        let (owned_count, missing_count) = collection_counts(&preview);
                        let kind_label = match collection_kind {
                            ShareCollectionKind::Playlist => t.library_playlist(),
                            ShareCollectionKind::Album => t.share_capture_album(),
                        };
                        let preview_for_commit = preview.clone();
                        let shown_tracks: Vec<_> = preview.tracks.iter().take(6).cloned().collect();
                        let remaining_tracks = preview.tracks.len().saturating_sub(shown_tracks.len());

                        rsx! {
                            div { class: "space-y-4",
                                // Collection summary header
                                div { class: "p-3.5 rounded-[14px] bg-beet-surface-low border border-beet-border-subtle space-y-1.5",
                                    div { class: "flex items-center gap-2 flex-wrap",
                                        span { class: "inline-flex items-center h-[20px] px-2 rounded-full bg-beet-accent-surface border border-beet-accent-solid/35 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-accent-text",
                                            "{t.player_track_count(preview.tracks.len() as u64)}"
                                        }
                                        span { class: "inline-flex items-center h-[20px] px-2 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-text-secondary",
                                            "{kind_label}"
                                        }
                                    }
                                    p { class: "text-[16px] font-bold text-beet-text-primary leading-snug truncate",
                                        "{preview.title}"
                                    }
                                    p { class: "text-[12.5px] text-beet-text-secondary",
                                        "{t.share_capture_counts(owned_count, missing_count)}"
                                    }
                                }

                                // Editable playlist name
                                label { class: "block space-y-1.5",
                                    span { class: "text-[12px] font-medium text-beet-text-secondary",
                                        "{t.share_capture_playlist_name()}"
                                    }
                                    input {
                                        r#type: "text",
                                        value: "{playlist_name}",
                                        placeholder: t.share_capture_playlist_placeholder(),
                                        disabled: importing(),
                                        class: "w-full h-10 px-3 rounded-[9px] bg-beet-sunken border border-beet-border-default text-[13.5px] text-beet-text-primary focus:border-beet-leaf-solid outline-none",
                                        oninput: move |evt| playlist_name.set(evt.value()),
                                    }
                                }

                                // Compact track preview list
                                div { class: "space-y-1.5",
                                    for track in shown_tracks {
                                        div {
                                            key: "{track.index}",
                                            class: "flex items-center justify-between gap-2.5 px-3 py-2 rounded-[9px] bg-beet-sunken border border-beet-border-subtle",
                                            div { class: "min-w-0 flex-1",
                                                p { class: "text-[12.5px] font-semibold text-beet-text-primary truncate",
                                                    "{track.title}"
                                                }
                                                p { class: "text-[11.5px] text-beet-text-tertiary truncate",
                                                    "{track.artist}"
                                                }
                                            }
                                            if matches!(track.match_status, ImportMatchStatus::InLibrary) {
                                                span { class: "inline-flex items-center h-[19px] px-2 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25 tabular-nums-mono text-[9.5px] font-semibold uppercase text-beet-leaf-text shrink-0",
                                                    "{t.share_capture_owned_badge()}"
                                                }
                                            } else {
                                                span { class: "inline-flex items-center h-[19px] px-2 rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[9.5px] font-semibold uppercase text-beet-text-tertiary shrink-0",
                                                    "{t.share_capture_queue_badge()}"
                                                }
                                            }
                                        }
                                    }
                                    if remaining_tracks > 0 {
                                        p { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary text-center pt-1",
                                            "{t.share_capture_more_tracks(remaining_tracks as u64)}"
                                        }
                                    }
                                }

                                if let Some(err) = import_error() {
                                    div {
                                        role: "alert",
                                        class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-solid/35 text-beet-crimson-text text-[12.5px]",
                                        "{err}"
                                    }
                                }

                                // Import action
                                button {
                                    r#type: "button",
                                    disabled: importing() || playlist_name().trim().is_empty(),
                                    class: "{primary_btn_cls}",
                                    onclick: move |_| {
                                        let name = playlist_name().trim().to_string();
                                        if name.is_empty() {
                                            import_error.set(Some(t.share_capture_enter_name().to_string()));
                                            return;
                                        }
                                        let tracks: Vec<CommitPlaylistImportTrack> = preview_for_commit
                                            .tracks
                                            .iter()
                                            .map(|t| CommitPlaylistImportTrack {
                                                artist: t.artist.clone(),
                                                title: t.title.clone(),
                                                album: t.album.clone(),
                                                duration_s: t.duration_s,
                                                recording_mbid: t.recording_mbid.clone(),
                                            })
                                            .collect();
                                        if tracks.is_empty() {
                                            import_error.set(Some(t.share_capture_no_tracks().to_string()));
                                            return;
                                        }
                                        let req = CommitPlaylistImportRequest {
                                            target: PlaylistImportTarget::Create {
                                                name: name.clone(),
                                                comment: Some(format!(
                                                    "Imported from {} ({})",
                                                    preview_for_commit.platform.display_name(),
                                                    preview_for_commit.source_url
                                                )),
                                                allow_duplicate_name: false,
                                            },
                                            tracks,
                                        };
                                        importing.set(true);
                                        import_error.set(None);
                                        let mut st = studio;
                                        spawn(async move {
                                            match auth.call(api::commit_playlist_import(req)).await {
                                                Ok(resp) => {
                                                    st.refresh_playlists();
                                                    st.show_toast(t.share_capture_created_toast(
                                                        &resp.playlist_name,
                                                        resp.already_in_library,
                                                        resp.queued_for_download,
                                                    ));
                                                    nav.push(Route::ActivityPage {
                                                        tab: Some("imports".to_string()),
                                                    });
                                                }
                                                Err(err) => {
                                                    import_error.set(Some(friendly_error(&err)));
                                                    importing.set(false);
                                                }
                                            }
                                        });
                                    },
                                    if importing() {
                                        IconLoader { size: 16 }
                                        span { "{t.share_capture_importing_btn()}" }
                                    } else {
                                        IconListMusic { size: 16 }
                                        span { "{t.share_capture_import_btn()}" }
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

async fn resolve_owned_track(
    nav_info: Option<&shared::client::NavidromeSessionInfo>,
    song_id: &str,
    title: &str,
    artist: &str,
    album: Option<String>,
    duration_s: Option<u32>,
) -> PlayerTrack {
    #[cfg(feature = "web")]
    if let Some(info) = nav_info {
        if let Ok(Some(track)) = crate::navidrome_web::fetch_song(info, song_id).await {
            return track;
        }
    }
    build_owned_player_track(song_id, title, artist, album, duration_s, nav_info.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn share_capture_query_parses_urls_with_ampersands_and_roundtrips() {
        let decoded = "title=Digital+Love&text=Check+this+https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm_source=copy-link&url=https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm_source=copy-link";
        let q = ShareCaptureQuery::from(decoded);
        assert_eq!(q.title.as_deref(), Some("Digital Love"));
        assert_eq!(
            q.text.as_deref(),
            Some("Check this https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm_source=copy-link")
        );
        assert_eq!(
            q.url.as_deref(),
            Some("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=abc&utm_source=copy-link")
        );
        assert_eq!(q.search_fallback_query(), "Digital Love");

        // Serialized form is strictly URL-safe and accepted by shared::oauth::accepted_return_to.
        let path = format!("/share-capture?{q}");
        assert_eq!(
            shared::oauth::accepted_return_to(&path),
            Some(path.as_str()),
            "path={path}"
        );
    }

    #[test]
    fn share_capture_combined_text_deduplicates_and_handles_empty() {
        let empty = ShareCaptureQuery::default();
        assert_eq!(empty.combined_raw_text(), None);

        let same_url = ShareCaptureQuery {
            title: Some("Song".into()),
            text: Some("https://deezer.com/track/123".into()),
            url: Some("https://deezer.com/track/123".into()),
        };
        assert_eq!(
            same_url.combined_raw_text().as_deref(),
            Some("https://deezer.com/track/123 Song")
        );
    }
}
