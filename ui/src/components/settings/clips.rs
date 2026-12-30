//! Whether listeners can hear 30 seconds of the songs that the catalog finds.

use dioxus::prelude::*;
use shared::clips::{ClipRegion, ClipSettings};
use soulbeet_i18n::use_i18n;

use super::folder_manager::{DETAIL, TITLE};
use super::panel::{LoadError, Loading, SettingList, SettingRow};
use crate::auth::use_auth;
use crate::{failure_reason, friendly_error, SelectOption, StudioSelect, Toggle};

#[component]
pub(super) fn ClipSwitch() -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut settings = use_signal(|| None::<Result<ClipSettings, ServerFnError>>);
    let mut is_busy = use_signal(|| false);
    let mut refused = use_signal(|| None::<String>);

    let load = use_callback(move |()| {
        spawn(async move {
            settings.set(Some(auth.call(api::get_clip_settings()).await));
        });
    });
    use_effect(move || load.call(()));
    let change = use_callback(move |wanted: ClipSettings| {
        if is_busy.replace(true) {
            return;
        }
        refused.set(None);
        spawn(async move {
            match auth.call(api::change_clip_settings(wanted)).await {
                Ok(new) => settings.set(Some(Ok(new))),
                Err(e) => refused.set(Some(failure_reason(&e, t))),
            }
            is_busy.set(false);
        });
    });

    rsx! {
        match &*settings.read() {
            None => rsx! {
                SettingList { SettingRow { Loading {} } }
            },
            Some(Err(e)) => rsx! {
                SettingList {
                    SettingRow { stack: true,
                        LoadError { message: friendly_error(e), on_retry: move |_| load.call(()) }
                    }
                }
            },
            Some(Ok(settings)) => rsx! {
                ClipView {
                    settings: settings.clone(),
                    is_busy: is_busy(),
                    refused: refused(),
                    on_change: change,
                }
            },
        }
    }
}

#[component]
fn ClipView(
    settings: ClipSettings,
    is_busy: bool,
    /// Why the last change was not kept.
    refused: Option<String>,
    on_change: EventHandler<ClipSettings>,
) -> Element {
    let t = use_i18n();
    let ClipSettings { enabled, region } = settings;
    let of_device = SelectOption::new("", t.settings_clips_region_device());
    let countries = ClipRegion::all().map(|of| SelectOption::new(of.code(), of.name()));
    let options: Vec<_> = std::iter::once(of_device).chain(countries).collect();
    rsx! {
        SettingList { allow_popover: true,
            div { class: "flex items-center justify-between gap-4 px-4 sm:px-5 py-4",
                div { class: "min-w-0 space-y-1",
                    p { class: TITLE, "{t.settings_clips_title()}" }
                    p { class: DETAIL, "{t.settings_clips_detail()}" }
                    div { aria_live: "polite",
                        if let Some(why) = refused {
                            p { class: "text-[13px] leading-normal text-beet-crimson-text", "{why}" }
                        }
                    }
                }
                Toggle {
                    on: enabled,
                    on_class: "bg-beet-leaf-solid",
                    aria_label: t.settings_clips_title(),
                    held: is_busy,
                    onclick: move |_| on_change.call(ClipSettings { enabled: !enabled, region }),
                }
            }
            if enabled {
                SettingRow {
                    div { class: "min-w-0 space-y-1",
                        p { class: TITLE, "{t.settings_clips_region()}" }
                        p { class: DETAIL, "{t.settings_clips_region_detail()}" }
                    }
                    StudioSelect {
                        value: region.map_or("", ClipRegion::code),
                        options,
                        aria_label: t.settings_clips_region(),
                        disabled: is_busy,
                        align_right: true,
                        wrap_label: true,
                        class: "w-full sm:w-64 shrink-0",
                        on_change: move |code: String| {
                            on_change.call(ClipSettings { enabled, region: ClipRegion::parse(&code) });
                        },
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(settings: ClipSettings) -> String {
        let mut dom = VirtualDom::new_with_props(
            |settings: ClipSettings| {
                rsx! {
                    ClipView { settings, is_busy: false, refused: None, on_change: |_| {} }
                }
            },
            settings,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn it_says_what_goes_to_apple_whether_it_is_on_or_off() {
        for enabled in [true, false] {
            let html = render(ClipSettings {
                enabled,
                region: None,
            });
            let checked = format!("aria-checked=\"{enabled}\"");
            assert!(html.contains(&checked), "{html}");
            for said in [
                "Apple",
                "artist, title and barcode",
                "words typed",
                "address",
            ] {
                assert!(html.contains(said), "{said}: {html}");
            }
            assert_eq!(html.contains("Country"), enabled, "{html}");
        }
    }

    #[test]
    fn the_country_is_that_of_each_device_until_one_is_chosen() {
        let on = |region| ClipSettings {
            enabled: true,
            region,
        };
        assert!(render(on(None)).contains("Same as each device"));
        let html = render(on(ClipRegion::parse("JP")));
        assert!(html.contains("日本"), "{html}");
        assert!(!html.contains("Same as each device"), "{html}");
    }
}
