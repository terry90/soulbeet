//! Reusable Refined Midnight Studio 3-pane listening & curation UI components.
//!
//! Designed to be shared identically between `web` (`dioxus-web`) and `desktop` (`dioxus-desktop`).

pub mod collection_actions;
pub mod command_palette;
pub mod cover_image;
mod device_commands;
mod device_words;
mod devices;
pub mod discovery_decision;
pub mod i18n;
pub mod lyrics;
mod lyrics_fill;
pub mod menu;
mod music_strip;
pub mod now_playing;
mod palette_key;
pub mod playback_failure;
pub mod player_bar;
mod queue_move;
mod queue_panel;
mod queue_row;
pub mod right_drawer;
pub mod share_modal;
pub mod share_people;
pub mod shared_music;
pub mod shell;
pub mod shortcuts_modal;
pub mod undo_queue;
mod wide_bar;
pub mod waiting_removals;

pub use collection_actions::{use_collection_presses, CollectionActions, CollectionCircle};
pub use command_palette::{
    filter_palette_commands, is_undo_chord, should_ignore_shortcut_target, CommandPalette,
    PaletteCategory, PaletteCommand,
};
pub use cover_image::{ArtFallbackKind, CoverImage, PlaylistArtwork};
pub use device_commands::{device_command, device_commands};
pub use devices::members::MemberRemote;
pub use device_words::{DeviceNames, Elsewhere, MusicPlace, PlaceMark, Shown, ThisDevice};
pub use discovery_decision::{DecisionSize, DiscoveryDecision};
pub use i18n::{
    discovery_days_remaining, format_candidate_reason, format_daily_mix_tags, format_decade_label,
    format_mix_subtitle, format_mix_title, format_mix_window_badge, format_rolling_profile_label,
    percent_encode_param, subsonic_cover_art_url, subsonic_rest_url, subsonic_stream_url,
    subsonic_stream_url_transcode, web_cover_art_url, AUTOPLAY_BLOCKED_RESUME_LABEL,
    AUTOPLAY_BLOCKED_RESUME_TOOLTIP, DISCOVERY_PREVIEW_BADGE_LABEL,
    DISCOVERY_PREVIEW_BADGE_TOOLTIP,
};
pub use lyrics::{
    find_active_lyric_line, normalize_track_lyrics, parse_lrc_lines, LyricsPanel,
    NormalizedLyricLine,
};
pub use menu::{
    restore_focus_to_trigger, use_close_menu, MenuTone, MenuTriggerRef, StudioMenu,
    StudioMenuButton, StudioMenuDivider, StudioMenuItem,
};
pub use playback_failure::{
    playback_failure_detail, playback_notice_label, PlayButton, PlaybackNoticeLine,
};
pub use player_bar::{ConnectEqBars, ConnectHubStatus, DevicePlatformIcon, StudioPlayerBar};
pub use right_drawer::{use_is_overlay_viewport, DrawerTab, StudioRightDrawer};
pub use share_modal::{ShareButton, ShareModal, ShareModalTarget};
pub use share_people::{ShareOutcome, SharePeople, SharePeopleState, SharePerson};
pub use shared_music::{ShareDirection, SharedMusicMessage};
pub use shell::{
    classify_local_playlist_category, classify_playlist_category, PlaylistCategory,
    SidebarPlaylistItem, StudioMobileNav, StudioNavSection, StudioSidebar, StudioTopBar,
};
pub use shortcuts_modal::ShortcutsModal;
pub use undo_queue::{
    use_decision_off, use_pending_drops, withdraw_removals, DecisionOff, OtherDevice, PendingDropItem,
    PendingDropQueue, Removal, SongRemovals,
};
pub use waiting_removals::{not_removed_notice, still_in_library, WaitingRemovals};
