//! Persistent 84px Refined Midnight Studio bottom player bar with isolated high-frequency
//! scrubber, context-aware curation (Discovery vs Permanent Library), Connect device switcher,
//! volume control, and right-drawer toggles.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::client::{ConnectDevice, DevicePlatform};
use soulbeet_i18n::{use_i18n, Translator};

use crate::{
    format_duration, use_player, FailureAction, IconCar, IconCheck, IconChevronDown, IconDiscover,
    IconHeart, IconInfo, IconLaptop, IconListMusic, IconMic2, IconMonitor, IconMusic, IconPencil,
    IconPictureInPicture2, IconPlay, IconRadio, IconRepeat, IconRepeatOne, IconShare2, IconShuffle,
    IconSkipBack, IconSkipForward, IconSmartphone, IconStar, IconThumbsDown, IconTrash2,
    IconVolume1, IconVolume2, IconVolumeX, IconX, PlaybackNotice, PlayerTrack, RepeatMode,
    StarStrip, StarStripSize, UndoNotices, UndoPlace,
};

use super::playback_failure::{
    use_last_attempt, PlayButton, PlaybackActionPill, PlaybackFailureAnnouncer, PlaybackNoticeLine,
    DOUBLE_CLICK_MS,
};
use super::DrawerTab;

fn repeat_aria_label(mode: RepeatMode, t: Translator) -> &'static str {
    match mode {
        RepeatMode::Off => t.player_repeat_off(),
        RepeatMode::All => t.player_repeat_all(),
        RepeatMode::One => t.player_repeat_one(),
    }
}

fn format_discovery_badge_localized(days_remaining: Option<u32>, t: Translator) -> String {
    match days_remaining {
        Some(0) => t.player_discovery_badge_urgent(t.player_expires_today()),
        Some(days) if days <= crate::URGENT_DISCOVERY_EXPIRY_DAYS => {
            let expiry = t.player_days_left_short(days);
            t.player_discovery_badge_urgent(&expiry)
        }
        _ => t.player_discovery_badge().to_string(),
    }
}

/// Computes the hovered percentage (`0.0..=100.0`) from a local horizontal offset and track width.
fn compute_hover_pct(offset_x: f64, width: f64) -> Option<f64> {
    if !offset_x.is_finite() || !width.is_finite() || width <= 0.0 {
        return None;
    }
    Some(((offset_x / width).clamp(0.0, 1.0)) * 100.0)
}

/// Clamps floating tooltip horizontal anchor percentage so it never clips past the track edges.
fn clamp_tooltip_left_pct(pct: f64) -> f64 {
    if !pct.is_finite() {
        return 6.0;
    }
    pct.clamp(6.0, 94.0)
}

/// Computes normalized playback progress (`0.0..=100.0`) for a given position and duration.
fn compute_progress_pct(pos: f64, dur: f64) -> f64 {
    if !pos.is_finite() || !dur.is_finite() || dur <= 0.0 {
        return 0.0;
    }
    ((pos.clamp(0.0, dur) / dur) * 100.0).clamp(0.0, 100.0)
}

/// Formats the preview timestamp for a hovered percentage along a track of `duration` seconds.
fn format_hover_timestamp(duration: f64, hover_pct: f64) -> String {
    if !duration.is_finite() || duration <= 0.0 || !hover_pct.is_finite() {
        return format_duration(0);
    }
    let frac = (hover_pct.clamp(0.0, 100.0)) / 100.0;
    let secs = (duration * frac).clamp(0.0, duration);
    format_duration(secs.floor() as u32)
}

/// Computes the integer volume percentage (`0..=100`), accounting for mute state and non-finite inputs.
fn compute_volume_pct(volume: f32, muted: bool) -> u32 {
    if muted || !volume.is_finite() {
        return 0;
    }
    (volume.clamp(0.0, 1.0) * 100.0).round() as u32
}

/// Isolated playback scrubber reading `player.position_signal()` and `player.duration_signal()`
/// so 4–10Hz audio time updates ONLY re-render this compact scrubber and never the rest of the
/// player bar or studio shell.
#[component]
fn PlayerScrubber(
    track_id: Option<String>,
    has_track: bool,
    codec_badge: Option<String>,
    #[props(default)] full_width: bool,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let mut track_el = use_signal(|| None::<Rc<MountedData>>);
    let mut track_rect = use_signal(|| (0.0f64, 0.0f64));
    let mut is_hovered = use_signal(|| false);
    let mut hover_pct = use_signal(|| None::<f64>);
    let mut drag_secs = use_signal(|| None::<f64>);

    use_effect(use_reactive(&track_id, move |_| {
        drag_secs.set(None);
    }));

    let pos = *player.position_signal().read();
    let dur = *player.duration_signal().read();
    let can_seek = has_track && dur.is_finite() && dur > 0.0;
    let max_dur = if can_seek { dur } else { 1.0 };

    let active_drag = if can_seek { drag_secs() } else { None };
    let is_dragging = active_drag.is_some();

    let display_pos = if let Some(ds) = active_drag {
        ds.clamp(0.0, max_dur)
    } else if pos.is_finite() {
        pos.clamp(0.0, max_dur)
    } else {
        0.0
    };
    let pct = compute_progress_pct(display_pos, if can_seek { dur } else { 0.0 });
    let active_hover = if can_seek { hover_pct() } else { None };

    let container_class = if full_width {
        "flex items-center gap-2.5 w-full"
    } else {
        "flex items-center gap-2.5 w-full max-w-xl"
    };

    let rail_height_class = match (full_width, is_dragging) {
        (true, true) => "h-2",
        (true, false) => "h-1.5 group-hover:h-2 group-focus-within:h-2",
        (false, true) => "h-1.5",
        (false, false) => "h-1 group-hover:h-1.5 group-focus-within:h-1.5",
    };

    let fill_class = if is_dragging {
        "relative h-full rounded-full bg-beet-leaf-glow transition-[background-color] duration-150"
    } else {
        "relative h-full rounded-full bg-beet-leaf-solid group-hover:bg-beet-leaf-glow group-focus-within:bg-beet-leaf-glow transition-[width,background-color] duration-75"
    };

    let thumb_visibility_class = if is_dragging {
        "scale-100 opacity-100"
    } else if full_width {
        "scale-0 opacity-0 group-hover:scale-100 group-hover:opacity-100 group-focus-within:scale-100 group-focus-within:opacity-100 [@media(hover:none)]:scale-100 [@media(hover:none)]:opacity-100"
    } else {
        "scale-0 opacity-0 group-hover:scale-100 group-hover:opacity-100 group-focus-within:scale-100 group-focus-within:opacity-100"
    };
    let scrubber_hit_height = if full_width { "h-10" } else { "h-5" };

    let tooltip_pct = if is_dragging {
        Some(pct)
    } else {
        active_hover
    };

    let dur_secs = if can_seek { dur.floor() as u32 } else { 0 };
    let display_secs = display_pos.floor() as u32;

    rsx! {
        div { class: "{container_class}",
            span { class: "w-10 text-right tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                "{format_duration(display_secs)}"
            }

            div {
                class: "relative flex-1 {scrubber_hit_height} flex items-center group",
                onmounted: move |evt| {
                    let data = evt.data();
                    track_el.set(Some(data.clone()));
                    spawn(async move {
                        if let Ok(rect) = data.get_client_rect().await {
                            let w = rect.size.width;
                            if w.is_finite() && w > 0.0 {
                                track_rect.set((rect.origin.x, w));
                            }
                        }
                    });
                },
                onmouseenter: move |evt: MouseEvent| {
                    is_hovered.set(true);
                    let client_x = evt.data().client_coordinates().x;
                    if let Some(el) = track_el.read().clone() {
                        spawn(async move {
                            if let Ok(rect) = el.get_client_rect().await {
                                let w = rect.size.width;
                                if w.is_finite() && w > 0.0 {
                                    track_rect.set((rect.origin.x, w));
                                    if *is_hovered.peek() {
                                        hover_pct.set(compute_hover_pct(client_x - rect.origin.x, w));
                                    }
                                }
                            }
                        });
                    }
                },
                onmousemove: move |evt: MouseEvent| {
                    is_hovered.set(true);
                    let client_x = evt.data().client_coordinates().x;
                    let (left, width) = *track_rect.read();
                    if width > 0.0 {
                        hover_pct.set(compute_hover_pct(client_x - left, width));
                    } else if let Some(el) = track_el.read().clone() {
                        spawn(async move {
                            if let Ok(rect) = el.get_client_rect().await {
                                let w = rect.size.width;
                                if w.is_finite() && w > 0.0 {
                                    track_rect.set((rect.origin.x, w));
                                    if *is_hovered.peek() {
                                        hover_pct.set(compute_hover_pct(client_x - rect.origin.x, w));
                                    }
                                }
                            }
                        });
                    }
                },
                onmouseleave: move |evt: MouseEvent| {
                    is_hovered.set(false);
                    hover_pct.set(None);
                    if evt.data().held_buttons().is_empty() {
                        drag_secs.set(None);
                    }
                },

                // Floating Commit Mono timestamp preview tooltip
                if let Some(tp) = tooltip_pct {
                    div {
                        class: "absolute -top-7 -translate-x-1/2 px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-default text-[11px] tabular-nums-mono text-beet-text-primary shadow-md whitespace-nowrap pointer-events-none z-10",
                        style: "left: {clamp_tooltip_left_pct(tp):.1}%;",
                        "{format_hover_timestamp(dur, tp)}"
                    }
                }

                // Visible scrubber rail with smooth expansion and keyboard focus ring
                div { class: "relative w-full rounded-full bg-beet-surface-highest overflow-hidden transition-[height,background-color] duration-150 pointer-events-none group-focus-within:ring-2 group-focus-within:ring-beet-leaf-glow/70 group-focus-within:ring-offset-1 group-focus-within:ring-offset-beet-canvas {rail_height_class}",
                    // Subtle cursor ghost fill behind active fill
                    if let Some(hp) = active_hover {
                        div {
                            class: "absolute inset-y-0 left-0 rounded-full bg-beet-leaf-glow/20 pointer-events-none",
                            style: "width: {hp:.2}%;",
                        }
                    }
                    // Active playback fill
                    div {
                        class: "{fill_class}",
                        style: "width: {pct:.2}%;",
                    }
                }

                // Glowing playhead scrubber thumb
                if can_seek {
                    div {
                        class: "absolute top-1/2 -translate-x-1/2 -translate-y-1/2 w-3 h-3 rounded-full bg-beet-text-primary ring-2 ring-beet-leaf-glow shadow-[0_0_8px_rgba(0,229,141,0.55)] pointer-events-none transition-[transform,opacity] duration-150 {thumb_visibility_class}",
                        style: "left: {pct:.2}%;",
                    }
                }

                input {
                    r#type: "range",
                    min: "0",
                    max: "{max_dur:.1}",
                    step: "0.5",
                    value: "{display_pos:.1}",
                    disabled: !can_seek,
                    aria_label: "{t.player_seek_aria()}",
                    class: "absolute inset-0 w-full h-full opacity-0 cursor-pointer disabled:cursor-default touch-none",
                    oninput: move |evt| {
                        if let Ok(next) = evt.value().parse::<f64>() {
                            let clamped = next.clamp(0.0, max_dur);
                            drag_secs.set(Some(clamped));
                            player.seek(clamped);
                        }
                    },
                    onchange: move |evt| {
                        if let Ok(next) = evt.value().parse::<f64>() {
                            player.seek(next.clamp(0.0, max_dur));
                        }
                        drag_secs.set(None);
                    },
                    onpointerup: move |_| {
                        drag_secs.set(None);
                    },
                    onmouseup: move |_| {
                        drag_secs.set(None);
                    },
                    onpointercancel: move |_| {
                        drag_secs.set(None);
                    },
                    onkeyup: move |_| {
                        drag_secs.set(None);
                    },
                    onblur: move |_| {
                        drag_secs.set(None);
                    },
                }
            }

            span { class: "w-10 text-left tabular-nums-mono text-[11px] text-beet-text-tertiary shrink-0",
                "{format_duration(dur_secs)}"
            }

            if let Some(badge) = codec_badge.as_deref().filter(|b| !b.trim().is_empty()) {
                span { class: "hidden md:inline-flex items-center px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold tracking-wider shrink-0",
                    "{badge}"
                }
            }
        }
    }
}

