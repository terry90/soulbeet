use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Locale, Translator};

use crate::IconWifiOff;

/// Formats the optional cached telemetry suffix for [`OfflineTogglePill`].
pub fn format_offline_telemetry(
    cached_tracks: Option<u32>,
    cache_size_label: Option<&str>,
    compact: bool,
) -> Option<String> {
    format_offline_telemetry_localized(
        cached_tracks,
        cache_size_label,
        compact,
        Translator(Locale::En),
    )
}

/// Locale-aware variant of [`format_offline_telemetry`].
pub fn format_offline_telemetry_localized(
    cached_tracks: Option<u32>,
    cache_size_label: Option<&str>,
    compact: bool,
    t: Translator,
) -> Option<String> {
    if compact {
        return None;
    }
    let clean_size = cache_size_label.map(str::trim).filter(|s| !s.is_empty());
    match (cached_tracks, clean_size) {
        (Some(count), Some(size)) => Some(format!("{count} · {size}")),
        (Some(count), None) => Some(t.modal_offline_cached_count(count)),
        (None, Some(size)) => Some(size.to_string()),
        (None, None) => None,
    }
}

/// Compact global connectivity toggle pill for Desktop's Online / Offline Only mode.
///
/// Clearly states the active mode so users never confuse "Online" with "Offline":
/// - Online (`offline_only == false`): green indicator dot + `"Online"`.
/// - Offline Only (`offline_only == true`): amber/gold `IconWifiOff` + `"Offline Only"`.
#[component]
pub fn OfflineTogglePill(
    offline_only: bool,
    on_toggle: EventHandler<bool>,
    #[props(default)] cached_tracks: Option<u32>,
    #[props(default)] cache_size_label: Option<String>,
    #[props(default)] compact: bool,
    #[props(default)] height_class: Option<String>,
    #[props(default)] class: String,
) -> Element {
    let t = use_i18n();
    let surface_class = if offline_only {
        "bg-beet-gold-surface border-beet-gold/45 text-beet-gold hover:brightness-110"
    } else {
        "bg-beet-surface border-beet-border-default text-beet-text-primary hover:bg-beet-surface-high"
    };

    let height_cls = height_class.as_deref().unwrap_or("min-h-[36px] h-[36px]");
    let telemetry =
        format_offline_telemetry_localized(cached_tracks, cache_size_label.as_deref(), compact, t);

    let tooltip = if offline_only {
        t.modal_offline_active_aria()
    } else {
        t.modal_offline_online_aria()
    };

    rsx! {
        button {
            r#type: "button",
            role: "switch",
            aria_checked: if offline_only { "true" } else { "false" },
            aria_label: "{tooltip}",
            title: "{tooltip}",
            class: "inline-flex items-center gap-2 rounded-full border px-3 {height_cls} text-[13px] font-medium transition-[color,background-color,border-color] duration-150 cursor-pointer shrink-0 {surface_class} {class}",
            onclick: move |_| on_toggle.call(!offline_only),
            if offline_only {
                IconWifiOff { size: 15 }
                span { "{t.modal_offline_only()}" }
            } else {
                span { class: "w-2 h-2 rounded-full shrink-0 bg-beet-leaf-glow", aria_hidden: "true" }
                span { "{t.modal_online()}" }
            }
            if let Some(meta) = telemetry {
                span { class: "tabular-nums-mono text-[11px] font-semibold tracking-wider opacity-80 pl-1 border-l border-current/20",
                    "{meta}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_whitespace_only_cache_size_label() {
        assert_eq!(
            format_offline_telemetry(Some(42), Some("   "), false),
            Some("42 cached".to_string())
        );
        assert_eq!(
            format_offline_telemetry(Some(42), Some(" 4.2 GB "), false),
            Some("42 · 4.2 GB".to_string())
        );
        assert_eq!(format_offline_telemetry(None, Some("   "), false), None);
        assert_eq!(
            format_offline_telemetry(Some(42), Some("4.2 GB"), true),
            None
        );
    }

    #[test]
    fn renders_clear_online_and_offline_only_states() {
        let mut online_dom = VirtualDom::new(|| {
            rsx! {
                OfflineTogglePill {
                    offline_only: false,
                    on_toggle: |_| {},
                }
            }
        });
        online_dom.rebuild_in_place();
        let online_html = dioxus_ssr::render(&online_dom);
        assert!(online_html.contains(">Online</span>"), "{online_html}");
        assert!(online_html.contains("bg-beet-leaf-glow"), "{online_html}");
        assert!(!online_html.contains(">Offline</span>"), "{online_html}");
        assert!(!online_html.contains("Offline Only</span>"), "{online_html}");

        let mut offline_dom = VirtualDom::new(|| {
            rsx! {
                OfflineTogglePill {
                    offline_only: true,
                    on_toggle: |_| {},
                }
            }
        });
        offline_dom.rebuild_in_place();
        let offline_html = dioxus_ssr::render(&offline_dom);
        assert!(offline_html.contains(">Offline Only</span>"), "{offline_html}");
        assert!(offline_html.contains("bg-beet-gold-surface"), "{offline_html}");
        assert!(offline_html.contains("text-beet-gold"), "{offline_html}");
        assert!(!offline_html.contains("amber-"), "{offline_html}");
    }
}
