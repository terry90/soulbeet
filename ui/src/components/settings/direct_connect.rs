//! The Direct Connect settings under its switch in Settings > Connections: where the
//! AirDC++ sidecar is and how Soulful signs in to it, and a check of what the sidecar says of
//! itself. The password is never shown, only whether one is stored.

use std::future::Future;
use std::pin::Pin;

use api::{SidecarReport, SidecarSettings, SidecarSettingsUpdate};
use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use super::panel::{
    LoadError, Messages, SecretInput, FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS,
    PRIMARY_BUTTON_CLASS,
};
use crate::{friendly_error, submitted_text, use_auth, use_i18n, ChangingWords, TextInput};

const URL: &str = "airdcpp_url";
const USERNAME: &str = "airdcpp_username";
const PASSWORD: &str = "airdcpp_password";

type Saver = Callback<
    SidecarSettingsUpdate,
    Pin<Box<dyn Future<Output = Result<SidecarSettings, ServerFnError>>>>,
>;
type Checker = Callback<(), Pin<Box<dyn Future<Output = Result<SidecarReport, ServerFnError>>>>>;

/// The settings form, once the stored settings are read.
#[component]
pub(super) fn DirectConnectSettings() -> Element {
    let auth = use_auth();
    let mut stored =
        use_resource(move || async move { auth.call(api::get_airdcpp_settings()).await });
    let save: Saver = use_callback(move |update: SidecarSettingsUpdate| {
        Box::pin(auth.call(api::update_airdcpp_settings(update)))
            as Pin<Box<dyn Future<Output = Result<SidecarSettings, ServerFnError>>>>
    });
    let check: Checker = use_callback(move |()| {
        Box::pin(auth.call(api::check_airdcpp()))
            as Pin<Box<dyn Future<Output = Result<SidecarReport, ServerFnError>>>>
    });
    let settings = match &*stored.read() {
        None => return rsx! {},
        Some(Err(e)) => {
            return rsx! {
                LoadError { message: friendly_error(e), on_retry: move |_| stored.restart() }
            };
        }
        Some(Ok(settings)) => settings.clone(),
    };
    rsx! {
        DirectConnectForm { stored: settings, save, check }
    }
}

