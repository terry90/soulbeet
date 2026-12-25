//! The switches of the download backends an admin turns on, under Settings > Connections.

use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use shared::backends::{BackendMeta, BackendSwitch, Switch};
use shared::system::DownloaderHealth;
use soulbeet_i18n::Translator;

use super::connection_status_row::StatusLine;
use super::direct_connect::DirectConnectSettings;
use super::panel::{
    BadgeTone, LoadError, SettingBadge, SettingList, SettingRow, SettingsSection,
    FORM_SECONDARY_BUTTON_CLASS, PRIMARY_BUTTON_CLASS,
};
use super::toggle::save_switch;
use crate::components::error_display::friendly_failure_message;
use crate::{friendly_error, use_auth, use_i18n, use_system_health, IconChevronDown, Toggle};

fn backend_about(meta: &BackendMeta, t: Translator) -> Vec<&'static str> {
    let matches_canonical =
        shared::backends::meta(meta.id).is_some_and(|canonical| canonical.about == meta.about);
    if !matches_canonical {
        return meta.about.to_vec();
    }
    match meta.id {
        "archive" => vec![
            t.settings_backends_archive_about_1(),
            t.settings_backends_archive_about_2(),
            t.settings_backends_archive_about_3(),
        ],
        "ytdlp" => vec![
            t.settings_backends_ytdlp_about_1(),
            t.settings_backends_ytdlp_about_2(),
            t.settings_backends_ytdlp_about_3(),
        ],
        "gdstudio" => vec![
            t.settings_backends_gdstudio_about_1(),
            t.settings_backends_gdstudio_about_2(),
            t.settings_backends_gdstudio_about_3(),
            t.settings_backends_gdstudio_about_4(),
        ],
        shared::airdcpp::BACKEND_ID => vec![
            t.settings_backends_airdcpp_about_1(),
            t.settings_backends_airdcpp_about_2(),
            t.settings_backends_airdcpp_about_3(),
        ],
        _ => meta.about.to_vec(),
    }
}

