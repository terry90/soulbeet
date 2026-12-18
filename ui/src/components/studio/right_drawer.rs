//! Collapsible 320px right contextual studio drawer (`Queue` / `Lyrics` / `Inspector`).

use dioxus::prelude::*;
use shared::client::{DeleteGuardPreview, TrackLyrics};
use shared::endless::EndlessFeel;
use shared::vibe::{SimilarLibraryTrack, TrackSoundProfile};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    classify_guard_mode, format_duration, protection_kind_label, use_player, CoverArtMode,
    GuardModalMode, IconCheck, IconChevronDown, IconChevronUp, IconInfo, IconListMusic,
    IconListPlus, IconLoader, IconMic2, IconPencil, IconPlay, IconRadio, IconRefreshCw, IconShare2,
    IconShieldAlert, IconShieldCheck, IconSparkles, IconThumbsDown, IconTrash2, IconX, PlayerTrack,
    RepeatMode, StarStrip, StarStripSize, TrackSoundProfileSection,
};

use super::{ArtFallbackKind, CoverImage, LyricsPanel};

/// Segmented contextual drawer tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    Queue,
    Lyrics,
    Inspector,
}

impl DrawerTab {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Queue => "Queue",
            Self::Lyrics => "Lyrics",
            Self::Inspector => "Inspector",
        }
    }

    pub fn label_localized(self, t: Translator) -> &'static str {
        match self {
            Self::Queue => t.player_queue_short(),
            Self::Lyrics => t.player_lyrics(),
            Self::Inspector => t.player_inspector_tab(),
        }
    }
}

fn endless_feel_label(feel: EndlessFeel, t: Translator) -> &'static str {
    match feel {
        EndlessFeel::Tight => t.player_endless_feel_tight(),
        EndlessFeel::Balanced => t.player_endless_feel_balanced(),
        EndlessFeel::Adventurous => t.player_endless_feel_adventurous(),
    }
}

/// Returns `(role, aria_modal)` attributes for the right contextual drawer.
///
/// On `< xl` overlay viewports the drawer behaves as a modal slide-over dialog;
/// on `xl+` desktop viewports it docks inline as a non-modal `<aside>` landmark rail
/// so global keyboard shortcuts remain active while the rail is open.
fn drawer_dialog_attrs(is_overlay: bool) -> (Option<&'static str>, Option<&'static str>) {
    if is_overlay {
        (Some("dialog"), Some("true"))
    } else {
        (None, None)
    }
}

#[cfg(target_arch = "wasm32")]
struct MediaQueryListenerGuard {
    mql: web_sys::MediaQueryList,
    cb: wasm_bindgen::closure::Closure<dyn FnMut()>,
}

#[cfg(target_arch = "wasm32")]
impl Drop for MediaQueryListenerGuard {
    fn drop(&mut self) {
        use wasm_bindgen::JsCast;
        let _ = self
            .mql
            .remove_event_listener_with_callback("change", self.cb.as_ref().unchecked_ref());
    }
}

/// Tracks whether the viewport is currently below the Tailwind `xl` breakpoint (`max-width: 1279px`),
/// defaulting to `false` (docked desktop landmark rail) on SSR and desktop viewports.
pub fn use_is_overlay_viewport() -> Signal<bool> {
    #[cfg(target_arch = "wasm32")]
    {
        let initial = web_sys::window()
            .and_then(|w| w.match_media("(max-width: 1279px)").ok().flatten())
            .is_some_and(|mql| mql.matches());
        let mut is_overlay = use_signal(move || initial);
        use_hook(move || {
            use wasm_bindgen::closure::Closure;
            use wasm_bindgen::JsCast;

            let mql = web_sys::window()?
                .match_media("(max-width: 1279px)")
                .ok()
                .flatten()?;
            let mql_for_cb = mql.clone();
            let runtime = dioxus::core::Runtime::current();
            let scope_id = dioxus::core::current_scope_id();
            let cb = Closure::<dyn FnMut()>::new(move || {
                runtime.in_scope(scope_id, || {
                    is_overlay.set(mql_for_cb.matches());
                });
            });
            let _ = mql.add_event_listener_with_callback("change", cb.as_ref().unchecked_ref());
            Some(std::rc::Rc::new(MediaQueryListenerGuard { mql, cb }))
        });
        is_overlay
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        use_signal(|| false)
    }
}

