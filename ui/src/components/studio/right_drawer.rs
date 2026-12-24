//! Collapsible 320px right contextual studio drawer (`Queue` / `Lyrics` / `Inspector`).

use dioxus::prelude::*;
use shared::client::{DeleteGuardPreview, TrackLyrics};
use shared::endless::EndlessFeel;
use shared::vibe::{SimilarLibraryTrack, TrackSoundProfile};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    classify_guard_mode, format_duration, protection_kind_label, use_player, CoverArtMode, DecisionSong,
    GuardModalMode, IconDiscover, IconInfo, IconListMusic, IconListPlus,
    IconLoader, IconPencil, IconPlay, IconRadio, IconRefreshCw, IconShare2, IconShieldAlert,
    IconShieldCheck, IconTrash2, IconX, PlayerTrack, SongDecision, StarStrip,
    StarStripSize, TextTabs, TrackSoundProfileSection, UndoNotices, UndoPlace,
};

use super::queue_panel::QueuePanel;
use super::{
    use_decision_off, ArtFallbackKind, CoverImage, DecisionOff, DecisionSize, DiscoveryDecision, LyricsPanel,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerTab {
    Queue,
    Lyrics,
    Inspector,
}

impl DrawerTab {
    const ALL: [Self; 3] = [Self::Queue, Self::Lyrics, Self::Inspector];

    const fn id(self) -> &'static str {
        match self {
            Self::Queue => "drawer-queue",
            Self::Lyrics => "drawer-lyrics",
            Self::Inspector => "drawer-inspector",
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
    on_decide: EventHandler<(PlayerTrack, SongDecision)>,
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

            div { class: "min-h-[56px] shrink-0 flex items-stretch justify-between px-[16px] border-b border-beet-border-subtle",
                TextTabs {
                    label: i18n.player_drawer_views_aria(),
                    tabs: DrawerTab::ALL
                        .map(|tab| (tab.id().to_string(), tab.label_localized(i18n).to_string()))
                        .to_vec(),
                    selected: DrawerTab::ALL.iter().position(|t| *t == tab).unwrap_or_default(),
                    on_select: move |at: usize| on_select_tab.call(DrawerTab::ALL[at]),
                }
                button {
                    r#type: "button",
                    "data-drawer-close": "true",
                    aria_label: "{i18n.player_close_drawer()}",
                    title: "{i18n.player_close_drawer()}",
                    class: "group relative z-10 self-center size-[44px] -mr-[16px] shrink-0 inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary cursor-pointer",
                    onclick: move |_| on_close.call(()),
                    span { class: "size-[32px] rounded-full inline-flex items-center justify-center group-hover:bg-beet-surface-high transition-colors duration-150",
                        IconX { size: 18 }
                    }
                }
            }

            div { class: "relative flex-1 min-h-0 flex flex-col",
              div {
                id: "{tab.id()}-panel",
                role: "tabpanel",
                aria_labelledby: "{tab.id()}-tab",
                class: if tab == DrawerTab::Queue {
                    "flex-1 min-h-0 flex flex-col"
                } else {
                    "flex-1 min-h-0 overflow-y-auto studio-scrollbar"
                },
                match tab {
                    DrawerTab::Queue => rsx! {
                        QueuePanel {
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
                            failure: state
                                .playback_notice()
                                .filter(|_| is_currently_playing)
                                .and_then(crate::PlaybackNotice::failure),
                            guard_preview,
                            guard_loading,
                            on_refresh_guard,
                            on_open_guard_modal,
                            on_decide,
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
              UndoNotices { place: UndoPlace::Drawer, class: "absolute z-20 inset-x-[16px] bottom-[16px]" }
            }
        }
    }
}

#[component]
fn InspectorTabBody(
    track: Option<PlayerTrack>,
    #[props(default)] is_currently_playing: bool,
    #[props(default)] failure: Option<crate::PlaybackFailure>,
    guard_preview: Option<DeleteGuardPreview>,
    guard_loading: bool,
    on_refresh_guard: EventHandler<String>,
    on_open_guard_modal: EventHandler<PlayerTrack>,
    on_decide: EventHandler<(PlayerTrack, SongDecision)>,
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
    // A song kept here holds the places of its buttons until the panel shows another one.
    let mut picked = use_hook(|| CopyValue::new(None::<DecisionSong>));
    let off = use_decision_off(track.as_ref().map(|track| DecisionSong::from(track).ids).unwrap_or_default());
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

    let track_decide = track.clone();
    let (picked, has_radio) = {
        let song = DecisionSong::from(&track);
        let mut picked = picked.write();
        let decides_here = song.discovery || song.seasonal;
        if decides_here || !picked.as_ref().is_some_and(|before| before.is(&song.ids)) {
            *picked = decides_here.then_some(song);
        }
        // Radio is one of the three buttons of a seasonal song.
        (picked.is_some(), picked.as_ref().is_some_and(|came| came.seasonal))
    };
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
        div { class: "p-[16px] space-y-4",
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

                if let Some(failure) = failure {
                    p { class: "text-[13px] leading-snug text-beet-crimson-text",
                        "{super::playback_failure_detail(t, failure)}"
                    }
                }

                div { class: "flex items-center justify-between gap-2 pt-2 border-t border-beet-border-subtle",
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-text-tertiary",
                        "{t.player_rating_label()}"
                    }
                    StarStrip {
                        rating: track.rating,
                        size: StarStripSize::Compact,
                        off,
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
                    if !has_radio {
                        div { class: "flex flex-wrap items-center gap-2",
                            button {
                                r#type: "button",
                                aria_disabled: off.map(|_| "true"),
                                class: "aria-disabled:opacity-40 aria-disabled:cursor-default flex-auto min-w-fit inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-2.5 rounded-full bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:border-beet-accent/40 hover:text-beet-accent-text text-[12px] font-medium whitespace-nowrap cursor-pointer transition-colors",
                                onclick: move |_| {
                                    if DecisionOff::takes_a_press(off) {
                                        on_start_radio.call(track_radio.clone());
                                    }
                                },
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
                    }
                    if picked {
                        DiscoveryDecision {
                            song: DecisionSong::from(&track),
                            size: DecisionSize::Panel,
                            on_decide: move |decision| on_decide.call((track_decide.clone(), decision)),
                        }
                    }
                }
            }

            // Discovery Provenance Card
            if track.waits_for_decision() || track.reason_label.is_some() {
                div { class: "rounded-[12px] bg-beet-surface-low border border-beet-accent/25 p-3.5 space-y-2",
                    div { class: "flex flex-wrap items-center justify-between gap-x-2 gap-y-1.5",
                        span { class: "inline-flex items-center gap-1.5 whitespace-nowrap text-[13px] font-semibold text-beet-accent-text",
                            IconDiscover { size: 14 }
                            "{t.player_why_this_song()}"
                        }
                        if track.waits_for_decision() {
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
                            if track.leaves_with_season() {
                                "{t.player_storage_seasonal()}"
                            } else if track.is_discovery {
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
                            aria_disabled: off.map(|_| "true"),
                            class: "aria-disabled:opacity-40 aria-disabled:cursor-default w-full inline-flex items-center justify-center gap-1.5 min-h-[44px] sm:min-h-[36px] py-1.5 px-3 rounded-[8px] bg-beet-surface-high border border-beet-border-subtle text-beet-crimson-text hover:border-beet-crimson-text/30 hover:bg-beet-crimson-surface text-[12px] font-medium cursor-pointer transition-colors",
                            onclick: move |_| {
                                if DecisionOff::takes_a_press(off) {
                                    on_open_guard_modal.call(track_modal.clone());
                                }
                            },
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

    #[test]
    fn inspector_shows_only_urgent_discovery_deadlines() {
        assert_eq!(inspector_discovery_badge(Some(0)), "Expires today");
        assert_eq!(inspector_discovery_badge(Some(1)), "1 day left");
        assert_eq!(inspector_discovery_badge(Some(3)), "3 days left");
        assert_eq!(inspector_discovery_badge(Some(4)), "Discovery");
        assert_eq!(inspector_discovery_badge(None), "Discovery");
    }

    #[component]
    fn Undoable(children: Element) -> Element {
        let host = crate::use_undo_host();
        crate::use_queue_undo_host(use_player(), host);
        rsx! { {children} }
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
    fn drawer_is_non_modal_landmark_on_desktop_and_modal_dialog_in_overlay_mode() {
        assert_eq!(drawer_dialog_attrs(false), (None, None));
        assert_eq!(drawer_dialog_attrs(true), (Some("dialog"), Some("true")));

        let mut dom = VirtualDom::new(|| {
            let state = use_signal(PlayerState::default);
            let pos = use_signal(|| 0.0f64);
            let dur = use_signal(|| 0.0f64);
            crate::use_undo_host();
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Lyrics),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_decide: move |_| {},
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
        assert!(html.contains("id=\"drawer-lyrics-panel\" role=\"tabpanel\" aria-labelledby=\"drawer-lyrics-tab\""), "{html}");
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
            crate::use_undo_host();
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Inspector),
                        inspected_track: Some(sample_track("other-2", "Inspected Track")),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_decide: move |_| {},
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
            crate::use_undo_host();
            rsx! {
                PlayerProvider {
                    state,
                    position_secs: pos,
                    duration_secs: dur,
                    on_command: move |_: PlayerCommand| {},
                    StudioRightDrawer {
                        active_tab: Some(DrawerTab::Inspector),
                        inspected_track: Some(sample_track("now-1", "Currently Playing")),
                        on_select_tab: move |_| {},
                        on_close: move |_| {},
                        on_fetch_lyrics: move |_| {},
                        on_refresh_guard: move |_| {},
                        on_open_guard_modal: move |_| {},
                        on_decide: move |_| {},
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
    fn the_details_of_a_seasonal_song_offer_to_add_it_or_to_take_it_out() {
        let details = |track: PlayerTrack| {
            let mut dom = VirtualDom::new_with_props(
                |track: PlayerTrack| {
                    let state = use_signal(PlayerState::default);
                    let (pos, dur) = (use_signal(|| 0.0f64), use_signal(|| 0.0f64));
                    crate::use_undo_host();
                    rsx! {
                        PlayerProvider {
                            state,
                            position_secs: pos,
                            duration_secs: dur,
                            on_command: move |_: PlayerCommand| {},
                            StudioRightDrawer {
                                active_tab: Some(DrawerTab::Inspector),
                                inspected_track: Some(track),
                                on_select_tab: move |_| {},
                                on_close: move |_| {},
                                on_fetch_lyrics: move |_| {},
                                on_refresh_guard: move |_| {},
                                on_open_guard_modal: move |_| {},
                                on_decide: move |_| {},
                                on_rate: move |_| {},
                                on_start_radio: move |_| {},
                            }
                        }
                    }
                },
                track,
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };
        let carol = PlayerTrack {
            is_discovery: true,
            is_seasonal: true,
            ..sample_track("carol", "Paper Cranes")
        };
        let html = details(carol.clone());
        for word in ["Remove from mix", "Add to library", "Seasonal mix"] {
            assert!(html.contains(word), "{word} in {html}");
        }
        // The places also hold the words of other songs, unseen.
        for never in ["Discovery", "\"Keep", "\"Drop", "Delete from Library", "Track Radio"] {
            assert!(!html.contains(never), "{never} in {html}");
        }
        // A song of the library has its own actions further down.
        let html = details(PlayerTrack { is_discovery: false, ..carol });
        assert!(html.contains("Delete from Library") && !html.contains("data-decision"), "{html}");
    }

    #[test]
    fn the_details_of_a_song_are_off_while_its_device_is_away() {
        let off = |inspected: &'static str, discovery: bool, away: bool| {
            let mut dom = VirtualDom::new_with_props(
                |(inspected, discovery, away): (&'static str, bool, bool)| {
                    let state = use_signal(|| {
                        let mut there = PlayerState::default();
                        let playing = vec![sample_track("there", "Paper Cranes")];
                        there.hydrate_restored_session(playing, 0, PlaybackStatus::Playing);
                        there.remote_device_id = Some("tv".into());
                        there.remote_away = away;
                        there
                    });
                    let (pos, dur) = (use_signal(|| 0.0f64), use_signal(|| 180.0f64));
                    let track = PlayerTrack {
                        is_discovery: discovery,
                        ..sample_track(inspected, "Paper Cranes")
                    };
                    rsx! {
                        PlayerProvider {
                            state,
                            position_secs: pos,
                            duration_secs: dur,
                            on_command: move |_: PlayerCommand| {},
                            StudioRightDrawer {
                                active_tab: Some(DrawerTab::Inspector),
                                inspected_track: Some(track),
                                on_select_tab: move |_| {},
                                on_close: move |_| {},
                                on_fetch_lyrics: move |_| {},
                                on_refresh_guard: move |_| {},
                                on_open_guard_modal: move |_| {},
                                on_decide: move |_| {},
                                on_rate: move |_| {},
                                on_start_radio: move |_| {},
                            }
                        }
                    }
                },
                (inspected, discovery, away),
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom).matches("aria-disabled=\"true\"").count()
        };
        let stars = 5;
        assert_eq!(off("there", true, true), 3 + stars + 1, "three decisions, the stars and the radio");
        assert_eq!(off("there", false, true), stars + 2, "the stars, the radio and Delete from library");
        assert_eq!(off("there", true, false), 0);
        assert_eq!(off("another", true, true), 0);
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
                    rsx! {
                        LocaleProvider {
                            initial_locale: loc,
                            initial_preference: Some(loc),
                            PlayerProvider {
                                state,
                                position_secs: pos,
                                duration_secs: dur,
                                on_command: move |_: PlayerCommand| {},
                                Undoable {
                                    StudioRightDrawer {
                                        active_tab: Some(DrawerTab::Queue),
                                        on_select_tab: move |_| {},
                                        on_close: move |_| {},
                                        on_fetch_lyrics: move |_| {},
                                        on_refresh_guard: move |_| {},
                                        on_open_guard_modal: move |_| {},
                                        on_decide: move |_| {},
                                        on_rate: move |_| {},
                                        on_start_radio: move |_| {},
                                    }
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
        assert!(fr.contains(">Équilibré<"), "{fr}");
        assert!(fr.contains("Inspecteur"), "{fr}");

        let de = render_in(Locale::De);
        assert!(de.contains("Endlos-Modus"), "{de}");
        assert!(de.contains(">Ausgewogen<"), "{de}");
        assert!(de.contains("Texte"), "{de}");
    }
}