fn backend_link_label(meta: &BackendMeta, fallback: &'static str, t: Translator) -> &'static str {
    let matches_canonical = shared::backends::meta(meta.id)
        .and_then(|canonical| canonical.link)
        .is_some_and(|(label, _)| label == fallback);
    if !matches_canonical {
        return fallback;
    }
    match meta.id {
        "archive" => t.settings_backends_archive_link(),
        "ytdlp" => t.settings_backends_ytdlp_link(),
        "gdstudio" => t.settings_backends_gdstudio_link(),
        shared::airdcpp::BACKEND_ID => t.settings_backends_airdcpp_link(),
        _ => fallback,
    }
}

#[allow(dead_code)]
pub fn backend_blocked_message(meta: &BackendMeta, t: Translator) -> String {
    if meta.id == "slskd" {
        t.settings_backends_blocked_slskd().to_string()
    } else {
        t.settings_backends_blocked_generic(meta.service)
    }
}

/// Saves the switch of the backend with an id. Resolves to what the server stored.
type SwitchSaver =
    Callback<(String, bool), Pin<Box<dyn Future<Output = Result<BackendSwitch, ServerFnError>>>>>;

/// One row per backend an admin can turn on; nothing when this build has none.
#[component]
pub fn BackendSwitches(#[props(default)] direct_only: bool) -> Element {
    let switchable: Vec<&'static BackendMeta> = (shared::backends::ALL.iter())
        .filter(|m| {
            m.switch == Switch::AdminToggle
                && (!direct_only || m.id == shared::backends::AIRDCPP.id)
        })
        .collect();
    // Fixed for the build, so the hooks below run on every render or on none.
    if switchable.is_empty() {
        return rsx! {};
    }
    let auth = use_auth();
    let health = use_system_health();
    let t = use_i18n();
    let mut stored =
        use_resource(move || async move { auth.call(api::get_backend_switches()).await });
    let save: SwitchSaver = use_callback(move |(id, enabled): (String, bool)| {
        Box::pin(auth.call(api::set_backend_enabled(id, enabled)))
            as Pin<Box<dyn Future<Output = Result<BackendSwitch, ServerFnError>>>>
    });

    let switches = match &*stored.read() {
        None => return rsx! {},
        Some(Err(e)) => {
            return rsx! {
                div { class: "mt-6",
                    LoadError { message: friendly_error(e), on_retry: move |_| stored.restart() }
                }
            };
        }
        Some(Ok(switches)) => switches.clone(),
    };
    rsx! {
        SettingsSection {
            title: t.settings_backends_title(),
            subtitle: Some(t.settings_backends_subtitle().to_string()),
            SettingList {
                for meta in switchable {
                    BackendSwitchRow {
                        key: "{meta.id}",
                        meta,
                        enabled: switches.iter().any(|s| s.id == meta.id && s.enabled),
                        health: health.downloader(meta.id),
                        save,
                    }
                }
            }
        }
    }
}

/// A backend's name, its switch, what it is, and while on, whether it can take work. Turning it
/// on asks first.
#[component]
fn BackendSwitchRow(
    meta: &'static BackendMeta,
    enabled: bool,
    health: Option<DownloaderHealth>,
    save: SwitchSaver,
) -> Element {
    let t = use_i18n();
    let on = use_signal(|| enabled);
    let error = use_signal(String::new);
    let mut confirming = use_signal(|| false);
    let mut saving = use_signal(|| false);
    let id = meta.id;
    let store = move |value: bool| save.call((id.to_string(), value));
    let about_lines = backend_about(meta, t);
    let summary_line = about_lines.first().copied().unwrap_or("");
    let extra_lines: Vec<&'static str> = if about_lines.len() > 1 {
        about_lines[1..].to_vec()
    } else {
        Vec::new()
    };
    let link = meta
        .link
        .map(|(text, url)| (backend_link_label(meta, text, t), url));

    rsx! {
        SettingRow { stack: true,
            div { role: "group", aria_label: "{meta.name}", class: "space-y-1 [overflow-wrap:anywhere]",
                div { class: "flex items-start sm:items-center justify-between gap-4",
                div { class: "min-w-0 flex-1 space-y-1",
                    div { class: "flex items-center gap-2 flex-wrap",
                        h3 { class: "text-[14px] font-medium text-beet-text-primary leading-snug", "{meta.name}" }
                        if meta.delivery == shared::backends::Delivery::LossyOnly {
                            SettingBadge { label: t.settings_backends_tag_lossy(), tone: BadgeTone::Gold }
                        }
                        if on() {
                            {status_line(health.as_ref(), t)}
                        }
                    }
                    if !summary_line.is_empty() {
                        p { id: "source-summary-{id}", class: "text-[12.5px] text-beet-text-secondary leading-[1.45] max-w-[60ch]", "{summary_line}" }
                    }
                }
                Toggle {
                    on: on(),
                    on_class: "bg-beet-leaf-solid",
                    aria_label: t.settings_backends_enable_aria(meta.name),
                    aria_describedby: (!summary_line.is_empty()).then(|| format!("source-summary-{id}")),
                    disabled: saving(),
                    onclick: move |_| {
                        if *saving.peek() {
                            return;
                        }
                        if on() {
                            confirming.set(false);
                            saving.set(true);
                            spawn(async move {
                                let _ = save_switch(on, error, store).await;
                                saving.set(false);
                            });
                        } else {
                            confirming.set(true);
                        }
                    },
                }
            }

            if !extra_lines.is_empty() || link.is_some() {
                if confirming() {
                    div { class: "space-y-2 rounded-[8px] bg-beet-surface border border-beet-border-subtle p-3.5",
                        for line in extra_lines {
                            p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]", "{line}" }
                        }
                        if let Some((text, url)) = link {
                            a {
                                class: "inline-block text-[12.5px] font-medium text-beet-leaf-text hover:text-beet-text-primary underline decoration-dotted underline-offset-4 transition-colors",
                                href: "{url}",
                                target: "_blank",
                                rel: "noopener noreferrer",
                                "{text}"
                            }
                        }
                    }
                } else {
                    details { class: "group text-[12.5px] text-beet-text-secondary",
                        summary { class: "min-h-[44px] cursor-pointer select-none hover:text-beet-text-primary transition-colors list-none [&::-webkit-details-marker]:hidden inline-flex items-center gap-1.5 font-medium",
                            IconChevronDown { size: 14, class: "group-open:rotate-180" }
                            "{t.settings_backends_notes_summary()}"
                        }
                        div { class: "mt-2 space-y-1.5 pl-0.5 text-beet-text-secondary",
                            for line in extra_lines {
                                p { class: "leading-[1.45]", "{line}" }
                            }
                            if let Some((text, url)) = link {
                                a {
                                    class: "inline-block font-medium text-beet-leaf-text hover:text-beet-text-primary underline decoration-dotted underline-offset-4 transition-colors",
                                    href: "{url}",
                                    target: "_blank",
                                    rel: "noopener noreferrer",
                                    "{text}"
                                }
                            }
                        }
                    }
                }
            }

            if confirming() {
                div { class: "flex flex-wrap items-center gap-2.5 pt-1",
                    button {
                        r#type: "button",
                        disabled: saving(),
                        class: PRIMARY_BUTTON_CLASS,
                        onclick: move |_| {
                            if *saving.peek() {
                                return;
                            }
                            confirming.set(false);
                            saving.set(true);
                            spawn(async move {
                                let _ = save_switch(on, error, store).await;
                                saving.set(false);
                            });
                        },
                        "{t.settings_backends_turn_on_btn(meta.name)}"
                    }
                    button {
                        r#type: "button",
                        disabled: saving(),
                        class: FORM_SECONDARY_BUTTON_CLASS,
                        onclick: move |_| confirming.set(false),
                        "{t.settings_cancel()}"
                    }
                }
            }
            if !error().is_empty() {
                p { class: "text-[12.5px] text-beet-crimson-text", "{error}" }
            }
            if let Some(form) = extra_settings(id) {
                {form}
            }
            }
        }
    }
}

