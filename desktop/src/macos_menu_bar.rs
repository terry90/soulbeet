//! macOS menu bar: the app menu (Mini Player, Quit, Edit, Window) and the status item (tray
//! icon) with playback controls. Test builds compile this module on every platform, so the
//! template-icon SVG rasterizer tests run on Linux and Windows CI too.

// Exercise the menu's native Hide action on the app's main thread. The external
// controller signals only after it has seen our window, then observes the result.
#[cfg(all(target_os = "macos", feature = "macos-smoke"))]
pub fn with_smoke_hide(cfg: dioxus_desktop::Config) -> dioxus_desktop::Config {
    use dioxus_desktop::tao::platform::macos::EventLoopWindowTargetExtMacOS;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let Some(path) = std::env::var_os("SOULBEET_MACOS_SMOKE_HIDE") else {
        return cfg;
    };
    let mut request = Some(std::path::PathBuf::from(path));
    let ready = Arc::new(AtomicBool::new(false));
    let signal = ready.clone();
    cfg.with_on_window(move |window, _| {
        let Some(request) = request.take() else {
            return;
        };
        let window = Arc::downgrade(&window);
        let signal = signal.clone();
        std::thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(60);
            while Instant::now() < deadline {
                if request.is_file() {
                    if let Some(window) = window.upgrade() {
                        signal.store(true, Ordering::Release);
                        window.request_redraw();
                    }
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        });
    })
    .with_custom_event_handler(move |_, target| {
        if ready.swap(false, Ordering::Acquire) {
            target.hide_application();
        }
    })
}

#[cfg(target_os = "macos")]
mod appkit {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use dioxus::prelude::*;
    use dioxus_desktop::muda::accelerator::{Accelerator, Code, Modifiers};
    use dioxus_desktop::muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
    use dioxus_desktop::tao::platform::macos::EventLoopWindowTargetExtMacOS;
    use dioxus_desktop::trayicon::{Icon, TrayIcon, TrayIconBuilder};
    use dioxus_desktop::{
        use_muda_event_handler, use_tray_menu_event_handler, use_window, use_wry_event_handler,
    };
    use soulbeet_i18n::Translator;
    use ui::PlayerContext;

    use super::{render_status_icon_rgba, ICON_PX, LOGO_SVG};
    use crate::desktop_state::DesktopStudio;

    const MENU_MINI_PLAYER: &str = "soulbeet.menu.mini_player";
    const MENU_QUIT: &str = "soulbeet.menu.quit";
    const TRAY_PLAY_PAUSE: &str = "soulbeet.tray.play_pause";
    const TRAY_NEXT: &str = "soulbeet.tray.next";
    const TRAY_PREVIOUS: &str = "soulbeet.tray.previous";
    const TRAY_MINI_PLAYER: &str = "soulbeet.tray.mini_player";
    const TRAY_SHOW: &str = "soulbeet.tray.show";
    const TRAY_QUIT: &str = "soulbeet.tray.quit";

    /// App menu items whose label or enabled state changes after launch. `menu` must outlive
    /// its use as the NSApp main menu.
    #[derive(Clone)]
    struct AppMenu {
        menu: Menu,
        mini_player: MenuItem,
        quit: MenuItem,
        edit: Submenu,
        window: Submenu,
    }

    impl AppMenu {
        fn set_labels(&self, t: Translator) {
            self.mini_player.set_text(t.window_menu_mini_player());
            self.quit.set_text(t.window_menu_quit());
            self.edit.set_text(t.window_menu_edit());
            self.window.set_text(t.window_menu_window());
        }
    }

    /// macOS routes Cmd+C, Cmd+V, Cmd+X, Cmd+A and Cmd+Z through the app's Edit menu, so without
    /// one the webview gets no copy or paste.
    fn build_app_menu(t: Translator) -> AppMenu {
        let mini_player = MenuItem::with_id(
            MENU_MINI_PLAYER,
            t.window_menu_mini_player(),
            false,
            Some(Accelerator::new(
                Some(Modifiers::SUPER | Modifiers::SHIFT),
                Code::KeyM,
            )),
        );
        // Both menu Quit actions close the mini player and the main window together.
        let quit = MenuItem::with_id(
            MENU_QUIT,
            t.window_menu_quit(),
            true,
            Some(Accelerator::new(Some(Modifiers::SUPER), Code::KeyQ)),
        );
        let app = Submenu::new("Soulbeet", true);
        let edit = Submenu::new(t.window_menu_edit(), true);
        // Omit Close Window: undecorated tao windows drop NSWindowStyleMask::Closable, so AppKit
        // `performClose:` refuses to close and beeps.
        let window = Submenu::new(t.window_menu_window(), true);
        let menu = Menu::new();

        let appended = app
            .append_items(&[
                &mini_player,
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &quit,
            ])
            .and_then(|()| {
                edit.append_items(&[
                    &PredefinedMenuItem::undo(None),
                    &PredefinedMenuItem::redo(None),
                    &PredefinedMenuItem::separator(),
                    &PredefinedMenuItem::cut(None),
                    &PredefinedMenuItem::copy(None),
                    &PredefinedMenuItem::paste(None),
                    &PredefinedMenuItem::select_all(None),
                ])
            })
            .and_then(|()| window.append_items(&[&PredefinedMenuItem::minimize(None)]))
            .and_then(|()| menu.append_items(&[&app, &edit, &window]));
        if let Err(err) = appended {
            tracing::warn!("app menu: could not build it: {err}");
        }

        AppMenu {
            menu,
            mini_player,
            quit,
            edit,
            window,
        }
    }

