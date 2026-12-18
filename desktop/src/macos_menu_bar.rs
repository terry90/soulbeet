//! macOS-only menu bar extras: the status item (tray icon) with playback controls, and the
//! "Mini Player" item (Shift+Cmd+M) in the app menu. Linux and Windows do not compile this.

use dioxus::prelude::*;
use dioxus_desktop::muda::accelerator::{Accelerator, Code, Modifiers};
use dioxus_desktop::muda::{MenuEvent, MenuItem};
use dioxus_desktop::trayicon::menu::{Menu, PredefinedMenuItem};
use dioxus_desktop::trayicon::{Icon, TrayIcon, TrayIconBuilder};
use dioxus_desktop::{use_muda_event_handler, use_tray_menu_event_handler, use_window};
use ui::{PlaybackStatus, PlayerContext};

use crate::desktop_state::DesktopStudio;

pub const MENU_MINI_PLAYER: &str = "soulbeet.menu.mini_player";
const TRAY_PLAY_PAUSE: &str = "soulbeet.tray.play_pause";
const TRAY_NEXT: &str = "soulbeet.tray.next";
const TRAY_PREVIOUS: &str = "soulbeet.tray.previous";
const TRAY_MINI_PLAYER: &str = "soulbeet.tray.mini_player";
const TRAY_SHOW: &str = "soulbeet.tray.show";

/// "Mini Player" item for the app submenu, with the Shift+Cmd+M accelerator.
pub fn mini_player_menu_item() -> MenuItem {
    MenuItem::with_id(
        MENU_MINI_PLAYER,
        "Mini Player",
        true,
        Some(Accelerator::new(
            Some(Modifiers::SUPER | Modifiers::SHIFT),
            Code::KeyM,
        )),
    )
}

/// The status item and the menu item whose label follows the playback state.
/// The status item is removed when the last clone is dropped (when `DesktopShell` unmounts).
#[derive(Clone)]
struct StatusItem {
    tray: Option<TrayIcon>,
    play_pause: MenuItem,
}

fn build_status_item() -> StatusItem {
    let play_pause = MenuItem::with_id(TRAY_PLAY_PAUSE, "Play", true, None);
    let next = MenuItem::with_id(TRAY_NEXT, "Next", true, None);
    let previous = MenuItem::with_id(TRAY_PREVIOUS, "Previous", true, None);
    let mini = MenuItem::with_id(TRAY_MINI_PLAYER, "Mini Player", true, None);
    let show = MenuItem::with_id(TRAY_SHOW, "Show Soulbeet", true, None);

    let menu = Menu::new();
    let appended = menu.append_items(&[
        &play_pause,
        &next,
        &previous,
        &PredefinedMenuItem::separator(),
        &mini,
        &show,
        &PredefinedMenuItem::separator(),
        &PredefinedMenuItem::quit(Some("Quit Soulbeet")),
    ]);
    if let Err(err) = appended {
        tracing::warn!("menu bar status item: could not build the menu: {err}");
    }

    let mut builder = TrayIconBuilder::new()
        .with_id("soulbeet.status_item")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(true)
        .with_tooltip("Soulbeet");
    match status_icon() {
        Ok(icon) => builder = builder.with_icon(icon).with_icon_as_template(true),
        Err(err) => tracing::warn!("menu bar status item: bad icon: {err}"),
    }
    let tray = builder
        .build()
        .inspect_err(|err| tracing::warn!("menu bar status item: could not create it: {err}"))
        .ok();

    StatusItem { tray, play_pause }
}

