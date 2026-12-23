use dioxus::prelude::*;
use shared::download::AcquireAndPlayStage;
use shared::transfers::{SongStatus, TransferProblem};
use soulbeet_i18n::{use_i18n, Locale, Translator};

use super::album_row::{use_row_presses, AlbumHeart, AlbumRow, ALBUM_ROW_BUTTON};
use crate::components::search::{InLibraryMark, ShowTransfersButton, SignPill};
use crate::{
    use_close_menu, use_decision_off, AlbumFacts, DecisionOff, DecisionSize, DecisionSong,
    DiscoveryDecision, IconAlertCircle, IconChevronDown, IconChevronUp, IconClock, IconCloudOff,
    IconDisc3, IconHeart, IconInfo, IconListMusic, IconListPlus, IconLoader, IconMusic, IconPlay,
    IconPlus, IconRefreshCw, IconShare2, IconSlidersHorizontal, IconStar, IconTrash2, IconUser,
    MenuTone, PlayerTrack, SongDecision, StarStrip, StarStripSize, StudioMenuButton,
    StudioMenuDivider, StudioMenuItem, WaitingSongs,
};

use super::song_rows::SONG_ROW;

/// What a song says that is not in the library, beside its tone.
const CATALOG_PILL: &str = "sm:h-[32px] gap-1.5 sm:px-3 tabular-nums-mono text-[11px] font-semibold tracking-wider";

/// The heart and the dots. On a phone their icons stand 8 px from the right end of the target.
const ROW_BUTTON: &str = "w-[44px] h-[44px] pl-[20px] pr-[8px] md:w-[32px] md:h-[32px] md:px-0 rounded-[8px]";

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