    /// Installs the app menu, keeps its labels in the app language, and routes Quit (app menu
    /// and status item) through the main window close, which saves the playback session.
    /// Call it from `DesktopRoot`, which stays mounted before and after setup.
    pub fn use_macos_app_menu(studio: DesktopStudio) {
        let locale = ui::use_locale_context().locale;
        let app_menu = use_hook(|| {
            let app_menu = build_app_menu(Translator::new(*locale.peek()));
            app_menu.menu.init_for_nsapp();
            app_menu
        });
        use_context_provider(|| app_menu.clone());

        let quit = use_callback(move |id: String| {
            if matches!(id.as_str(), MENU_QUIT | TRAY_QUIT) {
                let mut studio = studio;
                studio.quit();
            }
        });
        // See `use_macos_menu_bar` for why both handlers.
        use_muda_event_handler(move |event| quit.call(event.id().0.clone()));
        use_tray_menu_event_handler(move |event| quit.call(event.id().0.clone()));

        use_effect(move || app_menu.set_labels(Translator::new(locale())));
    }

    /// Status item and its menu items whose label or enabled state follows the player and the
    /// app language. The status item is removed when the last clone drops (when `DesktopShell`
    /// unmounts).
    #[derive(Clone)]
    struct StatusItem {
        tray: Option<TrayIcon>,
        play_pause: MenuItem,
        next: MenuItem,
        previous: MenuItem,
        mini_player: MenuItem,
        show: MenuItem,
        quit: MenuItem,
    }

    impl StatusItem {
        /// Every label but Play/Pause, which also follows playback.
        fn set_labels(&self, t: Translator) {
            self.next.set_text(t.player_next());
            self.previous.set_text(t.player_previous());
            self.mini_player.set_text(t.window_menu_mini_player());
            self.show.set_text(t.window_menu_show_app());
            self.quit.set_text(t.window_menu_quit());
        }
    }