/// Creates the menu bar status item once and routes the status item and app menu events.
/// Call it on every render of `DesktopShell`, before any early return (rules of hooks).
pub fn use_macos_menu_bar(studio: DesktopStudio, player: PlayerContext) {
    let status_item = use_hook(build_status_item);
    let desktop = use_window();
    let last_tooltip = use_hook(|| std::rc::Rc::new(std::cell::RefCell::new(String::new())));
    // The Play/Pause item starts as "Play", which matches `false` here.
    let last_playing = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(false)));

    let dispatch = use_callback(move |id: String| {
        let mut studio = studio;
        match id.as_str() {
            TRAY_PLAY_PAUSE => player.toggle_play_pause(),
            TRAY_NEXT => player.next(),
            TRAY_PREVIOUS => player.previous(),
            TRAY_MINI_PLAYER | MENU_MINI_PLAYER => studio.toggle_mini_player(player),
            TRAY_SHOW => {
                desktop.window.set_visible(true);
                desktop.window.set_minimized(false);
                desktop.window.set_focus();
            }
            _ => {}
        }
    });

    // tray-icon re-exports muda, so both share one global menu event channel: dioxus delivers
    // every menu event as one of these two variants. Listen to both; the ids are unique.
    use_muda_event_handler(move |event: &MenuEvent| dispatch.call(event.id().0.clone()));
    use_tray_menu_event_handler(move |event: &MenuEvent| dispatch.call(event.id().0.clone()));

    // Follow the current track (tooltip) and playback state (Play/Pause label).
    let effect_item = status_item.clone();
    use_effect(move || {
        let track = player.current_track();
        let playing = matches!(player.status(), PlaybackStatus::Playing);

        if last_playing.get() != playing {
            effect_item
                .play_pause
                .set_text(if playing { "Pause" } else { "Play" });
            last_playing.set(playing);
        }

        let tooltip = match track {
            Some(t) if !t.title.is_empty() && !t.artist.is_empty() => {
                format!("{} \u{2014} {}", t.title, t.artist)
            }
            Some(t) if !t.title.is_empty() => t.title,
            _ => "Soulbeet".to_string(),
        };
        if *last_tooltip.borrow() != tooltip {
            if let Some(tray) = effect_item.tray.as_ref() {
                let _ = tray.set_tooltip(Some(&tooltip));
            }
            *last_tooltip.borrow_mut() = tooltip;
        }
    });
}

/// Side of the status icon in pixels: 18 pt at 2x. tray-icon scales it to 18 pt high.
const ICON_PX: u32 = 36;
/// The logo is 64 units wide; 2 pixels per 4-unit logo cell keeps the pixel art crisp.
const LOGO_PX: u32 = 32;
const LOGO_UNITS: u32 = 64;
/// The Soulbeet pixel-art logo. Every path is a list of `Mx yhwvhh-wz` rectangles.
const LOGO_SVG: &str = include_str!("../../ui/assets/logo.svg");

/// The Soulbeet logo as a template image, centred in the status icon canvas. macOS tints a
/// template image like the other menu bar icons; only the alpha is used. The light pink shine
/// on the beet stays as a lighter shade so the logo keeps its shape detail.
fn status_icon() -> Result<Icon, dioxus_desktop::trayicon::BadIcon> {
    let mut rgba = vec![0u8; (ICON_PX * ICON_PX * 4) as usize];
    let offset = (ICON_PX - LOGO_PX) / 2;
    for (color, rects) in logo_paths(LOGO_SVG) {
        for (x, y, w, h) in rects {
            let scale = |v: u32| v * LOGO_PX / LOGO_UNITS;
            for py in scale(y)..scale(y + h).min(LOGO_PX) {
                for px in scale(x)..scale(x + w).min(LOGO_PX) {
                    let i = (((py + offset) * ICON_PX + px + offset) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[0, 0, 0, template_alpha(color)]);
                }
            }
        }
    }
    Icon::from_rgba(rgba, ICON_PX, ICON_PX)
}

/// Opaque for the logo, lighter for its light pink shine (bright and red, unlike the leaves).
fn template_alpha([r, g, b]: [u8; 3]) -> u8 {
    let luminance = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if luminance > 0.6 * 255.0 && r > 0x80 {
        110
    } else {
        255
    }
}

/// Reads `(rgb, rectangles)` from each `<path fill="#rrggbb" d="...">` of the logo.
/// A rectangle is `(x, y, width, height)` in logo units.
fn logo_paths(svg: &str) -> Vec<([u8; 3], Vec<(u32, u32, u32, u32)>)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        let start = tag.find(&format!("{name}=\""))? + name.len() + 2;
        let len = tag[start..].find('"')?;
        Some(tag[start..start + len].to_string())
    };
    svg.split("<path")
        .skip(1)
        .filter_map(|tag| {
            let fill = attr(tag, "fill")?;
            let hex = fill.strip_prefix('#')?;
            let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            let color = [byte(0)?, byte(2)?, byte(4)?];
            let rects = attr(tag, "d")?
                .split('M')
                .filter_map(parse_logo_rect)
                .collect();
            Some((color, rects))
        })
        .collect()
}

/// Parses one `x yhwvhh-wz` rectangle.
fn parse_logo_rect(segment: &str) -> Option<(u32, u32, u32, u32)> {
    let segment = segment.trim().strip_suffix('z')?;
    let (xy, rest) = segment.split_once('h')?;
    let (x, y) = xy.trim().split_once(' ')?;
    let (w, rest) = rest.split_once('v')?;
    let (h, _) = rest.split_once('h')?;
    Some((
        x.parse().ok()?,
        y.parse().ok()?,
        w.parse().ok()?,
        h.parse().ok()?,
    ))
}