impl TrackRowState {
    /// How a list shows a song. With `offline_only` a song that is not on this device is grey.
    pub fn of(track: &PlayerTrack, offline_only: bool) -> Self {
        if offline_only && !track.is_offline_cached {
            Self::OfflineUnavailable
        } else if track.is_discovery {
            Self::PendingDiscovery {
                days_remaining: track.days_remaining,
                reason_label: track.reason_label.clone(),
                rating: track.rating,
            }
        } else {
            Self::Owned {
                is_offline_cached: track.is_offline_cached,
                starred: track.starred,
                rating: track.rating,
            }
        }
    }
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

/// For the element around the rows of a long numbered list: its numbers are as wide as the largest,
/// so that every cover stands on one line.
pub fn number_column(songs: usize) -> String {
    format!("--song-number: {}ch", songs.max(1).ilog10() + 1)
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
    /// The number starts where its column starts, in a row whose content stands on the page margin.
    #[props(default)]
    on_margin: bool,
) -> Element {
    rsx! {
        span {
            class: if on_margin { "min-w-[max(24px,var(--song-number,0px))]" } else { "justify-center min-w-6 w-6 text-center" },
            class: "inline-flex items-center tabular-nums-mono text-[12px] leading-none text-beet-text-tertiary shrink-0 select-none {class}",
            "{number}"
        }
    }
}

/// Three bars that move while a song plays, `bar` wide each. `still` holds them where they are.
#[component]
pub fn PlayingBars(
    bar: &'static str,
    #[props(into)] class: String,
    #[props(default)] still: bool,
) -> Element {
    // Not a class: the one of the animation comes later in the stylesheet and starts it again.
    let still = if still { "animation-play-state:paused;" } else { "" };
    rsx! {
        span { class: "inline-flex items-end shrink-0 {class}", aria_hidden: "true",
            // Below zero, so that bars which never moved have three heights as well.
            for delay in [0, -180, -360] {
                span {
                    key: "{delay}",
                    class: "{bar} h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                    style: "animation-delay:{delay}ms;{still}",
                }
            }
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
    /// The song of the row, and what its buttons ask for while it waits for a decision.
    #[props(default)]
    song: Option<DecisionSong>,
    #[props(default)] on_decide: Option<EventHandler<SongDecision>>,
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
    /// Left from an earlier question: dimmed, and it plays nothing. Its other buttons still work.
    #[props(default)]
    held: bool,
    /// On the page of its album: what the header says for all songs. The row shows what differs.
    #[props(default)]
    in_album: Option<AlbumFacts>,
    /// The song of the player, also while it is paused. Shown on the page of an album.
    #[props(default)]
    is_current: bool,
    #[props(default)] class: String,
) -> Element {
    let t = use_i18n();
    let mut failed_art_url = use_signal(|| None::<String>);
    let menu_open = use_signal(|| false);
    let presses = use_row_presses();
    let mut picked = use_hook(|| CopyValue::new(None::<Vec<String>>));
    let off = use_decision_off(song.as_ref().map(|song| song.ids.clone()).unwrap_or_default());
    if matches!(state, TrackRowState::PendingDiscovery { .. }) {
        picked.set(song.as_ref().map(|song| song.ids.clone()));
    }
    let song_ids = song.as_ref().map(|song| song.ids.clone());
    // A song kept here holds the places of its buttons as long as the row shows it.
    let decision = song.zip(on_decide).filter(|(song, _)| {
        picked.peek().as_ref().is_some_and(|ids| song.is(ids))
            && matches!(state, TrackRowState::PendingDiscovery { .. } | TrackRowState::Owned { .. })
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
    let can_primary_click = !held
        && (is_primary_action_enabled(
            &state,
            on_play.is_some(),
            on_acquire.is_some(),
            on_pick_source.is_some(),
        ) || (opens_transfers && on_show_transfers.is_some()));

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

    // A song may wait although nothing says so yet.
    let is_owned = matches!(state, TrackRowState::Owned { .. })
        && in_album
            .as_ref()
            .is_none_or(|facts| facts.waiting == WaitingSongs::Known);
    let can_share = is_owned && on_share.is_some();
    let can_delete_from_library = is_owned && on_drop.is_some();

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

    // Unified `...` overflow menu when row actions exist; standalone Info button otherwise
    let menu = rsx! {
        if has_overflow_menu {
            StudioMenuButton {
                label: t.track_row_more_actions_for(&title),
                class: if in_album.is_some() {
                    "{ALBUM_ROW_BUTTON} -mr-[10px] shrink-0 text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high"
                } else {
                    "{ROW_BUTTON} -mr-[10px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high"
                },
                size: 16,
                title: title.clone(),
                subtitle: artist.clone(),
                header: on_rate.map(|on_rate| rsx! {
                    RateInMenu {
                        label: t.player_rate_track(&title),
                        rating: current_rating,
                        off,
                        on_rate,
                    }
                }),
                open: menu_open,
                presses: in_album.is_some().then_some(presses),
                if menu_open() {
                    if let Some(play_next_cb) = on_play_next {
                        StudioMenuItem {
                            icon: rsx! { IconPlay { size: 16 } },
                            label: t.player_play_next(),
                            on_pick: move |()| play_next_cb.call(()),
                        }
                    }
                    if let Some(add_q_cb) = on_add_to_queue {
                        StudioMenuItem {
                            icon: rsx! { IconListMusic { size: 16 } },
                            label: t.player_add_to_queue(),
                            on_pick: move |()| add_q_cb.call(()),
                        }
                    }
                    if let Some(add_pl_cb) = on_add_to_playlist {
                        StudioMenuItem {
                            icon: rsx! { IconListPlus { size: 16 } },
                            label: t.track_row_add_to_playlist(),
                            on_pick: move |()| add_pl_cb.call(()),
                        }
                    }
                    if let Some(share_cb) = on_share.filter(|_| can_share) {
                        StudioMenuItem {
                            icon: rsx! { IconShare2 { size: 16 } },
                            label: t.track_row_share_with_user(),
                            on_pick: move |()| share_cb.call(()),
                        }
                    }
                    if let Some(artist_cb) = on_artist_click {
                        StudioMenuItem {
                            icon: rsx! { IconUser { size: 16 } },
                            label: t.track_row_go_to_artist(),
                            on_pick: move |()| artist_cb.call(artist_for_menu.clone()),
                        }
                    }
                    if let (Some(album_cb), Some(alb)) = (on_album_click, album_for_menu) {
                        StudioMenuItem {
                            icon: rsx! { IconDisc3 { size: 16 } },
                            label: t.track_row_go_to_album(),
                            on_pick: move |()| album_cb.call(alb.clone()),
                        }
                    }
                    if let Some(inspect_cb) = on_inspect {
                        StudioMenuItem {
                            icon: rsx! { IconInfo { size: 16 } },
                            label: t.player_track_inspector(),
                            on_pick: move |()| inspect_cb.call(()),
                        }
                    }
                    if on_move_up.is_some() || on_move_down.is_some() {
                        StudioMenuDivider {}
                    }
                    if let Some(up_cb) = on_move_up {
                        StudioMenuItem {
                            icon: rsx! { IconChevronUp { size: 16 } },
                            label: t.track_row_move_up(),
                            on_pick: move |()| up_cb.call(()),
                        }
                    }
                    if let Some(down_cb) = on_move_down {
                        StudioMenuItem {
                            icon: rsx! { IconChevronDown { size: 16 } },
                            label: t.track_row_move_down(),
                            on_pick: move |()| down_cb.call(()),
                        }
                    }
                    if on_remove_from_playlist.is_some() || can_delete_from_library {
                        StudioMenuDivider {}
                    }
                    if let Some(rm_cb) = on_remove_from_playlist {
                        StudioMenuItem {
                            icon: rsx! { IconTrash2 { size: 16 } },
                            label: t.track_row_remove_from_playlist(),
                            tone: MenuTone::Danger,
                            on_pick: move |()| rm_cb.call(()),
                        }
                    }
                    if let Some(drop_cb) = on_drop.filter(|_| can_delete_from_library) {
                        StudioMenuItem {
                            icon: rsx! { IconTrash2 { size: 16 } },
                            label: t.player_delete_from_library(),
                            tone: MenuTone::Danger,
                            says_why: off.is_some(),
                            on_pick: move |()| {
                                if DecisionOff::takes_a_press(off) {
                                    drop_cb.call(());
                                }
                            },
                        }
                    }
                }
            }
        } else if let Some(inspect_cb) = on_inspect {
            button {
                r#type: "button",
                aria_label: t.track_row_inspect_track_aria(&title),
                title: t.track_row_track_inspector_lower(),
                class: "{ROW_BUTTON} -mr-[10px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer",
                onclick: move |evt| {
                    evt.stop_propagation();
                    inspect_cb.call(());
                },
                IconInfo { size: 16 }
            }
        }
    };

    if let Some(facts) = in_album {
        return rsx! {
            AlbumRow {
                choices: song_ids.as_deref().and_then(|ids| facts.choices_of(ids)),
                facts,
                number: track_number,
                title: title.clone(),
                artist,
                format: codec_badge,
                duration_secs,
                rating: current_rating,
                is_playing,
                is_current,
                is_offline_cached: matches!(state, TrackRowState::Owned { is_offline_cached: true, .. }),
                is_unavailable: is_offline_unavailable,
                is_waiting: matches!(state, TrackRowState::PendingDiscovery { .. }),
                presses,
                can_play: can_primary_click,
                on_play: move |()| trigger_primary(&state_for_title),
                on_artist_click,
                choice: match decision {
                    Some((song, on_decide)) => rsx! {
                        // Its circles end where the heart icons of the other songs do.
                        DiscoveryDecision { song, size: DecisionSize::Row, on_decide, class: "mr-[8px]" }
                    },
                    None => rsx! { AlbumHeart { title, state, off, on_star, presses } },
                },
                menu,
            }
        };
    }

    rsx! {
        div {
            role: "listitem",
            aria_disabled: if is_offline_unavailable { "true" } else { "false" },
            title: is_offline_unavailable.then_some(t.track_row_not_cached_offline()),
            class: "group @container/row relative {SONG_ROW} transition-[background-color,border-color,opacity] duration-150 {row_surface} {class}",

            // Optional track number column
            if let Some(num) = track_number {
                TrackIndex { number: num, on_margin: true }
            }

            // Primary Artwork Thumbnail Button (pointer convenience; title button is the single keyboard Tab stop)
            button {
                r#type: "button",
                tabindex: "-1",
                aria_hidden: "true",
                disabled: !can_primary_click,
                class: if can_primary_click {
                    "relative w-[44px] h-[44px] rounded-[6px] overflow-hidden bg-beet-surface shrink-0 flex items-center justify-center cursor-pointer border"
                } else {
                    "relative w-[44px] h-[44px] rounded-[6px] overflow-hidden bg-beet-surface shrink-0 flex items-center justify-center cursor-default border"
                },
                class: if is_playing {
                    "border-beet-leaf-solid/40"
                } else {
                    "border-beet-border-subtle"
                },
                class: if held { "opacity-70" },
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
                            PlayingBars { bar: "w-[3px]", class: "gap-[2px] h-3.5" }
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
            div {
                class: "flex-1 min-w-0",
                class: if held { "opacity-70" },
                div { class: "flex items-center gap-1.5 min-w-0",
                    button {
                        r#type: "button",
                        disabled: !can_primary_click,
                        aria_label: "{play_aria_label}",
                        class: if can_primary_click {
                            "text-[15px] font-semibold leading-[20px] truncate text-left cursor-pointer {title_class}"
                        } else {
                            "text-[15px] font-semibold leading-[20px] truncate text-left cursor-default {title_class}"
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

                div { class: "flex items-center gap-1.5 min-w-0 text-[13px] leading-[18px] text-beet-text-secondary",
                    if let Some(artist_cb) = on_artist_click {
                        button {
                            r#type: "button",
                            class: "min-w-0 md:shrink-0 md:max-w-[45%] truncate hover:text-beet-text-primary hover:underline cursor-pointer text-left",
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                artist_cb.call(artist_for_sub.clone());
                            },
                            "{artist}"
                        }
                    } else {
                        span { class: "min-w-0 md:shrink-0 md:max-w-[45%] truncate", "{artist}" }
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
            div { class: "flex items-center md:gap-[8px] shrink-0",
                // Optional codec/bitrate telemetry badge
                if let Some(badge) = codec_badge.as_deref().filter(|b| !b.trim().is_empty()) {
                    span { class: "hidden md:inline-flex items-center px-2 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold tracking-wider",
                        "{badge}"
                    }
                }

                // Compact rating badge only when rated > 0 (full 5-star strip lives in Inspector & `...` menu)
                if current_rating > 0 {
                    span {
                        class: "inline-flex items-center gap-0.5 mr-[4px] md:mr-0 px-1.5 py-0.5 rounded-[6px] bg-beet-gold-surface border border-beet-gold/30 text-beet-gold tabular-nums-mono text-[11px] font-semibold shrink-0",
                        title: t.track_row_rated_stars_title(current_rating),
                        IconStar { size: 10, filled: true }
                        span { "{current_rating}" }
                    }
                }

                // State-specific controls
                match &state {
                    _ if decision.is_some() => {
                        rsx! {
                            if let Some((song, on_decide)) = decision {
                                DiscoveryDecision { song, size: DecisionSize::Row, on_decide }
                            }
                        }
                    }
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
                                    aria_disabled: off.map(|_| "true"),
                                    class: "aria-disabled:opacity-40 aria-disabled:cursor-default",
                                    class: if is_starred {
                                        "{ROW_BUTTON} inline-flex items-center justify-center text-beet-accent-text hover:bg-beet-accent-surface transition-colors duration-150 cursor-pointer"
                                    } else {
                                        "{ROW_BUTTON} inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high transition-colors duration-150 cursor-pointer"
                                    },
                                    onclick: move |evt| {
                                        evt.stop_propagation();
                                        if DecisionOff::takes_a_press(off) {
                                            star_cb.call(!is_starred);
                                        }
                                    },
                                    IconHeart { size: 16, filled: is_starred }
                                }
                            }
                        }
                    }
                    TrackRowState::PendingDiscovery { .. } => rsx! {},
                    TrackRowState::UnownedCatalog { acquiring_stage } => {
                        match acquiring_stage {
                            Some(stage) if stage.is_in_flight() => {
                                rsx! {
                                    SignPill {
                                        sign: rsx! { IconLoader { size: 13 } },
                                        words: stage.badge_label_localized(t),
                                        class: "{CATALOG_PILL} bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text",
                                    }
                                }
                            }
                            Some(AcquireStageBadge::NeedsManualChoice { message }) => rsx! {
                                SignPill {
                                    sign: rsx! { IconSlidersHorizontal { size: 13 } },
                                    words: t.track_row_pick_source_upper(),
                                    name: t.track_row_pick_source_track_aria(&title),
                                    tip: (message.clone()).unwrap_or_else(|| t.track_row_pick_source_manual().to_string()),
                                    class: "{CATALOG_PILL} bg-beet-gold-surface border border-beet-gold/40 text-beet-gold hover:brightness-110 transition-[filter] duration-150",
                                    onclick: on_pick_source,
                                }
                            },
                            Some(AcquireStageBadge::Failed { message }) => {
                                let (sign, words, name) = match on_acquire {
                                    Some(_) => (
                                        rsx! { IconRefreshCw { size: 13 } },
                                        t.track_row_retry_upper(),
                                        t.track_row_retry_acquiring_aria(&title),
                                    ),
                                    None => (
                                        rsx! { IconAlertCircle { size: 13 } },
                                        t.track_row_failed_upper(),
                                        t.downloads_state_failed().to_string(),
                                    ),
                                };
                                rsx! {
                                    SignPill {
                                        sign,
                                        words,
                                        name,
                                        tip: (message.clone()).unwrap_or_else(|| t.track_row_acquire_failed_retry().to_string()),
                                        class: "{CATALOG_PILL} bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary transition-colors duration-150",
                                        onclick: on_acquire,
                                    }
                                }
                            }
                            Some(stage) if stage.opens_transfers() => rsx! {
                                ShowTransfersButton {
                                    imported: *stage == AcquireStageBadge::Imported,
                                    on_show: on_show_transfers,
                                    class: "sm:h-[32px]",
                                }
                            },
                            Some(AcquireStageBadge::InLibrary) => rsx! {
                                InLibraryMark { class: "sm:h-[32px]" }
                            },
                            _ => rsx! {
                                if let Some(acquire) = on_acquire {
                                    SignPill {
                                        sign: rsx! { IconPlus { size: 14 } },
                                        words: t.track_row_acquire_and_play(),
                                        name: t.track_row_acquire_play_track_aria(&title),
                                        tip: t.track_row_acquire_and_play_lower().to_string(),
                                        class: "sm:h-[32px] gap-1.5 sm:px-3 bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-accent-surface hover:border-beet-accent/40 hover:text-beet-accent-text text-[12px] font-medium transition-colors duration-150",
                                        onclick: acquire,
                                    }
                                }
                            },
                        }
                    }
                    TrackRowState::OfflineUnavailable => {
                        rsx! {
                            span { class: "inline-flex items-center gap-1 text-[11px] tabular-nums-mono text-beet-text-disabled",
                                IconCloudOff { size: 13 }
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

                {menu}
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

/// The rating of a song, above the entries of its menu.
#[component]
fn RateInMenu(
    label: String,
    rating: u8,
    off: Option<DecisionOff>,
    on_rate: EventHandler<u8>,
) -> Element {
    let t = use_i18n();
    let close = use_close_menu();
    rsx! {
        div {
            role: "group",
            aria_label: "{label}",
            class: "flex items-center justify-between gap-[8px] px-[10px] min-h-[44px] shrink-0",
            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                "{t.track_row_rate_short()}"
            }
            StarStrip {
                rating,
                size: StarStripSize::Compact,
                // The last star, not its target, ends where the line does.
                class: "-mr-[calc((1.5rem-12px)/2)] [@media(hover:none)]:-mr-[calc((2.25rem-12px)/2)]",
                off,
                on_rate: move |next| {
                    close.call(());
                    on_rate.call(next);
                },
                aria_label: label.clone(),
            }
        }
        StudioMenuDivider {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{SongRowsLoading, SONG_ROWS};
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
    fn a_held_row_plays_nothing_and_keeps_its_other_buttons() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                for held in [false, true] {
                    TrackRow {
                        key: "{held}",
                        title: if held { "Kiln Weather" } else { "Moth Lantern" },
                        artist: "Marrow Choir",
                        state: TrackRowState::default(),
                        held,
                        on_play: |_| {},
                        on_star: |_| {},
                        on_add_to_queue: |_| {},
                    }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let (free, held) = html.split_at(html.rfind("role=\"listitem\"").unwrap());
        assert!(!free.contains("disabled=true"), "{free}");
        assert!(!free.contains("opacity-70"), "{free}");
        assert_eq!(held.matches("disabled=true").count(), 2, "cover and title: {held}");
        assert_eq!(held.matches("opacity-70").count(), 2, "{held}");
        let buttons = |html: &str| html.matches("<button").count();
        assert_eq!(buttons(free), buttons(held));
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
    fn a_list_shows_a_song_as_what_it_is() {
        let mut track = PlayerTrack { rating: 4, starred: true, ..Default::default() };
        assert!(matches!(TrackRowState::of(&track, false), TrackRowState::Owned { starred: true, rating: 4, .. }));
        assert_eq!(TrackRowState::of(&track, true), TrackRowState::OfflineUnavailable);
        track.is_discovery = true;
        track.days_remaining = Some(3);
        assert!(matches!(
            TrackRowState::of(&track, false),
            TrackRowState::PendingDiscovery { days_remaining: Some(3), rating: 4, .. }
        ));
    }

    #[test]
    fn a_row_shows_the_decision_only_for_a_song_that_waits_or_was_kept_here() {
        #[derive(Clone, PartialEq)]
        struct Row {
            discovery: bool,
            decides: bool,
        }
        fn state(discovery: bool) -> TrackRowState {
            if discovery {
                TrackRowState::PendingDiscovery { days_remaining: None, reason_label: None, rating: 0 }
            } else {
                TrackRowState::default()
            }
        }
        let render = |row: Row| {
            let mut dom = VirtualDom::new_with_props(
                |row: Row| {
                    let song = DecisionSong {
                        ids: vec!["song".into()],
                        discovery: row.discovery,
                        favorite: false,
                    };
                    rsx! {
                        TrackRow {
                            title: "Paper Cranes",
                            artist: "Vela Norte",
                            state: state(row.discovery),
                            song: row.decides.then_some(song),
                            on_decide: |_| {},
                            on_star: |_| {},
                        }
                    }
                },
                row,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let waits = render(Row { discovery: true, decides: true });
        assert_eq!(waits.matches("data-decision").count(), 1, "{waits}");
        assert!(waits.contains("@max-[560px]/row:hidden"), "{waits}");
        for (discovery, decides) in [(true, false), (false, true), (false, false)] {
            let html = render(Row { discovery, decides });
            assert!(!html.contains("data-decision"), "{html}");
        }
    }

    /// The rows of a list while the TV that plays "there" cannot be reached.
    #[test]
    fn the_buttons_of_a_song_are_off_in_every_list_while_its_device_is_away() {
        let render = |id: &'static str, discovery: bool, away: bool| {
            let mut dom = VirtualDom::new_with_props(
                |(id, discovery, away): (&'static str, bool, bool)| {
                    let state = use_signal(|| {
                        let mut state = crate::PlayerState::default();
                        let track = PlayerTrack { id: "there".into(), ..Default::default() };
                        state.hydrate_restored_session(vec![track], 0, crate::PlaybackStatus::Playing);
                        state.remote_device_id = Some("tv".into());
                        state.remote_away = away;
                        state
                    });
                    let (pos, dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
                    let offline = crate::use_offline_only_memo(state);
                    use_context_provider(|| {
                        crate::PlayerContext::new(state, pos, dur, offline, Callback::new(|_| {}))
                    });
                    let track = PlayerTrack { id: id.into(), is_discovery: discovery, ..Default::default() };
                    rsx! {
                        TrackRow {
                            title: "Paper Cranes",
                            artist: "Vela Norte",
                            state: TrackRowState::of(&track, false),
                            song: DecisionSong::from(&track),
                            on_decide: |_| {},
                            on_star: |_| {},
                        }
                    }
                },
                (id, discovery, away),
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom).matches("aria-disabled=\"true\"").count()
        };
        for (id, discovery, away, off) in [
            ("there", true, true, 3),
            ("there", false, true, 1),
            ("there", true, false, 0),
            ("there", false, false, 0),
            ("another", true, true, 0),
            ("another", false, true, 0),
        ] {
            assert_eq!(render(id, discovery, away), off, "{id} discovery {discovery} away {away}");
        }
    }

    #[test]
    fn deleting_from_the_row_menu_is_off_while_the_device_of_the_song_is_away() {
        use crate::components::simple::{click, click_and_find, listeners};
        thread_local! {
            static PRESSED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        }
        for (away, off) in [(true, 1), (false, 0)] {
            PRESSED.set(0);
            let mut dom = VirtualDom::new_with_props(
                |away: bool| {
                    let track = PlayerTrack { id: "there".into(), ..Default::default() };
                    let playing = track.clone();
                    let state = use_signal(|| {
                        let mut state = crate::PlayerState::default();
                        state.hydrate_restored_session(vec![playing], 0, crate::PlaybackStatus::Playing);
                        state.remote_device_id = Some("tv".into());
                        state.remote_away = away;
                        state
                    });
                    let (pos, dur) = (use_signal(|| 0.0), use_signal(|| 0.0));
                    let offline = crate::use_offline_only_memo(state);
                    use_context_provider(|| {
                        crate::PlayerContext::new(state, pos, dur, offline, Callback::new(|_| {}))
                    });
                    rsx! {
                        TrackRow {
                            title: "Paper Cranes",
                            artist: "Vela Norte",
                            state: TrackRowState::of(&track, false),
                            song: DecisionSong::from(&track),
                            on_drop: |_| PRESSED.set(PRESSED.get() + 1),
                        }
                    }
                },
                away,
            );
            let dots = *listeners(&mut dom, "click").last().unwrap();
            let entries = click_and_find(&mut dom, dots, "click");
            let html = dioxus_ssr::render(&dom);
            assert_eq!(html.matches("aria-disabled=true").count(), off, "{html}");
            click(&mut dom, *entries.last().unwrap());
            assert_eq!(PRESSED.get(), 1, "the answer says why nothing is deleted");
        }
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
    fn what_takes_a_song_away_stands_last_behind_a_line_of_its_own() {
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
                    on_play_next: |_| {},
                    on_move_down: |_| {},
                    on_remove_from_playlist: |_| {},
                    on_drop: |_| {},
                }
            }
        });
        let trigger = *crate::listeners(&mut dom, "click").last().unwrap();
        crate::click(&mut dom, trigger);
        let html = dioxus_ssr::render(&dom);
        let at = |text: &str| html.find(text).unwrap_or_else(|| panic!("{text} in {html}"));
        let lines: Vec<_> = html.match_indices("role=\"separator\"").map(|(i, _)| i).collect();
        let [moves, danger] = lines[..] else {
            panic!("one line before the moves, one before the red entries: {html}")
        };
        assert!(at("Play Next") < moves && moves < at("Move Down"), "{html}");
        assert!(at("Move Down") < danger && danger < at("Remove from Playlist"), "{html}");
        assert!(at("Remove from Playlist") < at("Delete from Library"), "{html}");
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
    fn a_number_is_as_wide_as_the_largest_of_its_list() {
        for (songs, digits) in [(0, 1), (9, 1), (999, 3), (1_000, 4), (50_000, 5)] {
            assert_eq!(number_column(songs), format!("--song-number: {digits}ch"));
        }
    }

    #[test]
    fn numbers_covers_and_dots_of_a_row_stand_where_its_inside_starts_and_ends() {
        let mut dom = VirtualDom::new(|| {
            rsx! {
                TrackRow {
                    title: "Undertow",
                    artist: "Low Tide Social",
                    track_number: 7,
                    state: TrackRowState::Owned { is_offline_cached: false, starred: true, rating: 4 },
                    on_star: |_| {},
                    on_play_next: |_| {},
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        // Inset and border of the row are what a list on a page lets its rows reach past the margin.
        assert!(html.contains("px-[9px] md:px-[12px]") && SONG_ROWS.contains("-mx-[10px] md:-mx-[13px]"), "{html}");
        let number = &html[..html.find(">7<").expect("the number")];
        let number = &number[number.rfind("<span").unwrap()..];
        assert!(!number.contains("justify-center") && number.contains("var(--song-number,0px)"), "{html}");
        assert!(html.contains("-mr-[10px]"), "the dots end past the inside of the row: {html}");
        let loading = dioxus_ssr::render_element(rsx! { SongRowsLoading { label: "Loading" } });
        assert!(html.contains(SONG_ROW) && loading.contains(SONG_ROW), "one size: {loading}");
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
