//! The keys that open the command palette, as they stand on the listener's keyboard.

use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Translator};

use crate::IconCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PaletteKey {
    Control,
    Command,
    /// Neither can be promised, so the palette is named instead.
    Unknown,
}

impl PaletteKey {
    fn of(system: &str) -> Self {
        let system = system.to_lowercase();
        let is = |names: &[&str]| names.iter().any(|name| system.contains(name));
        // An iPad calls itself a Mac, and Darwin has "win" in it.
        if is(&["mac", "iphone", "ipad", "darwin"]) {
            Self::Command
        } else if is(&["win", "linux", "x11", "cros", "bsd"]) {
            Self::Control
        } else {
            Self::Unknown
        }
    }

    /// The keys one by one, none if they are not known.
    pub(super) fn keys(self, t: Translator) -> Vec<&'static str> {
        match self {
            Self::Control => vec![t.shortcuts_key_control(), "K"],
            Self::Command => vec!["⌘", "K"],
            Self::Unknown => Vec::new(),
        }
    }

    fn written(self, t: Translator) -> Option<String> {
        match self {
            Self::Control => Some(self.keys(t).join("+")),
            Self::Command => Some(self.keys(t).concat()),
            Self::Unknown => None,
        }
    }

    pub(super) fn tooltip(self, t: Translator) -> String {
        self.written(t).map_or_else(
            || t.nav_command_palette().to_string(),
            |keys| t.nav_command_palette_shortcut(keys),
        )
    }

    pub(super) fn idle_hint(self, t: Translator) -> String {
        self.written(t).map_or_else(
            || t.player_desktop_idle_hint_palette().to_string(),
            |keys| t.player_desktop_idle_hint(keys),
        )
    }
}

#[cfg(target_arch = "wasm32")]
fn system() -> String {
    web_sys::window()
        .map(|window| window.navigator())
        .map(|navigator| {
            [navigator.platform(), navigator.user_agent()]
                .map(Result::unwrap_or_default)
                .join(" ")
        })
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn system() -> String {
    std::env::consts::OS.to_string()
}

/// None on a page that the server has drawn, until it runs in the browser of the listener.
pub(super) fn use_palette_key() -> Option<PaletteKey> {
    let mut key = use_signal(|| None);
    use_effect(move || key.set(Some(PaletteKey::of(&system()))));
    key()
}

/// The keys as they stand in a search field.
#[component]
pub(super) fn PaletteKeys() -> Element {
    let t = use_i18n();
    let key = use_palette_key();
    rsx! {
        span {
            class: "inline-flex items-center gap-1 whitespace-nowrap tabular-nums-mono text-[10px]",
            class: if key.is_none() { "invisible" },
            match key.unwrap_or(PaletteKey::Control) {
                PaletteKey::Control => rsx! { "{t.shortcuts_key_control()} K" },
                PaletteKey::Command => rsx! {
                    IconCommand { size: 10 }
                    "K"
                },
                PaletteKey::Unknown => rsx! { "{t.nav_command_palette()}" },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Locale;

    #[test]
    fn the_keys_follow_the_system() {
        for (system, key) in [
            ("macos", PaletteKey::Command),
            ("MacIntel Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)", PaletteKey::Command),
            ("iPhone Mozilla/5.0 (iPhone; CPU iPhone OS 19_0 like Mac OS X)", PaletteKey::Command),
            ("windows", PaletteKey::Control),
            ("Win32 Mozilla/5.0 (Windows NT 10.0; Win64; x64)", PaletteKey::Control),
            ("linux", PaletteKey::Control),
            ("Linux armv81 Mozilla/5.0 (Linux; Android 16)", PaletteKey::Control),
            ("", PaletteKey::Unknown),
            ("PlayStation 5", PaletteKey::Unknown),
        ] {
            assert_eq!(PaletteKey::of(system), key, "{system}");
        }
    }

    #[test]
    fn tooltip_and_hint_name_the_palette_when_the_keys_are_not_known() {
        let t = Translator(Locale::En);
        assert_eq!(PaletteKey::Control.tooltip(t), "Command Palette (Ctrl+K)");
        assert_eq!(PaletteKey::Command.tooltip(t), "Command Palette (⌘K)");
        assert_eq!(PaletteKey::Unknown.tooltip(t), "Command Palette");
        assert!(PaletteKey::Command.idle_hint(t).ends_with("⌘K"));
        assert!(PaletteKey::Unknown.idle_hint(t).ends_with("Command Palette"));
        let german = Translator(Locale::De);
        assert_eq!(PaletteKey::Control.tooltip(german), "Befehlspalette (Strg+K)");
    }

    #[test]
    fn the_server_promises_no_key() {
        let mut dom = VirtualDom::new(PaletteKeys);
        dom.rebuild_in_place();
        assert!(dioxus_ssr::render(&dom).contains("invisible"));
    }
}