/// Custom-rail studio volume slider matching `PlayerScrubber`'s visual language:
/// hover-expand rail, active glow fill, playhead knob, floating `%` tooltip, and focus-within ring.
#[component]
fn PlayerVolumeSlider(volume: f32, muted: bool, on_change: EventHandler<f32>) -> Element {
    let t = use_i18n();
    let mut track_el = use_signal(|| None::<Rc<MountedData>>);
    let mut track_rect = use_signal(|| (0.0f64, 0.0f64));
    let mut is_hovered = use_signal(|| false);
    let mut hover_pct = use_signal(|| None::<f64>);
    let mut is_dragging = use_signal(|| false);

    let effective_vol = if muted {
        0.0f32
    } else if volume.is_finite() {
        volume.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let vol_pct = compute_volume_pct(volume, muted);
    let dragging = is_dragging();

    let rail_height_class = if dragging {
        "h-1.5"
    } else {
        "h-1 group-hover:h-1.5 group-focus-within:h-1.5"
    };

    let fill_class = if dragging {
        "relative h-full rounded-full bg-beet-leaf-glow transition-[background-color] duration-150"
    } else {
        "relative h-full rounded-full bg-beet-leaf-solid group-hover:bg-beet-leaf-glow group-focus-within:bg-beet-leaf-glow transition-[width,background-color] duration-75"
    };

    let thumb_visibility_class = if dragging {
        "scale-100 opacity-100"
    } else {
        "scale-0 opacity-0 group-hover:scale-100 group-hover:opacity-100 group-focus-within:scale-100 group-focus-within:opacity-100"
    };

    let tooltip = if dragging {
        Some((f64::from(vol_pct), vol_pct))
    } else {
        hover_pct().map(|hp| (hp, hp.round().clamp(0.0, 100.0) as u32))
    };

    rsx! {
        div {
            class: "relative w-20 h-5 flex items-center group",
            onmounted: move |evt| {
                let data = evt.data();
                track_el.set(Some(data.clone()));
                spawn(async move {
                    if let Ok(rect) = data.get_client_rect().await {
                        let w = rect.size.width;
                        if w.is_finite() && w > 0.0 {
                            track_rect.set((rect.origin.x, w));
                        }
                    }
                });
            },
            onmouseenter: move |evt: MouseEvent| {
                is_hovered.set(true);
                let client_x = evt.data().client_coordinates().x;
                if let Some(el) = track_el.read().clone() {
                    spawn(async move {
                        if let Ok(rect) = el.get_client_rect().await {
                            let w = rect.size.width;
                            if w.is_finite() && w > 0.0 {
                                track_rect.set((rect.origin.x, w));
                                if *is_hovered.peek() {
                                    hover_pct.set(compute_hover_pct(client_x - rect.origin.x, w));
                                }
                            }
                        }
                    });
                }
            },
            onmousemove: move |evt: MouseEvent| {
                is_hovered.set(true);
                let client_x = evt.data().client_coordinates().x;
                let (left, width) = *track_rect.read();
                if width > 0.0 {
                    hover_pct.set(compute_hover_pct(client_x - left, width));
                } else if let Some(el) = track_el.read().clone() {
                    spawn(async move {
                        if let Ok(rect) = el.get_client_rect().await {
                            let w = rect.size.width;
                            if w.is_finite() && w > 0.0 {
                                track_rect.set((rect.origin.x, w));
                                if *is_hovered.peek() {
                                    hover_pct.set(compute_hover_pct(client_x - rect.origin.x, w));
                                }
                            }
                        }
                    });
                }
            },
            onmouseleave: move |evt: MouseEvent| {
                is_hovered.set(false);
                hover_pct.set(None);
                if evt.data().held_buttons().is_empty() {
                    is_dragging.set(false);
                }
            },

            if let Some((anchor_pct, label_pct)) = tooltip {
                div {
                    class: "absolute -top-7 -translate-x-1/2 px-1.5 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-default text-[11px] tabular-nums-mono text-beet-text-primary shadow-md whitespace-nowrap pointer-events-none z-10",
                    style: "left: {clamp_tooltip_left_pct(anchor_pct):.1}%;",
                    "{label_pct}%"
                }
            }

            div { class: "relative w-full rounded-full bg-beet-surface-highest overflow-hidden transition-[height,background-color] duration-150 pointer-events-none group-focus-within:ring-2 group-focus-within:ring-beet-leaf-glow/70 group-focus-within:ring-offset-1 group-focus-within:ring-offset-beet-canvas {rail_height_class}",
                if let Some(hp) = hover_pct() {
                    div {
                        class: "absolute inset-y-0 left-0 rounded-full bg-beet-leaf-glow/20 pointer-events-none",
                        style: "width: {hp:.2}%;",
                    }
                }
                div {
                    class: "{fill_class}",
                    style: "width: {vol_pct}%;",
                }
            }

            div {
                class: "absolute top-1/2 -translate-x-1/2 -translate-y-1/2 w-3 h-3 rounded-full bg-beet-text-primary ring-2 ring-beet-leaf-glow shadow-[0_0_8px_rgba(0,229,141,0.55)] pointer-events-none transition-[transform,opacity] duration-150 {thumb_visibility_class}",
                style: "left: {vol_pct}%;",
            }

            input {
                r#type: "range",
                min: "0",
                max: "1",
                step: "0.01",
                value: "{effective_vol:.2}",
                aria_label: "{t.player_volume_aria()}",
                class: "absolute inset-0 w-full h-full opacity-0 cursor-pointer touch-none",
                oninput: move |evt| {
                    if let Ok(v) = evt.value().parse::<f32>() {
                        is_dragging.set(true);
                        on_change.call(v.clamp(0.0, 1.0));
                    }
                },
                onchange: move |evt| {
                    if let Ok(v) = evt.value().parse::<f32>() {
                        on_change.call(v.clamp(0.0, 1.0));
                    }
                    is_dragging.set(false);
                },
                onpointerup: move |_| is_dragging.set(false),
                onmouseup: move |_| is_dragging.set(false),
                onpointercancel: move |_| is_dragging.set(false),
                onkeyup: move |_| is_dragging.set(false),
                onblur: move |_| is_dragging.set(false),
            }
        }
    }
}

/// Isolated 2px top progress line for the mobile mini-player bar so high-frequency playback
/// position ticks never re-render the rest of the player bar.
#[component]
fn MobileProgressLine(has_track: bool) -> Element {
    let player = use_player();
    let pos = *player.position_signal().read();
    let dur = *player.duration_signal().read();
    let pct = if has_track {
        compute_progress_pct(pos, dur)
    } else {
        0.0
    };

    rsx! {
        div {
            aria_hidden: "true",
            class: "sm:hidden absolute inset-x-0 top-0 h-[2px] bg-beet-surface-highest overflow-hidden pointer-events-none",
            div {
                class: "h-full bg-beet-leaf-solid transition-[width] duration-150",
                style: "width: {pct:.2}%;",
            }
        }
    }
}

/// Connection state of the Soulbeet Connect multi-device WebSocket hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectHubStatus {
    /// Initial handshake or first reconnect attempt is in flight.
    #[default]
    Connecting,
    /// Handshake confirmed and live device events are flowing.
    Connected,
    /// Repeated handshake attempts failed without establishing a live socket.
    Unavailable,
}

/// Renders the matching platform icon for a Soulbeet Connect device.
#[component]
fn DevicePlatformIcon(
    platform: DevicePlatform,
    #[props(default = 15)] size: u32,
    #[props(default)] class: String,
) -> Element {
    match platform {
        DevicePlatform::Desktop => rsx! { IconMonitor { size, class } },
        DevicePlatform::Android => rsx! { IconSmartphone { size, class } },
        DevicePlatform::AndroidAuto => rsx! { IconCar { size, class } },
        DevicePlatform::Web => rsx! { IconLaptop { size, class } },
    }
}

/// Subtle 3-bar equalizer pulse shown when a Connect device is actively playing.
#[component]
fn ConnectEqBars() -> Element {
    rsx! {
        span {
            class: "inline-flex items-end gap-[2px] h-3 shrink-0",
            aria_hidden: "true",
            span { class: "w-[2px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar" }
            span {
                class: "w-[2px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                style: "animation-delay: 180ms;",
            }
            span {
                class: "w-[2px] h-full rounded-full bg-beet-leaf-glow beet-eq-bar",
                style: "animation-delay: 360ms;",
            }
        }
    }
}