#[component]
fn DirectConnectForm(stored: SidecarSettings, save: Saver, check: Checker) -> Element {
    let t = use_i18n();
    let mut shown = use_signal(|| stored.clone());
    let mut error = use_signal(String::new);
    let mut success = use_signal(String::new);
    let mut report = use_signal(|| None::<SidecarReport>);
    let mut saving = use_signal(|| false);
    let mut checking = use_signal(|| false);
    // Counts saves: each one mounts the form again, its password field empty.
    let mut saves = use_signal(|| 0u32);

    // Read from the form, which holds what a password manager filled in without an input event.
    let submit = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving.peek() {
            return;
        }
        saving.set(true);
        let password = submitted_text(&e, PASSWORD);
        let update = SidecarSettingsUpdate {
            url: submitted_text(&e, URL).trim().to_string(),
            username: submitted_text(&e, USERNAME).trim().to_string(),
            password: (!password.is_empty()).then_some(password),
        };
        error.set(String::new());
        success.set(String::new());
        spawn(async move {
            match save.call(update).await {
                Ok(settings) => {
                    shown.set(settings);
                    saves += 1;
                    success.set(t.settings_dc_saved().to_string());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };
    let run_check = move |_| {
        if *checking.peek() {
            return;
        }
        error.set(String::new());
        checking.set(true);
        spawn(async move {
            match check.call(()).await {
                Ok(found) => report.set(Some(found)),
                Err(e) => {
                    report.set(None);
                    error.set(friendly_error(&e));
                }
            }
            checking.set(false);
        });
    };
    let settings = shown();

    rsx! {
        div { class: "mt-3 pl-4 border-l border-beet-border-subtle space-y-3",
            h4 { class: "text-[15px] font-semibold text-beet-text-primary", "{t.settings_dc_title()}" }
            Messages { error: error(), success: success() }
            for count in [saves()] {
                // A post, so a submit the app fails to catch never puts the password in the
                // address.
                form { key: "{count}", method: "post", class: "space-y-3", onsubmit: submit,
                    div {
                        label { r#for: "airdcpp-url", class: LABEL_CLASS, "{t.settings_dc_url_label()}" }
                        TextInput {
                            id: "airdcpp-url",
                            name: URL,
                            value: settings.url.clone(),
                            placeholder: "http://airdcpp:5600",
                            aria_label: t.settings_dc_url_label(),
                            no_autocorrect: true,
                            class: "min-h-[44px] bg-beet-sunken text-[13px] tabular-nums-mono focus:bg-beet-surface",
                        }
                    }
                    div {
                        label { r#for: "airdcpp-username", class: LABEL_CLASS, "{t.settings_dc_username_label()}" }
                        TextInput {
                            id: "airdcpp-username",
                            name: USERNAME,
                            value: settings.username.clone(),
                            placeholder: t.settings_dc_username_placeholder(),
                            aria_label: t.settings_dc_username_label(),
                            no_autocorrect: true,
                            class: "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface",
                        }
                    }
                    div {
                        label { r#for: "airdcpp-password", class: LABEL_CLASS, "{t.settings_dc_password_label()}" }
                        SecretInput {
                            id: "airdcpp-password",
                            name: PASSWORD,
                            placeholder: (!settings.password_set).then(|| t.settings_dc_password_not_set().to_string()),
                            aria_describedby: settings.password_set.then(|| "airdcpp-password-hint".to_string()),
                            aria_label: t.settings_dc_password_label(),
                            autocomplete: "new-password",
                        }
                        if settings.password_set {
                            p { id: "airdcpp-password-hint", class: "mt-1.5 text-[12.5px] leading-[1.45] text-beet-text-secondary",
                                "{t.settings_dc_password_stored()}"
                            }
                        }
                    }
                    div { class: "flex flex-wrap items-center gap-2.5",
                        button {
                            class: PRIMARY_BUTTON_CLASS,
                            r#type: "submit",
                            aria_busy: saving(),
                            aria_disabled: saving(),
                            ChangingWords {
                                words: vec![t.settings_dc_save_btn().into()],
                                working: t.settings_common_saving(),
                                showing: if saving() { t.settings_common_saving() } else { t.settings_dc_save_btn() },
                            }
                        }
                        button {
                            class: FORM_SECONDARY_BUTTON_CLASS,
                            r#type: "button",
                            aria_busy: checking(),
                            aria_disabled: checking(),
                            onclick: run_check,
                            ChangingWords {
                                words: vec![t.settings_dc_check_btn().into()],
                                working: t.settings_status_checking_dots(),
                                showing: if checking() { t.settings_status_checking_dots() } else { t.settings_dc_check_btn() },
                            }
                        }
                    }
                }
            }
            if let Some(found) = report() {
                {check_lines(&found, t)}
            }
        }
    }
}

/// What a check found, one line each.
fn check_lines(report: &SidecarReport, t: Translator) -> Element {
    let unknown = t.settings_dc_unknown();
    let yes_no = |flag: Option<bool>, yes: &str, no: &str| match flag {
        Some(true) => yes.to_string(),
        Some(false) => no.to_string(),
        None => unknown.to_string(),
    };
    let mut lines: Vec<(&str, String)> = Vec::new();
    if let Some(version) = &report.client_version {
        lines.push((t.settings_dc_row_client(), version.clone()));
    }
    lines.push((
        t.settings_dc_row_hubs(),
        t.settings_dc_hubs_connected(report.hubs_connected, report.hubs),
    ));
    lines.push((
        t.settings_dc_row_connections(),
        yes_no(
            report.passive,
            t.settings_dc_conn_passive(),
            t.settings_dc_conn_active(),
        ),
    ));
    lines.push((
        t.settings_dc_row_shared_files(),
        report
            .shared_files
            .map_or_else(|| unknown.to_string(), |n| n.to_string()),
    ));
    lines.push((
        t.settings_dc_row_partial_sharing(),
        yes_no(
            report.partial_sharing,
            t.settings_dc_partial_on(),
            t.settings_dc_partial_off(),
        ),
    ));
    if let Some(folder) = &report.download_directory {
        let same = yes_no(
            report.same_folder,
            t.settings_dc_folder_same(),
            t.settings_dc_folder_different(),
        );
        lines.push((t.settings_dc_row_download_folder(), format!("{folder} ({same})")));
    }
    lines.push((
        t.settings_dc_row_web_user(),
        yes_no(
            report.admin_user,
            t.settings_dc_user_admin(),
            t.settings_dc_user_not_admin(),
        ),
    ));
    rsx! {
        div { class: "space-y-1 pt-1",
            match &report.problem {
                Some(problem) => rsx! {
                    p { class: "text-[13px] leading-[1.4] text-beet-crimson-text", "{problem}" }
                },
                None => rsx! {
                    p { class: "text-[13px] leading-[1.4] text-beet-leaf-text", "{t.settings_dc_check_ok()}" }
                },
            }
            for (label, value) in lines {
                p { class: "text-[12px] tabular-nums-mono text-beet-text-tertiary",
                    span { class: "text-beet-text-secondary", "{label}: " }
                    "{value}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Asked = Rc<RefCell<Vec<SidecarSettingsUpdate>>>;

    fn form(stored: SidecarSettings, asked: Asked, report: SidecarReport) -> VirtualDom {
        VirtualDom::new_with_props(
            move |(stored, asked, report): (SidecarSettings, Asked, SidecarReport)| {
                let save: Saver = use_callback(move |update: SidecarSettingsUpdate| {
                    asked.borrow_mut().push(update.clone());
                    Box::pin(async move {
                        Ok(SidecarSettings {
                            url: update.url,
                            username: update.username,
                            password_set: true,
                        })
                    })
                        as Pin<Box<dyn Future<Output = Result<SidecarSettings, ServerFnError>>>>
                });
                let check: Checker = use_callback(move |()| {
                    let report = report.clone();
                    Box::pin(async move { Ok(report) })
                        as Pin<Box<dyn Future<Output = Result<SidecarReport, ServerFnError>>>>
                });
                rsx! { DirectConnectForm { stored, save, check } }
            },
            (stored, asked, report),
        )
    }

    fn stored() -> SidecarSettings {
        SidecarSettings {
            url: "http://airdcpp:5600".into(),
            username: "soulbeet".into(),
            password_set: true,
        }
    }

    #[test]
    fn the_form_shows_the_address_and_the_user_and_never_a_password() {
        let mut dom = form(stored(), Rc::default(), SidecarReport::default());
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("value=\"http://airdcpp:5600\""), "{html}");
        assert!(html.contains("value=\"soulbeet\""), "{html}");
        for id in ["airdcpp-url", "airdcpp-username", "airdcpp-password"] {
            assert!(html.contains(&format!("for=\"{id}\"")), "{id} in {html}");
            assert!(html.contains(&format!("id=\"{id}\"")), "{id} in {html}");
        }
        let password = crate::opening_tag(&html, "aria-label=\"AirDC++ password\"");
        assert!(password.contains("type=\"password\""), "{password}");
        assert!(!password.contains("value"), "{password}");
        assert!(password.contains("aria-describedby=\"airdcpp-password-hint\""));
        assert!(!password.contains("placeholder="));
        assert!(html.contains(">Stored. Type a new one to change it</p>"));

        let mut dom = form(
            SidecarSettings::default(),
            Rc::default(),
            SidecarReport::default(),
        );
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("placeholder=\"Not set\""), "{html}");
    }

    #[test]
    fn a_save_sends_the_typed_settings_and_no_password_when_none_is_typed() {
        let asked: Asked = Rc::default();
        let mut dom = form(stored(), asked.clone(), SidecarReport::default());
        let submits = crate::listeners(&mut dom, "submit");
        assert_eq!(submits.len(), 1);
        crate::submit_form(
            &mut dom,
            submits[0],
            &[
                (URL, "http://dc.lan:5600"),
                (USERNAME, "sb"),
                (PASSWORD, ""),
            ],
        );
        assert_eq!(
            *asked.borrow(),
            vec![SidecarSettingsUpdate {
                url: "http://dc.lan:5600".into(),
                username: "sb".into(),
                password: None,
            }]
        );
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Direct Connect settings saved"), "{html}");
        assert!(html.contains("value=\"http://dc.lan:5600\""), "{html}");

        let submits = crate::listeners(&mut dom, "submit");
        crate::submit_form(
            &mut dom,
            submits[0],
            &[
                (URL, "http://dc.lan:5600"),
                (USERNAME, "sb"),
                (PASSWORD, "n3w"),
            ],
        );
        assert_eq!(asked.borrow()[1].password.as_deref(), Some("n3w"));
    }

    #[test]
    fn a_check_shows_what_the_sidecar_said() {
        let report = SidecarReport {
            problem: Some("AirDC++ is connected to no hub".into()),
            client_version: Some("AirDC++w 2.14.0 x86_64 (API 1)".into()),
            hubs_connected: 0,
            hubs: 3,
            passive: Some(true),
            shared_files: Some(0),
            partial_sharing: Some(false),
            download_directory: Some("/downloads/".into()),
            same_folder: Some(true),
            admin_user: Some(false),
        };
        let mut dom = form(stored(), Rc::default(), report);
        let clicks = crate::listeners(&mut dom, "click");
        assert_eq!(
            clicks.len(),
            2,
            "password reveal toggle and check button listen to clicks"
        );
        crate::click(&mut dom, clicks[0]);
        let html = dioxus_ssr::render(&dom);
        for text in [
            "AirDC++ is connected to no hub",
            "AirDC++w 2.14.0 x86_64 (API 1)",
            "0 of 3 connected",
            "passive: peers that take no incoming connection either cannot send",
            "/downloads/ (the folder Soulbeet downloads into)",
            "not an admin",
        ] {
            assert!(html.contains(text), "{text} in {html}");
        }
        assert!(!html.contains("Online"), "{html}");
    }

    #[test]
    fn a_save_in_flight_ignores_duplicate_submits_and_keeps_the_button_and_its_size() {
        let asked: Asked = Rc::default();
        let mut dom = VirtualDom::new_with_props(
            move |(stored, asked): (SidecarSettings, Asked)| {
                let save: Saver = use_callback(move |update: SidecarSettingsUpdate| {
                    asked.borrow_mut().push(update);
                    Box::pin(std::future::pending())
                        as Pin<Box<dyn Future<Output = Result<SidecarSettings, ServerFnError>>>>
                });
                let check: Checker = use_callback(move |()| {
                    Box::pin(async { Ok(SidecarReport::default()) })
                        as Pin<Box<dyn Future<Output = Result<SidecarReport, ServerFnError>>>>
                });
                rsx! { DirectConnectForm { stored, save, check } }
            },
            (stored(), asked.clone()),
        );
        let submits = crate::listeners(&mut dom, "submit");
        assert_eq!(submits.len(), 1);
        crate::submit_form(
            &mut dom,
            submits[0],
            &[
                (URL, "http://dc.lan:5600"),
                (USERNAME, "sb"),
                (PASSWORD, ""),
            ],
        );
        let html = dioxus_ssr::render(&dom);
        let submit_button = crate::opening_tag(&html, "type=\"submit\"");
        assert!(submit_button.contains("aria-busy=true"), "{submit_button}");
        assert!(
            submit_button.contains("aria-disabled=true"),
            "{submit_button}"
        );
        assert!(!submit_button.contains(" disabled="), "{submit_button}");
        assert!(html.contains("Saving...</span>"), "{html}");
        assert!(
            html.contains("aria-hidden=\"true\">Save Direct Connect</span>"),
            "{html}"
        );

        // A second submit while the first save is still pending must be ignored.
        crate::submit_form(
            &mut dom,
            submits[0],
            &[
                (URL, "http://dc.lan:5600"),
                (USERNAME, "sb"),
                (PASSWORD, ""),
            ],
        );
        assert_eq!(asked.borrow().len(), 1);
    }

    #[test]
    fn a_second_press_on_check_does_not_ask_again() {
        let asked = Rc::new(std::cell::Cell::new(0));
        let mut dom = VirtualDom::new_with_props(
            |(stored, asked): (SidecarSettings, Rc<std::cell::Cell<u32>>)| {
                let save: Saver = use_callback(move |_: SidecarSettingsUpdate| {
                    Box::pin(std::future::pending())
                        as Pin<Box<dyn Future<Output = Result<SidecarSettings, ServerFnError>>>>
                });
                let check: Checker = use_callback(move |()| {
                    asked.set(asked.get() + 1);
                    Box::pin(std::future::pending())
                        as Pin<Box<dyn Future<Output = Result<SidecarReport, ServerFnError>>>>
                });
                rsx! { DirectConnectForm { stored, save, check } }
            },
            (stored(), asked.clone()),
        );
        let check = crate::listeners(&mut dom, "click")[0];
        crate::click(&mut dom, check);
        crate::click(&mut dom, check);
        assert_eq!(asked.get(), 1);
        let html = dioxus_ssr::render(&dom);
        let button = &html[html.rfind("<button").unwrap()..];
        let tag = crate::opening_tag(button, "type=\"button\"");
        assert!(tag.contains("aria-busy=true"), "{tag}");
        assert!(!tag.contains(" disabled="), "keeps the focus: {tag}");
        assert!(tag.contains("aria-disabled:cursor-wait"), "{tag}");
    }
}