    fn build_status_item(t: Translator) -> StatusItem {
        let play_pause = MenuItem::with_id(TRAY_PLAY_PAUSE, t.player_play(), false, None);
        let next = MenuItem::with_id(TRAY_NEXT, t.player_next(), false, None);
        let previous = MenuItem::with_id(TRAY_PREVIOUS, t.player_previous(), false, None);
        let mini_player =
            MenuItem::with_id(TRAY_MINI_PLAYER, t.window_menu_mini_player(), true, None);
        let show = MenuItem::with_id(TRAY_SHOW, t.window_menu_show_app(), true, None);
        // Handled by `use_macos_app_menu`, like the app menu Quit.
        let quit = MenuItem::with_id(TRAY_QUIT, t.window_menu_quit(), true, None);

        let menu = Menu::new();
        let appended = menu.append_items(&[
            &play_pause,
            &next,
            &previous,
            &PredefinedMenuItem::separator(),
            &mini_player,
            &show,
            &PredefinedMenuItem::separator(),
            &quit,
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
            mini_player,
            show,
            quit,
        }
    }

    /// Creates the menu bar status item once, enables the app menu Mini Player, and routes the
    /// status item and Mini Player events.
    /// Call it on every render of `DesktopShell`, before any early return (rules of hooks).
    pub fn use_macos_menu_bar(studio: DesktopStudio, player: PlayerContext) {
        let locale = ui::use_locale_context().locale;
        let status_item = use_hook(|| build_status_item(Translator::new(*locale.peek())));
        let desktop = use_window();
        // Matches `.with_tooltip("Soulbeet")` in `build_status_item` to avoid a redundant first call.
        let last_tooltip = use_hook(|| Rc::new(RefCell::new("Soulbeet".to_string())));
        // Initial playback items are disabled, matching `false` in `build_status_item`.
        let last_can_play = use_hook(|| Rc::new(Cell::new(false)));
        let last_has_track = use_hook(|| Rc::new(Cell::new(false)));
        let last_play_label = use_hook(|| Rc::new(Cell::new(None::<&'static str>)));
        let pending_show = use_hook(|| Rc::new(Cell::new(false)));

        // The app menu Mini Player and its Shift+Cmd+M shortcut stay disabled until setup is done.
        let app_menu = use_context::<AppMenu>();
        let mini_player = app_menu.mini_player.clone();
        use_hook(move || app_menu.mini_player.set_enabled(true));
        use_drop(move || mini_player.set_enabled(false));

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

        // Follow the current track and queue (enabled state, tooltip) with the same rules as the
        // in-app transport, and the playback state and language (Play/Pause label).
        let effect_item = status_item.clone();
        use_effect(move || {
            let t = Translator::new(locale());
            let track = player.current_track();
            let has_track = track.is_some();
            let can_play = has_track || player.queue_len() > 0;
            let retry = player.state_signal().read().playback_notice().is_some_and(|notice| {
                notice.failure().and_then(ui::PlaybackFailure::action)
                    == Some(ui::FailureAction::Retry)
            });
            let play_label = if retry {
                t.errors_retry()
            } else if player.status().is_active() {
                t.player_pause()
            } else {
                t.player_play()
            };

            if last_can_play.get() != can_play {
                effect_item.play_pause.set_enabled(can_play);
                last_can_play.set(can_play);
            }

            if last_has_track.get() != has_track {
                effect_item.next.set_enabled(has_track);
                effect_item.previous.set_enabled(has_track);
                last_has_track.set(has_track);
            }

            if last_play_label.get() != Some(play_label) {
                effect_item.play_pause.set_text(play_label);
                last_play_label.set(Some(play_label));
            }

            let tooltip = match track {
                Some(cur) if !cur.title.is_empty() && !cur.artist.is_empty() => {
                    format!("{} - {}", cur.title, cur.artist)
                }
                Some(cur) if !cur.title.is_empty() => cur.title,
                _ => "Soulbeet".to_string(),
            };
            if *last_tooltip.borrow() != tooltip {
                if let Some(tray) = effect_item.tray.as_ref() {
                    let _ = tray.set_tooltip(Some(&tooltip));
                }
                *last_tooltip.borrow_mut() = tooltip;
            }
        });

        use_effect(move || status_item.set_labels(Translator::new(locale())));
    }

    fn status_icon() -> Result<Icon, String> {
        let rgba = render_status_icon_rgba(LOGO_SVG).map_err(str::to_string)?;
        Icon::from_rgba(rgba, ICON_PX, ICON_PX).map_err(|err| err.to_string())
    }
}

#[cfg(target_os = "macos")]
pub use appkit::{use_macos_app_menu, use_macos_menu_bar};

/// Side of the status icon in pixels: 18 pt at 2x. tray-icon scales it to 18 pt high.
const ICON_PX: u32 = 36;
/// The logo is 64 units wide; 2 pixels per 4-unit logo cell keeps the pixel art crisp.
const LOGO_PX: u32 = 32;
const LOGO_UNITS: u32 = 64;
/// The Soulbeet pixel-art logo. Every path is a list of `Mx yhwvhh-wz` rectangles.
const LOGO_SVG: &str = include_str!("../../ui/assets/logo.svg");

/// Rasterizes the Soulbeet logo SVG into a 36x36 RGBA macOS template image buffer.
/// macOS tints template images using only the alpha channel; the light pink shine on the beet
/// uses a lighter alpha so the logo keeps its shape detail.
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
fn template_alpha([r, g, b]: [u8; 3]) -> u8 {
    let luminance = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if luminance > 0.6 * 255.0 && r > 0x80 {
        110
    } else {
        255
    }
}

type LogoRect = (u32, u32, u32, u32);
type LogoPath = ([u8; 3], Vec<LogoRect>);

/// Reads `(rgb, rectangles)` from each `<path fill="#rrggbb" d="...">` of the logo, the only
/// shape it uses. A rectangle is `(x, y, width, height)` in logo units.
fn logo_paths(svg: &str) -> Vec<LogoPath> {
    svg.split("<path fill=\"#")
        .skip(1)
        .filter_map(|chunk| {
            let (hex, rest) = chunk.split_once('"')?;
            let (_, rest) = rest.split_once("d=\"")?;
            let (d, _) = rest.split_once('"')?;
            let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
            let color = [byte(0)?, byte(2)?, byte(4)?];
            let rects: Vec<LogoRect> = d.split('M').skip(1).filter_map(parse_logo_rect).collect();
            Some((color, rects))
        })
        .collect()
}

/// Parses one `x yhwvhh-wz` rectangle segment.
fn parse_logo_rect(segment: &str) -> Option<LogoRect> {
    let (x, rest) = segment.split_once(' ')?;
    let (y, rest) = rest.split_once('h')?;
    let (w, rest) = rest.split_once('v')?;
    let (h, _) = rest.split_once('h')?;
    let parse = |v: &str| v.parse::<u32>().ok();
    Some((parse(x)?, parse(y)?, parse(w)?, parse(h)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logo_svg_renders_template_icon_with_solid_and_highlight_alpha() {
        // The parser only reads the logo's own shape, so a changed logo must still parse whole.
        let paths = logo_paths(LOGO_SVG);
        assert_eq!(paths.len(), LOGO_SVG.matches("<path").count());
        let rects: usize = paths.iter().map(|(_, rects)| rects.len()).sum();
        assert_eq!(rects, LOGO_SVG.matches('M').count());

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
}
