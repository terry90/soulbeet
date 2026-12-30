//! Web PWA Share Target view (`/share-capture`).
//!
//! Captures shared links from Spotify, YouTube Music, Deezer, ListenBrainz, or
//! MusicBrainz via the PWA manifest `share_target` (or direct paste), resolves
//! them through `POST /api/share/resolve`, and offers 1-tap `Play Now` and
//! `Add to Library` for a song, or the playlist review for a list of songs.

use std::fmt::{self, Display, Formatter};

use dioxus::prelude::*;
use shared::download::AcquireAndPlayRequest;
use shared::playlist_import::ResolvedShareUrl;
use shared::transfers::ListedSongs;
use soulbeet_i18n::use_i18n;
use ui::{
    is_link_wrong, link_failure_line, use_player, use_playlist_review, web_cover_art_url,
    AcquireStageBadge, ArtFallbackKind, ChangingWords, CoverImage, FieldLook, IconCheck,
    IconDownload, IconListPlus, IconLoader, IconPlay, IconSearch, ImportFailure, Logo, PlayerTrack,
    ReviewBody, ReviewFoot, ReviewSource, TextInput,
};

use crate::auth::use_auth;
use crate::playlist_imports::{import_failure, use_import_service};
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
        words_of(self.text.as_deref().unwrap_or_default())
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
    /// One song.
    Track(ResolvedShareUrl),
    /// The songs of a playlist or an album, from the first look at the link to the result.
    Review,
    Error(ImportFailure),
}

/// The link leads to several songs, as far as it tells.
fn is_collection_link(raw: &str) -> bool {
    let raw = raw.to_ascii_lowercase();
    [
        "/playlist",
        "/album",
        "/release",
        ":playlist:",
        ":album:",
        "list=",
    ]
    .iter()
    .any(|mark| raw.contains(mark))
}

