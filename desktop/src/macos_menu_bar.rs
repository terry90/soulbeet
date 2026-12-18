//! macOS menu bar extras: the status item (tray icon) with playback controls, and the
//! "Mini Player" item (Shift+Cmd+M) in the app menu. The template-icon SVG rasterizer is
//! compiled on all platforms so unit tests run on Linux and Windows CI too.

#[cfg(target_os = "macos")]
mod appkit {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use dioxus::prelude::*;
    use dioxus_desktop::muda::accelerator::{Accelerator, Code, Modifiers};
    use dioxus_desktop::muda::MenuItem;
    use dioxus_desktop::tao::platform::macos::EventLoopWindowTargetExtMacOS;
    use dioxus_desktop::trayicon::menu::{Menu, PredefinedMenuItem};
    use dioxus_desktop::trayicon::{Icon, TrayIcon, TrayIconBuilder};
    use dioxus_desktop::{
        use_muda_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler,
    };
    use ui::{PlaybackStatus, PlayerContext};

    use super::{render_status_icon_rgba, ICON_PX, LOGO_SVG};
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

    /// Status item and playback menu items whose label/enabled state track the player.
    /// The status item is removed when the last clone drops (when `DesktopShell` unmounts).
    #[derive(Clone)]
    struct StatusItem {
        tray: Option<TrayIcon>,
        play_pause: MenuItem,
        next: MenuItem,
        previous: MenuItem,
    }

    fn build_status_item() -> StatusItem {
        let play_pause = MenuItem::with_id(TRAY_PLAY_PAUSE, "Play", false, None);
        let next = MenuItem::with_id(TRAY_NEXT, "Next", false, None);
        let previous = MenuItem::with_id(TRAY_PREVIOUS, "Previous", false, None);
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
            &PredefinedMenuItem::quit(None),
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

        StatusItem {
            tray,
            play_pause,
            next,
            previous,
        }
    }