/// Shared Connect device switcher body used inside both the desktop popover and the mobile sheet.
#[component]
fn ConnectDeviceListBody(
    connect_devices: Vec<ConnectDevice>,
    connect_status: ConnectHubStatus,
    local_device_id: String,
    controlled_device_id: Option<String>,
    can_transfer: bool,
    on_claim_active_device: Option<EventHandler<()>>,
    on_transfer_to_device: Option<EventHandler<String>>,
    on_control_device: Option<EventHandler<Option<String>>>,
    on_rename_device: Option<EventHandler<String>>,
    on_close: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let mut editing_self = use_signal(|| false);
    let mut draft_name = use_signal(String::new);

    let has_remote_controlled = controlled_device_id.is_some();

    rsx! {
        div { class: "space-y-2.5",
            div { class: "flex items-center justify-between gap-2",
                span { class: "text-[12px] font-semibold text-beet-text-primary",
                    "{t.player_connect_brand()}"
                }
                if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-gold",
                        "{t.player_connect_offline_badge()}"
                    }
                } else {
                    span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-wider text-beet-leaf-text",
                        "{t.player_connect_online_count(connect_devices.len())}"
                    }
                }
            }

            if connect_devices.is_empty() {
                if connect_status == ConnectHubStatus::Unavailable {
                    div { class: "rounded-[8px] bg-beet-gold-surface border border-beet-gold/30 px-2.5 py-2 space-y-1",
                        p { class: "text-[12px] font-medium text-beet-gold",
                            "{t.player_connect_unavailable_title()}"
                        }
                        p { class: "text-[11px] leading-relaxed text-beet-text-secondary",
                            "{t.player_connect_unavailable_hint()}"
                        }
                    }
                } else {
                    p { class: "text-[12px] text-beet-text-tertiary py-2",
                        "{t.player_connect_connecting()}"
                    }
                }
            } else {
                div { class: "space-y-1.5 max-h-[60vh] sm:max-h-72 overflow-y-auto studio-scrollbar",
                    for dev in connect_devices.iter() {
                        {
                            let is_self = dev.device_id == local_device_id;
                            let is_controlled = !is_self
                                && controlled_device_id.as_deref() == Some(dev.device_id.as_str());
                            let target_id = dev.device_id.clone();
                            let target_id_transfer = dev.device_id.clone();
                            let dev_name_for_edit = dev.name.clone();
                            let platform = dev.platform;
                            let dev_playing = dev.snapshot.as_ref().is_some_and(|s| s.is_playing);
                            let track_subtitle = dev.snapshot.as_ref().and_then(|s| {
                                let title = s.title.as_deref().map(str::trim).filter(|t| !t.is_empty())?;
                                let artist = s.artist.as_deref().map(str::trim).filter(|a| !a.is_empty());
                                Some(match artist {
                                    Some(a) => format!("{title} · {a}"),
                                    None => title.to_string(),
                                })
                            });
                            let row_class = if is_controlled {
                                "w-full rounded-[10px] bg-beet-leaf-surface border border-beet-leaf-solid/45 px-2.5 py-2 transition-colors"
                            } else if dev.is_active {
                                "w-full rounded-[10px] bg-beet-leaf-surface/60 border border-beet-leaf-solid/25 hover:border-beet-leaf-solid/45 px-2.5 py-2 transition-colors"
                            } else {
                                "w-full rounded-[10px] bg-beet-surface/50 hover:bg-beet-surface-highest border border-transparent px-2.5 py-2 transition-colors"
                            };
                            let icon_class = if is_controlled || dev.is_active {
                                "text-beet-leaf-text shrink-0".to_string()
                            } else {
                                "text-beet-text-secondary shrink-0".to_string()
                            };

                            if is_self {
                                rsx! {
                                    div {
                                        key: "{dev.device_id}",
                                        class: "{row_class}",
                                        if editing_self() {
                                            div {
                                                class: "flex items-center gap-1.5",
                                                onclick: move |evt: MouseEvent| evt.stop_propagation(),
                                                input {
                                                    r#type: "text",
                                                    aria_label: "{t.player_connect_rename_aria()}",
                                                    maxlength: "128",
                                                    autofocus: true,
                                                    value: "{draft_name}",
                                                    class: "flex-1 min-w-0 h-8 px-2 rounded-[6px] bg-beet-sunken border border-beet-border-strong text-[12px] text-beet-text-primary focus:outline-none focus:border-beet-leaf-solid",
                                                    oninput: move |evt| draft_name.set(evt.value()),
                                                    onkeydown: move |evt: KeyboardEvent| {
                                                        evt.stop_propagation();
                                                        if evt.key() == Key::Enter {
                                                            evt.prevent_default();
                                                            let trimmed = draft_name.peek().trim().to_string();
                                                            if !trimmed.is_empty() {
                                                                if let Some(cb) = &on_rename_device {
                                                                    cb.call(trimmed);
                                                                }
                                                            }
                                                            editing_self.set(false);
                                                        } else if evt.key() == Key::Escape {
                                                            evt.prevent_default();
                                                            editing_self.set(false);
                                                        }
                                                    },
                                                }
                                                button {
                                                    r#type: "button",
                                                    aria_label: "{t.player_connect_save_name_aria()}",
                                                    title: "{t.settings_save()}",
                                                    class: "w-7 h-7 rounded-[6px] inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 cursor-pointer shrink-0",
                                                    onclick: move |_| {
                                                        let trimmed = draft_name.peek().trim().to_string();
                                                        if !trimmed.is_empty() {
                                                            if let Some(cb) = &on_rename_device {
                                                                cb.call(trimmed);
                                                            }
                                                        }
                                                        editing_self.set(false);
                                                    },
                                                    IconCheck { size: 13 }
                                                }
                                                button {
                                                    r#type: "button",
                                                    aria_label: "{t.player_connect_cancel_rename_aria()}",
                                                    title: "{t.settings_cancel()}",
                                                    class: "w-7 h-7 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface cursor-pointer shrink-0",
                                                    onclick: move |_| editing_self.set(false),
                                                    IconX { size: 13 }
                                                }
                                            }
                                        } else {
                                            div { class: "flex items-center justify-between gap-2",
                                                div { class: "flex items-center gap-2 min-w-0 flex-1",
                                                    DevicePlatformIcon { platform, size: 15, class: icon_class }
                                                    div { class: "min-w-0 flex-1",
                                                        div { class: "flex items-center gap-1 min-w-0",
                                                            p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                                "{dev.name}"
                                                            }
                                                            span { class: "text-[11px] text-beet-text-tertiary shrink-0",
                                                                "{t.player_connect_this_device()}"
                                                            }
                                                            if on_rename_device.is_some() {
                                                                button {
                                                                    r#type: "button",
                                                                    aria_label: "{t.player_connect_rename_aria()}",
                                                                    title: "{t.player_connect_rename_title()}",
                                                                    class: "w-6 h-6 rounded-[6px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors shrink-0",
                                                                    onclick: move |evt: MouseEvent| {
                                                                        evt.stop_propagation();
                                                                        draft_name.set(dev_name_for_edit.clone());
                                                                        editing_self.set(true);
                                                                    },
                                                                    IconPencil { size: 11 }
                                                                }
                                                            }
                                                        }
                                                        if let Some(ref sub) = track_subtitle {
                                                            div { class: "flex items-center gap-1.5 min-w-0 mt-0.5",
                                                                if dev_playing {
                                                                    ConnectEqBars {}
                                                                }
                                                                p { class: "text-[11px] text-beet-text-tertiary truncate",
                                                                    "{sub}"
                                                                }
                                                                span {
                                                                    class: if dev_playing {
                                                                        "text-[10px] font-medium text-beet-leaf-text shrink-0"
                                                                    } else {
                                                                        "text-[10px] text-beet-text-disabled shrink-0"
                                                                    },
                                                                    if dev_playing { "{t.player_connect_playing()}" } else { "{t.player_connect_paused()}" }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                                div { class: "flex items-center gap-1 shrink-0",
                                                    if has_remote_controlled {
                                                        if let Some(cb) = &on_control_device {
                                                            {
                                                                let cb = *cb;
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "h-7 px-2 rounded-full border border-beet-border-strong bg-beet-surface text-[11px] font-medium text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                                                                        onclick: move |_| {
                                                                            cb.call(None);
                                                                            on_close.call(());
                                                                        },
                                                                        "{t.player_local()}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if !dev.is_active || has_remote_controlled {
                                                        if let Some(cb) = &on_claim_active_device {
                                                            {
                                                                let cb = *cb;
                                                                rsx! {
                                                                    button {
                                                                        r#type: "button",
                                                                        class: "h-7 px-2.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold hover:brightness-105 cursor-pointer transition-[filter]",
                                                                        onclick: move |_| {
                                                                            cb.call(());
                                                                            on_close.call(());
                                                                        },
                                                                        "{t.player_play_here()}"
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "tabular-nums-mono text-[10px] font-semibold text-beet-leaf-text px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/30",
                                                            "{t.player_connect_active_badge()}"
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            } else {
                                rsx! {
                                    div {
                                        key: "{dev.device_id}",
                                        class: "{row_class} flex items-center justify-between gap-2",
                                        button {
                                            r#type: "button",
                                            class: "flex items-center gap-2 min-w-0 flex-1 text-left cursor-pointer",
                                            onclick: move |_| {
                                                if let Some(cb) = &on_control_device {
                                                    cb.call(Some(target_id.clone()));
                                                } else if let Some(cb) = &on_transfer_to_device {
                                                    cb.call(target_id.clone());
                                                }
                                                on_close.call(());
                                            },
                                            DevicePlatformIcon { platform, size: 15, class: icon_class }
                                            div { class: "min-w-0 flex-1",
                                                div { class: "flex items-center gap-1.5 min-w-0",
                                                    p { class: "text-[13px] font-medium text-beet-text-primary truncate",
                                                        "{dev.name}"
                                                    }
                                                    if dev_playing {
                                                        ConnectEqBars {}
                                                    }
                                                }
                                                if let Some(ref sub) = track_subtitle {
                                                    div { class: "flex items-center gap-1.5 min-w-0 mt-0.5",
                                                        p { class: "text-[11px] text-beet-text-tertiary truncate",
                                                            "{sub}"
                                                        }
                                                        span {
                                                            class: if dev_playing {
                                                                "text-[10px] font-medium text-beet-leaf-text shrink-0"
                                                            } else {
                                                                "text-[10px] text-beet-text-disabled shrink-0"
                                                            },
                                                            if dev_playing { "{t.player_connect_playing()}" } else { "{t.player_connect_paused()}" }
                                                        }
                                                    }
                                                } else {
                                                    p { class: "text-[11px] text-beet-text-disabled truncate mt-0.5",
                                                        "{t.player_connect_tap_control()}"
                                                    }
                                                }
                                            }
                                        }
                                        div { class: "flex items-center gap-1.5 shrink-0",
                                            if is_controlled {
                                                span { class: "tabular-nums-mono text-[10px] font-semibold text-beet-leaf-text px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/35",
                                                    "{t.player_connect_controlling_badge()}"
                                                }
                                            } else if dev.is_active {
                                                span { class: "tabular-nums-mono text-[10px] font-semibold text-beet-leaf-text px-1.5 py-0.5 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/25",
                                                    "{t.player_connect_active_badge()}"
                                                }
                                            }
                                            if !is_controlled && can_transfer {
                                                if let Some(cb) = &on_transfer_to_device {
                                                    {
                                                        let cb = *cb;
                                                        rsx! {
                                                            button {
                                                                r#type: "button",
                                                                title: "{t.player_connect_transfer_to(&dev.name)}",
                                                                aria_label: "{t.player_connect_transfer_to(&dev.name)}",
                                                                class: "h-7 px-2.5 rounded-full border border-beet-border-strong bg-beet-surface text-[11px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer transition-colors",
                                                                onclick: move |evt: MouseEvent| {
                                                                    evt.stop_propagation();
                                                                    cb.call(target_id_transfer.clone());
                                                                    on_close.call(());
                                                                },
                                                                "{t.player_connect_transfer()}"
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
                }
            }
        }
    }
}

/// Persistent 84px studio bottom player bar shared across Web and Desktop.
/// On mobile phones (`< sm`), renders a Spotify-style mini-player bar with a thin top progress
/// line, full-width readable title/artist, 44x44px quick controls, and an expandable full-screen
/// Now Playing sheet.
#[component]
pub fn StudioPlayerBar(
    active_drawer_tab: Option<DrawerTab>,
    on_toggle_drawer: EventHandler<DrawerTab>,
    #[props(default)] connect_devices: Vec<ConnectDevice>,
    #[props(default)] connect_status: ConnectHubStatus,
    #[props(default)] local_device_id: String,
    #[props(default)] acquiring_in_flight: bool,
    #[props(default)] preview_can_count: Option<bool>,
    on_keep: EventHandler<PlayerTrack>,
    on_drop: EventHandler<PlayerTrack>,
    on_star: EventHandler<(PlayerTrack, bool)>,
    on_rate: EventHandler<(PlayerTrack, u8)>,
    on_start_radio: EventHandler<PlayerTrack>,
    #[props(default)] on_share: Option<EventHandler<PlayerTrack>>,
    #[props(default)] on_claim_active_device: Option<EventHandler<()>>,
    #[props(default)] on_transfer_to_device: Option<EventHandler<String>>,
    #[props(default)] mini_player_open: bool,
    #[props(default)] on_toggle_mini_player: Option<EventHandler<()>>,
    #[props(default)] on_inspect_current: Option<EventHandler<()>>,
    #[props(default)] on_artist_click: Option<EventHandler<String>>,
    #[props(default)] on_album_click: Option<EventHandler<String>>,
    #[props(default)] route_key: Option<String>,
    #[props(default)] initial_mobile_sheet_open: bool,
    #[props(default)] initial_connect_open: bool,
    #[props(default)] controlled_device_id: Option<String>,
    #[props(default)] on_control_device: Option<EventHandler<Option<String>>>,
    #[props(default)] on_rename_device: Option<EventHandler<String>>,
    #[props(default)] on_open_settings: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    let player = use_player();
    let state = player.snapshot();
    let short_song = use_memo(move || {
        let duration = player.duration_secs();
        if duration.is_finite() && duration > 0.0 {
            duration < 30.0
        } else {
            player
                .state_signal()
                .read()
                .current_track
                .as_ref()
                .and_then(|track| track.duration_secs)
                .is_some_and(|seconds| (1..30).contains(&seconds))
        }
    });
    let mut connect_open = use_signal(move || initial_connect_open);
    let mut now_playing_open = use_signal(move || initial_mobile_sheet_open);
    let mut rating_popover_open = use_signal(|| false);
    let mut last_route_key = use_signal(|| route_key.clone());
    if *last_route_key.peek() != route_key {
        last_route_key.set(route_key.clone());
        if *now_playing_open.peek() {
            now_playing_open.set(false);
        }
        if *rating_popover_open.peek() {
            rating_popover_open.set(false);
        }
    }
    let current_track_id = state.current_track.as_ref().map(|t| t.id.clone());
    let mut last_rated_track_id = use_signal(|| current_track_id.clone());
    if *last_rated_track_id.peek() != current_track_id {
        last_rated_track_id.set(current_track_id);
        if *rating_popover_open.peek() {
            rating_popover_open.set(false);
        }
    }
    let mut failed_art = use_signal(|| None::<String>);

    let current = state.current_track.clone();
    let has_track = current.is_some();
    let is_playing = state.status.is_playing();
    let show_autoplay_resume = state.autoplay_blocked && has_track && !is_playing;
    let is_busy = state.status.is_busy() || acquiring_in_flight;

    let show_art = current
        .as_ref()
        .and_then(|t| t.cover_art_url.as_ref())
        .filter(|u| !u.is_empty() && failed_art.read().as_ref() != Some(*u))
        .cloned();

    let other_device_count = connect_devices
        .iter()
        .filter(|d| d.device_id != local_device_id)
        .count();

    let effective_controlled_id = controlled_device_id
        .clone()
        .or_else(|| state.remote_device_id.clone());

    let controlled_device = effective_controlled_id.as_deref().and_then(|cid| {
        connect_devices
            .iter()
            .find(|d| d.device_id == cid && d.device_id != local_device_id)
    });

    let remote_banner_info: Option<(String, DevicePlatform, bool)> = if let Some(dev) =
        controlled_device
    {
        let remote_playing = dev
            .snapshot
            .as_ref()
            .map(|s| s.is_playing)
            .unwrap_or(is_playing);
        Some((dev.name.clone(), dev.platform, remote_playing))
    } else if let Some(ref rname) = state.remote_device_name {
        Some((
            rname.clone(),
            state.remote_device_platform.unwrap_or(DevicePlatform::Web),
            is_playing,
        ))
    } else {
        None
    };

    let is_remote_mode = remote_banner_info.is_some();
    let notice = state.playback_notice().filter(|_| !is_remote_mode);
    let song_tools = !notice.is_some_and(PlaybackNotice::hides_song_tools);
    let action_beside_song = notice.is_some_and(PlaybackNotice::has_action);
    let song_title = current.as_ref().map(|t| t.title.clone()).unwrap_or_default();
    let recover = use_callback(move |action: FailureAction| {
        player.recover_playback(action);
        if action == FailureAction::OpenSettings {
            now_playing_open.set(false);
            on_open_settings.call(());
        }
    });

    // The wide bar has Pause and Retry in two places, one at a time. The keyboard goes along.
    let mut wide_play = use_signal(|| None::<Rc<MountedData>>);
    let mut wide_action = use_signal(|| None::<Rc<MountedData>>);
    let mut play_focused = use_signal(|| false);
    let mut action_focused = use_signal(|| false);
    use_effect(move || {
        let notice = player.state_signal().read().playback_notice();
        let (mut left, next) = if notice.is_some_and(PlaybackNotice::has_action) {
            (play_focused, wide_action)
        } else {
            (action_focused, wide_play)
        };
        if !left.replace(false) {
            return;
        }
        let next = next.peek().clone();
        if let Some(next) = next {
            spawn(async move {
                let _ = next.set_focus(true).await;
            });
        }
    });
    let last_attempt = use_last_attempt();
    // The tools come back where Retry or Pause stood, but not under the end of a double click.
    let mut tools_wait = use_signal(|| false);
    let mut tools_return = use_signal(|| None::<dioxus::core::Task>);
    use_effect(use_reactive!(|action_beside_song| {
        if let Some(task) = tools_return.replace(None) {
            task.cancel();
        }
        if action_beside_song {
            tools_wait.set(true);
        } else if *tools_wait.peek() {
            let task = spawn(async move {
                crate::sleep_ms(DOUBLE_CLICK_MS as u32).await;
                tools_wait.set(false);
            });
            tools_return.set(Some(task));
        }
    }));
    let preview_hint = super::i18n::discovery_preview_badge_tooltip(
        t,
        preview_can_count
            .filter(|_| !is_remote_mode && effective_controlled_id.is_none())
            .map(|enabled| enabled && !short_song()),
    );
    let can_transfer = has_track || !state.queue.is_empty();

    let open_inspector = move || {
        if let Some(cb) = &on_inspect_current {
            cb.call(());
        } else {
            on_toggle_drawer.call(DrawerTab::Inspector);
        }
    };

    rsx! {
        footer {
            aria_label: "{t.player_audio_player_aria()}",
            "data-bottom-bar": "",
            class: "relative shrink-0 bg-beet-surface-low border-t border-beet-border-subtle flex flex-col z-30",

            PlaybackFailureAnnouncer { notice, song: song_title.clone() }

            // Integrated Remote Control Mint Banner along the top of StudioPlayerBar
            if let Some((ref rname, rplatform, rplaying)) = remote_banner_info {
                div {
                    role: "status",
                    aria_live: "polite",
                    class: "w-full bg-beet-leaf-surface border-b border-beet-leaf-solid/30 text-beet-leaf-text pl-[calc(0.75rem+env(safe-area-inset-left,0px))] pr-[calc(0.75rem+env(safe-area-inset-right,0px))] sm:pl-[calc(1.25rem+env(safe-area-inset-left,0px))] sm:pr-[calc(1.25rem+env(safe-area-inset-right,0px))] py-1 flex flex-wrap sm:flex-nowrap items-center justify-between gap-x-2 gap-y-1 text-[12px]",
                    div { class: "flex items-center gap-1.5 sm:gap-2 min-w-0 flex-1",
                        DevicePlatformIcon {
                            platform: rplatform,
                            size: 14,
                            class: "text-beet-leaf-text shrink-0".to_string(),
                        }
                        if rplaying {
                            ConnectEqBars {}
                        }
                        span { class: "font-medium min-w-0 truncate",
                            if rplaying {
                                "{t.player_listening_on(rname)}"
                            } else {
                                "{t.player_controlling(rname)}"
                            }
                        }
                    }
                    div { class: "flex items-center gap-1 sm:gap-1.5 shrink-0 max-w-full",
                        if let Some(claim_cb) = on_claim_active_device {
                            button {
                                r#type: "button",
                                class: "h-6 px-2 sm:px-2.5 max-w-[140px] sm:max-w-none truncate rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold hover:brightness-105 cursor-pointer transition-[filter]",
                                onclick: move |_| claim_cb.call(()),
                                "{t.player_play_here()}"
                            }
                        }
                        if let Some(ctrl_cb) = on_control_device {
                            button {
                                r#type: "button",
                                class: "h-6 px-2 sm:px-2.5 max-w-[110px] sm:max-w-none truncate rounded-full border border-beet-leaf-solid/40 bg-beet-surface/70 text-beet-leaf-text text-[11px] font-medium hover:bg-beet-surface-high cursor-pointer transition-colors",
                                onclick: move |_| ctrl_cb.call(None),
                                "{t.player_local()}"
                            }
                        }
                    }
                }
            }

            // Main Player Bar Container
            div {
                class: "relative pl-[calc(0.75rem+env(safe-area-inset-left,0px))] pr-[calc(0.75rem+env(safe-area-inset-right,0px))] sm:pl-[calc(1.25rem+env(safe-area-inset-left,0px))] sm:pr-[calc(1.25rem+env(safe-area-inset-right,0px))] py-1.5 sm:pt-2 sm:pb-2.5 md:py-0 md:h-[84px] lg:h-[calc(84px+env(safe-area-inset-bottom,0px))] lg:pb-[env(safe-area-inset-bottom,0px)] flex flex-col md:flex-row md:items-center md:justify-between gap-1.5 md:gap-3",

            // Signature Soulbeet 2px seam-light sweep when buffering / loading / acquiring
            if is_busy {
                div {
                    class: "beet-seam-light absolute inset-x-0 top-0 pointer-events-none z-10",
                    aria_hidden: "true",
                }
            } else {
                // Thin mobile top progress line (< sm)
                MobileProgressLine { has_track }
            }

            // ================================================================
            // MOBILE MINI-PLAYER BAR (< sm / < 640px)
            // Full-width readable artwork + title/artist, 44x44px Play/Pause &
            // quick favorite/curation controls; tapping track info opens sheet.
            // ================================================================
            div { class: "flex items-center gap-1.5 w-full min-h-[54px] sm:hidden",
                button {
                    r#type: "button",
                    aria_label: "{t.player_expand_now_playing()}",
                    aria_expanded: if now_playing_open() { "true" } else { "false" },
                    class: "flex-1 min-w-0 min-h-[44px] flex items-center gap-2.5 text-left rounded-[8px] py-0.5 pr-1 hover:bg-beet-surface/60 active:bg-beet-surface transition-colors cursor-pointer",
                    onclick: move |_| now_playing_open.set(true),

                    div { class: "w-11 h-11 rounded-[8px] overflow-hidden bg-beet-surface border border-beet-border-subtle shrink-0 flex items-center justify-center",
                        if let Some(ref url) = show_art {
                            {
                                let failed_url = url.clone();
                                rsx! {
                                    img {
                                        src: "{url}",
                                        alt: "",
                                        class: "w-full h-full object-cover",
                                        onerror: move |_| failed_art.set(Some(failed_url.clone())),
                                    }
                                }
                            }
                        } else {
                            IconMusic { size: 20, class: "text-beet-text-disabled".to_string() }
                        }
                    }

                    if let Some(ref track) = current {
                        div { class: "min-w-0 flex-1",
                            p { class: "text-[14px] font-semibold text-beet-text-primary truncate leading-tight",
                                "{track.title}"
                            }
                            PlaybackNoticeLine {
                                notice,
                                class: if song_tools {
                                    "mt-0.5 text-[12px] leading-tight"
                                } else if track.is_discovery {
                                    "mt-0.5 text-[12px] leading-tight max-[410px]:overflow-visible"
                                } else {
                                    "mt-0.5 text-[12px] leading-tight max-[360px]:overflow-visible"
                                },
                                div { class: "flex items-center gap-1.5 min-w-0 mt-0.5",
                                    p { class: "text-[12px] text-beet-text-secondary truncate leading-tight min-w-0",
                                        "{track.artist}"
                                    }
                                    if track.is_discovery {
                                        span {
                                            class: "hidden min-[380px]:inline-flex items-center gap-0.5 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0",
                                            role: "img",
                                            title: "{preview_hint}",
                                            aria_label: "{preview_hint}",
                                            IconDiscover { size: 10 }
                                            "{t.player_preview_badge()}"
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        div { class: "min-w-0 flex-1",
                            p { class: "text-[14px] font-medium text-beet-text-secondary truncate leading-tight",
                                "{t.player_ready_to_listen()}"
                            }
                            p { class: "text-[12px] text-beet-text-tertiary truncate leading-tight mt-0.5",
                                "{t.player_mobile_idle_hint()}"
                            }
                        }
                    }
                }

                // Quick mobile Connect + curation + 44x44px Play/Pause
                div { class: "flex items-center gap-1.5 shrink-0",
                    button {
                        r#type: "button",
                        aria_expanded: if connect_open() { "true" } else { "false" },
                        aria_label: "{t.player_connect_devices_aria()}",
                        title: "{t.player_connect_devices_title()}",
                        class: if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                            "relative min-w-[40px] min-h-[40px] w-10 h-10 rounded-full inline-flex items-center justify-center text-beet-gold hover:bg-beet-surface-high active:scale-95 transition-colors cursor-pointer"
                        } else if is_remote_mode || connect_open() || other_device_count > 0 {
                            "relative min-w-[40px] min-h-[40px] w-10 h-10 rounded-full inline-flex items-center justify-center text-beet-leaf-text bg-beet-leaf-surface/70 hover:bg-beet-leaf-surface active:scale-95 transition-colors cursor-pointer"
                        } else {
                            "relative min-w-[40px] min-h-[40px] w-10 h-10 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high active:scale-95 transition-colors cursor-pointer"
                        },
                        // On a narrow phone the message needs this place too.
                        class: if !song_tools { "max-[360px]:invisible" },
                        class: if !song_tools && current.as_ref().is_some_and(|track| track.is_discovery) { "max-[410px]:invisible" },
                        onclick: move |_| connect_open.toggle(),
                        if let Some((_, rplatform, _)) = remote_banner_info {
                            DevicePlatformIcon { platform: rplatform, size: 17 }
                        } else {
                            IconLaptop { size: 17 }
                        }
                        if is_remote_mode || other_device_count > 0 {
                            span { class: "absolute top-2 right-2 w-1.5 h-1.5 rounded-full bg-beet-leaf-glow" }
                        } else if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                            span { class: "absolute top-2 right-2 w-1.5 h-1.5 rounded-full bg-beet-gold" }
                        }
                    }

                    if let Some(track) = current.clone() {
                        {
                            let t_drop = track.clone();
                            let t_keep = track.clone();
                            let t_star = track.clone();
                            let is_starred = track.starred;
                            if !song_tools {
                                let room = if track.is_discovery { 2 } else { 1 };
                                rsx! {
                                    for _ in 0..room {
                                        span { class: "min-w-[44px] w-11", aria_hidden: "true" }
                                    }
                                }
                            } else if track.is_discovery {
                                rsx! {
                                    button {
                                        r#type: "button",
                                        title: "{t.player_drop_from_discovery()}",
                                        aria_label: "{t.player_drop_discovery_aria()}",
                                        class: "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text active:scale-95 transition-transform cursor-pointer",
                                        onclick: move |_| on_drop.call(t_drop.clone()),
                                        IconThumbsDown { size: 16 }
                                    }
                                    button {
                                        r#type: "button",
                                        title: "{t.player_keep_in_library()}",
                                        aria_label: "{t.player_keep_discovery_aria()}",
                                        class: "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text active:scale-95 transition-transform cursor-pointer",
                                        onclick: move |_| on_keep.call(t_keep.clone()),
                                        IconCheck { size: 16 }
                                    }
                                }
                            } else {
                                rsx! {
                                    button {
                                        r#type: "button",
                                        aria_pressed: if is_starred { "true" } else { "false" },
                                        title: if is_starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                                        aria_label: if is_starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                                        class: if is_starred {
                                            "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-accent-text hover:bg-beet-accent-surface active:scale-95 transition-[color,background-color,transform] cursor-pointer"
                                        } else {
                                            "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-accent-text hover:bg-beet-surface-high active:scale-95 transition-[color,background-color,transform] cursor-pointer"
                                        },
                                        onclick: move |_| on_star.call((t_star.clone(), !is_starred)),
                                        IconHeart { size: 18, filled: is_starred }
                                    }
                                }
                            }
                        }
                    }

                    PlayButton {
                        status: state.status.clone(),
                        notice,
                        song: song_title.clone(),
                        icon: 18,
                        tooltip: t.player_play_pause_title(),
                        disabled: !has_track && state.queue.is_empty(),
                        class: "ml-1 min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter,transform]",
                        on_toggle: move |_| player.toggle_play_pause(),
                        on_action: recover,
                    }
                }
            }

            // Desktop (md+): floating centered one-click pill when browser blocked reload autoplay
            if show_autoplay_resume {
                button {
                    r#type: "button",
                    title: "{t.player_autoplay_resume_tooltip()}",
                    aria_label: "{t.player_autoplay_resume_label()}",
                    class: "hidden md:inline-flex items-center gap-1.5 absolute -top-9 left-1/2 -translate-x-1/2 z-40 h-7 px-3 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold shadow-lg ring-1 ring-beet-leaf-glow/40 hover:brightness-105 active:scale-95 cursor-pointer transition-[filter,transform] whitespace-nowrap",
                    onclick: move |_| player.toggle_play_pause(),
                    IconPlay { size: 12, filled: true }
                    span { "{t.player_autoplay_resume_label()}" }
                }
            }

            // Mobile & Tablet (< md): compact centered one-click pill when browser blocked reload autoplay
            if show_autoplay_resume {
                div { class: "w-full flex justify-center md:hidden pb-0.5",
                    button {
                        r#type: "button",
                        title: "{t.player_autoplay_resume_tooltip()}",
                        aria_label: "{t.player_autoplay_resume_label()}",
                        class: "inline-flex items-center gap-1.5 min-h-[36px] py-1.5 px-3.5 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold shadow-sm hover:brightness-105 active:scale-95 cursor-pointer transition-[filter,transform] whitespace-nowrap",
                        onclick: move |_| player.toggle_play_pause(),
                        IconPlay { size: 12, filled: true }
                        span { "{t.player_autoplay_resume_label()}" }
                    }
                }
            }

            // ================================================================
            // TABLET (sm..md): Dedicated full-width seek bar flanked by Shuffle & Repeat
            // ================================================================
            div { class: "hidden sm:flex w-full items-center gap-2 md:hidden",
                button {
                    r#type: "button",
                    aria_pressed: if state.shuffle { "true" } else { "false" },
                    aria_label: "{t.player_toggle_shuffle()}",
                    title: "{t.player_shuffle()}",
                    class: if state.shuffle {
                        "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-leaf-text bg-beet-leaf-surface shrink-0 cursor-pointer transition-colors"
                    } else {
                        "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary shrink-0 cursor-pointer transition-colors"
                    },
                    onclick: move |_| player.toggle_shuffle(),
                    IconShuffle { size: 15 }
                }
                div { class: "flex-1 min-w-0",
                    PlayerScrubber {
                        track_id: current.as_ref().map(|t| t.id.clone()),
                        has_track,
                        codec_badge: None,
                        full_width: true,
                    }
                }
                button {
                    r#type: "button",
                    aria_label: "{repeat_aria_label(state.repeat, t)}",
                    title: "{repeat_aria_label(state.repeat, t)}",
                    class: if state.repeat != RepeatMode::Off {
                        "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-leaf-text bg-beet-leaf-surface shrink-0 cursor-pointer transition-colors"
                    } else {
                        "min-w-[36px] min-h-[36px] w-9 h-9 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary shrink-0 cursor-pointer transition-colors"
                    },
                    onclick: move |_| player.cycle_repeat(),
                    if state.repeat == RepeatMode::One {
                        IconRepeatOne { size: 15 }
                    } else {
                        IconRepeat { size: 15 }
                    }
                }
            }

            // ================================================================
            // TABLET & DESKTOP CONTROLS ROW (hidden on < sm; dissolved via md:contents on md+)
            // ================================================================
            div { class: "hidden sm:flex items-center justify-between gap-2 w-full md:contents",
            // LEFT (30-32%): Artwork, Title/Artist, compact Discovery pill, Context-Aware Curation
            div { class: "flex items-center gap-2.5 sm:gap-3 min-w-0 flex-1 md:w-[30%] lg:w-[32%] md:flex-none",
                // Cover Art (44px on tablet, 52px on desktop)
                button {
                    r#type: "button",
                    aria_label: "{t.player_open_inspector()}",
                    title: "{t.player_inspect_current()}",
                    disabled: !has_track,
                    class: "group relative w-11 h-11 md:w-[52px] md:h-[52px] rounded-[8px] overflow-hidden bg-beet-surface border border-beet-border-subtle hover:border-beet-border-strong disabled:hover:border-beet-border-subtle disabled:cursor-not-allowed disabled:pointer-events-none shrink-0 flex items-center justify-center cursor-pointer transition-colors",
                    onclick: move |_| open_inspector(),
                    if let Some(ref url) = show_art {
                        {
                            let failed_url = url.clone();
                            rsx! {
                                img {
                                    src: "{url}",
                                    alt: "",
                                    class: "w-full h-full object-cover group-hover:scale-105 transition-transform duration-200",
                                    onerror: move |_| failed_art.set(Some(failed_url.clone())),
                                }
                            }
                        }
                    } else {
                        IconMusic {
                            size: 20,
                            class: if has_track {
                                "text-beet-text-disabled transition-opacity duration-150 group-hover:opacity-0 group-focus-visible:opacity-0".to_string()
                            } else {
                                "text-beet-text-disabled".to_string()
                            },
                        }
                    }
                    if has_track {
                        span {
                            class: "absolute inset-0 bg-beet-sunken/70 opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100 transition-opacity duration-150 flex items-center justify-center pointer-events-none",
                            aria_hidden: "true",
                            IconInfo { size: 16, class: "text-beet-text-primary".to_string() }
                        }
                    }
                }

                // Track Meta
                if let Some(track) = current.clone() {
                    {
                        let track_keep = track.clone();
                        let track_drop = track.clone();
                        let track_star = track.clone();
                        let track_rate_inline = track.clone();
                        let track_radio = track.clone();
                        let artist_for_click = track.artist.clone();
                        let track_share = track.clone();
                        let is_starred = track.starred;
                        let rating_open = rating_popover_open();

                        rsx! {
                            div { class: "min-w-0 flex-1",
                                div { class: "flex items-center gap-1.5 min-w-0",
                                    p { class: "text-[14px] font-semibold text-beet-text-primary truncate leading-tight",
                                        "{track.title}"
                                    }
                                    div {
                                        class: "relative hidden sm:inline-flex shrink-0",
                                        onkeydown: move |evt: KeyboardEvent| {
                                            if evt.key() == Key::Escape && *rating_popover_open.peek() {
                                                evt.stop_propagation();
                                                rating_popover_open.set(false);
                                            }
                                        },
                                        button {
                                            r#type: "button",
                                            aria_label: if track.rating > 0 {
                                                t.player_rated_aria(track.rating)
                                            } else {
                                                t.player_rate_track(&track.title)
                                            },
                                            aria_expanded: if rating_open { "true" } else { "false" },
                                            title: if track.rating > 0 {
                                                t.player_rated_tooltip(track.rating)
                                            } else {
                                                t.player_rate_track_tooltip().to_string()
                                            },
                                            class: if track.rating > 0 {
                                                "inline-flex items-center gap-0.5 min-h-[28px] px-1.5 py-0.5 rounded-[6px] bg-beet-gold-surface border border-beet-gold/30 hover:border-beet-gold/60 text-beet-gold tabular-nums-mono text-[11px] font-semibold cursor-pointer transition-colors"
                                            } else {
                                                "inline-flex items-center justify-center min-w-[28px] min-h-[28px] rounded-[6px] border border-transparent hover:border-beet-border-default hover:bg-beet-surface-high text-beet-text-tertiary hover:text-beet-gold cursor-pointer transition-colors"
                                            },
                                            onclick: move |evt| {
                                                evt.stop_propagation();
                                                rating_popover_open.toggle();
                                            },
                                            IconStar { size: 12, filled: track.rating > 0 }
                                            if track.rating > 0 {
                                                span { "{track.rating}" }
                                            }
                                        }
                                        if rating_open {
                                            div {
                                                class: "fixed inset-0 z-40",
                                                onclick: move |evt| {
                                                    evt.stop_propagation();
                                                    rating_popover_open.set(false);
                                                },
                                            }
                                            div {
                                                role: "dialog",
                                                aria_label: "{t.player_rate_track(&track.title)}",
                                                class: "absolute bottom-full left-0 mb-2 z-50 px-2.5 py-2 rounded-[10px] bg-beet-surface-high border border-beet-border-strong shadow-xl flex items-center gap-2 whitespace-nowrap",
                                                onclick: move |evt| evt.stop_propagation(),
                                                StarStrip {
                                                    rating: track.rating,
                                                    size: StarStripSize::Compact,
                                                    allow_clear: true,
                                                    aria_label: t.player_rate_track(&track.title),
                                                    on_rate: move |r| {
                                                        on_rate.call((track_rate_inline.clone(), r));
                                                        rating_popover_open.set(false);
                                                    },
                                                }
                                            }
                                        }
                                    }
                                }
                                PlaybackNoticeLine {
                                    notice,
                                    class: if song_tools {
                                        "mt-0.5 text-[13px] leading-[18px]"
                                    } else {
                                        "mt-0.5 text-[13px] leading-[18px] max-lg:overflow-visible"
                                    },
                                    div { class: "flex items-center gap-1.5 min-w-0 mt-0.5 text-[12px] text-beet-text-secondary",
                                        if let Some(artist_cb) = on_artist_click {
                                            button {
                                                r#type: "button",
                                                class: "min-w-0 truncate text-left hover:text-beet-text-primary hover:underline cursor-pointer",
                                                onclick: move |_| artist_cb.call(artist_for_click.clone()),
                                                "{track.artist}"
                                            }
                                        } else {
                                            span { class: "min-w-0 truncate",
                                                "{track.artist}"
                                            }
                                        }
                                        if track.is_discovery {
                                            {
                                                let disc_label = format_discovery_badge_localized(track.days_remaining, t);
                                                rsx! {
                                                    span {
                                                        role: "img",
                                                        title: "{preview_hint}",
                                                        aria_label: "{preview_hint}",
                                                        class: "inline-flex items-center gap-1 max-w-[110px] truncate px-1.5 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold shrink-0 leading-none",
                                                        IconDiscover { size: 10 }
                                                        span { class: "min-w-0 truncate", "{disc_label}" }
                                                    }
                                                }
                                            }
                                        } else if let Some(alb) = track.album.as_deref().filter(|a| !a.trim().is_empty()) {
                                            span { class: "hidden xl:inline text-beet-text-disabled shrink-0", "·" }
                                            if let Some(album_cb) = on_album_click {
                                                {
                                                    let alb_for_click = alb.to_string();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            class: "hidden xl:inline min-w-0 truncate text-left text-beet-text-tertiary hover:text-beet-text-primary hover:underline cursor-pointer",
                                                            onclick: move |_| album_cb.call(alb_for_click.clone()),
                                                            "{alb}"
                                                        }
                                                    }
                                                }
                                            } else {
                                                span { class: "hidden xl:inline min-w-0 truncate text-beet-text-tertiary",
                                                    "{alb}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            div { class: "grid shrink-0 items-center justify-items-end",
                            if let Some(notice) = notice.filter(|_| action_beside_song) {
                                div {
                                    // The last tool of a very wide bar deletes the song: its place stays empty.
                                    class: if track.is_discovery {
                                        "col-start-1 row-start-1 z-10 hidden lg:block"
                                    } else {
                                        "col-start-1 row-start-1 z-10 hidden lg:block 2xl:mr-[38px]"
                                    },
                                    PlaybackActionPill {
                                        notice,
                                        song: track.title.clone(),
                                        beside_drop: track.is_discovery,
                                        last_attempt,
                                        on_toggle: move |_| player.toggle_play_pause(),
                                        on_action: recover,
                                        onmounted: move |evt: MountedEvent| wide_action.set(Some(evt.data())),
                                        onfocus: move |_| action_focused.set(true),
                                        onblur: move |_| {
                                            // The browser also reports the focus of a removed button as lost.
                                            let notice = player.state_signal().peek().playback_notice();
                                            if notice.is_some_and(PlaybackNotice::has_action) {
                                                action_focused.set(false);
                                            }
                                        },
                                    }
                                }
                            }

                            // Context-Aware Quick Curation (calm & compact so title never crushes)
                            div {
                                class: "col-start-1 row-start-1",
                                class: if !song_tools || tools_wait() { "invisible" },
                                class: if track.is_discovery {
                                    "hidden sm:flex items-center gap-3 shrink-0"
                                } else {
                                    "hidden sm:flex items-center gap-1.5 shrink-0"
                                },
                                if track.is_discovery {
                                    button {
                                        r#type: "button",
                                        title: "{t.player_drop_from_discovery_shortcut()}",
                                        aria_label: "{t.player_drop_discovery_aria()}",
                                        class: "w-8 h-8 rounded-full inline-flex items-center justify-center bg-beet-crimson-surface border border-beet-crimson-text/30 text-beet-crimson-text hover:bg-beet-crimson-solid hover:text-beet-text-primary cursor-pointer transition-colors",
                                        onclick: move |_| on_drop.call(track_drop.clone()),
                                        IconThumbsDown { size: 14 }
                                    }
                                    button {
                                        r#type: "button",
                                        title: "{t.player_keep_in_permanent_shortcut()}",
                                        aria_label: "{t.player_keep_discovery_aria()}",
                                        class: "w-8 h-8 2xl:w-auto 2xl:px-3 rounded-full inline-flex items-center justify-center gap-1.5 bg-beet-leaf-solid text-beet-leaf-ink text-[12px] font-semibold hover:brightness-105 cursor-pointer transition-[filter]",
                                        onclick: move |_| on_keep.call(track_keep.clone()),
                                        IconCheck { size: 14 }
                                        span { class: "hidden 2xl:inline", "{t.player_keep()}" }
                                    }
                                } else {
                                    button {
                                        r#type: "button",
                                        aria_pressed: if is_starred { "true" } else { "false" },
                                        title: if is_starred { t.player_unfavorite_track_shortcut() } else { t.player_favorite_track_shortcut() },
                                        aria_label: if is_starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                                        class: if is_starred {
                                            "w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-accent-text hover:bg-beet-accent-surface cursor-pointer transition-colors"
                                        } else {
                                            "w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high cursor-pointer transition-colors"
                                        },
                                        onclick: move |_| on_star.call((track_star.clone(), !is_starred)),
                                        IconHeart { size: 16, filled: is_starred }
                                    }
                                    button {
                                        r#type: "button",
                                        title: "{t.player_start_track_radio_shortcut()}",
                                        aria_label: "{t.player_start_track_radio()}",
                                        class: "hidden xl:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-accent-text hover:bg-beet-surface-high cursor-pointer transition-colors",
                                        onclick: move |_| on_start_radio.call(track_radio.clone()),
                                        IconRadio { size: 15 }
                                    }
                                    if !track.is_discovery && !track.id.is_empty() {
                                        if let Some(share_cb) = on_share {
                                            button {
                                                r#type: "button",
                                                title: "{t.player_share_track()}",
                                                aria_label: "{t.player_share_track()}",
                                                class: "hidden xl:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-leaf-text hover:bg-beet-surface-high cursor-pointer transition-colors",
                                                onclick: move |_| share_cb.call(track_share.clone()),
                                                IconShare2 { size: 15 }
                                            }
                                        }
                                    }
                                    button {
                                        r#type: "button",
                                        title: "{t.player_remove_from_library_shortcut()}",
                                        aria_label: "{t.player_remove_track_from_library_aria()}",
                                        class: "hidden 2xl:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface cursor-pointer transition-colors",
                                        onclick: move |_| on_drop.call(track_drop.clone()),
                                        IconTrash2 { size: 15 }
                                    }
                                }
                            }
                            }
                        }
                    }
                } else {
                    div { class: "min-w-0",
                        p { class: "text-[14px] font-medium text-beet-text-secondary truncate",
                            "{t.player_ready_to_listen()}"
                        }
                        p { class: "text-[12px] text-beet-text-tertiary truncate",
                            "{t.player_desktop_idle_hint()}"
                        }
                    }
                }
            }

            // CENTER: Transport + Isolated Scrubber (scrubber shown inline on md+; full-width row on mobile)
            div { class: "flex flex-col items-center justify-center gap-1 shrink-0 md:flex-1 md:max-w-xl",
                div { class: "flex items-center gap-1.5 sm:gap-2.5",
                    button {
                        r#type: "button",
                        aria_pressed: if state.shuffle { "true" } else { "false" },
                        aria_label: "{t.player_toggle_shuffle()}",
                        title: "{t.player_shuffle()}",
                        class: if state.shuffle {
                            "hidden md:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-leaf-text bg-beet-leaf-surface hover:bg-beet-surface-high hover:brightness-110 cursor-pointer transition-[color,background-color,filter]"
                        } else {
                            "hidden md:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors"
                        },
                        onclick: move |_| player.toggle_shuffle(),
                        IconShuffle { size: 15 }
                    }

                    button {
                        r#type: "button",
                        aria_label: "{t.player_previous_track()}",
                        title: "{t.player_previous_shortcut()}",
                        disabled: !has_track,
                        class: "min-w-[36px] min-h-[36px] md:min-w-[32px] md:min-h-[32px] w-9 h-9 md:w-8 md:h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors",
                        onclick: move |_| player.previous(),
                        IconSkipBack { size: 16 }
                    }

                    // Below 1024 px this is the action too. Above it stands beside the song, and
                    // this place stays, empty.
                    PlayButton {
                        status: state.status.clone(),
                        notice,
                        song: song_title.clone(),
                        icon: 17,
                        tooltip: t.player_play_pause_shortcut(),
                        disabled: !has_track && state.queue.is_empty(),
                        class: if action_beside_song {
                            "min-w-[40px] min-h-[40px] w-10 h-10 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 active:scale-95 cursor-pointer transition-[filter,transform] lg:invisible"
                        } else {
                            "min-w-[40px] min-h-[40px] w-10 h-10 rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter,transform]"
                        },
                        onmounted: move |evt: MountedEvent| wide_play.set(Some(evt.data())),
                        onfocus: move |_| play_focused.set(true),
                        onblur: move |_| {
                            let notice = player.state_signal().peek().playback_notice();
                            if !notice.is_some_and(PlaybackNotice::has_action) {
                                play_focused.set(false);
                            }
                        },
                        on_toggle: move |_| player.toggle_play_pause(),
                        on_action: recover,
                    }

                    button {
                        r#type: "button",
                        aria_label: "{t.player_next_track()}",
                        title: "{t.player_next_shortcut()}",
                        disabled: !has_track,
                        class: "min-w-[36px] min-h-[36px] md:min-w-[32px] md:min-h-[32px] w-9 h-9 md:w-8 md:h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high disabled:opacity-40 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-colors",
                        onclick: move |_| player.next(),
                        IconSkipForward { size: 16 }
                    }

                    button {
                        r#type: "button",
                        aria_label: "{repeat_aria_label(state.repeat, t)}",
                        title: "{repeat_aria_label(state.repeat, t)}",
                        class: if state.repeat != RepeatMode::Off {
                            "hidden md:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-leaf-text bg-beet-leaf-surface hover:bg-beet-surface-high hover:brightness-110 cursor-pointer transition-[color,background-color,filter]"
                        } else {
                            "hidden md:inline-flex w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors"
                        },
                        onclick: move |_| player.cycle_repeat(),
                        if state.repeat == RepeatMode::One {
                            IconRepeatOne { size: 15 }
                        } else {
                            IconRepeat { size: 15 }
                        }
                    }
                }

                div { class: "hidden md:flex w-full justify-center",
                    PlayerScrubber {
                        track_id: current.as_ref().map(|t| t.id.clone()),
                        has_track,
                        codec_badge: current.as_ref().and_then(|t| t.codec_badge.clone()),
                    }
                }
            }

            // RIGHT: Drawer Toggles, Connect Switcher, Volume (visible from md+ 768px)
            div { class: "flex items-center justify-end gap-1.5 sm:gap-2.5 md:w-[30%] lg:w-[28%] shrink-0",
                // Lyrics Toggle
                button {
                    r#type: "button",
                    aria_pressed: if active_drawer_tab == Some(DrawerTab::Lyrics) { "true" } else { "false" },
                    aria_label: "{t.player_toggle_lyrics()}",
                    title: "{t.player_lyrics_shortcut()}",
                    class: drawer_toggle_class(active_drawer_tab == Some(DrawerTab::Lyrics), "inline-flex"),
                    onclick: move |_| on_toggle_drawer.call(DrawerTab::Lyrics),
                    IconMic2 { size: 16 }
                }

                // Queue Toggle
                button {
                    r#type: "button",
                    aria_pressed: if active_drawer_tab == Some(DrawerTab::Queue) { "true" } else { "false" },
                    aria_label: "{t.player_toggle_queue()}",
                    title: "{t.player_queue_shortcut()}",
                    class: drawer_toggle_class(active_drawer_tab == Some(DrawerTab::Queue), "inline-flex"),
                    onclick: move |_| on_toggle_drawer.call(DrawerTab::Queue),
                    IconListMusic { size: 16 }
                }

                // Inspector Toggle
                button {
                    r#type: "button",
                    aria_pressed: if active_drawer_tab == Some(DrawerTab::Inspector) { "true" } else { "false" },
                    aria_label: "{t.player_toggle_inspector()}",
                    title: "{t.player_inspector_shortcut()}",
                    class: drawer_toggle_class(active_drawer_tab == Some(DrawerTab::Inspector), "hidden sm:inline-flex"),
                    onclick: move |_| on_toggle_drawer.call(DrawerTab::Inspector),
                    IconInfo { size: 16 }
                }

                // Connect Device Switcher
                div { class: "relative",
                    button {
                        r#type: "button",
                        aria_expanded: if connect_open() { "true" } else { "false" },
                        aria_label: "{t.player_connect_devices_aria()}",
                        title: if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                            t.player_connect_offline_title()
                        } else {
                            t.player_connect_devices_title()
                        },
                        class: if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                            "relative w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-gold hover:bg-beet-surface-high cursor-pointer transition-colors"
                        } else if is_remote_mode || connect_open() || other_device_count > 0 {
                            "relative w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-leaf-text hover:bg-beet-surface-high cursor-pointer transition-colors"
                        } else {
                            "relative w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors"
                        },
                        onclick: move |_| connect_open.toggle(),
                        onkeydown: move |evt: KeyboardEvent| {
                            if evt.key() == Key::Escape && connect_open() {
                                evt.prevent_default();
                                connect_open.set(false);
                            }
                        },
                        if let Some((_, rplatform, _)) = remote_banner_info {
                            DevicePlatformIcon { platform: rplatform, size: 16 }
                        } else {
                            IconLaptop { size: 16 }
                        }
                        if is_remote_mode || other_device_count > 0 {
                            span { class: "absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full bg-beet-leaf-glow" }
                        } else if connect_status == ConnectHubStatus::Unavailable && connect_devices.is_empty() {
                            span { class: "absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full bg-beet-gold" }
                        }
                    }

                    if connect_open() {
                        div {
                            class: "hidden sm:block fixed inset-0 z-40",
                            onclick: move |_| connect_open.set(false),
                        }
                        div {
                            role: "dialog",
                            aria_label: "{t.player_connect_devices_aria()}",
                            tabindex: "-1",
                            onkeydown: move |evt: KeyboardEvent| {
                                if evt.key() == Key::Escape {
                                    evt.prevent_default();
                                    connect_open.set(false);
                                }
                            },
                            class: "hidden sm:block absolute bottom-11 right-0 z-50 w-80 rounded-[12px] bg-beet-surface-high border border-beet-border-default shadow-2xl p-3",
                            ConnectDeviceListBody {
                                connect_devices: connect_devices.clone(),
                                connect_status,
                                local_device_id: local_device_id.clone(),
                                controlled_device_id: effective_controlled_id.clone(),
                                can_transfer,
                                on_claim_active_device,
                                on_transfer_to_device,
                                on_control_device,
                                on_rename_device,
                                on_close: move |_| connect_open.set(false),
                            }
                        }
                    }
                }

                // Volume Control (reachable from md+ 768px)
                div { class: "hidden md:flex items-center gap-1.5 pl-1.5 border-l border-beet-border-subtle",
                    button {
                        r#type: "button",
                        aria_label: if state.muted { t.player_unmute() } else { t.player_mute() },
                        title: "{t.player_mute_shortcut()}",
                        class: "w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors",
                        onclick: move |_| player.toggle_mute(),
                        if state.muted || state.volume <= 0.001 {
                            IconVolumeX { size: 16 }
                        } else if state.volume < 0.5 {
                            IconVolume1 { size: 16 }
                        } else {
                            IconVolume2 { size: 16 }
                        }
                    }
                    PlayerVolumeSlider {
                        volume: state.volume,
                        muted: state.muted,
                        on_change: move |v| player.set_volume(v),
                    }
                }

                // Desktop Pop-Out Floating Mini-Player Toggle
                if let Some(mini_cb) = on_toggle_mini_player {
                    button {
                        r#type: "button",
                        aria_pressed: if mini_player_open { "true" } else { "false" },
                        aria_label: if mini_player_open { t.player_close_mini_player_aria() } else { t.player_open_mini_player_aria() },
                        title: if mini_player_open { t.player_close_mini_player() } else { t.player_pop_out_mini_player() },
                        class: if mini_player_open {
                            "w-8 h-8 rounded-[8px] inline-flex items-center justify-center bg-beet-leaf-surface border border-beet-leaf-solid/35 text-beet-leaf-text cursor-pointer transition-colors"
                        } else {
                            "w-8 h-8 rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors"
                        },
                        onclick: move |_| mini_cb.call(()),
                        IconPictureInPicture2 { size: 16 }
                    }
                }
            }
            }
            }
        }

        // ================================================================
        // EXPANDABLE FULL-SCREEN MOBILE NOW PLAYING SHEET (< sm)
        // Rendered as a sibling after <footer> so `fixed inset-0 z-50`
        // participates in the root stacking context above StudioMobileNav.
        // ================================================================
        if now_playing_open() {
                div {
                    role: "dialog",
                    aria_modal: "true",
                    aria_label: "{t.player_now_playing_section()}",
                    tabindex: "-1",
                    class: "fixed inset-0 h-dvh z-50 bg-beet-canvas flex flex-col overflow-hidden sm:hidden safe-top safe-bottom safe-x",
                    onmounted: move |evt| {
                        spawn(async move {
                            let _ = evt.set_focus(true).await;
                        });
                    },
                    onkeydown: move |evt: KeyboardEvent| {
                        if evt.key() == Key::Escape {
                            evt.prevent_default();
                            now_playing_open.set(false);
                        }
                    },

                    // Sheet Top Bar
                    div { class: "flex items-center justify-between px-4 pt-2 pb-1 shrink-0",
                        button {
                            r#type: "button",
                            aria_label: "{t.player_close_now_playing()}",
                            title: "{t.player_collapse_now_playing()}",
                            class: "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface transition-colors cursor-pointer",
                            onclick: move |_| now_playing_open.set(false),
                            IconChevronDown { size: 22 }
                        }

                        div { class: "flex flex-col items-center min-w-0 px-2",
                            span { class: "tabular-nums-mono text-[11px] font-semibold uppercase tracking-[0.16em] text-beet-text-tertiary",
                                "{t.player_now_playing_upper()}"
                            }
                            if let Some(ref track) = current {
                                if track.is_discovery {
                                    {
                                        let disc_label = format_discovery_badge_localized(track.days_remaining, t);
                                        rsx! {
                                            span {
                                                role: "img",
                                                title: "{preview_hint}",
                                                aria_label: "{preview_hint}",
                                                class: "mt-1 inline-flex items-center gap-1 px-2 py-0.5 rounded-full bg-beet-accent-surface border border-beet-accent/35 text-beet-accent-text tabular-nums-mono text-[11px] font-semibold",
                                                IconDiscover { size: 10 }
                                                "{disc_label}"
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        button {
                            r#type: "button",
                            aria_label: "{t.player_inspect_current()}",
                            title: "{t.player_track_inspector()}",
                            disabled: !has_track,
                            class: "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface disabled:opacity-40 disabled:pointer-events-none transition-colors cursor-pointer",
                            onclick: move |_| {
                                now_playing_open.set(false);
                                open_inspector();
                            },
                            IconInfo { size: 19 }
                        }
                    }

                    // Remote Control Banner inside Mobile Now Playing Sheet
                    if let Some((ref rname, rplatform, rplaying)) = remote_banner_info {
                        div {
                            class: "mx-4 mb-1 px-3 py-1.5 rounded-[10px] bg-beet-leaf-surface border border-beet-leaf-solid/30 text-beet-leaf-text flex flex-wrap sm:flex-nowrap items-center justify-between gap-x-2 gap-y-1 text-[12px] shrink-0",
                            div { class: "flex items-center gap-1.5 sm:gap-2 min-w-0 flex-1",
                                DevicePlatformIcon {
                                    platform: rplatform,
                                    size: 14,
                                    class: "text-beet-leaf-text shrink-0".to_string(),
                                }
                                if rplaying {
                                    ConnectEqBars {}
                                }
                                span { class: "font-medium min-w-0 truncate",
                                    if rplaying {
                                        "{t.player_listening_on(rname)}"
                                    } else {
                                        "{t.player_controlling(rname)}"
                                    }
                                }
                            }
                            div { class: "flex items-center gap-1 sm:gap-1.5 shrink-0 max-w-full",
                                if let Some(claim_cb) = on_claim_active_device {
                                    button {
                                        r#type: "button",
                                        class: "h-7 px-2 sm:px-2.5 max-w-[140px] sm:max-w-none truncate rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[11px] font-semibold cursor-pointer",
                                        onclick: move |_| claim_cb.call(()),
                                        "{t.player_play_here()}"
                                    }
                                }
                                if let Some(ctrl_cb) = on_control_device {
                                    button {
                                        r#type: "button",
                                        class: "h-7 px-2 max-w-[110px] sm:max-w-none truncate rounded-full border border-beet-leaf-solid/40 bg-beet-surface/70 text-beet-leaf-text text-[11px] font-medium cursor-pointer",
                                        onclick: move |_| ctrl_cb.call(None),
                                        "{t.player_local()}"
                                    }
                                }
                            }
                        }
                    }

                    div { class: "relative z-10 shrink-0",
                        UndoNotices { place: UndoPlace::NowPlaying, class: "absolute inset-x-[20px] top-[4px]" }
                    }

                    // Sheet Body (100% portrait fit, scrolls safely on short/landscape viewports)
                    div { class: "flex-1 min-h-0 overflow-y-auto studio-scrollbar flex flex-col justify-between px-4 sm:px-5 pb-3 pt-1 gap-2.5 max-w-md mx-auto w-full",
                        // Large Artwork (size container keeps exact 1:1 square ratio across WebKit/Blink)
                        div {
                            class: "flex-1 min-h-[120px] w-full flex items-center justify-center py-1",
                            style: "container-type: size;",
                            div { class: "w-[min(100cqw,100cqh,280px)] h-[min(100cqw,100cqh,280px)] rounded-[16px] overflow-hidden bg-beet-surface border border-beet-border-default shadow-2xl flex items-center justify-center shrink-0",
                                if let Some(ref url) = show_art {
                                    {
                                        let failed_url = url.clone();
                                        rsx! {
                                            img {
                                                src: "{url}",
                                                alt: "",
                                                class: "w-full h-full object-cover",
                                                onerror: move |_| failed_art.set(Some(failed_url.clone())),
                                            }
                                        }
                                    }
                                } else {
                                    IconMusic { size: 52, class: "text-beet-text-disabled".to_string() }
                                }
                            }
                        }

                        // Track Meta & Quality Badge
                        if let Some(track) = current.clone() {
                            {
                                let artist_for_sheet = track.artist.clone();
                                let album_for_sheet = track.album.clone();
                                rsx! {
                                    div { class: "shrink-0 space-y-0.5 min-w-0",
                                        div { class: "flex items-center justify-between gap-2",
                                            h2 { class: "text-[18px] font-bold tracking-[-0.02em] text-beet-text-primary leading-snug truncate min-w-0",
                                                "{track.title}"
                                            }
                                            if let Some(badge) = track.codec_badge.as_deref().filter(|b| !b.trim().is_empty()) {
                                                span { class: "inline-flex items-center px-2 py-0.5 rounded-[6px] bg-beet-surface-high border border-beet-border-subtle text-beet-text-tertiary tabular-nums-mono text-[11px] font-semibold tracking-wider shrink-0",
                                                    "{badge}"
                                                }
                                            }
                                        }
                                        PlaybackNoticeLine { notice, class: "text-[13px]",
                                            div { class: "flex items-center gap-1.5 text-[13px] text-beet-text-secondary min-w-0",
                                                if let Some(artist_cb) = on_artist_click {
                                                    button {
                                                        r#type: "button",
                                                        class: "truncate text-left hover:text-beet-text-primary hover:underline cursor-pointer",
                                                        onclick: move |_| {
                                                            now_playing_open.set(false);
                                                            artist_cb.call(artist_for_sheet.clone());
                                                        },
                                                        "{track.artist}"
                                                    }
                                                } else {
                                                    span { class: "truncate", "{track.artist}" }
                                                }
                                                if let Some(alb) = album_for_sheet.as_deref().filter(|a| !a.trim().is_empty()) {
                                                    span { class: "text-beet-text-disabled shrink-0", "·" }
                                                    if let Some(album_cb) = on_album_click {
                                                        {
                                                            let alb_click = alb.to_string();
                                                            rsx! {
                                                                button {
                                                                    r#type: "button",
                                                                    class: "truncate text-left text-beet-text-tertiary hover:text-beet-text-primary hover:underline cursor-pointer",
                                                                    onclick: move |_| {
                                                                        now_playing_open.set(false);
                                                                        album_cb.call(alb_click.clone());
                                                                    },
                                                                    "{alb}"
                                                                }
                                                            }
                                                        }
                                                    } else {
                                                        span { class: "truncate text-beet-text-tertiary", "{alb}" }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        } else {
                            div { class: "shrink-0 text-center space-y-0.5",
                                p { class: "text-[18px] font-semibold text-beet-text-secondary", "{t.player_sheet_idle_title()}" }
                                p { class: "text-[13px] text-beet-text-tertiary", "{t.player_sheet_idle_hint()}" }
                            }
                        }

                        // Full Scrubber
                        div { class: "w-full shrink-0",
                            PlayerScrubber {
                                track_id: current.as_ref().map(|t| t.id.clone()),
                                has_track,
                                codec_badge: None,
                                full_width: true,
                            }
                        }

                        // Primary 44px+ Transport Controls
                        div { class: "flex items-center justify-between gap-2 w-full shrink-0",
                            button {
                                r#type: "button",
                                aria_pressed: if state.shuffle { "true" } else { "false" },
                                aria_label: "{t.player_toggle_shuffle()}",
                                class: if state.shuffle {
                                    "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-leaf-text bg-beet-leaf-surface cursor-pointer transition-colors"
                                } else {
                                    "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface cursor-pointer transition-colors"
                                },
                                onclick: move |_| player.toggle_shuffle(),
                                IconShuffle { size: 18 }
                            }

                            button {
                                r#type: "button",
                                aria_label: "{t.player_previous_track()}",
                                disabled: !has_track,
                                class: "min-w-[48px] min-h-[48px] w-12 h-12 rounded-full inline-flex items-center justify-center text-beet-text-primary hover:bg-beet-surface disabled:opacity-40 disabled:pointer-events-none cursor-pointer transition-colors",
                                onclick: move |_| player.previous(),
                                IconSkipBack { size: 22 }
                            }

                            PlayButton {
                                status: state.status.clone(),
                                notice,
                                song: song_title.clone(),
                                icon: 24,
                                disabled: !has_track && state.queue.is_empty(),
                                class: "min-w-[60px] min-h-[60px] w-[60px] h-[60px] rounded-full inline-flex items-center justify-center bg-beet-leaf-solid text-beet-leaf-ink shadow-xl hover:brightness-105 active:scale-95 disabled:opacity-40 disabled:pointer-events-none cursor-pointer transition-[filter,transform]",
                                on_toggle: move |_| player.toggle_play_pause(),
                                on_action: recover,
                            }

                            button {
                                r#type: "button",
                                aria_label: "{t.player_next_track()}",
                                disabled: !has_track,
                                class: "min-w-[48px] min-h-[48px] w-12 h-12 rounded-full inline-flex items-center justify-center text-beet-text-primary hover:bg-beet-surface disabled:opacity-40 disabled:pointer-events-none cursor-pointer transition-colors",
                                onclick: move |_| player.next(),
                                IconSkipForward { size: 22 }
                            }

                            button {
                                r#type: "button",
                                aria_label: "{repeat_aria_label(state.repeat, t)}",
                                class: if state.repeat != RepeatMode::Off {
                                    "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-leaf-text bg-beet-leaf-surface cursor-pointer transition-colors"
                                } else {
                                    "min-w-[44px] min-h-[44px] w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface cursor-pointer transition-colors"
                                },
                                onclick: move |_| player.cycle_repeat(),
                                if state.repeat == RepeatMode::One {
                                    IconRepeatOne { size: 18 }
                                } else {
                                    IconRepeat { size: 18 }
                                }
                            }
                        }

                        // Curation Controls (Keep/Drop for Discovery, Heart + Star Rating + Remove for Library)
                        if let Some(track) = current.clone() {
                            {
                                let t_keep = track.clone();
                                let t_drop = track.clone();
                                let t_star = track.clone();
                                let is_starred = track.starred;
                                let current_rating = track.rating;
                                rsx! {
                                    div { class: "shrink-0 space-y-2",
                                        if track.is_discovery {
                                            div { class: "flex items-center gap-3",
                                                button {
                                                    r#type: "button",
                                                    aria_label: "{t.player_drop_track_aria()}",
                                                    class: "min-h-[44px] flex-1 px-4 rounded-full bg-beet-crimson-surface border border-beet-crimson-text/35 text-beet-crimson-text text-[14px] font-semibold whitespace-nowrap inline-flex items-center justify-center gap-2 hover:bg-beet-crimson-solid hover:text-beet-text-primary active:scale-[0.98] transition-colors cursor-pointer",
                                                    onclick: move |_| on_drop.call(t_drop.clone()),
                                                    IconThumbsDown { size: 16 }
                                                    span { "{t.player_drop()}" }
                                                }
                                                button {
                                                    r#type: "button",
                                                    aria_label: "{t.player_keep_in_library()}",
                                                    class: "min-h-[44px] flex-1 px-4 rounded-full bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold whitespace-nowrap inline-flex items-center justify-center gap-2 hover:brightness-105 active:scale-[0.98] transition-[filter,transform] cursor-pointer",
                                                    onclick: move |_| on_keep.call(t_keep.clone()),
                                                    IconCheck { size: 16 }
                                                    span { "{t.player_keep()}" }
                                                }
                                            }
                                        }

                                        div { class: "flex items-center justify-between gap-1 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle px-1.5 py-1",
                                            // Favorite / Heart button
                                            button {
                                                r#type: "button",
                                                aria_pressed: if is_starred { "true" } else { "false" },
                                                aria_label: if is_starred { t.player_unfavorite_track() } else { t.player_favorite_track() },
                                                class: if is_starred {
                                                    "min-w-[40px] min-h-[44px] w-10 sm:w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-accent-text bg-beet-accent-surface cursor-pointer transition-colors shrink-0"
                                                } else {
                                                    "min-w-[40px] min-h-[44px] w-10 sm:w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-secondary hover:text-beet-accent-text hover:bg-beet-surface-high cursor-pointer transition-colors shrink-0"
                                                },
                                                onclick: move |_| on_star.call((t_star.clone(), !is_starred)),
                                                IconHeart { size: 19, filled: is_starred }
                                            }

                                            // 1-5 Star Rating Strip
                                            {
                                                let t_rate = track.clone();
                                                rsx! {
                                                    StarStrip {
                                                        rating: current_rating,
                                                        size: StarStripSize::Standard,
                                                        aria_label: t.player_rate_track_generic().to_string(),
                                                        on_rate: move |next_rating| on_rate.call((t_rate.clone(), next_rating)),
                                                    }
                                                }
                                            }

                                            // Remove from library (non-discovery tracks)
                                            if !track.is_discovery {
                                                {
                                                    let t_rm = track.clone();
                                                    rsx! {
                                                        button {
                                                            r#type: "button",
                                                            aria_label: "{t.player_remove_track_from_library_aria()}",
                                                            title: "{t.player_remove_from_library()}",
                                                            class: "min-w-[40px] min-h-[44px] w-10 sm:w-11 h-11 rounded-full inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-crimson-text hover:bg-beet-crimson-surface cursor-pointer transition-colors shrink-0",
                                                            onclick: move |_| on_drop.call(t_rm.clone()),
                                                            IconTrash2 { size: 17 }
                                                        }
                                                    }
                                                }
                                            } else {
                                                div { class: "w-10 sm:w-11 shrink-0" }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        // Sheet Utility Row (Lyrics, Queue, Devices, Radio, Share/Inspector)
                        div { class: "shrink-0 grid grid-cols-5 gap-1 pt-2 border-t border-beet-border-subtle",
                            button {
                                r#type: "button",
                                aria_label: "{t.player_open_lyrics()}",
                                class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                onclick: move |_| {
                                    now_playing_open.set(false);
                                    on_toggle_drawer.call(DrawerTab::Lyrics);
                                },
                                IconMic2 { size: 16 }
                                span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_lyrics()}" }
                            }

                            button {
                                r#type: "button",
                                aria_label: "{t.player_open_queue()}",
                                class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors",
                                onclick: move |_| {
                                    now_playing_open.set(false);
                                    on_toggle_drawer.call(DrawerTab::Queue);
                                },
                                IconListMusic { size: 16 }
                                span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_queue_short()}" }
                            }

                            button {
                                r#type: "button",
                                aria_label: "{t.player_connect_devices_aria()}",
                                class: if is_remote_mode || other_device_count > 0 {
                                    "relative min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-leaf-surface hover:bg-beet-surface-high border border-beet-leaf-solid/35 flex flex-col items-center justify-center gap-1 py-1.5 text-beet-leaf-text cursor-pointer transition-colors"
                                } else {
                                    "relative min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-text-primary cursor-pointer transition-colors"
                                },
                                onclick: move |_| connect_open.set(true),
                                if let Some((_, rplatform, _)) = remote_banner_info {
                                    DevicePlatformIcon { platform: rplatform, size: 16 }
                                } else {
                                    IconLaptop { size: 16 }
                                }
                                span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_devices()}" }
                                if is_remote_mode || other_device_count > 0 {
                                    span { class: "absolute top-1.5 right-1.5 w-1.5 h-1.5 rounded-full bg-beet-leaf-glow" }
                                }
                            }

                            if let Some(track) = current.clone() {
                                {
                                    let t_radio = track.clone();
                                    rsx! {
                                        button {
                                            r#type: "button",
                                            aria_label: "{t.player_start_track_radio()}",
                                            class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-accent-text cursor-pointer transition-colors",
                                            onclick: move |_| {
                                                now_playing_open.set(false);
                                                on_start_radio.call(t_radio.clone());
                                            },
                                            IconRadio { size: 16 }
                                            span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_radio()}" }
                                        }
                                    }
                                }
                            } else {
                                button {
                                    r#type: "button",
                                    disabled: true,
                                    class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-disabled opacity-50",
                                    IconRadio { size: 16 }
                                    span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_radio()}" }
                                }
                            }

                            if let (Some(track), Some(share_cb)) = (current.clone().filter(|t| !t.is_discovery && !t.id.is_empty()), on_share) {
                                button {
                                    r#type: "button",
                                    aria_label: "{t.player_share_track()}",
                                    class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-leaf-text cursor-pointer transition-colors",
                                    onclick: move |_| {
                                        now_playing_open.set(false);
                                        share_cb.call(track.clone());
                                    },
                                    IconShare2 { size: 16 }
                                    span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_share()}" }
                                }
                            } else {
                                button {
                                    r#type: "button",
                                    aria_label: "{t.player_open_inspector()}",
                                    disabled: !has_track,
                                    class: "min-w-0 min-h-[44px] px-0.5 rounded-[8px] bg-beet-surface hover:bg-beet-surface-high border border-beet-border-subtle flex flex-col items-center justify-center gap-1 py-1.5 text-beet-text-secondary hover:text-beet-text-primary disabled:opacity-40 cursor-pointer transition-colors",
                                    onclick: move |_| {
                                        now_playing_open.set(false);
                                        open_inspector();
                                    },
                                    IconInfo { size: 16 }
                                    span { class: "text-[10px] font-medium tracking-[-0.015em] truncate max-w-full", "{t.player_inspect()}" }
                                }
                            }
                        }
                    }
                }
        }

        // ================================================================
        // MOBILE CONNECT DEVICE SHEET (< sm)
        // Rendered outside <footer> at z-[60] so it overlays both the shell
        // and the expanded Now Playing sheet cleanly on mobile browsers.
        // ================================================================
        if connect_open() {
            div {
                class: "sm:hidden fixed inset-0 z-[60] flex items-end justify-center",
                div {
                    class: "fixed inset-0 bg-beet-scrim",
                    onclick: move |_| connect_open.set(false),
                }
                div {
                    role: "dialog",
                    aria_modal: "true",
                    aria_label: "{t.player_connect_devices_aria()}",
                    tabindex: "-1",
                    onkeydown: move |evt: KeyboardEvent| {
                        if evt.key() == Key::Escape {
                            evt.prevent_default();
                            connect_open.set(false);
                        }
                    },
                    class: "relative z-10 w-full rounded-t-[16px] bg-beet-surface-high border-t border-beet-border-default shadow-2xl p-4 pb-[calc(1rem+env(safe-area-inset-bottom,0px))] space-y-3",
                    div { class: "w-10 h-1 rounded-full bg-beet-border-strong mx-auto", aria_hidden: "true" }
                    ConnectDeviceListBody {
                        connect_devices: connect_devices.clone(),
                        connect_status,
                        local_device_id: local_device_id.clone(),
                        controlled_device_id: effective_controlled_id.clone(),
                        can_transfer,
                        on_claim_active_device,
                        on_transfer_to_device,
                        on_control_device,
                        on_rename_device,
                        on_close: move |_| connect_open.set(false),
                    }
                }
            }
        }
    }
}

fn drawer_toggle_class(active: bool, display: &str) -> String {
    if active {
        format!("{display} w-8 h-8 rounded-[8px] items-center justify-center bg-beet-accent-surface border border-beet-accent/30 text-beet-accent-text hover:bg-beet-surface-high hover:border-beet-accent/50 hover:brightness-110 cursor-pointer transition-[color,background-color,border-color,filter]")
    } else {
        format!("{display} w-8 h-8 rounded-[8px] items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer transition-colors")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compute_hover_pct_clamps_and_handles_invalid_inputs() {
        assert_eq!(compute_hover_pct(0.0, 200.0), Some(0.0));
        assert_eq!(compute_hover_pct(100.0, 200.0), Some(50.0));
        assert_eq!(compute_hover_pct(200.0, 200.0), Some(100.0));
        assert_eq!(compute_hover_pct(-20.0, 200.0), Some(0.0));
        assert_eq!(compute_hover_pct(260.0, 200.0), Some(100.0));

        assert_eq!(compute_hover_pct(50.0, 0.0), None);
        assert_eq!(compute_hover_pct(50.0, -10.0), None);
        assert_eq!(compute_hover_pct(f64::NAN, 200.0), None);
        assert_eq!(compute_hover_pct(50.0, f64::INFINITY), None);
    }

    #[test]
    fn clamp_tooltip_left_pct_keeps_tooltip_within_rail_bounds() {
        assert_eq!(clamp_tooltip_left_pct(0.0), 6.0);
        assert_eq!(clamp_tooltip_left_pct(5.9), 6.0);
        assert_eq!(clamp_tooltip_left_pct(42.5), 42.5);
        assert_eq!(clamp_tooltip_left_pct(95.0), 94.0);
        assert_eq!(clamp_tooltip_left_pct(100.0), 94.0);
        assert_eq!(clamp_tooltip_left_pct(f64::NAN), 6.0);
    }

    #[test]
    fn compute_progress_pct_normalizes_and_guards_edges() {
        assert_eq!(compute_progress_pct(0.0, 240.0), 0.0);
        assert_eq!(compute_progress_pct(120.0, 240.0), 50.0);
        assert_eq!(compute_progress_pct(300.0, 240.0), 100.0);
        assert_eq!(compute_progress_pct(-5.0, 240.0), 0.0);
        assert_eq!(compute_progress_pct(10.0, 0.0), 0.0);
        assert_eq!(compute_progress_pct(f64::NAN, 240.0), 0.0);
    }

    #[test]
    fn format_hover_timestamp_handles_boundaries_and_hours() {
        assert_eq!(format_hover_timestamp(200.0, 0.0), "00:00");
        assert_eq!(format_hover_timestamp(200.0, 50.0), "01:40");
        assert_eq!(format_hover_timestamp(200.0, 100.0), "03:20");
        assert_eq!(format_hover_timestamp(200.0, 150.0), "03:20");
        assert_eq!(format_hover_timestamp(200.0, -10.0), "00:00");
        assert_eq!(format_hover_timestamp(7200.0, 50.0), "1:00:00");
        assert_eq!(format_hover_timestamp(0.0, 50.0), "00:00");
        assert_eq!(format_hover_timestamp(f64::NAN, 50.0), "00:00");
    }

    #[test]
    fn compute_volume_pct_respects_mute_and_clamping() {
        assert_eq!(compute_volume_pct(0.8, false), 80);
        assert_eq!(compute_volume_pct(0.8, true), 0);
        assert_eq!(compute_volume_pct(1.5, false), 100);
        assert_eq!(compute_volume_pct(-0.2, false), 0);
        assert_eq!(compute_volume_pct(f32::NAN, false), 0);
    }

    fn render_player_bar(
        track: PlayerTrack,
        sheet_open: bool,
        preview_can_count: Option<bool>,
    ) -> String {
        #[derive(Props, PartialEq, Clone)]
        struct Harness {
            track: PlayerTrack,
            sheet_open: bool,
            preview_can_count: Option<bool>,
        }
        let mut dom = VirtualDom::new_with_props(
            |h: Harness| {
                let duration = h.track.duration_secs.map(f64::from).unwrap_or_default();
                let state = use_signal(move || {
                    let mut s = crate::PlayerState::default();
                    s.current_track = Some(h.track.clone());
                    s.status = crate::PlaybackStatus::Playing;
                    s
                });
                let pos = use_signal(|| 64.0f64);
                let dur = use_signal(move || duration);
                let offline = crate::use_offline_only_memo(state);
                let dispatcher = Callback::new(|_| {});
                crate::use_undo_host();
                use_context_provider(|| {
                    crate::PlayerContext::new(state, pos, dur, offline, dispatcher)
                });

                rsx! {
                    StudioPlayerBar {
                        active_drawer_tab: None,
                        on_toggle_drawer: |_| {},
                        on_keep: |_| {},
                        on_drop: |_| {},
                        on_star: |_| {},
                        on_rate: |_| {},
                        on_start_radio: |_| {},
                        initial_mobile_sheet_open: h.sheet_open,
                        preview_can_count: h.preview_can_count,
                    }
                }
            },
            Harness {
                track,
                sheet_open,
                preview_can_count,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn preview_hint_explains_the_active_play_in_all_player_sizes() {
        let can = "This preview can count in your listening history.";
        let cannot = "This preview won’t count in your listening history.";
        for (can_count, duration_secs, hint) in [
            (None, Some(60), crate::DISCOVERY_PREVIEW_BADGE_TOOLTIP),
            (Some(true), None, can),
            (Some(true), Some(29), cannot),
            (Some(true), Some(30), can),
            (Some(false), Some(60), cannot),
        ] {
            let track = PlayerTrack {
                id: "preview".into(),
                is_discovery: true,
                duration_secs,
                ..Default::default()
            };
            let html = render_player_bar(track, true, can_count);
            assert_eq!(html.matches(&format!(r#"title="{hint}""#)).count(), 3);
            assert_eq!(html.matches(&format!(r#"aria-label="{hint}""#)).count(), 3);
        }
    }

    #[test]
    fn mobile_mini_player_renders_44px_controls_and_expand_trigger() {
        let track = PlayerTrack {
            id: "t1".into(),
            title: "Midnight Telemetry".into(),
            artist: "Static Harbor".into(),
            album: Some("Glass Atlas".into()),
            is_discovery: true,
            days_remaining: Some(9),
            rating: 4,
            ..Default::default()
        };
        let html = render_player_bar(track, false, None);
        assert!(html.contains("aria-label=\"Expand Now Playing\""), "{html}");
        assert!(html.contains("min-w-[44px] min-h-[44px]"), "{html}");
        assert!(html.contains("Midnight Telemetry"), "{html}");
        assert!(html.contains("Keep discovery track in library"), "{html}");
        assert!(html.contains("Drop discovery track"), "{html}");
        assert!(!html.contains("role=\"dialog\""), "{html}");
    }

    #[test]
    fn expanded_mobile_now_playing_sheet_renders_curation_and_drawer_actions() {
        let track = PlayerTrack {
            id: "t2".into(),
            title: "Northern Line".into(),
            artist: "Static Harbor".into(),
            album: Some("Glass Atlas".into()),
            codec_badge: Some("FLAC 24-bit".into()),
            is_discovery: true,
            days_remaining: Some(5),
            rating: 4,
            ..Default::default()
        };
        let html = render_player_bar(track, true, None);
        assert!(html.contains("role=\"dialog\""), "{html}");
        assert!(html.contains("NOW PLAYING"), "{html}");
        assert!(html.contains("aria-label=\"Keep in library\""), "{html}");
        assert!(html.contains(">Keep<"), "{html}");
        assert!(html.contains("Rate 5 out of 5 stars"), "{html}");
        assert!(html.contains("Open Lyrics"), "{html}");
        assert!(html.contains("Open Queue"), "{html}");
        assert!(html.contains("FLAC 24-bit"), "{html}");
        assert!(html.contains("tabindex=\"-1\""), "{html}");
        assert!(html.contains("touch-none"), "{html}");
        assert!(html.contains("role=\"radiogroup\""), "{html}");
        let footer_end = html
            .find("</footer>")
            .expect("footer element should close before the modal sheet");
        let dialog_start = html
            .find("role=\"dialog\"")
            .expect("Now Playing dialog should render");
        assert!(
            dialog_start > footer_end,
            "Now Playing dialog must be rendered outside <footer> stacking context: {html}"
        );
    }

    fn render_connect_popup(status: ConnectHubStatus) -> String {
        #[derive(Clone, PartialEq)]
        struct Harness {
            status: ConnectHubStatus,
        }
        let mut dom = VirtualDom::new_with_props(
            |h: Harness| {
                let state = use_signal(crate::PlayerState::default);
                let pos = use_signal(|| 0.0f64);
                let dur = use_signal(|| 0.0f64);
                let offline = crate::use_offline_only_memo(state);
                let dispatcher = Callback::new(|_| {});
                use_context_provider(|| {
                    crate::PlayerContext::new(state, pos, dur, offline, dispatcher)
                });

                rsx! {
                    StudioPlayerBar {
                        active_drawer_tab: None,
                        on_toggle_drawer: |_| {},
                        connect_status: h.status,
                        on_keep: |_| {},
                        on_drop: |_| {},
                        on_star: |_| {},
                        on_rate: |_| {},
                        on_start_radio: |_| {},
                        initial_connect_open: true,
                    }
                }
            },
            Harness { status },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn connect_popup_shows_connecting_state_initially() {
        let html = render_connect_popup(ConnectHubStatus::Connecting);
        assert!(html.contains("0 ONLINE"), "{html}");
        assert!(html.contains("Connecting to multi-device hub"), "{html}");
        assert!(!html.contains("OFFLINE"), "{html}");
    }

    #[test]
    fn connect_popup_points_to_service_status_when_unavailable() {
        let html = render_connect_popup(ConnectHubStatus::Unavailable);
        assert!(html.contains("OFFLINE"), "{html}");
        assert!(html.contains("Could not connect for multi-device playback. Retrying..."), "{html}");
        assert!(html.contains("Service status in Settings &#62; Account"), "{html}");
    }

    #[test]
    fn remote_control_banner_and_upgraded_connect_popover_render_cleanly() {
        use shared::client::{ConnectRepeatMode, PlaybackSnapshot};

        #[derive(Clone, PartialEq)]
        struct Harness {
            controlled_id: Option<String>,
            is_playing: bool,
        }

        let render = |controlled_id: Option<String>, is_playing: bool| -> String {
            let mut dom = VirtualDom::new_with_props(
                |h: Harness| {
                    let state = use_signal(move || {
                        let mut s = crate::PlayerState::default();
                        s.current_track = Some(PlayerTrack {
                            id: "s1".into(),
                            title: "Signal Path".into(),
                            artist: "Analog Wave".into(),
                            ..Default::default()
                        });
                        s.status = if h.is_playing {
                            crate::PlaybackStatus::Playing
                        } else {
                            crate::PlaybackStatus::Paused
                        };
                        s
                    });
                    let pos = use_signal(|| 30.0f64);
                    let dur = use_signal(|| 180.0f64);
                    let offline = crate::use_offline_only_memo(state);
                    let dispatcher = Callback::new(|_| {});
                    use_context_provider(|| {
                        crate::PlayerContext::new(state, pos, dur, offline, dispatcher)
                    });

                    let devices = vec![
                        ConnectDevice {
                            device_id: "web-1".into(),
                            name: "Chrome on Linux".into(),
                            platform: DevicePlatform::Web,
                            is_active: false,
                            last_seen_unix: 100,
                            snapshot: None,
                        },
                        ConnectDevice {
                            device_id: "desktop-1".into(),
                            name: "Studio Mac".into(),
                            platform: DevicePlatform::Desktop,
                            is_active: true,
                            last_seen_unix: 100,
                            snapshot: Some(PlaybackSnapshot {
                                active_play: None,
                                song_id: Some("s1".into()),
                                title: Some("Signal Path".into()),
                                artist: Some("Analog Wave".into()),
                                album: None,
                                cover_art_id: None,
                                is_playing: h.is_playing,
                                position_ms: 30_000,
                                duration_ms: 180_000,
                                queue_song_ids: vec!["s1".into()],
                                queue_endless: Vec::new(),
                                queue_index: 0,
                                queue_window_start: 0,
                                volume: 0.9,
                                is_pending_discovery: false,
                                updated_at_unix: 100,
                                updated_at_ms: 100_000,
                                shuffle: false,
                                repeat_mode: ConnectRepeatMode::Off,
                                muted: false,
                                queue_tracks: Vec::new(),
                                queue_tracks_offset: 0,
                                endless: true,
                                suffix: None,
                                content_type: None,
                            }),
                        },
                        ConnectDevice {
                            device_id: "android-1".into(),
                            name: "Pixel 9".into(),
                            platform: DevicePlatform::Android,
                            is_active: false,
                            last_seen_unix: 100,
                            snapshot: None,
                        },
                    ];

                    rsx! {
                        StudioPlayerBar {
                            active_drawer_tab: None,
                            on_toggle_drawer: |_| {},
                            connect_devices: devices,
                            connect_status: ConnectHubStatus::Connected,
                            local_device_id: "web-1".to_string(),
                            controlled_device_id: h.controlled_id.clone(),
                            on_keep: |_| {},
                            on_drop: |_| {},
                            on_star: |_| {},
                            on_rate: |_| {},
                            on_start_radio: |_| {},
                            on_claim_active_device: |_| {},
                            on_transfer_to_device: |_| {},
                            on_control_device: |_| {},
                            on_rename_device: |_| {},
                            initial_connect_open: true,
                        }
                    }
                },
                Harness {
                    controlled_id,
                    is_playing,
                },
            );
            dom.rebuild_in_place();
            dioxus_ssr::render(&dom)
        };

        let playing_html = render(Some("desktop-1".into()), true);
        assert!(playing_html.contains("Listening on Studio Mac"), "{playing_html}");
        assert!(playing_html.contains("Play here"), "{playing_html}");
        assert!(playing_html.contains("Local"), "{playing_html}");
        assert!(playing_html.contains("CONTROLLING"), "{playing_html}");
        assert!(playing_html.contains("Signal Path · Analog Wave"), "{playing_html}");
        assert!(playing_html.contains("Rename this device"), "{playing_html}");
        assert!(playing_html.contains("Transfer playback to Pixel 9"), "{playing_html}");
        assert!(playing_html.contains("3 ONLINE"), "{playing_html}");

        let paused_html = render(Some("desktop-1".into()), false);
        assert!(paused_html.contains("Controlling Studio Mac"), "{paused_html}");
        assert!(paused_html.contains("Paused"), "{paused_html}");
    }

    #[test]
    fn mobile_now_playing_sheet_locks_to_viewport_without_scroll() {
        let disc = PlayerTrack {
            id: "song-disc-1".into(),
            title: "Nightcall".into(),
            artist: "Kavinsky".into(),
            album: Some("OutRun".into()),
            duration_secs: Some(210),
            is_discovery: true,
            days_remaining: Some(4),
            codec_badge: Some("FLAC".into()),
            ..Default::default()
        };

        let html = render_player_bar(disc, true, None);
        let sheet = html.split_once(r#"role="dialog""#).unwrap().1;
        let seek = sheet
            .split("<input")
            .filter_map(|input| input.split_once('>').map(|(attrs, _)| attrs))
            .find(|attrs| attrs.contains(r#"aria-label="Seek playback position""#))
            .expect("Mobile Now Playing includes a seek control");
        assert!(seek.contains(r#"max="210.0""#), "{seek}");
        assert!(seek.contains(r#"value="64.0""#), "{seek}");
        assert!(!seek.contains(" disabled="), "{seek}");
        assert!(
            html.contains("fixed inset-0 h-dvh z-50 bg-beet-canvas flex flex-col overflow-hidden"),
            "Mobile Now Playing dialog must lock to h-dvh with overflow-hidden: {html}"
        );
        assert!(
            !html.contains("fixed inset-0 z-50 bg-beet-canvas flex flex-col overflow-y-auto"),
            "Mobile Now Playing dialog must never enable outer vertical scrolling: {html}"
        );
        assert!(
            html.contains("flex-1 min-h-0 overflow-y-auto studio-scrollbar flex flex-col justify-between"),
            "Mobile Now Playing inner body must stay scrollable on short/landscape viewports: {html}"
        );
        assert!(
            html.contains("container-type: size;"),
            "Mobile Now Playing artwork wrapper must use size container queries for exact 1:1 scaling: {html}"
        );
        assert!(
            html.contains("w-[min(100cqw,100cqh,280px)] h-[min(100cqw,100cqh,280px)]"),
            "Mobile Now Playing artwork must scale squarely without forcing overflow: {html}"
        );
        assert!(
            html.contains("[@media(hover:none)]:scale-100 [@media(hover:none)]:opacity-100"),
            "Full-width mobile scrubber must keep playhead thumb visible on touch devices: {html}"
        );
        assert!(
            html.contains("relative flex-1 h-10 flex items-center group"),
            "Full-width mobile scrubber must provide 40px touch hit area: {html}"
        );
    }

    #[test]
    fn player_bar_renders_idiomatic_french_and_german_copy_in_locale_provider() {
        use crate::{Locale, LocaleProvider};

        let render_in = |loc: Locale| {
            let mut dom = VirtualDom::new_with_props(
                |loc: Locale| {
                    let state = use_signal(|| {
                        let mut s = crate::PlayerState::default();
                        s.current_track = Some(PlayerTrack {
                            id: "t1".into(),
                            title: "Midnight Telemetry".into(),
                            artist: "Static Harbor".into(),
                            is_discovery: true,
                            days_remaining: Some(5),
                            ..Default::default()
                        });
                        s.status = crate::PlaybackStatus::Playing;
                        s.remote_device_name = Some("Studio Mac".into());
                        s
                    });
                    let pos = use_signal(|| 30.0f64);
                    let dur = use_signal(|| 180.0f64);
                    let offline = crate::use_offline_only_memo(state);
                    let dispatcher = Callback::new(|_| {});
                    crate::use_undo_host();
                    use_context_provider(|| {
                        crate::PlayerContext::new(state, pos, dur, offline, dispatcher)
                    });

                    rsx! {
                        LocaleProvider {
                            initial_locale: loc,
                            initial_preference: Some(loc),
                            StudioPlayerBar {
                                active_drawer_tab: None,
                                on_toggle_drawer: |_| {},
                                on_keep: |_| {},
                                on_drop: |_| {},
                                on_star: |_| {},
                                on_rate: |_| {},
                                on_start_radio: |_| {},
                                on_claim_active_device: |_| {},
                                on_control_device: |_| {},
                                preview_can_count: Some(true),
                                initial_mobile_sheet_open: true,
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
        assert!(fr.contains(Translator(Locale::Fr).discover_preview_tooltip()), "{fr}");
        assert!(fr.contains("Écoute sur Studio Mac"), "{fr}");
        assert!(fr.contains("Lire ici"), "{fr}");
        assert!(fr.contains(">Garder<"), "{fr}");
        assert!(fr.contains(">Ignorer<"), "{fr}");
        assert!(fr.contains(">Paroles<"), "{fr}");
        assert!(fr.contains(">File<"), "{fr}");
        assert!(fr.contains(">Appareils<"), "{fr}");

        let de = render_in(Locale::De);
        assert!(de.contains("Wiedergabe auf Studio Mac"), "{de}");
        assert!(de.contains("Hier abspielen"), "{de}");
        assert!(de.contains(">Behalten<"), "{de}");
        assert!(de.contains(">Verwerfen<"), "{de}");
        assert!(de.contains(">Texte<"), "{de}");
        assert!(de.contains(">Liste<"), "{de}");
        assert!(de.contains(">Geräte<"), "{de}");
    }
}