/// `text` without its links, to search for.
fn words_of(text: &str) -> String {
    let link = |word: &str| {
        let word = word.to_ascii_lowercase();
        ["http://", "https://", "spotify:"]
            .iter()
            .any(|start| word.starts_with(start))
    };
    let words: Vec<&str> = text.split_whitespace().filter(|word| !link(word)).collect();
    words.join(" ")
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
    let review = use_playlist_review(use_import_service(|_, _| {}));
    let mut platform = use_signal(|| None::<&'static str>);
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
        library_queued.set(false);
        platform.set(None);
        if is_collection_link(&trimmed) {
            review.read(&trimmed);
            phase.set(CapturePhase::Review);
        } else {
            phase.set(CapturePhase::Resolving);
        }

        spawn(async move {
            let answer = auth.call(api::resolve_share_url(trimmed)).await;
            if *resolve_gen.peek() != next_gen {
                return;
            }
            match answer {
                Ok(ResolvedShareUrl::Collection { preview, .. }) => {
                    platform.set(Some(preview.platform.display_name()));
                    review.show(preview);
                    phase.set(CapturePhase::Review);
                }
                Ok(track) => {
                    if let ResolvedShareUrl::Track { platform: from, .. } = &track {
                        platform.set(Some(from.display_name()));
                    }
                    phase.set(CapturePhase::Track(track));
                }
                Err(err) => phase.set(CapturePhase::Error(import_failure(&err))),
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
    let words = match query.search_fallback_query() {
        words if words.is_empty() => words_of(&raw_input.read()),
        words => words,
    };
    let reviewing = current == CapturePhase::Review;
    let title = (review.imported_name().filter(|_| reviewing))
        .unwrap_or_else(|| t.share_capture_title().to_string());
    let edit_link = use_callback(move |()| {
        resolve_gen += 1;
        phase.set(CapturePhase::Empty);
    });

    let primary_btn_cls = "w-full inline-flex items-center justify-center gap-2 h-11 min-h-[44px] px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 active:scale-[0.99] transition-[filter,transform] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";
    // As wide as their words and on the left, away from every button of the review that follows.
    let link_btn_cls = "inline-flex items-center justify-center gap-[8px] min-h-[44px] px-[20px] rounded-full text-[14px] font-semibold cursor-pointer";
    let look_up_cls = "bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 transition-[filter] disabled:bg-beet-surface-high disabled:text-beet-text-tertiary disabled:cursor-not-allowed";
    let secondary_btn_cls = "w-full inline-flex items-center justify-center gap-2 h-11 min-h-[44px] px-4 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary text-[14px] font-semibold hover:bg-beet-surface-highest hover:border-beet-border-strong transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed";

    rsx! {
        div { class: "w-full max-w-[512px] mx-auto py-[14px] sm:py-[32px] text-beet-text-primary",
            div { class: "[--side:14px] md:[--side:24px] rounded-[18px] bg-beet-surface border border-beet-border-default p-[var(--side)] shadow-xl",
                div { class: "flex items-start gap-[8px] mb-[16px]",
                    // Its picture has an empty edge of 2 on the left and 4 on the right.
                    div { class: "shrink-0 -ml-[2px]",
                        Logo { size: 32 }
                    }
                    div { class: "min-w-0 flex-1",
                        div { class: "flex items-center justify-between gap-[12px]",
                            h1 { class: "min-w-0 line-clamp-2 [overflow-wrap:anywhere] text-[18px] leading-[24px] font-semibold text-beet-text-primary font-display",
                                "{title}"
                            }
                            if let Some(name) = platform() {
                                span { class: "inline-flex items-center h-[24px] px-[10px] rounded-full bg-beet-surface-high border border-beet-border-subtle tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-text-secondary shrink-0",
                                    // The line below names the service too.
                                    class: if reviewing { "max-[373px]:hidden" },
                                    "{name}"
                                }
                            }
                        }
                        if !reviewing {
                            p { class: "mt-[4px] text-[13px] leading-[18px] text-beet-text-tertiary",
                                "{t.share_capture_subtitle()}"
                            }
                        } else {
                            div { class: "mt-[4px]",
                                ReviewSource { review, on_back: edit_link }
                            }
                        }
                    }
                }

                // Body by phase
                match current {
                    CapturePhase::Empty => rsx! {
                        form {
                            class: "flex flex-col items-start gap-[16px] *:first:w-full",
                            onsubmit: move |evt: Event<FormData>| {
                                evt.prevent_default();
                                run_resolve.call(raw_input());
                            },
                            div { class: "flex flex-col gap-[4px]",
                                label {
                                    r#for: "share-capture-link",
                                    class: "text-[13px] leading-[18px] text-beet-text-secondary",
                                    "{t.share_capture_input_label()}"
                                }
                                TextInput {
                                    id: "share-capture-link",
                                    look: FieldLook::Tall,
                                    value: raw_input(),
                                    placeholder: "https://open.spotify.com/track/...",
                                    no_autocorrect: true,
                                    oninput: move |link| raw_input.set(link),
                                }
                            }
                            button {
                                r#type: "submit",
                                disabled: raw_input().trim().is_empty(),
                                class: "{link_btn_cls} {look_up_cls}",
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

                    CapturePhase::Error(failure) => {
                        let wrong = is_link_wrong(failure);
                        rsx! {
                            p {
                                role: "alert",
                                class: "text-[13px] leading-[18px] text-beet-crimson-text",
                                "{link_failure_line(t, failure)}"
                            }
                            div { class: "mt-[16px] flex flex-wrap gap-[8px]",
                                button {
                                    r#type: "button",
                                    class: "{link_btn_cls} {look_up_cls}",
                                    onclick: move |_| {
                                        if wrong {
                                            edit_link.call(());
                                        } else {
                                            run_resolve.call(raw_input());
                                        }
                                    },
                                    if wrong {
                                        "{t.share_capture_edit_link()}"
                                    } else {
                                        "{t.modal_try_again()}"
                                    }
                                }
                                if !words.is_empty() {
                                    button {
                                        r#type: "button",
                                        class: "{link_btn_cls} bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest hover:border-beet-border-strong transition-colors",
                                        onclick: move |_| {
                                            nav.push(Route::SearchPage {
                                                query: SearchRouteQuery::with_query(words.clone()),
                                            });
                                        },
                                        IconSearch { size: 16 }
                                        "{t.share_capture_search_soulbeet()}"
                                    }
                                }
                            }
                        }
                    }

                    CapturePhase::Track(ResolvedShareUrl::Track {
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
                                        if matches!(st.badge, AcquireStageBadge::NeedsManualChoice { .. }) {
                                            button {
                                                r#type: "button",
                                                class: "min-h-[44px] sm:min-h-[36px] sm:h-9 px-3 rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold shrink-0 cursor-pointer",
                                                onclick: move |_| studio.open_acquire_picker(auth, player, &key),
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
                                            aria_busy: in_flight,
                                            aria_disabled: in_flight,
                                            class: "{primary_btn_cls} aria-disabled:cursor-wait",
                                            onclick: move |_| {
                                                if in_flight {
                                                    return;
                                                }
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
                                                        play_now: Some(true),
                                                        key: None,
                                                        disc: None,
                                                        position: None,
                                                    },
                                                    None,
                                                    true,
                                                );
                                            },
                                            ChangingWords {
                                                words: vec![t.player_play_now().to_string()],
                                                working: t.share_capture_preparing_track(),
                                                showing: if in_flight { t.share_capture_preparing_track() } else { t.player_play_now() },
                                                icon: rsx! { IconPlay { size: 16, filled: true } },
                                            }
                                        }
                                        button {
                                            r#type: "button",
                                            disabled: in_flight,
                                            class: "{secondary_btn_cls}",
                                            onclick: move |_| {
                                                let is_asked = studio.trigger_acquire(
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
                                                        play_now: Some(false),
                                                        key: None,
                                                        disc: None,
                                                        position: None,
                                                    },
                                                    None,
                                                    false,
                                                );
                                                library_queued.set(is_asked);
                                            },
                                            IconDownload { size: 16 }
                                            span { "{t.share_capture_add_library()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    CapturePhase::Track(ResolvedShareUrl::Collection { .. }) => rsx! {},

                    CapturePhase::Review => rsx! {
                        // A song with the keyboard's focus stops above the foot.
                        div { class: "[&_input:focus-visible]:scroll-mb-[200px]",
                            ReviewBody { review }
                        }
                        // Stays on the player while a long list scrolls under it: the page pads its end
                        // by 6. The page's own color hides the list behind the round corners.
                        div { class: "fade-above sticky [@media(max-height:480px)]:static z-10 -bottom-6 mt-[16px] mx-[calc(-1px-var(--side))] mb-[calc(-1px-var(--side))] bg-beet-canvas",
                            div { class: "px-[var(--side)] pt-[12px] pb-[var(--side)] rounded-b-[18px] border border-beet-border-default border-t-beet-border-subtle bg-beet-surface",
                                ReviewFoot {
                                    review,
                                    on_done: move |()| {
                                        nav.push(Route::HomePage {});
                                    },
                                    on_view_activity: move |()| {
                                        nav.push(Route::ActivityPage {
                                            tab: Some("imports".to_string()),
                                        });
                                    },
                                }
                            }
                        }
                    },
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
    fn a_bare_link_leaves_nothing_to_search_for() {
        assert_eq!(
            words_of("https://open.spotify.com/playlist/1 spotify:track:2"),
            ""
        );
        let shared = "Night Walk https://open.spotify.com/playlist/1?si=a";
        assert_eq!(words_of(shared), "Night Walk");
    }

    #[test]
    fn links_to_several_songs_are_told_before_they_are_read() {
        for link in [
            "Night Walk https://open.spotify.com/playlist/1",
            "https://music.youtube.com/watch?v=a&list=PL1",
            "https://www.deezer.com/en/album/2",
        ] {
            assert!(is_collection_link(link), "{link}");
        }
        assert!(!is_collection_link("https://open.spotify.com/track/3"));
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
