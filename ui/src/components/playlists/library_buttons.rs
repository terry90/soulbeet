use dioxus::prelude::*;
use soulbeet_i18n::{use_i18n, Locale};

use crate::{IconListPlus, IconPlus};

const PILL: &str = "relative shrink-0 inline-flex items-center justify-center gap-[6px] h-[36px] px-[16px] rounded-full border text-[13px] leading-[18px] font-semibold whitespace-nowrap cursor-pointer transition-[color,background-color,border-color,filter] after:absolute after:inset-x-0 after:-inset-y-[5px] disabled:opacity-40 disabled:cursor-not-allowed";

/// New Playlist and Import Playlist, always side by side.
#[component]
pub fn PlaylistLibraryButtons(
    on_new: EventHandler,
    on_import: EventHandler,
    /// Why neither works now.
    #[props(default)]
    disabled: Option<&'static str>,
) -> Element {
    let t = use_i18n();
    let new = t.playlists_new_title();
    // Only the English words fit beside each other on the narrowest phones.
    let (fold, words) = match t.0 {
        Locale::En => ("", ""),
        _ => (
            "max-[373px]:w-[36px] max-[373px]:px-0 max-[373px]:after:-inset-x-[5px]",
            "max-[373px]:sr-only",
        ),
    };
    rsx! {
        div { class: "flex items-center gap-[8px]",
            button {
                r#type: "button",
                disabled: disabled.is_some(),
                title: disabled.unwrap_or(new),
                class: "{PILL} {fold} border-transparent bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105",
                onclick: move |_| on_new.call(()),
                IconPlus { size: 16 }
                span { class: "{words}", "{new}" }
            }
            button {
                r#type: "button",
                disabled: disabled.is_some(),
                title: disabled,
                class: "{PILL} border-beet-accent-solid/45 bg-beet-accent-surface text-beet-accent-text hover:bg-beet-accent-solid hover:text-beet-text-primary",
                onclick: move |_| on_import.call(()),
                IconListPlus { size: 16 }
                "{t.playlists_import_title()}"
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::simple::opening_tag;

    fn buttons(locale: Locale, disabled: Option<&'static str>) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(locale, disabled): (Locale, Option<&'static str>)| {
                use_context_provider(|| Signal::new(locale));
                rsx! {
                    PlaylistLibraryButtons { on_new: |_| {}, on_import: |_| {}, disabled }
                }
            },
            (locale, disabled),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_plus_without_words_keeps_its_name_and_a_tooltip() {
        for locale in [Locale::De, Locale::Fr, Locale::Es, Locale::Ru] {
            let html = buttons(locale, None);
            let name = soulbeet_i18n::Translator(locale).playlists_new_title();
            assert!(
                html.contains(&format!("max-[373px]:sr-only\">{name}</span>")),
                "{html}"
            );
            let button = opening_tag(&html, "max-[373px]:w-[36px]");
            assert!(button.contains(&format!("title=\"{name}\"")), "{button}");
        }
        assert!(!buttons(Locale::En, None).contains("sr-only"));
    }

    #[test]
    fn both_say_why_they_do_not_work() {
        let html = buttons(Locale::En, Some("Connect a server"));
        assert_eq!(html.matches("title=\"Connect a server\"").count(), 2);
        assert_eq!(html.matches("disabled=true").count(), 2);
    }
}