    /// Creates the menu bar status item once and routes the status item and app menu events.
    /// Call it on every render of `DesktopShell`, before any early return (rules of hooks).
    pub fn use_macos_menu_bar(studio: DesktopStudio, player: PlayerContext) {
        let status_item = use_hook(build_status_item);
        let desktop = use_window();
        // Matches `.with_tooltip("Soulbeet")` in `build_status_item` to avoid a redundant first call.
        let last_tooltip = use_hook(|| Rc::new(RefCell::new("Soulbeet".to_string())));
        // Initial playback items are disabled and labeled "Play", matching `false` below.
        let last_playing = use_hook(|| Rc::new(Cell::new(false)));
        let last_has_track = use_hook(|| Rc::new(Cell::new(false)));
        let pending_show = use_hook(|| Rc::new(Cell::new(false)));

        let pending_show_dispatch = pending_show.clone();
        let dispatch = use_callback(move |id: String| {
            let mut studio = studio;
            match id.as_str() {
                TRAY_PLAY_PAUSE => player.toggle_play_pause(),
                TRAY_NEXT => player.next(),
                TRAY_PREVIOUS => player.previous(),
                TRAY_MINI_PLAYER | MENU_MINI_PLAYER => studio.toggle_mini_player(player),
                TRAY_SHOW => pending_show_dispatch.set(true),
                _ => {}
            }
        });

        // tray-icon re-exports muda, so both share one global menu event channel: dioxus delivers
        // every menu event as one of these two variants. Listen to both; the ids are unique.
        use_muda_event_handler(move |event| dispatch.call(event.id().0.clone()));
        use_tray_menu_event_handler(move |event| dispatch.call(event.id().0.clone()));

        // Runs on the same tick or the following MainEventsCleared pass to unhide Cmd+H apps.
        use_wry_event_handler(move |_event, target| {
            if pending_show.replace(false) {
                target.show_application();
                desktop.window.set_minimized(false);
                desktop.window.set_visible(true);
                desktop.window.set_focus();
            }
        });

        // Follow the current track (tooltip, enabled state) and playback state (Play/Pause label).
        let effect_item = status_item.clone();
        use_effect(move || {
            let track = player.current_track();
            let has_track = track.is_some();
            let playing = matches!(
                player.status(),
                PlaybackStatus::Playing | PlaybackStatus::Loading | PlaybackStatus::Buffering
            );

            if last_has_track.get() != has_track {
                effect_item.play_pause.set_enabled(has_track);
                effect_item.next.set_enabled(has_track);
                effect_item.previous.set_enabled(has_track);
                last_has_track.set(has_track);
            }

            if last_playing.get() != playing {
                effect_item
                    .play_pause
                    .set_text(if playing { "Pause" } else { "Play" });
                last_playing.set(playing);
            }

            let tooltip = match track {
                Some(t) if !t.title.is_empty() && !t.artist.is_empty() => {
                    format!("{} - {}", t.title, t.artist)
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

    fn status_icon() -> Result<Icon, String> {
        let rgba = render_status_icon_rgba(LOGO_SVG).map_err(str::to_string)?;
        Icon::from_rgba(rgba, ICON_PX, ICON_PX).map_err(|err| err.to_string())
    }
}

#[cfg(target_os = "macos")]
pub use appkit::{mini_player_menu_item, use_macos_menu_bar};

/// Side of the status icon in pixels: 18 pt at 2x. tray-icon scales it to 18 pt high.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const ICON_PX: u32 = 36;
/// The logo is 64 units wide; 2 pixels per 4-unit logo cell keeps the pixel art crisp.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOGO_PX: u32 = 32;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOGO_UNITS: u32 = 64;
/// The Soulbeet pixel-art logo. Every path is a list of `Mx yhwvhh-wz` rectangles.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const LOGO_SVG: &str = include_str!("../../ui/assets/logo.svg");

/// Rasterizes the Soulbeet logo SVG into a 36x36 RGBA macOS template image buffer.
/// macOS tints template images using only the alpha channel; the light pink shine on the beet
/// uses a lighter alpha so the logo keeps its shape detail.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn render_status_icon_rgba(svg: &str) -> Result<Vec<u8>, &'static str> {
    let mut rgba = vec![0u8; (ICON_PX * ICON_PX * 4) as usize];
    let offset = (ICON_PX - LOGO_PX) / 2;
    let mut drawn_pixels = 0usize;

    for (color, rects) in logo_paths(svg) {
        let alpha = template_alpha(color);
        for (x, y, w, h) in rects {
            let scale = |v: u32| v.saturating_mul(LOGO_PX) / LOGO_UNITS;
            let y0 = scale(y).min(LOGO_PX);
            let y1 = scale(y.saturating_add(h)).min(LOGO_PX);
            let x0 = scale(x).min(LOGO_PX);
            let x1 = scale(x.saturating_add(w)).min(LOGO_PX);
            for py in y0..y1 {
                for px in x0..x1 {
                    let i = (((py + offset) * ICON_PX + px + offset) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&[0, 0, 0, alpha]);
                    drawn_pixels += 1;
                }
            }
        }
    }

    if drawn_pixels == 0 {
        return Err("SVG produced no visible status icon pixels");
    }
    Ok(rgba)
}

/// Opaque for the logo, lighter for its light pink shine (bright and red, unlike the leaves).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn template_alpha([r, g, b]: [u8; 3]) -> u8 {
    let luminance = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if luminance > 0.6 * 255.0 && r > 0x80 {
        110
    } else {
        255
    }
}

/// Extracts an XML attribute value from a tag body, matching attribute names on token boundaries.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn extract_svg_attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let key_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let key = &tag[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let val = &tag[val_start..i];
        i += 1;
        if key == name {
            return Some(val);
        }
    }
    None
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
type LogoRect = (u32, u32, u32, u32);
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
type LogoPath = ([u8; 3], Vec<LogoRect>);

/// Reads `(rgb, rectangles)` from each `<path fill="#rrggbb" d="...">` of the logo.
/// A rectangle is `(x, y, width, height)` in logo units.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn logo_paths(svg: &str) -> Vec<LogoPath> {
    svg.split("<path")
        .skip(1)
        .filter_map(|chunk| {
            // Require whitespace after `<path` so elements like `<pathname>` are ignored.
            if !chunk.as_bytes().first().is_some_and(u8::is_ascii_whitespace) {
                return None;
            }
            let (tag, _) = chunk.split_once('>')?;
            let fill = extract_svg_attr(tag, "fill")?;
            let hex = fill.trim().strip_prefix('#')?;
            if hex.len() != 6 {
                return None;
            }
            let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            let color = [byte(0)?, byte(2)?, byte(4)?];
            let rects: Vec<_> = extract_svg_attr(tag, "d")?
                .split('M')
                .skip(1)
                .filter_map(parse_logo_rect)
                .collect();
            if rects.is_empty() {
                return None;
            }
            Some((color, rects))
        })
        .collect()
}

/// Parses one `x y h w v h -w z` rectangle segment (with or without whitespace, `z` or `Z`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse_logo_rect(segment: &str) -> Option<LogoRect> {
    let segment = segment.trim();
    let segment = segment
        .strip_suffix('z')
        .or_else(|| segment.strip_suffix('Z'))?
        .trim();
    let (xy, rest) = segment.split_once('h')?;
    let mut coords = xy.split_whitespace();
    let x = coords.next()?.parse().ok()?;
    let y = coords.next()?.parse().ok()?;
    if coords.next().is_some() {
        return None;
    }
    let (w, rest) = rest.split_once('v')?;
    let (h, back) = rest.split_once('h')?;
    let w: u32 = w.trim().parse().ok()?;
    let h: u32 = h.trim().parse().ok()?;
    let back_w: i64 = back.trim().parse().ok()?;
    if back_w != -i64::from(w) {
        return None;
    }
    Some((x, y, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_svg_renders_template_icon_with_solid_and_highlight_alpha() {
        let rgba = render_status_icon_rgba(LOGO_SVG).expect("logo.svg should rasterize");
        assert_eq!(rgba.len(), (ICON_PX * ICON_PX * 4) as usize);

        let mut solid_count = 0usize;
        let mut highlight_count = 0usize;
        let mut transparent_count = 0usize;

        for px in rgba.chunks_exact(4) {
            assert_eq!(&px[..3], &[0, 0, 0], "template icon RGB channels stay zero");
            match px[3] {
                0 => transparent_count += 1,
                110 => highlight_count += 1,
                255 => solid_count += 1,
                other => panic!("unexpected template alpha value: {other}"),
            }
        }

        assert!(solid_count > 0, "expected solid pixels in status icon");
        assert!(
            highlight_count > 0,
            "expected highlight (110) pixels in status icon"
        );
        assert!(
            transparent_count > 0,
            "expected transparent margin pixels in 36x36 canvas"
        );
    }

    #[test]
    fn path_id_attribute_does_not_collide_with_d_attribute() {
        let svg = r##"<svg><path id="beet-1" fill="#000000" d="M 1 2 h 3 v 4 h -3 Z"/></svg>"##;
        let parsed = logo_paths(svg);
        assert_eq!(parsed, vec![([0, 0, 0], vec![(1, 2, 3, 4)])]);

        let rgba = render_status_icon_rgba(svg).expect("valid rect should draw pixels");
        assert!(rgba.chunks_exact(4).any(|px| px[3] == 255));

        // Reversed attribute order, whitespace around fill, and extra attributes containing `d=`.
        let reordered = r##"<svg><path data-d="ignored" title=' d="nope"' d='M4 8h8v4h-8z' fill=' #ff9eff '/></svg>"##;
        assert_eq!(
            logo_paths(reordered),
            vec![([0xff, 0x9e, 0xff], vec![(4, 8, 8, 4)])]
        );
    }

    #[test]
    fn empty_and_invalid_svg_return_error_without_panicking() {
        for bad in [
            "",
            "<svg></svg>",
            r##"<svg><path id="beet-1" fill="#000000" d="not-a-rect"/></svg>"##,
            r##"<svg><path fill="#zzzzzz" d="M0 0h4v4h-4z"/></svg>"##,
            r##"<svg><path fill="#000" d="M0 0h4v4h-4z"/></svg>"##,
            r##"<svg><pathname fill="#000000" d="M0 0h4v4h-4z"/></svg>"##,
        ] {
            assert!(
                render_status_icon_rgba(bad).is_err(),
                "expected error for invalid SVG: {bad}"
            );
        }
    }
}