/// 320px right contextual studio drawer (inline on `xl+`, slide-over overlay on smaller viewports).
#[component]
pub fn StudioRightDrawer(
    active_tab: Option<DrawerTab>,
    on_select_tab: EventHandler<DrawerTab>,
    on_close: EventHandler<()>,
    #[props(default)] inspected_track: Option<PlayerTrack>,
    #[props(default)] lyrics: Vec<TrackLyrics>,
    #[props(default)] lyrics_loading: bool,
    #[props(default)] lyrics_fetched: bool,
    #[props(default)] lyrics_error: Option<String>,
    on_fetch_lyrics: EventHandler<()>,
    #[props(default)] guard_preview: Option<DeleteGuardPreview>,
    #[props(default)] guard_loading: bool,
    on_refresh_guard: EventHandler<String>,
    on_open_guard_modal: EventHandler<PlayerTrack>,
    on_keep: EventHandler<PlayerTrack>,
    on_drop: EventHandler<PlayerTrack>,
    on_rate: EventHandler<(PlayerTrack, u8)>,
    on_start_radio: EventHandler<PlayerTrack>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_album_click: Option<EventHandler<String>>,
    #[props(default)] on_save_queue_as_playlist: Option<EventHandler<()>>,
    #[props(default)] on_share: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_fix_metadata: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_toggle_endless: Option<EventHandler<bool>>,
    #[props(default)] on_change_endless_feel: Option<EventHandler<EndlessFeel>>,
    #[props(default)] on_refresh_endless: Option<EventHandler<()>>,
    #[props(default)] sound_profile: Option<TrackSoundProfile>,
    #[props(default)] sound_profile_loading: bool,
    #[props(default)] sound_profile_error: Option<String>,
    #[props(default)] sound_profile_offline: bool,
    #[props(default)] cover_art_mode: CoverArtMode,
    #[props(default)] on_retry_sound_profile: Option<EventHandler<String>>,
    #[props(default)] on_play_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_play_next_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_drift_from_here: Option<EventHandler<(PlayerTrack, Vec<SimilarLibraryTrack>)>>,
    #[props(default)] on_jump_to_style: Option<EventHandler<String>>,
    #[props(default)] on_play_inspected: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_play_next_inspected: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_add_to_queue_inspected: Option<EventHandler<PlayerTrack>>,
) -> Element {
    // Hooks MUST run unconditionally before any early return (Dioxus 0.7 Rules of Hooks).
    let i18n = use_i18n();
    let player = use_player();
    let is_overlay_viewport = use_is_overlay_viewport();

    let Some(tab) = active_tab else {
        return rsx! {};
    };

    // Only subscribe to `PlayerState` once the drawer is open.
    let state = player.snapshot();
    let target_track = inspected_track.or_else(|| state.current_track.clone());
    let is_currently_playing = target_track.as_ref().is_some_and(|track| {
        state.current_track.as_ref().map(|t| t.id.as_str()) == Some(track.id.as_str())
    });
    let (drawer_role, drawer_aria_modal) = drawer_dialog_attrs(is_overlay_viewport());

    rsx! {
        // Mobile/tablet backdrop for overlay mode (< xl)
        div {
            class: "fixed top-[var(--beet-window-top,0px)] right-[var(--beet-window-edge,0px)] bottom-[var(--beet-window-edge,0px)] left-[var(--beet-window-edge,0px)] bg-beet-sunken/75 backdrop-blur-xs z-40 xl:hidden",
            onclick: move |_| on_close.call(()),
        }

        aside {
            role: drawer_role,
            aria_modal: drawer_aria_modal,
            aria_label: "{i18n.player_drawer_aria()}",
            class: "fixed right-[var(--beet-window-edge,0px)] top-[var(--beet-window-top,0px)] bottom-[var(--beet-window-edge,0px)] lg:bottom-[calc(84px+var(--beet-window-edge,0px)+env(safe-area-inset-bottom,0px))] z-50 w-[320px] max-w-[92vw] xl:static xl:z-auto xl:bottom-auto xl:h-full bg-beet-sunken border-l border-beet-border-subtle flex flex-col shrink-0 safe-top safe-bottom safe-right lg:pb-0",

            // Segmented Header
            div { class: "min-h-14 py-1.5 px-1.5 sm:px-3 border-b border-beet-border-subtle flex items-center justify-between gap-1 sm:gap-2 shrink-0",
                div {
                    role: "tablist",
                    aria_label: "{i18n.player_drawer_views_aria()}",
                    class: "flex items-center gap-1 p-1 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle flex-1 min-w-0",
                    for t in [DrawerTab::Queue, DrawerTab::Lyrics, DrawerTab::Inspector] {
                        {
                            let selected = tab == t;
                            let cls = if selected {
                                "bg-beet-surface-high text-beet-text-primary border-beet-border-default"
                            } else {
                                "text-beet-text-tertiary hover:text-beet-text-secondary border-transparent"
                            };
                            rsx! {
                                button {
                                    key: "{t.label()}",
                                    r#type: "button",
                                    role: "tab",
                                    aria_selected: if selected { "true" } else { "false" },
                                    class: "flex-auto min-w-0 min-h-[44px] sm:min-h-[36px] py-1 px-0.5 sm:px-1.5 rounded-[8px] border inline-flex items-center justify-center gap-1 text-[12px] font-medium transition-colors cursor-pointer {cls}",
                                    onclick: move |_| on_select_tab.call(t),
                                    if selected {
                                        span { class: "hidden sm:inline-flex shrink-0",
                                            match t {
                                                DrawerTab::Queue => rsx! { IconListMusic { size: 13 } },
                                                DrawerTab::Lyrics => rsx! { IconMic2 { size: 13 } },
                                                DrawerTab::Inspector => rsx! { IconInfo { size: 13 } },
                                            }
                                        }
                                    }
                                    span { class: "truncate", "{t.label_localized(i18n)}" }
                                }
                            }
                        }
                    }
                }

                button {
                    r#type: "button",
                    aria_label: "{i18n.player_close_drawer()}",
                    title: "{i18n.player_close_drawer()}",
                    class: "min-w-[44px] min-h-[44px] w-[44px] h-[44px] sm:min-w-[36px] sm:min-h-[36px] sm:w-[36px] sm:h-[36px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer shrink-0",
                    onclick: move |_| on_close.call(()),
                    IconX { size: 16 }
                }
            }

            // Tab Body
            div { class: "flex-1 overflow-y-auto studio-scrollbar",
                match tab {
                    DrawerTab::Queue => rsx! {
                        QueueTabBody {
                            on_artist_click,
                            on_save_queue_as_playlist,
                            on_toggle_endless,
                            on_change_endless_feel,
                            on_refresh_endless,
                        }
                    },
                    DrawerTab::Lyrics => rsx! {
                        LyricsPanel {
                            lyrics,
                            loading: lyrics_loading,
                            fetched: lyrics_fetched,
                            error: lyrics_error,
                            has_track: state.current_track.is_some(),
                            on_fetch: move |_| on_fetch_lyrics.call(()),
                        }
                    },
                    DrawerTab::Inspector => rsx! {
                        InspectorTabBody {
                            track: target_track,
                            is_currently_playing,
                            guard_preview,
                            guard_loading,
                            on_refresh_guard,
                            on_open_guard_modal,
                            on_keep,
                            on_drop,
                            on_rate,
                            on_start_radio,
                            on_artist_click,
                            on_album_click,
                            on_share,
                            on_fix_metadata,
                            sound_profile,
                            sound_profile_loading,
                            sound_profile_error,
                            sound_profile_offline,
                            cover_art_mode,
                            on_retry_sound_profile,
                            on_play_similar,
                            on_play_next_similar,
                            on_drift_from_here,
                            on_jump_to_style,
                            on_play_inspected,
                            on_play_next_inspected,
                            on_add_to_queue_inspected,
                        }
                    },
                }
            }
        }
    }
}

