use std::sync::atomic::{AtomicUsize, Ordering};

use dioxus::prelude::*;
use shared::download::AcquireAndPlayStage;
use shared::transfers::{SongStatus, TransferProblem};
use soulbeet_i18n::{use_i18n, Locale, Translator};

use crate::{
    restore_focus_to_trigger, IconCheck, IconChevronDown, IconChevronUp, IconClock, IconDisc3,
    IconHeart, IconInfo, IconListMusic, IconListPlus, IconLoader, IconMoreHorizontal, IconMusic,
    IconPlay, IconPlus, IconRefreshCw, IconShare2, IconSlidersHorizontal, IconStar, IconThumbsDown,
    IconTrash2, IconUser, IconWifiOff, MenuTriggerRef, StarStrip, StarStripSize, StudioMenu,
};

static NEXT_TRACK_TRIGGER_ID: AtomicUsize = AtomicUsize::new(0);

/// Mount one more page as scrolling reaches the end. Playback always uses the full list.
#[component]
pub fn TrackPageEnd(mut limit: Signal<usize>, total: usize, page_size: usize) -> Element {
    let shown = limit();
    if shown >= total {
        return rsx! {};
    }
    rsx! {
        div {
            key: "{shown}",
            style: "height: 1px",
            aria_hidden: "true",
            onvisible: move |event| {
                if event.is_intersecting().unwrap_or(false) {
                    limit.set(shown + page_size);
                }
            },
        }
    }
}

/// Visual acquisition stage badge for an unowned catalog track undergoing
/// 1-tap `Acquire & Play`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcquireStageBadge {
    Acquiring { label: Option<String> },
    Importing,
    Indexing,
    NeedsManualChoice { message: Option<String> },
    Failed { message: Option<String> },
    /// Its file is there, and what is left to do with it is on the Transfers list.
    NeedsAttention,
    /// Imported, by a server that does not say whether the library shows it.
    Imported,
    InLibrary,
}

impl AcquireStageBadge {
    /// The badge of a song that is on the Transfers list. None for one that has to be asked for
    /// again.
    pub fn of_listed(status: SongStatus) -> Option<Self> {
        match status {
            SongStatus::Queued | SongStatus::Downloading(_) => {
                Some(Self::Acquiring { label: None })
            }
            SongStatus::Waiting | SongStatus::Organizing => Some(Self::Importing),
            SongStatus::Adding => Some(Self::Indexing),
            SongStatus::NeedsAttention | SongStatus::NeedsMatch => Some(Self::NeedsAttention),
            SongStatus::Imported => Some(Self::Imported),
            SongStatus::InLibrary | SongStatus::AlreadyInLibrary => Some(Self::InLibrary),
            SongStatus::Failed | SongStatus::Cancelled => None,
        }
    }

    /// Whether the song is there already as far as is known, so that asking for it again would
    /// download it a second time.
    pub fn opens_transfers(&self) -> bool {
        matches!(self, Self::NeedsAttention | Self::Imported)
    }

    /// Maps a backend WebSocket [`AcquireAndPlayStage`] event into a row badge.
    /// Returns `None` once the track reaches `Ready` (the row should transition to `Owned`).
    pub fn from_stage(stage: &AcquireAndPlayStage) -> Option<Self> {
        Self::from_stage_localized(stage, crate::i18n::active_translator())
    }

    /// Locale-aware variant of [`AcquireStageBadge::from_stage`].
    pub fn from_stage_localized(stage: &AcquireAndPlayStage, t: Translator) -> Option<Self> {
        match stage {
            AcquireAndPlayStage::Acquiring {
                backend_name,
                quality,
                ..
            } => {
                let label = match quality {
                    Some(q) if !q.trim().is_empty() => Some(format!("{backend_name} · {q}")),
                    _ if !backend_name.trim().is_empty() => Some(backend_name.clone()),
                    _ => None,
                };
                Some(Self::Acquiring { label })
            }
            AcquireAndPlayStage::Importing => Some(Self::Importing),
            AcquireAndPlayStage::Indexing => Some(Self::Indexing),
            AcquireAndPlayStage::NeedsManualChoice { .. } => Some(Self::NeedsManualChoice {
                message: Some(t.track_row_ambiguous_match().to_string()),
            }),
            AcquireAndPlayStage::Failed { failure } => Some(Self::Failed {
                message: Some(crate::problem_text(t, TransferProblem::of(failure)).to_string()),
            }),
            AcquireAndPlayStage::Ready { .. } => None,
        }
    }

    pub fn is_in_flight(&self) -> bool {
        matches!(
            self,
            Self::Acquiring { .. } | Self::Importing | Self::Indexing
        )
    }

    pub fn badge_label(&self) -> String {
        match self {
            Self::Acquiring { label: Some(text) } if !text.trim().is_empty() => {
                format!("ACQUIRING · {}", text.trim())
            }
            Self::Acquiring { .. } => "ACQUIRING…".to_string(),
            Self::Importing => "IMPORTING…".to_string(),
            Self::Indexing => "INDEXING…".to_string(),
            Self::NeedsManualChoice { .. } => "PICK SOURCE".to_string(),
            Self::Failed { .. } => "RETRY".to_string(),
            Self::NeedsAttention => "NEEDS ATTENTION".to_string(),
            Self::Imported => "IMPORTED".to_string(),
            Self::InLibrary => "IN LIBRARY".to_string(),
        }
    }

    pub fn badge_label_localized(&self, t: Translator) -> String {
        match self {
            Self::Acquiring { label: Some(text) } if !text.trim().is_empty() => {
                t.track_row_acquiring_detail(text.trim())
            }
            Self::Acquiring { .. } => t.track_row_acquiring().to_string(),
            Self::Importing => t.track_row_importing().to_string(),
            Self::Indexing => t.track_row_indexing().to_string(),
            Self::NeedsManualChoice { .. } => t.track_row_pick_source_upper().to_string(),
            Self::Failed { .. } => t.track_row_retry_upper().to_string(),
            Self::NeedsAttention => t.activity_badge_attention().to_string(),
            Self::Imported => t.downloads_state_imported().to_string(),
            Self::InLibrary => t.downloads_state_in_library().to_string(),
        }
    }
}

/// The 4 unified track states in Soulbeet's Refined Midnight Studio UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackRowState {
    /// Permanent library track owned by the user.
    Owned {
        is_offline_cached: bool,
        starred: bool,
        rating: u8,
    },
    /// Staged discovery track awaiting user curation (`Keep` or `Drop`).
    PendingDiscovery {
        days_remaining: Option<u32>,
        reason_label: Option<String>,
        rating: u8,
    },
    /// Global catalog track not yet in the library; tappable for `Acquire & Play`.
    UnownedCatalog {
        acquiring_stage: Option<AcquireStageBadge>,
    },
    /// Uncached library track while global `Offline Only` mode is active.
    OfflineUnavailable,
}

impl Default for TrackRowState {
    fn default() -> Self {
        Self::Owned {
            is_offline_cached: false,
            starred: false,
            rating: 0,
        }
    }
}