/// A backend's own settings form, under its switch. Each backend that has one adds its arm.
fn extra_settings(id: &str) -> Option<Element> {
    match id {
        shared::airdcpp::BACKEND_ID => Some(rsx! { DirectConnectSettings {} }),
        _ => None,
    }
}

/// Whether the backend can take work: what the last health check said, or that it is checked.
fn status_line(health: Option<&DownloaderHealth>, t: Translator) -> Element {
    let (dot, summary) = match health {
        None => (
            "bg-beet-text-tertiary animate-pulse",
            t.settings_status_checking_dots().to_string(),
        ),
        Some(h) if h.online => ("bg-beet-leaf-solid", t.settings_status_online().to_string()),
        Some(h) => (
            "bg-beet-crimson-text",
            h.failure.as_ref().map_or_else(
                || t.settings_status_offline().to_string(),
                |f| friendly_failure_message(f, t),
            ),
        ),
    };
    rsx! {
        StatusLine { dot_class: dot, summary }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    static ARCHIVE: BackendMeta = BackendMeta {
        id: "archive",
        name: "Internet Archive",
        service: "archive.org",
        switch: Switch::AdminToggle,
        about: &["Free and public domain recordings, many of them live."],
        link: Some((
            "What the archive holds",
            "https://archive.org/details/audio",
        )),
        ..shared::backends::SLSKD
    };

    /// A row starting `enabled`, whose saves answer `fails` or what was asked, recorded in
    /// `asked`.
    fn row(enabled: bool, fails: bool, asked: Rc<RefCell<Vec<bool>>>) -> VirtualDom {
        VirtualDom::new_with_props(
            move |(enabled, fails, asked): (bool, bool, Rc<RefCell<Vec<bool>>>)| {
                let save: SwitchSaver = use_callback(move |(id, value): (String, bool)| {
                    assert_eq!(id, "archive");
                    asked.borrow_mut().push(value);
                    Box::pin(async move {
                        if fails {
                            Err(ServerFnError::ServerError {
                                message: "Only an admin can do this".into(),
                                code: api::FORBIDDEN_CODE,
                                details: None,
                            })
                        } else {
                            Ok(BackendSwitch {
                                id: "archive".into(),
                                enabled: value,
                            })
                        }
                    })
                        as Pin<Box<dyn Future<Output = Result<BackendSwitch, ServerFnError>>>>
                });
                let health = Some(DownloaderHealth {
                    id: "archive".into(),
                    name: "Internet Archive".into(),
                    online: true,
                    failure: None,
                });
                rsx! { BackendSwitchRow { meta: &ARCHIVE, enabled, health, save } }
            },
            (enabled, fails, asked),
        )
    }

    /// Clicks the switch, then returns the buttons the click showed.
    fn click_switch(dom: &mut VirtualDom) -> Vec<dioxus::core::ElementId> {
        let switch = crate::listeners(dom, "click");
        assert_eq!(switch.len(), 1, "only the switch listens before a click");
        crate::click_and_find(dom, switch[0], "click")
    }

    #[test]
    fn source_summaries_do_not_claim_enabled_sources_are_off() {
        let t = crate::components::error_display::current_translator();
        for meta in shared::backends::ALL
            .iter()
            .filter(|m| m.switch == Switch::AdminToggle)
        {
            let lines = backend_about(meta, t);
            assert!(!lines[0].starts_with("Off until"), "{}", meta.name);
            assert!(lines.len() > 1, "retain notes for {}", meta.name);
        }
    }

    #[test]
    fn a_row_shows_the_backend_and_what_it_is() {
        let mut dom = row(false, false, Rc::default());
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        for text in [
            ">Internet Archive</h3>",
            ">Free and public domain recordings, many of them live.</p>",
            "href=\"https://archive.org/details/audio\"",
            ">What the archive holds</a>",
        ] {
            assert!(html.contains(text), "{text} in {html}");
        }
        assert!(!html.contains("Online"), "no status while off: {html}");
        assert!(extra_settings("archive").is_none());
        assert!(!html.contains("<form"), "no form of its own: {html}");
    }

    #[test]
    fn turning_on_asks_first_and_saves_only_on_yes() {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let mut dom = row(false, false, asked.clone());
        let buttons = click_switch(&mut dom);
        let html = dioxus_ssr::render(&dom);
        assert!(
            html.contains(">Turn on Internet Archive</button>"),
            "{html}"
        );
        assert!(asked.borrow().is_empty(), "nothing saved before the yes");
        // The yes, then the cancel button, after the switch.
        assert_eq!(buttons.len(), 2, "{html}");
        crate::click(&mut dom, buttons[0]);
        let html = dioxus_ssr::render(&dom);
        assert_eq!(*asked.borrow(), vec![true]);
        assert!(html.contains("bg-beet-leaf-solid"), "{html}");
        assert!(!html.contains("Turn on Internet Archive"), "{html}");
        assert!(html.contains(">Online</span>"), "{html}");
    }

    #[test]
    fn a_cancelled_turn_on_saves_nothing() {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let mut dom = row(false, false, asked.clone());
        let buttons = click_switch(&mut dom);
        crate::click(&mut dom, buttons[1]);
        let html = dioxus_ssr::render(&dom);
        assert!(asked.borrow().is_empty());
        assert!(!html.contains("Turn on Internet Archive"), "{html}");
        assert!(html.contains("bg-beet-surface-highest"), "{html}");
    }

    #[test]
    fn turning_off_asks_nothing_and_a_refusal_puts_the_switch_back() {
        let asked = Rc::new(RefCell::new(Vec::new()));
        let mut dom = row(true, true, asked.clone());
        let shown = click_switch(&mut dom);
        assert!(shown.is_empty(), "no question before turning off");
        let html = dioxus_ssr::render(&dom);
        assert_eq!(*asked.borrow(), vec![false]);
        assert!(html.contains("bg-beet-leaf-solid"), "{html}");
        assert!(html.contains("Only an admin can do this"), "{html}");
    }
}