#[component]
fn QueueTabBody(
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_save_queue_as_playlist: Option<EventHandler<()>>,
    #[props(default)] on_toggle_endless: Option<EventHandler<bool>>,
    #[props(default)] on_change_endless_feel: Option<EventHandler<EndlessFeel>>,
    #[props(default)] on_refresh_endless: Option<EventHandler<()>>,
    #[props(default)] sound_profile: Option<TrackSoundProfile>,
    #[props(default)] sound_profile_loading: bool,
    #[props(default)] sound_profile_error: Option<String>,
    #[props(default)] sound_profile_offline: bool,
    #[props(default)] cover_art_mode: CoverArtMode,
    #[props(default)] on_retry_sound_profile: Option<EventHandler<String>>,
    #[props(default)] on_play_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_play_next_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_drift_from_here: Option<EventHandler<(PlayerTrack, Vec<SimilarLibraryTrack>)>>,
    #[props(default)] on_jump_to_style: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let state = player.snapshot();
    let is_playing = state.status.is_playing();
    let is_remote = state.remote_device_id.is_some();
    let remote_name = state.remote_device_name.clone();

    if state.queue.is_empty() {
        return rsx! {
            div { class: "h-full flex flex-col items-center justify-center text-center px-6 py-12 text-beet-text-tertiary space-y-2",
                IconListMusic { size: 28, class: "text-beet-text-disabled".to_string() }
                p { class: "text-[14px] font-medium text-beet-text-secondary",
                    if let Some(ref rname) = remote_name {
                        "{t.player_queue_empty_remote_title(rname)}"
                    } else {
                        "{t.player_queue_empty_title()}"
                    }
                }
                p { class: "text-[12px]",
                    if let Some(ref rname) = remote_name {
                        "{t.player_queue_empty_remote_hint(rname)}"
                    } else {
                        "{t.player_queue_empty_hint()}"
                    }
                }
            }
        };
    }

    let queue_len = state.queue.len();
    let sections = state.display_sections();
    let upcoming_start = sections.upcoming_start_display_index;
    let endless_enabled = state.endless;
    let endless_feel = state.endless_feel;
    let endless_loading = state.endless_loading;
    let repeat_active = state.repeat != RepeatMode::Off;
    let last_manual_display_idx = sections.up_next.last().map(|e| e.display_index);

    rsx! {
        div { class: "p-3 space-y-4",
            div { class: "flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5 px-1",
                div { class: "flex items-center gap-1.5 min-w-0",
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary shrink-0",
                        "{t.player_in_queue_count(queue_len)}"
                    }
                    if state.shuffle {
                        span { class: "px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[10px] font-semibold uppercase tracking-[0.06em] shrink-0",
                            "{t.player_shuffled_badge()}"
                        }
                    }
                    if let Some(ref rname) = remote_name {
                        span { class: "px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text text-[10px] font-semibold truncate",
                            "{t.player_on_device_badge(rname)}"
                        }
                    }
                }
                div { class: "flex items-center gap-2 shrink-0",
                    if let Some(save_cb) = on_save_queue_as_playlist {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center gap-1.5 min-h-[36px] px-2.5 rounded-[8px] hover:bg-beet-surface-high text-[12px] font-medium text-beet-leaf-text hover:underline cursor-pointer transition-colors",
                            onclick: move |_| save_cb.call(()),
                            IconListPlus { size: 13 }
                            span { "{t.settings_save()}" }
                        }
                    }
                    if !is_remote {
                        button {
                            r#type: "button",
                            class: "inline-flex items-center min-h-[36px] px-2.5 rounded-[8px] hover:bg-beet-surface-high text-[12px] font-medium text-beet-text-tertiary hover:text-beet-crimson-text cursor-pointer transition-colors",
                            onclick: move |_| player.clear_queue(),
                            "{t.player_clear()}"
                        }
                    }
                }
            }

            if let Some(entry) = sections.now_playing {
                div { class: "space-y-1.5",
                    p { class: "px-1 tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.player_now_playing_section()}"
                    }
                    div { role: "list", aria_label: "{t.player_now_playing()}",
                        QueueRowItem {
                            display_index: entry.display_index,
                            queue_index: entry.queue_index,
                            item: entry.track,
                            is_current: true,
                            is_playing,
                            queue_len,
                            can_reorder: false,
                            on_artist_click,
                        }
                    }
                }
            }

            if !sections.up_next.is_empty() {
                div { class: "space-y-1.5",
                    p { class: "px-1 tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.player_up_next_count(sections.up_next.len())}"
                    }
                    div { class: "space-y-1", role: "list", aria_label: "{t.player_up_next()}",
                        for entry in sections.up_next {
                            QueueRowItem {
                                key: "next-{entry.display_index}-{entry.queue_index}-{entry.track.id}",
                                display_index: entry.display_index,
                                queue_index: entry.queue_index,
                                item: entry.track,
                                is_current: false,
                                is_playing: false,
                                queue_len,
                                can_reorder: !is_remote,
                                min_move_up_idx: upcoming_start,
                                max_move_down_idx: last_manual_display_idx,
                                on_artist_click,
                            }
                        }
                    }
                }
            }

            // Endless section divider directly below Up Next
            div { class: "space-y-2 pt-3 border-t border-beet-border-subtle",
                div { class: "flex items-center justify-between gap-2 px-1",
                    div { class: "flex items-center gap-1.5 min-w-0",
                        IconSparkles {
                            size: 12,
                            class: if endless_enabled {
                                "text-beet-leaf-text shrink-0".to_string()
                            } else {
                                "text-beet-text-tertiary shrink-0".to_string()
                            },
                        }
                        span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            if sections.endless.is_empty() {
                                "{t.player_endless_label()}"
                            } else {
                                "{t.player_endless_count(sections.endless.len())}"
                            }
                        }
                    }
                    div { class: "flex items-center gap-1.5 shrink-0",
                        if endless_enabled && !is_remote {
                            button {
                                r#type: "button",
                                aria_label: "{t.player_endless_refresh_aria()}",
                                title: "{t.player_endless_refresh_title()}",
                                disabled: endless_loading,
                                class: "min-w-[28px] min-h-[28px] w-7 h-7 [@media(hover:none)]:min-w-[34px] [@media(hover:none)]:min-h-[34px] rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 cursor-pointer transition-colors",
                                onclick: move |_| {
                                    if let Some(cb) = on_refresh_endless {
                                        cb.call(());
                                    } else {
                                        player.refresh_endless();
                                    }
                                },
                                IconRefreshCw { size: 12 }
                            }
                        }
                        button {
                            r#type: "button",
                            role: "switch",
                            aria_checked: if endless_enabled { "true" } else { "false" },
                            aria_label: "{t.player_endless_toggle_aria()}",
                            class: if endless_enabled {
                                "min-h-[26px] [@media(hover:none)]:min-h-[34px] [@media(hover:none)]:min-w-[34px] px-2.5 py-0.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold cursor-pointer transition-colors"
                            } else {
                                "min-h-[26px] [@media(hover:none)]:min-h-[34px] [@media(hover:none)]:min-w-[34px] px-2.5 py-0.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-tertiary hover:text-beet-text-primary text-[11px] font-medium cursor-pointer transition-colors"
                            },
                            onclick: move |_| {
                                let next = !endless_enabled;
                                if let Some(cb) = on_toggle_endless {
                                    cb.call(next);
                                } else {
                                    player.set_endless(next);
                                }
                            },
                            if endless_enabled { "{t.player_endless_on()}" } else { "{t.player_endless_off()}" }
                        }
                    }
                }

                if endless_enabled && !is_remote {
                    div {
                        role: "radiogroup",
                        aria_label: "{t.player_endless_feel_aria()}",
                        class: "grid grid-cols-3 gap-1 p-0.5 rounded-[8px] bg-beet-surface-low border border-beet-border-subtle",
                        for feel in EndlessFeel::ALL {
                            {
                                let selected = endless_feel == feel;
                                let cls = if selected {
                                    "bg-beet-surface-high text-beet-text-primary border-beet-border-default font-semibold"
                                } else {
                                    "text-beet-text-tertiary hover:text-beet-text-secondary border-transparent font-medium"
                                };
                                rsx! {
                                    button {
                                        key: "{feel.as_str()}",
                                        r#type: "button",
                                        role: "radio",
                                        aria_checked: if selected { "true" } else { "false" },
                                        class: "min-h-[28px] [@media(hover:none)]:min-h-[34px] py-0.5 px-1 rounded-[6px] border text-[11px] whitespace-nowrap truncate transition-colors cursor-pointer {cls}",
                                        onclick: move |_| {
                                            if let Some(cb) = on_change_endless_feel {
                                                cb.call(feel);
                                            } else {
                                                player.set_endless_feel(feel);
                                            }
                                        },
                                        "{endless_feel_label(feel, t)}"
                                    }
                                }
                            }
                        }
                    }
                }

                if endless_enabled && repeat_active {
                    p { class: "px-1 text-[11px] text-beet-text-tertiary",
                        "{t.player_endless_paused_repeat()}"
                    }
                }

                if !sections.endless.is_empty() {
                    div { class: "space-y-1", role: "list", aria_label: "{t.player_endless_queue_aria()}",
                        for entry in sections.endless {
                            QueueRowItem {
                                key: "endless-{entry.display_index}-{entry.queue_index}-{entry.track.id}",
                                display_index: entry.display_index,
                                queue_index: entry.queue_index,
                                item: entry.track,
                                is_current: false,
                                is_playing: false,
                                queue_len,
                                can_reorder: !is_remote,
                                is_endless_item: true,
                                min_move_up_idx: upcoming_start,
                                on_artist_click,
                            }
                        }
                    }
                }

                if endless_loading {
                    div { class: "flex items-center gap-2 px-3 py-2 rounded-[8px] bg-beet-surface-low/60 text-[12px] text-beet-text-tertiary",
                        IconLoader {
                            size: 13,
                            class: "animate-spin motion-reduce:animate-none text-beet-leaf-text shrink-0".to_string(),
                        }
                        span { "{t.player_endless_finding()}" }
                    }
                }
            }

            if !sections.earlier.is_empty() {
                div { class: "space-y-1.5",
                    p { class: "px-1 tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.player_earlier()}"
                    }
                    div { class: "space-y-1", role: "list", aria_label: "{t.player_earlier_aria()}",
                        for entry in sections.earlier {
                            QueueRowItem {
                                key: "prev-{entry.display_index}-{entry.queue_index}-{entry.track.id}",
                                display_index: entry.display_index,
                                queue_index: entry.queue_index,
                                item: entry.track,
                                is_current: false,
                                is_playing: false,
                                queue_len,
                                can_reorder: !is_remote,
                                on_artist_click,
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn QueueRowItem(
    display_index: usize,
    queue_index: usize,
    item: PlayerTrack,
    is_current: bool,
    is_playing: bool,
    queue_len: usize,
    can_reorder: bool,
    #[props(default)] is_endless_item: bool,
    #[props(default)] min_move_up_idx: usize,
    #[props(default)] max_move_down_idx: Option<usize>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let row_cls = if is_current {
        "bg-beet-surface border-beet-leaf-solid/35 hover:bg-beet-surface-high hover:border-beet-leaf-solid/50"
    } else {
        "bg-transparent border-transparent hover:bg-beet-surface-low"
    };
    let overlay_bg_cls = if is_current {
        "sm:from-beet-surface sm:from-75% sm:via-beet-surface/95 sm:via-85% sm:group-hover:from-beet-surface-high sm:group-hover:via-beet-surface-high/95"
    } else {
        "sm:from-beet-surface-low sm:from-75% sm:via-beet-surface-low/95 sm:via-85%"
    };
    let artist_for_click = item.artist.clone();
    let endless_reason = is_endless_item
        .then(|| {
            item.reason_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .flatten();
    let has_line3 = endless_reason.is_some() || item.is_discovery;

    rsx! {
        div {
            role: "listitem",
            class: "group relative flex items-center gap-2.5 px-2.5 py-2 rounded-[8px] border transition-colors {row_cls}",
            button {
                r#type: "button",
                class: "min-w-[24px] w-6 shrink-0 inline-flex items-center justify-center text-center tabular-nums-mono text-[12px] text-beet-text-tertiary cursor-pointer",
                aria_label: "{t.player_play_track_aria(&item.title)}",
                onclick: move |_| player.select_queue_index(queue_index),
                if is_current && is_playing {
                    span {
                        class: "inline-flex items-end justify-center gap-[2px] h-3.5",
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
                } else if is_current {
                    IconPlay {
                        size: 12,
                        filled: true,
                        class: "text-beet-leaf-text".to_string(),
                    }
                } else {
                    "{display_index + 1}"
                }
            }

            div { class: "flex-1 min-w-0",
                button {
                    r#type: "button",
                    class: if is_current {
                        "block w-full text-left text-[13px] leading-[1.3] font-semibold text-beet-leaf-text truncate cursor-pointer"
                    } else {
                        "block w-full text-left text-[13px] leading-[1.3] font-medium text-beet-text-primary truncate cursor-pointer"
                    },
                    onclick: move |_| player.select_queue_index(queue_index),
                    "{item.title}"
                }
                div { class: "flex items-center gap-1.5 mt-0.5 min-w-0",
                    if let Some(artist_cb) = on_artist_click {
                        button {
                            r#type: "button",
                            class: "block max-w-full text-left text-[11px] leading-[1.35] text-beet-text-secondary hover:text-beet-text-primary hover:underline truncate cursor-pointer",
                            onclick: move |evt: MouseEvent| {
                                evt.stop_propagation();
                                artist_cb.call(artist_for_click.clone());
                            },
                            "{item.artist}"
                        }
                    } else {
                        span { class: "block text-[11px] leading-[1.35] text-beet-text-secondary truncate",
                            "{item.artist}"
                        }
                    }
                    if !item.is_discovery && item.is_offline_cached {
                        span {
                            class: "w-1.5 h-1.5 rounded-full bg-beet-leaf-glow shrink-0",
                            title: "{t.player_available_offline()}",
                        }
                    }
                }
                if has_line3 {
                    div { class: "flex items-center gap-1.5 mt-1 min-w-0",
                        if item.is_discovery {
                            span { class: "inline-flex items-center shrink-0 px-1.5 py-0.5 rounded-[5px] bg-beet-accent-surface text-beet-accent-text text-[10px] leading-none font-semibold uppercase tracking-wider",
                                "{t.player_disc_badge()}"
                            }
                        }
                        if let Some(reason) = endless_reason {
                            span { class: "inline-block align-middle min-w-0 max-w-full truncate px-1.5 py-0.5 rounded-[5px] bg-beet-surface-high text-beet-text-tertiary text-[10px] leading-tight font-medium",
                                "{reason}"
                            }
                        }
                    }
                }
            }

            if !can_reorder {
                if let Some(dur) = item.duration_secs {
                    span { class: "tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0 sm:group-hover:opacity-0 sm:group-focus-within:opacity-0 [@media(hover:none)]:opacity-100 transition-opacity",
                        "{format_duration(dur)}"
                    }
                }
            }

            // Unified trailing action cluster: desktop hover/focus overlay pill so idle rows
            // reclaim full text width; inline on touch screens with 36px targets.
            div {
                class: "flex items-center gap-0.5 [@media(hover:none)]:gap-1 shrink-0 sm:absolute sm:inset-y-0 sm:right-0 sm:pr-2 sm:pl-8 sm:rounded-r-[8px] sm:bg-gradient-to-l {overlay_bg_cls} sm:to-transparent sm:opacity-0 sm:pointer-events-none sm:group-hover:opacity-100 sm:group-hover:pointer-events-auto sm:group-focus-within:opacity-100 sm:group-focus-within:pointer-events-auto [@media(hover:none)]:static [@media(hover:none)]:pr-0 [@media(hover:none)]:pl-0 [@media(hover:none)]:bg-none [@media(hover:none)]:opacity-100 [@media(hover:none)]:pointer-events-auto transition-opacity",
                if can_reorder {
                    if is_endless_item {
                        button {
                            r#type: "button",
                            aria_label: "{t.player_add_track_to_up_next_aria(&item.title)}",
                            title: "{t.player_add_to_up_next()}",
                            class: "min-w-[28px] min-h-[28px] w-7 h-7 [@media(hover:none)]:min-w-[36px] [@media(hover:none)]:min-h-[36px] [@media(hover:none)]:w-9 [@media(hover:none)]:h-9 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high cursor-pointer",
                            onclick: move |_| player.promote_to_manual(queue_index),
                            IconListPlus { size: 12 }
                        }
                    }
                    if display_index > min_move_up_idx {
                        button {
                            r#type: "button",
                            aria_label: "{t.player_move_track_up_aria(&item.title)}",
                            title: "{t.player_move_up()}",
                            class: if is_endless_item {
                                "min-w-[28px] min-h-[28px] w-7 h-7 rounded-[6px] inline-flex [@media(hover:none)]:hidden items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer"
                            } else {
                                "min-w-[28px] min-h-[28px] w-7 h-7 [@media(hover:none)]:min-w-[36px] [@media(hover:none)]:min-h-[36px] [@media(hover:none)]:w-9 [@media(hover:none)]:h-9 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer"
                            },
                            onclick: move |_| player.move_queue_item(display_index, display_index - 1),
                            IconChevronUp { size: 12 }
                        }
                    }
                    if !is_endless_item
                        && max_move_down_idx
                            .map_or(display_index + 1 < queue_len, |max_idx| display_index < max_idx)
                    {
                        button {
                            r#type: "button",
                            aria_label: "{t.player_move_track_down_aria(&item.title)}",
                            title: "{t.player_move_down()}",
                            class: "min-w-[28px] min-h-[28px] w-7 h-7 [@media(hover:none)]:min-w-[36px] [@media(hover:none)]:min-h-[36px] [@media(hover:none)]:w-9 [@media(hover:none)]:h-9 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                            onclick: move |_| player.move_queue_item(display_index, display_index + 1),
                            IconChevronDown { size: 12 }
                        }
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "{t.player_remove_track_from_queue_aria(&item.title)}",
                    title: "{t.player_remove_from_queue()}",
                    class: "min-w-[28px] min-h-[28px] w-7 h-7 [@media(hover:none)]:min-w-[36px] [@media(hover:none)]:min-h-[36px] [@media(hover:none)]:w-9 [@media(hover:none)]:h-9 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-surface-high cursor-pointer shrink-0",
                    onclick: move |_| player.remove_from_queue(queue_index),
                    IconX { size: 13 }
                }
            }
        }
    }
}

#[component]
fn InspectorTabBody(
    track: Option<PlayerTrack>,
    #[props(default)] is_currently_playing: bool,
    guard_preview: Option<DeleteGuardPreview>,
    guard_loading: bool,
    on_refresh_guard: EventHandler<String>,
    on_open_guard_modal: EventHandler<PlayerTrack>,
    on_keep: EventHandler<PlayerTrack>,
    on_drop: EventHandler<PlayerTrack>,
    on_rate: EventHandler<(PlayerTrack, u8)>,
    on_start_radio: EventHandler<PlayerTrack>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_album_click: Option<EventHandler<String>>,
    #[props(default)] on_share: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_fix_metadata: Option<EventHandler<PlayerTrack>>,
    #[props(default)] sound_profile: Option<TrackSoundProfile>,
    #[props(default)] sound_profile_loading: bool,
    #[props(default)] sound_profile_error: Option<String>,
    #[props(default)] sound_profile_offline: bool,
    #[props(default)] cover_art_mode: CoverArtMode,
    #[props(default)] on_retry_sound_profile: Option<EventHandler<String>>,
    #[props(default)] on_play_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_play_next_similar: Option<EventHandler<SimilarLibraryTrack>>,
    #[props(default)] on_drift_from_here: Option<EventHandler<(PlayerTrack, Vec<SimilarLibraryTrack>)>>,
    #[props(default)] on_jump_to_style: Option<EventHandler<String>>,
    #[props(default)] on_play_inspected: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_play_next_inspected: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_add_to_queue_inspected: Option<EventHandler<PlayerTrack>>,
) -> Element {
    let t = use_i18n();
    let Some(track) = track else {
        return rsx! {
            div { class: "h-full flex flex-col items-center justify-center text-center px-6 py-12 text-beet-text-tertiary space-y-2",
                IconInfo { size: 28, class: "text-beet-text-disabled".to_string() }
                p { class: "text-[14px] font-medium text-beet-text-secondary",
                    "{t.player_track_inspector()}"
                }
                p { class: "text-[12px]",
                    "{t.player_inspector_empty_hint()}"
                }
            }
        };
    };

    let track_keep = track.clone();
    let track_drop = track.clone();
    let track_rate = track.clone();
    let track_radio = track.clone();
    let track_share = track.clone();
    let track_modal = track.clone();
    let track_retag = track.clone();
    let track_play_now = track.clone();
    let track_play_next = track.clone();
    let track_add_queue = track.clone();
    let guard_refresh_id = track.id.clone();
    let show_playback_actions = !is_currently_playing
        && (on_play_inspected.is_some()
            || on_play_next_inspected.is_some()
            || on_add_to_queue_inspected.is_some());

    let matching_guard = guard_preview
        .as_ref()
        .filter(|g| g.song_id == track.id)
        .cloned();

    rsx! {
        div { class: "p-4 space-y-4",
            // Track Identity Card
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-3",
                div { class: "flex items-start gap-3",
                    div { class: "w-14 h-14 rounded-[8px] overflow-hidden bg-beet-surface-high border border-beet-border-subtle shrink-0 flex items-center justify-center",
                        CoverImage {
                            src: track.cover_art_url.clone(),
                            alt: track.title.clone(),
                            kind: ArtFallbackKind::Track,
                            icon_size: 22,
                        }
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-[15px] font-semibold text-beet-text-primary leading-snug break-words",
                            "{track.title}"
                        }
                        if let Some(artist_cb) = on_artist_click {
                            {
                                let artist_val = track.artist.clone();
                                rsx! {
                                    button {
                                        r#type: "button",
                                        class: "block max-w-full text-left text-[13px] text-beet-text-secondary hover:text-beet-text-primary hover:underline truncate cursor-pointer",
                                        onclick: move |_| artist_cb.call(artist_val.clone()),
                                        "{track.artist}"
                                    }
                                }
                            }
                        } else {
                            p { class: "text-[13px] text-beet-text-secondary truncate",
                                "{track.artist}"
                            }
                        }
                        if let Some(alb) = track.album.as_deref().filter(|a| !a.is_empty()) {
                            if let Some(album_cb) = on_album_click {
                                {
                                    let alb_val = alb.to_string();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            class: "block max-w-full text-left text-[12px] text-beet-text-tertiary hover:text-beet-text-primary hover:underline truncate cursor-pointer",
                                            onclick: move |_| album_cb.call(alb_val.clone()),
                                            "{alb}"
                                        }
                                    }
                                }
                            } else {
                                p { class: "text-[12px] text-beet-text-tertiary truncate",
                                    "{alb}"
                                }
                            }
                        }
                    }
                }

                div { class: "flex items-center justify-between gap-2 pt-2 border-t border-beet-border-subtle",
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.player_rating_label()}"
                    }
                    StarStrip {
                        rating: track.rating,
                        size: StarStripSize::Compact,
                        on_rate: move |r| on_rate.call((track_rate.clone(), r)),
                        aria_label: t.player_rate_track(&track.title),
                    }
                }

                div { class: "space-y-2.5",
                    if show_playback_actions {
                        div { class: "space-y-2",
                            if let Some(play_cb) = on_play_inspected {
                                button {
                                    r#type: "button",
                                    class: "w-full inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold cursor-pointer transition-[filter]",
                                    onclick: move |_| play_cb.call(track_play_now.clone()),
                                    IconPlay { size: 13, filled: true }
                                    span { "{t.player_play_now()}" }
                                }
                            }
                            if on_play_next_inspected.is_some() || on_add_to_queue_inspected.is_some() {
                                div { class: "flex flex-wrap items-center gap-2",
                                    if let Some(play_next_cb) = on_play_next_inspected {
                                        button {
                                            r#type: "button",
                                            class: "flex-auto min-w-fit inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-2 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 hover:text-beet-leaf-text text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors",
                                            onclick: move |_| play_next_cb.call(track_play_next.clone()),
                                            IconListMusic { size: 13 }
                                            span { class: "truncate", "{t.player_play_next()}" }
                                        }
                                    }
                                    if let Some(add_q_cb) = on_add_to_queue_inspected {
                                        button {
                                            r#type: "button",
                                            class: "flex-auto min-w-fit inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-2 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 hover:text-beet-leaf-text text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors",
                                            onclick: move |_| add_q_cb.call(track_add_queue.clone()),
                                            IconListPlus { size: 13 }
                                            span { class: "truncate", "{t.player_add_to_queue()}" }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-2",
                        button {
                            r#type: "button",
                            class: "flex-auto min-w-fit inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-accent/40 hover:text-beet-accent-text text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors",
                            onclick: move |_| on_start_radio.call(track_radio.clone()),
                            IconRadio { size: 13 }
                            span { class: "truncate", "{t.player_track_radio()}" }
                        }
                        if !track.is_discovery && !track.id.is_empty() {
                            if let Some(share_cb) = on_share {
                                button {
                                    r#type: "button",
                                    class: "flex-auto min-w-fit inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-leaf-solid/40 hover:text-beet-leaf-text text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors",
                                    onclick: move |_| share_cb.call(track_share.clone()),
                                    IconShare2 { size: 13 }
                                    span { class: "truncate", "{t.player_share()}" }
                                }
                            }
                        }
                    }
                    if track.is_discovery {
                        div { class: "flex items-center gap-3",
                            button {
                                r#type: "button",
                                aria_label: "{t.player_drop_discovery_aria()}",
                                title: "{t.player_drop_from_discovery()}",
                                class: "flex-1 min-w-0 inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary text-[12px] font-semibold cursor-pointer transition-colors",
                                onclick: move |_| on_drop.call(track_drop.clone()),
                                IconThumbsDown { size: 14 }
                                span { class: "min-w-0 truncate", "{t.player_drop()}" }
                            }
                            button {
                                r#type: "button",
                                class: "flex-1 min-w-0 inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 text-[12px] font-semibold cursor-pointer transition-[filter]",
                                onclick: move |_| on_keep.call(track_keep.clone()),
                                IconCheck { size: 14 }
                                span { class: "min-w-0 truncate", "{t.player_keep()}" }
                            }
                        }
                    }
                }
            }

            // Discovery Provenance Card
            if track.is_discovery || track.reason_label.is_some() {
                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-accent/25 p-3.5 space-y-2",
                    div { class: "flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5",
                        span { class: "inline-flex items-center gap-1.5 whitespace-nowrap text-[13px] font-semibold text-beet-accent-text",
                            IconSparkles { size: 14 }
                            "{t.player_why_this_song()}"
                        }
                        if track.is_discovery {
                            span { class: "shrink-0 whitespace-nowrap rounded-full bg-beet-accent-surface px-2 py-0.5 text-[11px] font-semibold text-beet-accent-text tabular-nums",
                                "{inspector_discovery_badge_localized(track.days_remaining, t)}"
                            }
                        }
                    }
                    p { class: "text-[13px] text-beet-text-primary leading-relaxed wrap-anywhere",
                        {track.reason_label.as_deref().unwrap_or_else(|| t.player_discovery_fallback_reason())}
                    }
                }
            }

            // Track Sound Profile & "Sounds Like This"
            if !track.is_discovery
                && !track.id.is_empty()
                && (sound_profile.is_some()
                    || sound_profile_loading
                    || sound_profile_error.is_some()
                    || on_drift_from_here.is_some())
            {
                TrackSoundProfileSection {
                    track: track.clone(),
                    profile: sound_profile,
                    loading: sound_profile_loading,
                    error: sound_profile_error,
                    offline_mode: sound_profile_offline,
                    cover_mode: cover_art_mode,
                    on_retry: on_retry_sound_profile,
                    on_play_similar,
                    on_play_next_similar,
                    on_drift_from_here,
                    on_jump_to_style,
                }
            }

            // Audio Quality
            div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-2",
                p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                    "{t.player_audio_quality()}"
                }
                dl { class: "space-y-1.5 text-[12px]",
                    div { class: "flex items-center justify-between gap-2 min-w-0",
                        dt { class: "text-beet-text-tertiary shrink-0", "{t.player_format_label()}" }
                        dd { class: "tabular-nums-mono font-medium text-beet-text-primary wrap-anywhere text-right min-w-0",
                            {track.codec_badge.as_deref().unwrap_or_else(|| t.player_direct_stream())}
                        }
                    }
                    div { class: "flex items-center justify-between gap-2 min-w-0",
                        dt { class: "text-beet-text-tertiary shrink-0", "{t.player_storage_label()}" }
                        dd { class: "tabular-nums-mono font-medium text-beet-text-primary wrap-anywhere text-right min-w-0",
                            if track.is_discovery {
                                "{t.player_storage_discovery()}"
                            } else if track.is_offline_cached {
                                "{t.player_storage_cached()}"
                            } else {
                                "{t.player_storage_permanent()}"
                            }
                        }
                    }
                    if let Some(dur) = track.duration_secs {
                        div { class: "flex items-center justify-between gap-2 min-w-0",
                            dt { class: "text-beet-text-tertiary shrink-0", "{t.player_duration_label()}" }
                            dd { class: "tabular-nums-mono font-medium text-beet-text-primary wrap-anywhere text-right min-w-0",
                                "{format_duration(dur)}"
                            }
                        }
                    }
                }
            }

            // Library File Actions
            if !track.is_discovery && !track.id.is_empty() {
                div { class: "rounded-[12px] bg-beet-surface border border-beet-border-subtle p-3.5 space-y-3",
                    div { class: "flex items-center justify-between gap-2",
                        p { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                            "{t.player_library_file_actions()}"
                        }
                        button {
                            r#type: "button",
                            disabled: guard_loading,
                            aria_label: "{t.player_refresh_protection_aria()}",
                            title: "{t.player_refresh_protection_aria()}",
                            class: "w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-50 transition-colors cursor-pointer shrink-0",
                            onclick: move |_| on_refresh_guard.call(guard_refresh_id.clone()),
                            if guard_loading {
                                IconLoader { size: 13 }
                            } else {
                                IconRefreshCw { size: 13 }
                            }
                        }
                    }

                    if guard_loading {
                        div {
                            role: "status",
                            class: "flex items-center gap-2 px-2.5 py-2 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-[12px] text-beet-text-secondary",
                            IconLoader { size: 13, class: "shrink-0 text-beet-text-tertiary".to_string() }
                            span { class: "truncate", "{t.player_checking_protection()}" }
                        }
                    } else if let Some(preview) = matching_guard {
                        {
                            let mode = classify_guard_mode(&preview);
                            match mode {
                                GuardModalMode::ListenerProtected => rsx! {
                                    div { class: "space-y-1.5 text-[12px]",
                                        p { class: "text-beet-gold flex items-center gap-1.5 font-medium",
                                            IconShieldAlert { size: 14, class: "shrink-0".to_string() }
                                            span { "{t.player_protected_by_household()}" }
                                        }
                                        for (i, item) in preview.other_listeners.iter().enumerate() {
                                            div {
                                                key: "{i}",
                                                class: "p-2 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle flex items-center justify-between gap-2 min-w-0",
                                                span { class: "text-beet-text-primary truncate min-w-0", "{item.summary}" }
                                                span { class: "tabular-nums-mono text-[11px] uppercase text-beet-text-tertiary shrink-0",
                                                    "{protection_kind_label(item.kind)}"
                                                }
                                            }
                                        }
                                    }
                                },
                                GuardModalMode::HardBlocked => rsx! {
                                    div { class: "p-2 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-[12px] text-beet-text-secondary",
                                        {preview.block_reason.as_deref().unwrap_or_else(|| t.player_deletion_unavailable())}
                                    }
                                },
                                GuardModalMode::PermanentDelete => rsx! {
                                    div { class: "flex items-center gap-1.5 px-2.5 py-1.5 rounded-[8px] bg-beet-leaf-surface border border-beet-leaf-solid/25 text-[12px] font-medium text-beet-leaf-text",
                                        IconShieldCheck { size: 14, class: "shrink-0".to_string() }
                                        span { "{t.player_safe_to_remove()}" }
                                    }
                                },
                                GuardModalMode::PendingDiscovery => rsx! {},
                            }
                        }
                    }

                    div { class: "space-y-2",
                        if let Some(retag_cb) = on_fix_metadata {
                            button {
                                r#type: "button",
                                class: "w-full inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-border-strong hover:bg-beet-surface-highest text-[12px] font-medium cursor-pointer transition-colors",
                                onclick: move |_| retag_cb.call(track_retag.clone()),
                                IconPencil { size: 13 }
                                span { "{t.player_fix_metadata()}" }
                            }
                        }

                        button {
                            r#type: "button",
                            class: "w-full inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-beet-crimson-text hover:border-beet-crimson-text/30 hover:bg-beet-crimson-surface text-[12px] font-medium cursor-pointer transition-colors",
                            onclick: move |_| on_open_guard_modal.call(track_modal.clone()),
                            IconTrash2 { size: 13 }
                            span { "{t.player_delete_from_library()}" }
                        }
                    }
                }
            }
        }
    }
}

fn inspector_discovery_badge_localized(days_remaining: Option<u32>, t: Translator) -> String {
    match days_remaining {
        Some(0) => t.player_expires_today().into(),
        Some(days) if days <= crate::URGENT_DISCOVERY_EXPIRY_DAYS => {
            t.player_days_left(days as u64)
        }
        _ => t.player_discovery_badge().into(),
    }
}

#[cfg(test)]
fn inspector_discovery_badge(days_remaining: Option<u32>) -> String {
    inspector_discovery_badge_localized(days_remaining, Translator(soulbeet_i18n::Locale::En))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PlaybackStatus, PlayerCommand, PlayerProvider, PlayerState};
    use shared::endless::QueueItemOrigin;

    #[test]
    fn inspector_shows_only_urgent_discovery_deadlines() {
        assert_eq!(inspector_discovery_badge(Some(0)), "Expires today");
        assert_eq!(inspector_discovery_badge(Some(1)), "1 day left");
        assert_eq!(inspector_discovery_badge(Some(3)), "3 days left");
        assert_eq!(inspector_discovery_badge(Some(4)), "Discovery");
        assert_eq!(inspector_discovery_badge(None), "Discovery");
    }

    fn sample_track(id: &str, title: &str) -> PlayerTrack {
        PlayerTrack {
            id: id.into(),
            title: title.into(),
            artist: "Artist".into(),
            ..Default::default()
        }
    }

    #[test]
    fn queue_uses_track_row_rhythm_and_replaces_raw_play_glyph() {
        let mut playing_dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                s.current_track = Some(sample_track("t1", "First Track"));
                s.queue = vec![
                    sample_track("t1", "First Track"),
                    sample_track("t2", "Second Track"),
                ];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        playing_dom.rebuild_in_place();
        let html = dioxus_ssr::render(&playing_dom);
        assert!(html.contains("gap-2.5 px-2.5 py-2"), "{html}");
        assert!(html.contains("min-w-[24px] w-6 shrink-0"), "{html}");
        assert!(html.contains("beet-eq-bar"), "{html}");
        assert!(!html.contains("▶"), "{html}");

        let mut paused_dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                s.current_track = Some(sample_track("t1", "First Track"));
                s.queue = vec![sample_track("t1", "First Track")];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Paused;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        paused_dom.rebuild_in_place();
        let paused_html = dioxus_ssr::render(&paused_dom);
        assert!(!paused_html.contains("beet-eq-bar"), "{paused_html}");
        assert!(!paused_html.contains("▶"), "{paused_html}");
        assert!(paused_html.contains("<svg"), "{paused_html}");
    }

    #[test]
    fn drawer_is_non_modal_landmark_on_desktop_and_modal_dialog_in_overlay_mode() {
        assert_eq!(drawer_dialog_attrs(false), (None, None));
        assert_eq!(drawer_dialog_attrs(true), (Some("dialog"), Some("true")));

        let mut dom = VirtualDom::new(|| {
            let state = use_signal(PlayerState::default);
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 0.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Queue),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_keep: move |_| {},
                        on_drop: move |_| {},
                        on_rate: move |_| {},
                        on_start_radio: move |_| {},
                    }
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("<aside"), "{html}");
        assert!(
            html.contains("aria-label=\"Studio contextual drawer\""),
            "{html}"
        );
        assert!(!html.contains("role=\"dialog\""), "{html}");
        assert!(!html.contains("aria-modal=\"true\""), "{html}");
    }

    #[test]
    fn queue_renders_up_next_and_endless_sections_with_reason_chips() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                let mut e1 = sample_track("e1", "Endless Drift");
                e1.origin = QueueItemOrigin::Endless;
                e1.reason_label = Some("Sonic match".into());
                s.current_track = Some(sample_track("c1", "Now Song"));
                s.queue = vec![
                    sample_track("c1", "Now Song"),
                    sample_track("m1", "Manual Next"),
                    e1,
                ];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s.endless = true;
                s.endless_loading = true;
                s.repeat = RepeatMode::All;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Up Next · 1"), "{html}");
        assert!(html.contains("Endless · 1"), "{html}");
        assert!(html.contains("Sonic match"), "{html}");
        assert!(html.contains("Paused while Repeat is active"), "{html}");
        assert!(html.contains("Finding next tracks..."), "{html}");
        assert!(html.contains("Tight"), "{html}");
        assert!(html.contains("Balanced"), "{html}");
        assert!(html.contains("Adventurous"), "{html}");
        assert!(
            !html.contains("Move Manual Next down"),
            "Last manual upcoming track must not move down past Endless items: {html}"
        );
    }

    #[test]
    fn manual_move_down_stops_at_last_manual_upcoming_track() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                let mut e1 = sample_track("e1", "Endless Drift");
                e1.origin = QueueItemOrigin::Endless;
                s.current_track = Some(sample_track("c1", "Now Song"));
                s.queue = vec![
                    sample_track("c1", "Now Song"),
                    sample_track("m1", "Manual First"),
                    sample_track("m2", "Manual Second"),
                    e1,
                ];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s.endless = true;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Move Manual First down"), "{html}");
        assert!(
            !html.contains("Move Manual Second down"),
            "Last manual track must not move down into Endless section: {html}"
        );
    }

    #[test]
    fn queue_row_uses_hover_overlay_and_line3_metadata_for_endless_and_discovery() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                let mut e1 = sample_track("e1", "Very Long Ambient Discovery Track Title");
                e1.origin = QueueItemOrigin::Endless;
                e1.is_discovery = true;
                e1.reason_label = Some("Similar sonic texture".into());
                s.current_track = Some(sample_track("c1", "Now Song"));
                s.queue = vec![
                    sample_track("c1", "Now Song"),
                    sample_track("m1", "Manual Next"),
                    e1,
                ];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s.endless = true;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("sm:absolute sm:inset-y-0 sm:right-0 sm:pr-2 sm:pl-8 sm:rounded-r-[8px]"), "{html}");
        assert!(html.contains("sm:from-75%"), "{html}");
        assert!(html.contains("sm:via-85%"), "{html}");
        assert!(html.contains("[@media(hover:none)]:hidden"), "{html}");
        assert!(html.contains("[@media(hover:none)]:w-9 [@media(hover:none)]:h-9"), "{html}");
        assert!(html.contains("min-w-[24px] w-6 shrink-0"), "{html}");
        assert!(html.contains("inline-block align-middle min-w-0 max-w-full truncate px-1.5 py-0.5 rounded-[5px] bg-beet-surface-high text-beet-text-tertiary text-[10px] leading-tight font-medium"), "{html}");
        assert!(html.contains("DISC"), "{html}");
        assert!(html.contains("Similar sonic texture"), "{html}");
        assert!(html.contains("aria-label=\"Add Very Long Ambient Discovery Track Title to Up Next\""), "{html}");
        assert!(html.contains("aria-label=\"Move Very Long Ambient Discovery Track Title up\""), "{html}");
        assert!(html.contains("aria-label=\"Remove Very Long Ambient Discovery Track Title from queue\""), "{html}");
        assert!(html.contains("whitespace-nowrap truncate"), "{html}");
        assert!(!html.contains("SHUFFLED"), "non-shuffled queue must not show SHUFFLED badge: {html}");
    }

    #[test]
    fn queue_renders_in_shuffled_playback_order_with_sequential_display_badges() {
        let mut dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                let (mut pos, mut dur) = (0.0, 0.0);
                s.shuffle = true;
                s.hydrate_restored_session_with_shuffle_order(
                    vec![
                        sample_track("t0", "Alpha"),
                        sample_track("t1", "Bravo"),
                        sample_track("t2", "Charlie"),
                        sample_track("t3", "Delta"),
                    ],
                    2, // Charlie
                    PlaybackStatus::Playing,
                    Some(&[2, 3, 0, 1]),
                );
                let _ = (&mut pos, &mut dur);
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    QueueTabBody {}
                }
            }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("SHUFFLED"), "shuffled queue must render SHUFFLED header pill: {html}");
        assert!(html.contains("min-w-[24px] w-6 shrink-0"), "{html}");
        let idx_charlie = html.find("Charlie").expect("Charlie rendered");
        let idx_delta = html.find("Delta").expect("Delta rendered");
        let idx_alpha = html.find("Alpha").expect("Alpha rendered");
        let idx_bravo = html.find("Bravo").expect("Bravo rendered");
        assert!(
            idx_charlie < idx_delta && idx_delta < idx_alpha && idx_alpha < idx_bravo,
            "expected shuffled order Charlie -> Delta -> Alpha -> Bravo in DOM: {html}"
        );
        // First Up Next item (Delta) must not have a "Move Delta up" button (bounded by upcoming_start)
        assert!(
            !html.contains("Move Delta up"),
            "first Up Next item must not move above Now Playing: {html}"
        );
        assert!(html.contains("Move Alpha up"), "{html}");
    }

    #[test]
    fn inspector_shows_playback_actions_only_when_inspected_track_is_not_playing() {
        let mut not_playing_dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                s.current_track = Some(sample_track("now-1", "Currently Playing"));
                s.queue = vec![sample_track("now-1", "Currently Playing")];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Inspector),
                        inspected_track: Some(sample_track("other-2", "Inspected Track")),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_keep: move |_| {},
                        on_drop: move |_| {},
                        on_rate: move |_| {},
                        on_start_radio: move |_| {},
                        on_play_inspected: move |_| {},
                        on_play_next_inspected: move |_| {},
                        on_add_to_queue_inspected: move |_| {},
                    }
                }
            }
        });
        not_playing_dom.rebuild_in_place();
        let html = dioxus_ssr::render(&not_playing_dom);
        assert!(html.contains("Play Now"), "{html}");
        assert!(html.contains("Play Next"), "{html}");
        assert!(html.contains("Add to Queue"), "{html}");

        let mut playing_dom = VirtualDom::new(|| {
            let state = use_signal(|| {
                let mut s = PlayerState::default();
                s.current_track = Some(sample_track("now-1", "Currently Playing"));
                s.queue = vec![sample_track("now-1", "Currently Playing")];
                s.queue_index = Some(0);
                s.status = PlaybackStatus::Playing;
                s
            });
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 180.0f64);
            let offline_only = crate::use_offline_only_memo(state);
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    offline_only,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Inspector),
                        inspected_track: Some(sample_track("now-1", "Currently Playing")),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_keep: move |_| {},
                        on_drop: move |_| {},
                        on_rate: move |_| {},
                        on_start_radio: move |_| {},
                        on_play_inspected: move |_| {},
                        on_play_next_inspected: move |_| {},
                        on_add_to_queue_inspected: move |_| {},
                    }
                }
            }
        });
        playing_dom.rebuild_in_place();
        let playing_html = dioxus_ssr::render(&playing_dom);
        assert!(!playing_html.contains("Play Now"), "{playing_html}");
        assert!(!playing_html.contains("Play Next"), "{playing_html}");
        assert!(!playing_html.contains("Add to Queue"), "{playing_html}");
    }

    #[test]
    fn right_drawer_renders_french_and_german_copy_in_locale_provider() {
        use crate::{Locale, LocaleProvider};

        let render_in = |loc: Locale| {
            let mut dom = VirtualDom::new_with_props(
                |loc: Locale| {
                    let state = use_signal(|| {
                        let mut s = PlayerState::default();
                        s.current_track = Some(sample_track("c1", "Now Song"));
                        s.queue = vec![sample_track("c1", "Now Song")];
                        s.queue_index = Some(0);
                        s.status = PlaybackStatus::Playing;
                        s.endless = true;
                        s
                    });
                    let pos = use_signal(|| 0.0f64);
                    let dur = use_signal(|| 180.0f64);
                    let offline_only = crate::use_offline_only_memo(state);
                    rsx! {
                        LocaleProvider {
                            initial_locale: loc,
                            initial_preference: Some(loc),
                            PlayerProvider {
                                state,
                                position_secs: pos,
                                duration_secs: dur,
                                offline_only,
                                on_command: move |_: PlayerCommand| {},
                                StudioRightDrawer {
                                    active_tab: Some(DrawerTab::Queue),
                                    on_select_tab: move |_| {},
                                    on_close: move |_| {},
                                    on_fetch_lyrics: move |_| {},
                                    on_refresh_guard: move |_| {},
                                    on_open_guard_modal: move |_| {},
                                    on_keep: move |_| {},
                                    on_drop: move |_| {},
                                    on_rate: move |_| {},
                                    on_start_radio: move |_| {},
                                }
                            }
                        }
                    }
                },
                loc,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };

        let fr = render_in(Locale::Fr);
        assert!(fr.contains("Lecture continue"), "{fr}");
        assert!(fr.contains("Fidèle"), "{fr}");
        assert!(fr.contains("Équilibré"), "{fr}");
        assert!(fr.contains("Audacieux"), "{fr}");
        assert!(fr.contains("Inspecteur"), "{fr}");

        let de = render_in(Locale::De);
        assert!(de.contains("Endlos-Modus"), "{de}");
        assert!(de.contains("Nah"), "{de}");
        assert!(de.contains("Ausgewogen"), "{de}");
        assert!(de.contains("Entdecker"), "{de}");
        assert!(de.contains("Texte"), "{de}");
    }
}