/// Computes whether the row's primary click surface is interactive for `state` and callbacks.
pub fn is_primary_action_enabled(
    state: &TrackRowState,
    has_play: bool,
    has_acquire: bool,
    has_pick_source: bool,
) -> bool {
    match state {
        TrackRowState::OfflineUnavailable => false,
        TrackRowState::UnownedCatalog { acquiring_stage } => match acquiring_stage {
            Some(stage) if stage.is_in_flight() => false,
            Some(AcquireStageBadge::NeedsManualChoice { .. }) => has_pick_source,
            None | Some(AcquireStageBadge::Failed { .. } | AcquireStageBadge::InLibrary) => {
                has_acquire
            }
            Some(_) => false,
        },
        TrackRowState::Owned { .. } | TrackRowState::PendingDiscovery { .. } => has_play,
    }
}

/// Formats track duration in seconds as `MM:SS` or `H:MM:SS` for tabular mono display.
pub fn format_duration(total_secs: u32) -> String {
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Threshold (in days) at or below which a discovery track's expiry countdown
/// is considered urgent and surfaced inline.
pub const URGENT_DISCOVERY_EXPIRY_DAYS: u32 = 3;

/// Returns a human-readable urgent expiry label (`"Expires today"` or `"{d}d left"`)
/// only when a discovery track has `<= URGENT_DISCOVERY_EXPIRY_DAYS` remaining.
pub fn format_urgent_discovery_expiry(days_remaining: Option<u32>) -> Option<String> {
    format_urgent_discovery_expiry_localized(days_remaining, Translator(Locale::En))
}

/// Locale-aware variant of [`format_urgent_discovery_expiry`].
pub fn format_urgent_discovery_expiry_localized(
    days_remaining: Option<u32>,
    t: Translator,
) -> Option<String> {
    match days_remaining {
        Some(0) => Some(t.player_expires_today().to_string()),
        Some(days) if days <= URGENT_DISCOVERY_EXPIRY_DAYS => Some(t.player_days_left_short(days)),
        _ => None,
    }
}

/// Formats the discovery provenance badge (`"Discovery · 2d left"` when urgent,
/// otherwise calm `"Discovery"`).
pub fn format_discovery_badge(days_remaining: Option<u32>) -> String {
    format_discovery_badge_localized(days_remaining, Translator(Locale::En))
}

/// Locale-aware variant of [`format_discovery_badge`].
pub fn format_discovery_badge_localized(days_remaining: Option<u32>, t: Translator) -> String {
    match format_urgent_discovery_expiry_localized(days_remaining, t) {
        Some(urgent) => t.player_discovery_badge_urgent(urgent),
        None => t.player_discovery_badge().to_string(),
    }
}

/// Minimum vertical viewport clearance below the trigger button before flipping
/// the row overflow menu upward.
const OVERFLOW_MENU_FLIP_CLEARANCE_PX: f64 = 320.0;

/// Returns `true` when space below `trigger_bottom` in a viewport of height
/// `viewport_height` is smaller than [`OVERFLOW_MENU_FLIP_CLEARANCE_PX`].
pub fn should_flip_menu_upward(trigger_bottom: f64, viewport_height: f64) -> bool {
    trigger_bottom.is_finite()
        && viewport_height.is_finite()
        && viewport_height > 0.0
        && (viewport_height - trigger_bottom) < OVERFLOW_MENU_FLIP_CLEARANCE_PX
}

/// Synchronously reads `(trigger_bottom, viewport_height)` on Web before opening
/// the menu so rows near the bottom flip upward on the very first painted frame.
#[cfg(target_arch = "wasm32")]
fn measure_trigger_bottom_sync(trigger_id: &str) -> Option<(f64, f64)> {
    use wasm_bindgen::JsCast;

    #[wasm_bindgen::prelude::wasm_bindgen]
    extern "C" {
        type RectLike;
        #[wasm_bindgen(method, getter)]
        fn bottom(this: &RectLike) -> f64;

        type ElementWithRect;
        #[wasm_bindgen(method, js_name = getBoundingClientRect)]
        fn get_bounding_client_rect_like(this: &ElementWithRect) -> RectLike;
    }
    let window = web_sys::window()?;
    let vh = window.inner_height().ok()?.as_f64()?;
    let doc = window.document()?;
    let el: ElementWithRect = doc.get_element_by_id(trigger_id)?.unchecked_into();
    Some((el.get_bounding_client_rect_like().bottom(), vh))
}

#[cfg(not(target_arch = "wasm32"))]
fn measure_trigger_bottom_sync(_trigger_id: &str) -> Option<(f64, f64)> {
    None
}

/// Canonical track-number gutter cell for all numbered track lists.
///
/// Uses a centered, fixed-width (`w-6`, 24px) tabular-nums slot instead of
/// `w-5`/`w-6 text-right`, which leaves an awkward hollow margin on the left of
/// single-digit numbers (`1`..`9`) while crowding the track title on the right.
/// Pair with matching row left padding and flex gap (e.g. `px-2.5 gap-2.5` or
/// `pl-2.5 pr-3 gap-2.5`) so single-, double-, and triple-digit track numbers
/// sit optically centered between the card edge and the title.
#[component]
pub fn TrackIndex(
    /// 1-based track number to display.
    number: u32,
    /// Optional extra Tailwind classes (e.g. `text-[11px]` for compact lists).
    #[props(default)]
    class: String,
) -> Element {
    rsx! {
        span {
            class: "inline-flex items-center justify-center min-w-6 w-6 text-center tabular-nums-mono text-[12px] leading-none text-beet-text-tertiary shrink-0 select-none {class}",
            "{number}"
        }
    }
}

/// Unified Refined Midnight Studio track row supporting Owned, Pending Discovery,
/// Unowned Catalog (with `seam-light` acquisition sweep & manual source choice),
/// and Offline Unavailable states.
#[component]
pub fn TrackRow(
    title: String,
    artist: String,
    #[props(default)] album: Option<String>,
    #[props(default)] cover_art_url: Option<String>,
    #[props(default)] duration_secs: Option<u32>,
    #[props(default)] codec_badge: Option<String>,
    #[props(default)] is_playing: bool,
    #[props(default)] state: TrackRowState,
    #[props(default)] track_number: Option<u32>,
    #[props(default)] on_play: Option<EventHandler<()>>,
    #[props(default)] on_keep: Option<EventHandler<()>>,
    #[props(default)] on_drop: Option<EventHandler<()>>,
    #[props(default)] on_star: Option<EventHandler<bool>>,
    #[props(default)] on_rate: Option<EventHandler<u8>>,
    #[props(default)] on_acquire: Option<EventHandler<()>>,
    #[props(default)] on_pick_source: Option<EventHandler<()>>,
    /// Shows the Transfers list, for a song that only it can help.
    #[props(default)]
    on_show_transfers: Option<EventHandler<()>>,
    #[props(default)] on_share: Option<EventHandler<()>>,
    #[props(default)] on_inspect: Option<EventHandler<()>>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_album_click: Option<EventHandler<String>>,
    #[props(default)] on_play_next: Option<EventHandler<()>>,
    #[props(default)] on_add_to_queue: Option<EventHandler<()>>,
    #[props(default)] on_add_to_playlist: Option<EventHandler<()>>,
    #[props(default)] on_move_up: Option<EventHandler<()>>,
    #[props(default)] on_move_down: Option<EventHandler<()>>,
    #[props(default)] on_remove_from_playlist: Option<EventHandler<()>>,
    #[props(default)] open_upward: bool,
    #[props(default)] class: String,
) -> Element {
    let t = use_i18n();
    let mut failed_art_url = use_signal(|| None::<String>);
    let mut menu_open = use_signal(|| false);
    let mut trigger_el = use_signal(|| None::<MenuTriggerRef>);
    let trigger_id = use_hook(|| {
        format!(
            "track-row-menu-btn-{}",
            NEXT_TRACK_TRIGGER_ID.fetch_add(1, Ordering::Relaxed)
        )
    });
    let mut flip_upward = use_signal(|| false);
    let mut flip_gen = use_signal(|| 0u64);
    let mut close_menu = move || {
        let next = flip_gen.peek().wrapping_add(1);
        flip_gen.set(next);
        menu_open.set(false);
        flip_upward.set(false);
    };
    let trigger_id_open = trigger_id.clone();
    let open_menu = use_callback(move |force_upward: bool| {
        let gen = flip_gen.peek().wrapping_add(1);
        flip_gen.set(gen);
        if force_upward {
            flip_upward.set(true);
            menu_open.set(true);
            return;
        }
        if let Some((bottom, vh)) = measure_trigger_bottom_sync(&trigger_id_open) {
            flip_upward.set(should_flip_menu_upward(bottom, vh));
            menu_open.set(true);
            return;
        }
        flip_upward.set(false);
        menu_open.set(true);
        if let Some(MenuTriggerRef(el)) = trigger_el.read().clone() {
            spawn(async move {
                let rect_bottom = el
                    .get_client_rect()
                    .await
                    .ok()
                    .map(|r| r.origin.y + r.size.height);
                let viewport_h = document::eval("return window.innerHeight;")
                    .await
                    .ok()
                    .and_then(|v| v.as_f64());
                if *flip_gen.peek() == gen && *menu_open.peek() {
                    if let (Some(bottom), Some(vh)) = (rect_bottom, viewport_h) {
                        flip_upward.set(should_flip_menu_upward(bottom, vh));
                    }
                }
            });
        }
    });

    let is_offline_unavailable = matches!(state, TrackRowState::OfflineUnavailable);
    let is_acquiring = matches!(
        state,
        TrackRowState::UnownedCatalog {
            acquiring_stage: Some(ref stage)
        } if stage.is_in_flight()
    );
    let is_unowned_idle = matches!(
        state,
        TrackRowState::UnownedCatalog {
            acquiring_stage: None
        }
    );

    let opens_transfers = matches!(
        &state,
        TrackRowState::UnownedCatalog { acquiring_stage: Some(stage) } if stage.opens_transfers()
    );
    let can_primary_click = is_primary_action_enabled(
        &state,
        on_play.is_some(),
        on_acquire.is_some(),
        on_pick_source.is_some(),
    ) || (opens_transfers && on_show_transfers.is_some());

    // Put `border-transparent` exclusively in non-playing branches so Tailwind cascade never
    // overrides `border-beet-leaf-solid/25` on the playing row.
    let row_surface = if is_offline_unavailable {
        "opacity-[0.42] bg-transparent border-transparent cursor-not-allowed"
    } else if is_playing {
        "bg-beet-surface-low border-beet-leaf-solid/25 hover:bg-beet-surface-high/60"
    } else if is_unowned_idle {
        "opacity-[0.78] border-transparent hover:opacity-100 hover:bg-beet-surface-low"
    } else {
        "border-transparent hover:bg-beet-surface-low"
    };

    let title_class = if is_playing {
        "text-beet-leaf-text"
    } else if is_offline_unavailable {
        "text-beet-text-disabled"
    } else {
        "text-beet-text-primary"
    };

    let show_art = cover_art_url
        .as_ref()
        .filter(|url| !url.is_empty() && failed_art_url.read().as_ref() != Some(*url))
        .cloned();

    let clean_album = album
        .as_deref()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string);

    let can_share = matches!(state, TrackRowState::Owned { .. }) && on_share.is_some();
    let can_delete_from_library = matches!(state, TrackRowState::Owned { .. }) && on_drop.is_some();

    let has_overflow_menu = on_play_next.is_some()
        || on_add_to_queue.is_some()
        || on_add_to_playlist.is_some()
        || can_share
        || on_move_up.is_some()
        || on_move_down.is_some()
        || on_remove_from_playlist.is_some()
        || can_delete_from_library
        || on_artist_click.is_some()
        || (on_album_click.is_some() && clean_album.is_some())
        || on_rate.is_some();

    let play_aria_label = match &state {
        TrackRowState::OfflineUnavailable => t.track_row_play_not_cached_aria(&title, &artist),
        TrackRowState::UnownedCatalog {
            acquiring_stage: Some(AcquireStageBadge::NeedsManualChoice { .. }),
        } => t.track_row_pick_source_aria(&title, &artist),
        TrackRowState::UnownedCatalog {
            acquiring_stage: Some(stage),
        } if stage.opens_transfers() => {
            format!("{title}, {artist}: {}", stage.badge_label_localized(t))
        }
        TrackRowState::UnownedCatalog { .. } => {
            t.track_row_acquire_play_artist_aria(&title, &artist)
        }
        _ if is_playing => t.track_row_now_playing_aria(&title, &artist),
        _ => t.track_row_play_by_artist_aria(&title, &artist),
    };

    let state_for_art = state.clone();
    let state_for_title = state.clone();
    let trigger_primary = move |st: &TrackRowState| {
        if !can_primary_click {
            return;
        }
        match st {
            TrackRowState::UnownedCatalog { acquiring_stage } => match acquiring_stage {
                Some(AcquireStageBadge::NeedsManualChoice { .. }) => {
                    if let Some(handler) = &on_pick_source {
                        handler.call(());
                    }
                }
                Some(stage) if stage.opens_transfers() => {
                    if let Some(handler) = &on_show_transfers {
                        handler.call(());
                    }
                }
                None | Some(AcquireStageBadge::Failed { .. } | AcquireStageBadge::InLibrary) => {
                    if let Some(handler) = &on_acquire {
                        handler.call(());
                    }
                }
                Some(_) => {}
            },
            TrackRowState::Owned { .. } | TrackRowState::PendingDiscovery { .. } => {
                if let Some(handler) = &on_play {
                    handler.call(());
                }
            }
            TrackRowState::OfflineUnavailable => {}
        }
    };

    let current_rating = match &state {
        TrackRowState::Owned { rating, .. } | TrackRowState::PendingDiscovery { rating, .. } => {
            (*rating).min(5)
        }
        _ => 0,
    };

    let artist_for_sub = artist.clone();
    let artist_for_menu = artist.clone();
    let album_for_sub = clean_album.clone();
    let album_for_menu = clean_album.clone();

    rsx! {
        div {
            role: "listitem",
            aria_disabled: if is_offline_unavailable { "true" } else { "false" },
            title: is_offline_unavailable.then_some(t.track_row_not_cached_offline()),
            class: "group relative flex items-center gap-2.5 sm:gap-3 px-2.5 sm:px-3 py-2 min-h-[56px] rounded-[8px] border transition-[background-color,border-color,opacity] duration-150 {row_surface} {class}",

            // Optional track number column
            if let Some(num) = track_number {
                TrackIndex { number: num }
            }

            // Primary Artwork Thumbnail Button (pointer convenience; title button is the single keyboard Tab stop)
            button {
                r#type: "button",
                tabindex: "-1",
                aria_hidden: "true",
                disabled: !can_primary_click,
                class: if can_primary_click {
                    "relative w-10 h-10 sm:w-11 sm:h-11 rounded-[6px] overflow-hidden bg-beet-surface shrink-0 flex items-center justify-center cursor-pointer border"
                } else {
                    "relative w-10 h-10 sm:w-11 sm:h-11 rounded-[6px] overflow-hidden bg-beet-surface shrink-0 flex items-center justify-center cursor-default border"
                },
                class: if is_playing {
                    "border-beet-leaf-solid/40"
                } else {
                    "border-beet-border-subtle"
                },
                onclick: move |_| trigger_primary(&state_for_art),
                if let Some(url) = show_art {
                    img {
                        src: "{url}",
                        alt: "",
                        class: "w-full h-full object-cover",
                        loading: "lazy",
                        decoding: "async",
                        onerror: move |_| failed_art_url.set(Some(url.clone())),
                    }
                } else {
                    IconMusic { size: 18, class: "text-beet-text-disabled".to_string() }
                }

                if can_primary_click || is_playing {
                    span {
                        class: if is_playing {
                            "absolute inset-0 bg-beet-canvas/60 flex items-center justify-center"
                        } else {
                            "absolute inset-0 bg-beet-canvas/60 opacity-0 group-hover:opacity-100 transition-opacity duration-150 flex items-center justify-center"
                        },
                        if is_playing {
                            span {
                                class: "flex items-end gap-[2px] h-3.5",
                                aria_hidden: "true",
                                span { class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar" }
                                span {
                                    class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                                    style: "animation-delay: 180ms;",
                                }
                                span {
                                    class: "w-[3px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                                    style: "animation-delay: 360ms;",
                                }
                            }
                        } else {
                            IconPlay {
                                size: 16,
                                filled: true,
                                class: "text-beet-text-primary ml-0.5".to_string(),
                            }
                        }
                    }
                }
            }

            // Track Title, Clickable Artist/Album, and Discovery Reason (generous flex-1 min-w-0)
            div { class: "flex-1 min-w-0",
                div { class: "flex items-center gap-1.5 min-w-0",
                    button {
                        r#type: "button",
                        disabled: !can_primary_click,
                        aria_label: "{play_aria_label}",
                        class: if can_primary_click {
                            "text-[14px] sm:text-[15px] font-medium leading-[1.35] truncate text-left cursor-pointer {title_class}"
                        } else {
                            "text-[14px] sm:text-[15px] font-medium leading-[1.35] truncate text-left cursor-default {title_class}"
                        },
                        onclick: move |_| trigger_primary(&state_for_title),
                        "{title}"
                    }
                    // Owned offline-cached status dot
                    if matches!(state, TrackRowState::Owned { is_offline_cached: true, .. }) {
                        span {
                            class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0",
                            title: t.player_available_offline(),
                            aria_label: t.player_available_offline(),
                        }
                    }
                    // Urgent expiry pill only (<= 3 days left) so normal list rows stay calm and uncramped.
                    if let TrackRowState::PendingDiscovery { days_remaining, .. } = &state {
                        if let Some(urgent) =
                            format_urgent_discovery_expiry_localized(*days_remaining, t)
                        {
                            span {
                                title: t.track_row_temp_discovery_tooltip(&urgent),
                                class: "hidden sm:inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/35 text-beet-gold tabular-nums-mono text-[11px] font-semibold shrink-0",
                                IconClock { size: 10 }
                                "{urgent}"
                            }
                        }
                    }
                }

                div { class: "flex items-center gap-1.5 mt-0.5 min-w-0 text-[12px] sm:text-[13px] text-beet-text-secondary",
                    if let Some(artist_cb) = on_artist_click {
                        button {
                            r#type: "button",
                            class: "shrink-0 max-w-[65%] sm:max-w-[45%] truncate hover:text-beet-text-primary hover:underline cursor-pointer text-left",
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                artist_cb.call(artist_for_sub.clone());
                            },
                            "{artist}"
                        }
                    } else {
                        span { class: "shrink-0 max-w-[65%] sm:max-w-[45%] truncate", "{artist}" }
                    }

                    if let Some(ref alb) = album_for_sub {
                        span { class: "text-beet-text-disabled shrink-0 hidden md:inline", "·" }
                        if let Some(album_cb) = on_album_click {
                            {
                                let alb_click = alb.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "hidden md:inline truncate hover:text-beet-text-primary hover:underline cursor-pointer text-left min-w-0",
                                        onclick: move |evt: MouseEvent| {
                                            evt.stop_propagation();
                                            album_cb.call(alb_click.clone());
                                        },
                                        "{alb}"
                                    }
                                }
                            }
                        } else {
                            span { class: "hidden md:inline truncate min-w-0", "{alb}" }
                        }
                    }

                    if let TrackRowState::PendingDiscovery {
                        days_remaining,
                        reason_label,
                        ..
                    } = &state
                    {
                        if let Some(urgent) =
                            format_urgent_discovery_expiry_localized(*days_remaining, t)
                        {
                            span {
                                title: t.track_row_temp_discovery_tooltip(&urgent),
                                class: "sm:hidden inline-flex items-center gap-1 px-1.5 py-0.5 rounded-full bg-beet-gold-surface border border-beet-gold/35 text-beet-gold tabular-nums-mono text-[11px] font-semibold shrink-0 leading-none",
                                IconClock { size: 10 }
                                "{urgent}"
                            }
                        }
                        if let Some(reason) = reason_label.as_deref().filter(|r| !r.trim().is_empty()) {
                            span { class: "hidden 2xl:inline-flex items-center gap-1 text-[11px] tabular-nums-mono text-beet-accent-text/90 truncate min-w-0",
                                "· {reason}"
                            }
                        }
                    }
                }
            }

            // Right-side state actions & telemetry (calm Spotify-grade density)
            div { class: "flex items-center gap-1.5 sm:gap-2 shrink-0",
                // Optional codec/bitrate telemetry badge
                if let Some(badge) = codec_badge.as_deref().filter(|b| !b.trim().is_empty()) {
                    span { class: "hidden md:inline-flex items-center px-2 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold tracking-wider",
                        "{badge}"
                    }
                }

                // Compact rating badge only when rated > 0 (full 5-star strip lives in Inspector & `...` menu)
                if current_rating > 0 {
                    span {
                        class: "inline-flex items-center gap-0.5 px-1.5 py-0.5 rounded-[6px] bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold shrink-0",
                        title: t.track_row_rated_stars_title(current_rating),
                        IconStar { size: 10, filled: true }
                        span { "{current_rating}" }
                    }
                }

                // State-specific controls
                match &state {
                    TrackRowState::Owned { starred, .. } => {
                        let is_starred = *starred;
                        rsx! {
                            if let Some(star_cb) = on_star {
                                button {
                                    r#type: "button",
                                    aria_pressed: if is_starred { "true" } else { "false" },
                                    aria_label: if is_starred {
                                        t.track_row_unfavorite_track_aria(&title)
                                    } else {
                                        t.track_row_favorite_track_aria(&title)
                                    },
                                    title: if is_starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                                    class: if is_starred {
                                        "min-w-[36px] min-h-[36px] w-[36px] h-[36px] sm:min-w-[32px] sm:min-h-[32px] sm:w-[32px] sm:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-accent-text hover:bg-beet-accent-surface transition-colors duration-150 cursor-pointer"
                                    } else {
                                        "min-w-[36px] min-h-[36px] w-[36px] h-[36px] sm:min-w-[32px] sm:min-h-[32px] sm:w-[32px] sm:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer"
                                    },
                                    onclick: move |evt| {
                                        evt.stop_propagation();
                                        star_cb.call(!is_starred);
                                    },
                                    IconHeart { size: 16, filled: is_starred }
                                }
                            }
                        }
                    }
                    TrackRowState::PendingDiscovery { .. } => {
                        rsx! {
                            div { class: "flex items-center gap-3",
                                if let Some(drop_cb) = on_drop {
                                    button {
                                        r#type: "button",
                                        aria_label: t.track_row_drop_track_aria(&title),
                                        title: t.player_drop_from_discovery(),
                                        class: "inline-flex items-center justify-center gap-1.5 w-10 h-10 sm:w-auto sm:h-8 sm:px-3 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary text-[12px] font-semibold transition-colors duration-150 cursor-pointer",
                                        onclick: move |evt| {
                                            evt.stop_propagation();
                                            drop_cb.call(());
                                        },
                                        IconThumbsDown { size: 14 }
                                        span { class: "hidden sm:inline", "{t.player_drop()}" }
                                    }
                                }
                                if let Some(keep_cb) = on_keep {
                                    button {
                                        r#type: "button",
                                        aria_label: t.track_row_keep_track_aria(&title),
                                        title: t.track_row_keep_permanent_title(),
                                        class: "inline-flex items-center justify-center gap-1.5 w-10 h-10 sm:w-auto sm:h-8 sm:px-3 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text hover:bg-beet-leaf-solid hover:text-beet-leaf-ink text-[12px] font-semibold transition-colors duration-150 cursor-pointer",
                                        onclick: move |evt| {
                                            evt.stop_propagation();
                                            keep_cb.call(());
                                        },
                                        IconCheck { size: 14 }
                                        span { class: "hidden sm:inline", "{t.player_keep()}" }
                                    }
                                }
                            }
                        }
                    }
                    TrackRowState::UnownedCatalog { acquiring_stage } => {
                        match acquiring_stage {
                            Some(stage) if stage.is_in_flight() => {
                                let label = stage.badge_label_localized(t);
                                rsx! {
                                    span { class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold tracking-wider",
                                        IconLoader { size: 13 }
                                        span { class: "truncate", "{label}" }
                                    }
                                }
                            }
                            Some(AcquireStageBadge::NeedsManualChoice { message }) => {
                                let tip = message
                                    .as_deref()
                                    .unwrap_or_else(|| t.track_row_pick_source_manual());
                                rsx! {
                                    if let Some(pick_cb) = on_pick_source {
                                        button {
                                            r#type: "button",
                                            title: "{tip}",
                                            aria_label: t.track_row_pick_source_track_aria(&title),
                                            class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-gold-surface border border-beet-gold/40 text-beet-gold hover:brightness-110 tabular-nums-mono text-[11px] font-semibold tracking-wider transition-[filter] duration-150 cursor-pointer",
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                pick_cb.call(());
                                            },
                                            IconSlidersHorizontal { size: 13 }
                                            span { class: "truncate", "{t.track_row_pick_source_upper()}" }
                                        }
                                    } else {
                                        span {
                                            title: "{tip}",
                                            class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-gold-surface border border-beet-gold/40 text-beet-gold tabular-nums-mono text-[11px] font-semibold tracking-wider",
                                            IconSlidersHorizontal { size: 13 }
                                            span { class: "truncate", "{t.track_row_pick_source_upper()}" }
                                        }
                                    }
                                }
                            }
                            Some(AcquireStageBadge::Failed { message }) => {
                                let tip = message
                                    .as_deref()
                                    .unwrap_or_else(|| t.track_row_acquire_failed_retry());
                                rsx! {
                                    if let Some(acquire_cb) = on_acquire {
                                        button {
                                            r#type: "button",
                                            title: "{tip}",
                                            aria_label: t.track_row_retry_acquiring_aria(&title),
                                            class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary tabular-nums-mono text-[11px] font-semibold tracking-wider transition-colors duration-150 cursor-pointer",
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                acquire_cb.call(());
                                            },
                                            IconRefreshCw { size: 13 }
                                            span { class: "truncate", "{t.track_row_retry_upper()}" }
                                        }
                                    } else {
                                        span {
                                            title: "{tip}",
                                            class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text tabular-nums-mono text-[11px] font-semibold tracking-wider",
                                            span { class: "truncate", "{t.track_row_failed_upper()}" }
                                        }
                                    }
                                }
                            }
                            Some(stage) if stage.opens_transfers() => rsx! {
                                button {
                                    r#type: "button",
                                    class: "inline-flex items-center min-h-[36px] sm:min-h-[32px] px-3 rounded-full border text-[12px] font-medium whitespace-nowrap hover:brightness-110 transition-[filter] duration-150 cursor-pointer",
                                    class: if *stage == AcquireStageBadge::Imported {
                                        "bg-beet-surface-high border-beet-border-default text-beet-text-secondary"
                                    } else {
                                        "bg-beet-gold-surface border-beet-gold/40 text-beet-gold"
                                    },
                                    onclick: move |evt| {
                                        evt.stop_propagation();
                                        if let Some(show) = &on_show_transfers {
                                            show.call(());
                                        }
                                    },
                                    "{stage.badge_label_localized(t)}"
                                }
                            },
                            Some(stage @ AcquireStageBadge::InLibrary) => rsx! {
                                span { class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] px-2 text-beet-leaf-text text-[12px] font-medium whitespace-nowrap",
                                    IconCheck { size: 14 }
                                    "{stage.badge_label_localized(t)}"
                                }
                            },
                            _ => {
                                rsx! {
                                    if let Some(acquire_cb) = on_acquire {
                                        button {
                                            r#type: "button",
                                            aria_label: t.track_row_acquire_play_track_aria(&title),
                                            title: t.track_row_acquire_and_play_lower(),
                                            class: "inline-flex items-center gap-1.5 min-h-[36px] sm:min-h-[32px] max-w-[150px] sm:max-w-none px-3 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-accent-surface hover:border-beet-accent/40 hover:text-beet-accent-text text-[12px] font-medium transition-colors duration-150 cursor-pointer",
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                acquire_cb.call(());
                                            },
                                            IconPlus { size: 14 }
                                            span { class: "hidden sm:inline truncate", "{t.track_row_acquire_and_play()}" }
                                            span { class: "sm:hidden truncate", "{t.player_play()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    TrackRowState::OfflineUnavailable => {
                        rsx! {
                            span { class: "inline-flex items-center gap-1 text-[11px] tabular-nums-mono text-beet-text-disabled",
                                IconWifiOff { size: 13 }
                                span { class: "hidden sm:inline", "{t.track_row_not_cached_short()}" }
                            }
                        }
                    }
                }

                // Duration in Commit Mono tabular-nums
                if let Some(secs) = duration_secs {
                    span { class: "hidden sm:inline-block w-11 text-right tabular-nums-mono text-[12px] text-beet-text-tertiary shrink-0",
                        "{format_duration(secs)}"
                    }
                }

                // Unified `...` overflow menu when row actions exist; standalone Info button otherwise
                if has_overflow_menu {
                    div {
                        class: "relative",
                        button {
                            id: "{trigger_id}",
                            r#type: "button",
                            aria_haspopup: "menu",
                            aria_expanded: if menu_open() { "true" } else { "false" },
                            aria_label: t.track_row_more_actions_for(&title),
                            title: t.track_row_more_actions(),
                            class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] sm:min-w-[32px] sm:min-h-[32px] sm:w-[32px] sm:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer",
                            onmounted: move |evt| {
                                trigger_el.set(Some(MenuTriggerRef(evt.data())));
                            },
                            onkeydown: move |evt: KeyboardEvent| {
                                if evt.key() == Key::ArrowDown && !menu_open() {
                                    evt.prevent_default();
                                    evt.stop_propagation();
                                    open_menu.call(open_upward);
                                } else if evt.key() == Key::Escape && menu_open() {
                                    evt.prevent_default();
                                    evt.stop_propagation();
                                    close_menu();
                                    restore_focus_to_trigger(trigger_el.read().clone());
                                }
                            },
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                if *menu_open.peek() {
                                    close_menu();
                                } else {
                                    open_menu.call(open_upward);
                                }
                            },
                            IconMoreHorizontal { size: 16 }
                        }

                        if menu_open() {
                            {
                                let menu_pos = if open_upward || flip_upward() {
                                    "bottom-full mb-1"
                                } else {
                                    "top-full mt-1"
                                };
                                let rating_header = on_rate.map(|rate_cb| {
                                    let rate_label = t.player_rate_track(&title);
                                    let strip_label = rate_label.clone();
                                    rsx! {
                                        div {
                                            role: "group",
                                            aria_label: "{rate_label}",
                                            class: "flex items-center justify-between gap-2 px-2.5 py-2 border-b border-beet-border-subtle mb-1",
                                            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                                                "{t.track_row_rate_short()}"
                                            }
                                            StarStrip {
                                                rating: current_rating,
                                                size: StarStripSize::Compact,
                                                on_rate: move |next| {
                                                    rate_cb.call(next);
                                                    close_menu();
                                                },
                                                aria_label: strip_label,
                                            }
                                        }
                                    }
                                });
                                rsx! {
                                    StudioMenu {
                                        aria_label: t.track_row_actions_for(&title),
                                        popover_class: format!(
                                            "absolute right-0 {menu_pos} z-50 w-56 max-h-[70vh] overflow-y-auto studio-scrollbar"
                                        ),
                                        header: rating_header,
                                        trigger_el: trigger_el.read().clone(),
                                        on_close: move |_| close_menu(),

                                        if let Some(play_next_cb) = on_play_next {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    play_next_cb.call(());
                                                    close_menu();
                                                },
                                                IconPlay { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.player_play_next()}" }
                                            }
                                        }

                                        if let Some(add_q_cb) = on_add_to_queue {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    add_q_cb.call(());
                                                    close_menu();
                                                },
                                                IconListMusic { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.player_add_to_queue()}" }
                                            }
                                        }

                                        if let Some(add_pl_cb) = on_add_to_playlist {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    add_pl_cb.call(());
                                                    close_menu();
                                                },
                                                IconListPlus { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.track_row_add_to_playlist()}" }
                                            }
                                        }

                                        if matches!(state, TrackRowState::Owned { .. }) {
                                            if let Some(share_cb) = on_share {
                                                button {
                                                    r#type: "button",
                                                    role: "menuitem",
                                                    class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                    onclick: move |_| {
                                                        share_cb.call(());
                                                        close_menu();
                                                    },
                                                    IconShare2 { size: 14, class: "text-beet-leaf-text".to_string() }
                                                    span { "{t.track_row_share_with_user()}" }
                                                }
                                            }
                                        }

                                        if let Some(artist_cb) = on_artist_click {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    artist_cb.call(artist_for_menu.clone());
                                                    close_menu();
                                                },
                                                IconUser { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.track_row_go_to_artist()}" }
                                            }
                                        }

                                        if let (Some(album_cb), Some(alb)) = (on_album_click, album_for_menu) {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    album_cb.call(alb.clone());
                                                    close_menu();
                                                },
                                                IconDisc3 { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.track_row_go_to_album()}" }
                                            }
                                        }

                                        if let Some(inspect_cb) = on_inspect {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    inspect_cb.call(());
                                                    close_menu();
                                                },
                                                IconInfo { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.player_track_inspector()}" }
                                            }
                                        }

                                        if on_move_up.is_some()
                                            || on_move_down.is_some()
                                            || on_remove_from_playlist.is_some()
                                            || can_delete_from_library
                                        {
                                            div { class: "my-1 border-t border-beet-border-subtle" }
                                        }

                                        if let Some(up_cb) = on_move_up {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    up_cb.call(());
                                                    close_menu();
                                                },
                                                IconChevronUp { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.track_row_move_up()}" }
                                            }
                                        }

                                        if let Some(down_cb) = on_move_down {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-text-primary hover:bg-beet-surface-highest text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    down_cb.call(());
                                                    close_menu();
                                                },
                                                IconChevronDown { size: 14, class: "text-beet-text-secondary".to_string() }
                                                span { "{t.track_row_move_down()}" }
                                            }
                                        }

                                        if let Some(rm_cb) = on_remove_from_playlist {
                                            button {
                                                r#type: "button",
                                                role: "menuitem",
                                                class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                                                onclick: move |_| {
                                                    rm_cb.call(());
                                                    close_menu();
                                                },
                                                IconTrash2 { size: 14 }
                                                span { "{t.track_row_remove_from_playlist()}" }
                                            }
                                        }

                                        if can_delete_from_library {
                                            if let Some(drop_cb) = on_drop {
                                                button {
                                                    r#type: "button",
                                                    role: "menuitem",
                                                    class: "w-full min-h-[38px] flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] text-[13px] text-beet-crimson-text hover:bg-beet-crimson-surface text-left cursor-pointer transition-colors",
                                                    onclick: move |_| {
                                                        drop_cb.call(());
                                                        close_menu();
                                                    },
                                                    IconTrash2 { size: 14 }
                                                    span { "{t.player_delete_from_library()}" }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(inspect_cb) = on_inspect {
                    button {
                        r#type: "button",
                        aria_label: t.track_row_inspect_track_aria(&title),
                        title: t.track_row_track_inspector_lower(),
                        class: "min-w-[36px] min-h-[36px] w-[36px] h-[36px] sm:min-w-[32px] sm:min-h-[32px] sm:w-[32px] sm:h-[32px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer",
                        onclick: move |evt| {
                            evt.stop_propagation();
                            inspect_cb.call(());
                        },
                        IconInfo { size: 16 }
                    }
                }
            }

            // Signature Soulbeet seam-light sweep while acquiring / importing / indexing
            if is_acquiring {
                div {
                    class: "beet-seam-light absolute inset-x-2 bottom-0 rounded-full pointer-events-none",
                    aria_hidden: "true",
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::failure::{Failure, FailureCode, RetryAdvice, Stage};

    #[test]
    fn formats_durations_in_mm_ss_and_h_mm_ss() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(222), "03:42");
        assert_eq!(format_duration(3661), "1:01:01");
    }

    #[test]
    fn formats_discovery_badges_consistently() {
        assert_eq!(format_urgent_discovery_expiry(Some(9)), None);
        assert_eq!(format_urgent_discovery_expiry(Some(4)), None);
        assert_eq!(format_urgent_discovery_expiry(Some(3)), Some("3d left".to_string()));
        assert_eq!(format_urgent_discovery_expiry(Some(0)), Some("Expires today".to_string()));
        assert_eq!(format_urgent_discovery_expiry(None), None);

        assert_eq!(format_discovery_badge(Some(9)), "Discovery");
        assert_eq!(format_discovery_badge(Some(2)), "Discovery · 2d left");
        assert_eq!(format_discovery_badge(Some(0)), "Discovery · Expires today");
        assert_eq!(format_discovery_badge(None), "Discovery");
    }

    #[test]
    fn maps_acquire_and_play_stages_including_manual_choice() {
        let acq = AcquireStageBadge::from_stage(&AcquireAndPlayStage::Acquiring {
            backend_id: "slskd".into(),
            backend_name: "Soulseek".into(),
            source: None,
            quality: Some("FLAC".into()),
        })
        .unwrap();
        assert!(acq.is_in_flight());
        assert_eq!(acq.badge_label(), "ACQUIRING · Soulseek · FLAC");

        let imp = AcquireStageBadge::from_stage(&AcquireAndPlayStage::Importing).unwrap();
        assert!(imp.is_in_flight());
        assert_eq!(imp.badge_label(), "IMPORTING…");

        let idx = AcquireStageBadge::from_stage(&AcquireAndPlayStage::Indexing).unwrap();
        assert!(idx.is_in_flight());
        assert_eq!(idx.badge_label(), "INDEXING…");

        let manual = AcquireStageBadge::from_stage(&AcquireAndPlayStage::NeedsManualChoice {
            search_id: "s1".into(),
            results: vec![],
            best_score: 0.4,
            threshold: 0.7,
        })
        .unwrap();
        assert!(!manual.is_in_flight());
        assert!(matches!(
            manual,
            AcquireStageBadge::NeedsManualChoice { .. }
        ));
        assert_eq!(manual.badge_label(), "PICK SOURCE");

        let ready = AcquireStageBadge::from_stage(&AcquireAndPlayStage::Ready {
            navidrome_song_id: Some("song-1".into()),
            codec: Some("FLAC".into()),
            is_lossy: false,
            already_owned: false,
            backend_id: None,
        });
        assert!(ready.is_none());

        let failed = AcquireStageBadge::from_stage(&AcquireAndPlayStage::Failed {
            failure: Failure::new(
                FailureCode::InvalidInput,
                Stage::SourceSearch,
                RetryAdvice::OtherSource,
                "No peer answered",
            ),
        })
        .unwrap();
        assert!(!failed.is_in_flight());
        assert_eq!(failed.badge_label(), "RETRY");
    }

    #[test]
    fn computes_primary_action_enabled_strictly_per_state() {
        // UnownedCatalog never falls back to on_play
        assert!(!is_primary_action_enabled(
            &TrackRowState::UnownedCatalog {
                acquiring_stage: None
            },
            true,
            false,
            false
        ));
        // Acquiring disables primary click even if callbacks exist
        assert!(!is_primary_action_enabled(
            &TrackRowState::UnownedCatalog {
                acquiring_stage: Some(AcquireStageBadge::Importing)
            },
            true,
            true,
            true
        ));
        // NeedsManualChoice enables primary click only with on_pick_source
        assert!(!is_primary_action_enabled(
            &TrackRowState::UnownedCatalog {
                acquiring_stage: Some(AcquireStageBadge::NeedsManualChoice { message: None })
            },
            true,
            true,
            false
        ));
        assert!(is_primary_action_enabled(
            &TrackRowState::UnownedCatalog {
                acquiring_stage: Some(AcquireStageBadge::NeedsManualChoice { message: None })
            },
            false,
            false,
            true
        ));
        // OfflineUnavailable is always disabled
        assert!(!is_primary_action_enabled(
            &TrackRowState::OfflineUnavailable,
            true,
            true,
            true
        ));
    }

    #[test]
    fn renders_valid_listitem_markup_and_non_interactive_status_fallbacks() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Rare Track".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::UnownedCatalog {
                        acquiring_stage: Some(AcquireStageBadge::Failed {
                            message: Some("Timed out".to_string()),
                        }),
                    },
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("role=\"listitem\""), "{html}");
        assert!(!html.contains("title=\"\""), "{html}");
        assert!(html.contains(">FAILED</span>"), "{html}");
        // Verify no <div> nested inside the primary <button>
        let btn_start = html.find("<button").unwrap();
        let btn_end = html[btn_start..].find("</button>").unwrap() + btn_start;
        assert!(!html[btn_start..btn_end].contains("<div"), "{html}");

        let mut dom_pick = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Ambiguous Track".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::UnownedCatalog {
                        acquiring_stage: Some(AcquireStageBadge::NeedsManualChoice {
                            message: None,
                        }),
                    },
                }
            }
        });
        dom_pick.rebuild_in_place();
        let html_pick = dioxus_ssr::render(&dom_pick);
        assert!(html_pick.contains("PICK SOURCE</span>"), "{html_pick}");
    }

    #[test]
    fn renders_star_ratings_for_owned_and_pending_discovery_rows() {
        let mut dom_readonly = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Rated Song".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::Owned {
                        is_offline_cached: false,
                        starred: false,
                        rating: 4,
                    },
                }
            }
        });
        dom_readonly.rebuild_in_place();
        let html_readonly = dioxus_ssr::render(&dom_readonly);
        assert!(
            html_readonly.contains("Rated 4 out of 5 stars"),
            "{html_readonly}"
        );

        let mut dom_disc = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Discovery Gem".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::PendingDiscovery {
                        days_remaining: Some(5),
                        reason_label: Some("Similar artist".to_string()),
                        rating: 5,
                    },
                    on_rate: |_| {},
                }
            }
        });
        dom_disc.rebuild_in_place();
        let html_disc = dioxus_ssr::render(&dom_disc);
        assert!(html_disc.contains("Rated 5 out of 5 stars"), "{html_disc}");
        assert!(html_disc.contains("More actions for Discovery Gem"), "{html_disc}");

        // Active playing row must not contain `border-transparent` which would override its active border.
        let mut dom_playing = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Playing Song".to_string(),
                    artist: "Artist".to_string(),
                    is_playing: true,
                }
            }
        });
        dom_playing.rebuild_in_place();
        let html_playing = dioxus_ssr::render(&dom_playing);
        assert!(html_playing.contains("border-beet-leaf-solid/25"), "{html_playing}");
        assert!(!html_playing.contains("border-transparent"), "{html_playing}");
    }

    #[test]
    fn renders_share_button_only_for_owned_tracks() {
        let mut owned_dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Owned Song".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::Owned {
                        is_offline_cached: false,
                        starred: false,
                        rating: 0,
                    },
                    on_share: |_| {},
                }
            }
        });
        owned_dom.rebuild_in_place();
        let owned_html = dioxus_ssr::render(&owned_dom);
        assert!(
            owned_html.contains("aria-label=\"More actions for Owned Song\""),
            "{owned_html}"
        );

        let mut disc_dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Discovery Song".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::PendingDiscovery {
                        days_remaining: Some(3),
                        reason_label: None,
                        rating: 0,
                    },
                    on_share: |_| {},
                }
            }
        });
        disc_dom.rebuild_in_place();
        let disc_html = dioxus_ssr::render(&disc_dom);
        assert!(
            !disc_html.contains("aria-label=\"More actions for Discovery Song\""),
            "{disc_html}"
        );
    }

    #[test]
    fn overflow_menu_flips_upward_when_near_viewport_bottom_or_forced() {
        assert!(should_flip_menu_upward(620.0, 800.0));
        assert!(!should_flip_menu_upward(400.0, 800.0));
        assert!(!should_flip_menu_upward(f64::NAN, 800.0));
        assert!(!should_flip_menu_upward(620.0, 0.0));

        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Bottom Track".to_string(),
                    artist: "Artist".to_string(),
                    on_play_next: |_| {},
                    open_upward: true,
                }
            }
        });
        let clicks = crate::listeners(&mut dom, "click");
        let trigger = *clicks.last().expect("overflow trigger click listener");
        crate::click(&mut dom, trigger);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("role=\"menu\""), "{html}");
        assert!(html.contains("bottom-full mb-1"), "{html}");
        assert!(html.contains("max-h-[70vh] overflow-y-auto"), "{html}");
        assert!(html.contains("rounded-[12px]"), "{html}");
        assert!(html.contains("rounded-[8px]"), "{html}");
        assert!(html.contains("min-h-[38px]"), "{html}");
    }

    #[test]
    fn owned_track_overflow_menu_renders_delete_from_library() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Owned Song".to_string(),
                    artist: "Artist".to_string(),
                    state: TrackRowState::Owned {
                        is_offline_cached: false,
                        starred: false,
                        rating: 0,
                    },
                    on_drop: |_| {},
                }
            }
        });
        let clicks = crate::listeners(&mut dom, "click");
        let trigger = *clicks.last().expect("overflow trigger click listener");
        crate::click(&mut dom, trigger);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("role=\"menu\""), "{html}");
        assert!(html.contains("Delete from Library"), "{html}");
    }

    #[test]
    fn rating_radiogroup_renders_as_sibling_outside_role_menu() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Rated Song".to_string(),
                    artist: "Artist".to_string(),
                    on_rate: |_| {},
                    on_play_next: |_| {},
                }
            }
        });
        let clicks = crate::listeners(&mut dom, "click");
        let trigger = *clicks.last().expect("overflow trigger click listener");
        crate::click(&mut dom, trigger);
        let html = dioxus_ssr::render(&dom);
        let group_idx = html.find("role=\"group\"").expect("rating group present");
        let rg_idx = html
            .find("role=\"radiogroup\"")
            .expect("StarStrip radiogroup present");
        let menu_idx = html.find("role=\"menu\"").expect("menu present");
        assert!(group_idx < rg_idx && rg_idx < menu_idx, "{html}");
    }

    #[test]
    fn track_index_renders_centered_tabular_nums_without_right_align() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackIndex { number: 1 }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("justify-center"), "{html}");
        assert!(html.contains("text-center"), "{html}");
        assert!(html.contains("tabular-nums-mono"), "{html}");
        assert!(!html.contains("text-right"), "{html}");
        assert!(html.contains(">1<"), "{html}");
    }

    #[test]
    fn no_ad_hoc_right_aligned_track_index_columns() {
        fn scan_dir(dir: &std::path::Path, violations: &mut Vec<String>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    scan_dir(&path, violations);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("rs") {
                    continue;
                }
                let Ok(content) = std::fs::read_to_string(&path) else {
                    continue;
                };
                for (line_idx, line) in content.lines().enumerate() {
                    let trimmed = line.trim();
                    if trimmed.starts_with("//") {
                        continue;
                    }
                    let has_narrow_right_col = (trimmed.contains("w-5 ")
                        || trimmed.contains("w-6 "))
                        && trimmed.contains("text-right")
                        && trimmed.contains("tabular-nums-mono");
                    if has_narrow_right_col {
                        violations.push(format!(
                            "{}:{}: use `ui::TrackIndex` instead of right-aligned narrow track number span: {}",
                            path.display(),
                            line_idx + 1,
                            trimmed
                        ));
                    }
                }
            }
        }

        let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = manifest_dir.parent().unwrap_or(manifest_dir);
        let mut violations = Vec::new();
        scan_dir(&manifest_dir.join("src"), &mut violations);
        scan_dir(&workspace_root.join("web/src"), &mut violations);
        assert!(
            violations.is_empty(),
            "Found ad-hoc right-aligned track index columns (use `ui::TrackIndex` instead):\n{}",
            violations.join("\n")
        );
    }
}
