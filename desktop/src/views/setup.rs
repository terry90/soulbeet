//! First-run and server connection setup view for Soulbeet Desktop.
//!
//! Offers a clean 3-way front door (Browser Sign-In, Pairing Code, and Password)
//! with automatic server sign-in detection and a collapsed Advanced disclosure
//! for direct music server overrides.

use std::time::{Duration, Instant};

use client_core::models::NavidromeCredentials;
use dioxus::prelude::*;
use tokio::sync::oneshot;
use ui::{
    use_player, IconCheck, IconChevronDown, IconGlobe, IconKeyRound, IconLoader, IconMusic,
    IconQrCode, IconRefreshCw, Logo, PasswordEye, SelectOption, SignInButton, SignInFailure,
    SignInMessage, SignInMessagePlace, StudioSelect, Translator,
};

use super::server_probe::{use_server_probe, ServerProbe};
use crate::auth_handoff::{
    apply_native_exchange_to_config, normalize_server_url, redeem_pairing_input,
    run_desktop_browser_sign_in,
};
use crate::desktop_state::{
    login_with_password, normalize_auth_token, use_desktop_studio, verify_desktop_config,
    DesktopAuthKind,
};

/// Whether a sign-in at what was typed would really go over an open connection.
fn is_open_http(typed: &str) -> bool {
    normalize_server_url(typed).is_ok_and(|url| shared::handoff::is_public_http_address(&url))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SetupTab {
    BrowserSso,
    PairingCode,
    Password,
}

/// Where a sign-in starts. What comes of it is told right above its button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Tab(SetupTab),
    Advanced,
}

const BROWSER: Place = Place::Tab(SetupTab::BrowserSso);
const PAIRING: Place = Place::Tab(SetupTab::PairingCode);
const PASSWORD: Place = Place::Tab(SetupTab::Password);

impl Place {
    /// All that can go wrong here.
    fn failures(self) -> Vec<SignInFailure> {
        use SignInFailure::*;
        let mut failures = match self {
            BROWSER => {
                // The last one says the same as DefaultPassword.
                let mut failures = [
                    "failed",
                    "denied",
                    "not_registered",
                    "disabled",
                    "password_change_required",
                ]
                .map(SignInFailure::of_sso_code)
                .to_vec();
                failures.push(BrowserStopped);
                failures
            }
            PAIRING => vec![
                CodeIncomplete,
                CodeRefused,
                CodeUnreadable,
                DefaultPasswordToPair,
            ],
            PASSWORD => vec![Credentials, DefaultPassword],
            Place::Advanced => {
                vec![Key, DetailsMissing, MusicServerRefused, MusicServerNoAnswer]
            }
        };
        failures.extend([
            Address,
            NoAnswer,
            Unavailable,
            Refused,
            Wait(Some(59)),
            Wait(Some(900)),
            Wait(None),
            LocalFiles,
        ]);
        failures
    }

    /// What it says while nothing is wrong, the first that applies.
    fn calm_words(
        self,
        t: Translator,
        cleartext: bool,
        no_browser_sign_in: bool,
    ) -> Vec<(bool, SignInMessage)> {
        let hint = |text: &str| SignInMessage::Hint(text.to_string());
        let warning = |text: &str| SignInMessage::Warning(text.to_string());
        let mut words = vec![(cleartext, warning(t.setup_cleartext_warning()))];
        match self {
            BROWSER => words.extend([
                (no_browser_sign_in, warning(t.setup_browser_not_detected())),
                (true, hint(t.setup_browser_hint())),
            ]),
            PAIRING => words.push((true, hint(t.setup_pairing_hint()))),
            _ => {}
        }
        words
    }
}

const FIELD_CLASS: &str = "w-full h-[44px] px-[13px] rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none";
const LABEL_CLASS: &str =
    "block mb-[4px] text-[12px] leading-[16px] font-medium text-beet-text-secondary";

const URL_ID: &str = "desktop-server-url";
const PAIRING_ID: &str = "desktop-pairing-code";
const USERNAME_ID: &str = "desktop-login-username";
const PASSWORD_ID: &str = "desktop-login-password";
const BROWSER_ID: &str = "desktop-browser-sign-in";
const TABS_ID: &str = "desktop-setup-tabs";

/// Runs `script` once the page shows what this event renders.
fn after_render(script: &str) {
    document::eval(&format!("setTimeout(()=>{{{script}}},50)"));
}

fn focus(id: &str) {
    after_render(&format!("document.getElementById('{id}')?.focus()"));
}

/// Where the listener goes on after a failed sign-in: at the field that has to
/// change, else at `place`'s own. A password nobody judged is sent again as it is.
fn field_to_correct(place: Place, failure: SignInFailure) -> Option<&'static str> {
    match (place, failure) {
        (_, SignInFailure::Address | SignInFailure::NoAnswer) => Some(URL_ID),
        (BROWSER, _) => Some(BROWSER_ID),
        (PASSWORD, SignInFailure::Unavailable) => None,
        (PASSWORD, _) => Some(PASSWORD_ID),
        (PAIRING, _) => Some(PAIRING_ID),
        _ => None,
    }
}

/// What the browser tab says while the browser has the sign-in.
fn waiting_words(t: Translator, provider: Option<&str>) -> SignInMessage {
    SignInMessage::Waiting {
        title: t.setup_browser_waiting_title().to_string(),
        text: match provider {
            Some(name) => t.setup_browser_waiting_provider_body(name),
            None => t.setup_browser_waiting_body().to_string(),
        },
    }
}

/// Room for these words, also for a provider's name before the options loaded.
fn waiting_room(t: Translator, provider: Option<&str>) -> Vec<SignInMessage> {
    let name = provider.unwrap_or("Single Sign-On");
    vec![waiting_words(t, None), waiting_words(t, Some(name))]
}

/// The message and the button of one way to sign in.
#[component]
fn SignInPlace(
    place: Place,
    failure: Option<SignInFailure>,
    cleartext: bool,
    #[props(default)] no_browser_sign_in: bool,
    /// Shown instead while the browser has the sign-in.
    #[props(default)]
    waiting: Option<SignInMessage>,
    /// Words the waiting message may have, for its room.
    #[props(default)]
    waiting_room: Vec<SignInMessage>,
    #[props(default)] pending: Option<String>,
    children: Element,
) -> Element {
    let t = ui::use_i18n();
    let calm = place.calm_words(t, cleartext, no_browser_sign_in);
    let room = place
        .failures()
        .into_iter()
        .map(|failure| SignInMessage::Failure(failure.message(t)))
        .chain(calm.iter().map(|(_, words)| words.clone()))
        .chain(waiting_room)
        .collect::<Vec<_>>();
    let shown = waiting
        .or(failure.map(|failure| SignInMessage::Failure(failure.message(t))))
        .or_else(|| {
            let mut calm = calm.into_iter();
            calm.find_map(|(applies, words)| applies.then_some(words))
        });
    rsx! {
        SignInMessagePlace { shown, room, pending }
        {children}
    }
}

#[component]
pub fn SetupView() -> Element {
    let t = ui::use_i18n();
    let mut studio = use_desktop_studio();
    let player = use_player();
    let initial = studio.config.read().clone();
    let init_sb_url = initial.soulbeet_base_url.clone().unwrap_or_default();
    let init_auth_tok = initial.auth_token.clone().unwrap_or_default();
    let init_auth_kind = initial.auth_kind;
    let init_nav_url = initial
        .navidrome
        .as_ref()
        .map(|n| n.base_url.clone())
        .unwrap_or_default();
    let init_nav_user = initial
        .navidrome
        .as_ref()
        .map(|n| n.username.clone())
        .unwrap_or_default();
    let init_nav_token = initial
        .navidrome
        .as_ref()
        .map(|n| n.subsonic_token.clone())
        .unwrap_or_default();
    let init_nav_salt = initial
        .navidrome
        .as_ref()
        .map(|n| n.subsonic_salt.clone())
        .unwrap_or_default();

    let mut active_tab = use_signal(|| SetupTab::PairingCode);
    let mut user_chose_tab = use_signal(|| false);
    let mut soulbeet_url = use_signal(move || init_sb_url);
    let mut pairing_input = use_signal(String::new);
    let mut login_username = use_signal(String::new);
    let mut login_password = use_signal(String::new);
    let mut show_password = use_signal(|| false);
    let mut advanced_open = use_signal(|| false);
    let mut auth_token = use_signal(move || init_auth_tok);
    let mut auth_kind = use_signal(move || init_auth_kind);
    let mut nav_url = use_signal(move || init_nav_url);
    let mut nav_user = use_signal(move || init_nav_user);
    let mut nav_token = use_signal(move || init_nav_token);
    let mut nav_salt = use_signal(move || init_nav_salt);

    let (probe, ask_again) = use_server_probe(soulbeet_url);
    let mut asked_again = use_signal(|| false);
    let mut busy = use_signal(|| None::<Place>);
    let mut failure = use_signal(|| None::<(Place, SignInFailure)>);
    let mut began = use_signal(|| None::<Place>);
    let mut sso_gen = use_signal(|| 0u64);
    let mut sso_cancel = use_signal(|| None::<oneshot::Sender<()>>);
    let mut sso_since = use_signal(|| None::<Instant>);

    // Cancel any active loopback listener if SetupView unmounts.
    use_drop(move || {
        let next_gen = sso_gen.peek().wrapping_add(1);
        sso_gen.set(next_gen);
        if let Some(tx) = sso_cancel.write().take() {
            let _ = tx.send(());
        }
    });

    // Leads to the browser when the server offers it and nothing was begun here.
    use_effect(move || {
        let ServerProbe::Ready(options) = probe() else {
            return;
        };
        if options.sso_provider.is_some()
            && !*user_chose_tab.peek()
            && pairing_input.peek().trim().is_empty()
            && busy.peek().is_none()
            && failure.peek().is_none()
        {
            active_tab.set(SetupTab::BrowserSso);
        }
        if *asked_again.peek() {
            // The button that asked is gone.
            after_render(&format!(
                "if(document.activeElement===document.body)document.querySelector('#{TABS_ID} [aria-selected=true]')?.focus()"
            ));
        }
    });

    let mut cancel_browser_sso = move || {
        let next_gen = sso_gen.peek().wrapping_add(1);
        sso_gen.set(next_gen);
        if let Some(tx) = sso_cancel.write().take() {
            let _ = tx.send(());
        }
        busy.set(None);
    };

    let mut begin = move |place: Place| {
        failure.set(None);
        studio.local_files_failed.set(false);
        began.set(Some(place));
        busy.set(Some(place));
    };

    let mut fail = move |place: Place, reason: SignInFailure| {
        failure.set(Some((place, reason)));
        // What the server turned down is no use for the next try.
        match (place, reason) {
            (PASSWORD, reason) if reason.turned_down() => login_password.set(String::new()),
            (PAIRING, SignInFailure::CodeRefused) => pairing_input.set(String::new()),
            _ => {}
        }
        if let Some(id) = field_to_correct(place, reason) {
            focus(id);
        }
    };

    let mut choose_tab = move |tab: SetupTab| {
        if busy() == Some(BROWSER) {
            cancel_browser_sso();
        }
        failure.set(None);
        studio.local_files_failed.set(false);
        user_chose_tab.set(true);
        active_tab.set(tab);
    };

    let sso_provider = match probe() {
        ServerProbe::Ready(options) => options.sso_provider,
        _ => None,
    };
    let no_browser_sign_in = sso_provider.is_none() && matches!(probe(), ServerProbe::Ready(_));
    let cleartext = is_open_http(&soulbeet_url());
    let current_tab = active_tab();
    let place = Place::Tab(current_tab);
    let working = busy().is_some();
    let loading_again = asked_again() && probe() == ServerProbe::Checking;
    let local_files_failed = *studio.local_files_failed.read();
    let failure_at = move |at: Place| match failure() {
        Some((failed_at, failure)) => (failed_at == at).then_some(failure),
        None => (local_files_failed && at == began().unwrap_or(place))
            .then_some(SignInFailure::LocalFiles),
    };

    let tab_btn_class = |selected: bool| {
        if selected {
            "h-[44px] min-w-0 px-[8px] rounded-[8px] bg-beet-surface-high border border-beet-border-strong text-beet-text-primary text-[13px] font-semibold inline-flex items-center justify-center gap-[8px] cursor-pointer transition-colors"
        } else {
            "h-[44px] min-w-0 px-[8px] rounded-[8px] bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface text-[13px] font-medium inline-flex items-center justify-center gap-[8px] cursor-pointer transition-colors"
        }
    };

    let sign_in_with_browser = move |()| {
        if busy().is_some() {
            return;
        }
        let my_gen = sso_gen.peek().wrapping_add(1);
        sso_gen.set(my_gen);
        let url = soulbeet_url();
        let base_cfg = studio.config.peek().clone();
        let device_name = base_cfg.device_name.clone();
        let active_locale = t.locale();
        let (tx, rx) = oneshot::channel::<()>();
        sso_cancel.set(Some(tx));
        sso_since.set(Some(Instant::now()));
        begin(BROWSER);

        spawn(async move {
            let result = run_desktop_browser_sign_in(&url, &device_name, rx, active_locale).await;
            if *sso_gen.peek() != my_gen {
                return;
            }
            sso_cancel.set(None);
            busy.set(None);
            match result {
                Ok((resolved_base, exchanged)) => {
                    let (next_cfg, boot) =
                        apply_native_exchange_to_config(base_cfg, resolved_base, exchanged);
                    studio.connect_with_config(next_cfg, Some(boot), player);
                }
                Err(err) => fail(BROWSER, err),
            }
        });
    };

    let pair = move |evt: Event<FormData>| {
        evt.prevent_default();
        if busy().is_some() {
            return;
        }
        let url_hint = soulbeet_url();
        let raw_code = pairing_input();
        if raw_code.trim().is_empty() {
            focus(PAIRING_ID);
            return;
        }
        let base_cfg = studio.config.peek().clone();
        let device_name = base_cfg.device_name.clone();
        begin(PAIRING);

        spawn(async move {
            let result = redeem_pairing_input(&url_hint, &raw_code, &device_name).await;
            busy.set(None);
            match result {
                Ok((resolved_base, exchanged)) => {
                    // The code is used up, also when the library does not open now.
                    pairing_input.set(String::new());
                    let (next_cfg, boot) =
                        apply_native_exchange_to_config(base_cfg, resolved_base, exchanged);
                    studio.connect_with_config(next_cfg, Some(boot), player);
                }
                Err(err) => fail(PAIRING, err),
            }
        });
    };

    let sign_in_with_password = move |evt: Event<FormData>| {
        evt.prevent_default();
        if busy().is_some() {
            return;
        }
        let sb_url = soulbeet_url().trim().trim_end_matches('/').to_string();
        let uname = login_username().trim().to_string();
        let pass = login_password();
        let missing = [
            (sb_url.is_empty(), URL_ID),
            (uname.is_empty(), USERNAME_ID),
            (pass.is_empty(), PASSWORD_ID),
        ];
        if let Some((_, id)) = missing.into_iter().find(|(empty, _)| *empty) {
            focus(id);
            return;
        }
        let mut next = studio.config.peek().clone();
        begin(PASSWORD);

        spawn(async move {
            let result = async {
                let cookie = login_with_password(&sb_url, &uname, &pass).await?;
                next.soulbeet_base_url = Some(sb_url);
                next.auth_kind = DesktopAuthKind::SessionCookie;
                next.auth_token = Some(cookie);
                next.navidrome = None;
                let boot = verify_desktop_config(&next).await.map_err(|e| match e {
                    // The listener typed no key.
                    SignInFailure::Key => SignInFailure::Unavailable,
                    e => e,
                })?;
                Ok((next, boot))
            }
            .await;
            busy.set(None);
            match result {
                Ok((next, boot)) => studio.connect_with_config(next, boot, player),
                Err(err) => fail(PASSWORD, err),
            }
        });
    };

    let connect_with_key = move |()| {
        if busy().is_some() {
            return;
        }
        let trimmed = |text: String| text.trim().trim_end_matches('/').to_string();
        let sb_url = trimmed(soulbeet_url());
        let raw_tok = auth_token();
        let akind = auth_kind();
        let nu = trimmed(nav_url());
        let nuser = nav_user().trim().to_string();
        let ntok = nav_token().trim().to_string();
        let nsalt = nav_salt().trim().to_string();
        let mut next = studio.config.peek().clone();
        begin(Place::Advanced);

        spawn(async move {
            let normalized_tok = normalize_auth_token(&raw_tok, akind);
            next.soulbeet_base_url = (!sb_url.is_empty()).then_some(sb_url);
            next.auth_token = (!normalized_tok.is_empty()).then_some(normalized_tok);
            next.auth_kind = akind;
            next.navidrome = (!nu.is_empty() && !nuser.is_empty()).then(|| NavidromeCredentials {
                base_url: nu,
                username: nuser,
                subsonic_salt: nsalt,
                subsonic_token: ntok,
                api_version: "1.16.1".to_string(),
                client_name: "Soulbeet".to_string(),
            });
            let result = if next.is_configured() {
                verify_desktop_config(&next).await
            } else {
                Err(SignInFailure::DetailsMissing)
            };
            busy.set(None);
            match result {
                Ok(boot) => studio.connect_with_config(next, boot, player),
                Err(err) => fail(Place::Advanced, err),
            }
        });
    };

    rsx! {
        div { class: "flex-1 min-h-0 w-full bg-beet-canvas text-beet-text-primary flex flex-col items-center px-[24px] pt-[max(24px,calc(50svh-308px))] pb-[24px] overflow-y-auto studio-scrollbar",
            div { class: "w-full max-w-[576px] rounded-[18px] bg-beet-surface border border-beet-border-default p-[32px] shadow-2xl",
                // Header
                div { class: "flex items-start justify-between gap-[12px] mb-[24px]",
                    div { class: "flex items-center gap-[16px] min-w-0",
                        Logo { size: 48 }
                        div { class: "min-w-0",
                            h1 { class: "text-[23px] leading-[28px] font-bold tracking-[-0.025em] text-beet-text-primary font-display",
                                "{t.setup_title()}"
                            }
                            p { class: "mt-[4px] text-[13px] leading-[18px] text-beet-text-secondary",
                                "{t.setup_subtitle()}"
                            }
                        }
                    }
                    div { class: "shrink-0",
                        ui::CompactLanguagePicker {
                            align_right: true,
                            on_select: move |choice: Option<ui::Locale>| {
                                studio.set_locale_preference(choice, player);
                            },
                        }
                    }
                }

                // Shared Server Address
                div { class: "flex items-end justify-between gap-[8px] h-[22px] mb-[4px]",
                    label {
                        r#for: URL_ID,
                        class: "text-[12px] leading-[16px] font-medium text-beet-text-secondary",
                        "{t.setup_server_address_label()}"
                    }
                    if let Some(ref provider) = sso_provider {
                        // Clear of the ring the field has while it is typed in.
                        span { class: "-mt-[4px] mb-[4px] inline-flex items-center h-[22px] px-[10px] min-w-0 rounded-full bg-beet-accent-surface border border-beet-accent-solid/35 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-accent-text",
                            span { class: "truncate", "{t.setup_provider_detected(provider)}" }
                        }
                    } else if probe() == ServerProbe::Checking && !loading_again {
                        span { class: "inline-flex items-center gap-[6px] tabular-nums-mono text-[11px] leading-[16px] text-beet-text-tertiary",
                            IconLoader { size: 12 }
                            span { "{t.setup_checking_server()}" }
                        }
                    }
                }
                ui::KeptInput {
                    id: URL_ID,
                    r#type: "url",
                    autocapitalize: "none",
                    "autocorrect": "off",
                    spellcheck: "false",
                    readonly: working,
                    value: "{soulbeet_url}",
                    placeholder: "https://music.example.com",
                    class: "{FIELD_CLASS} tabular-nums-mono",
                    oninput: move |evt: FormEvent| {
                        failure.set(None);
                        asked_again.set(false);
                        soulbeet_url.set(evt.value());
                    },
                }

                // 3-Way Mode Switcher
                div {
                    id: TABS_ID,
                    role: "tablist",
                    aria_label: "{t.setup_method_aria()}",
                    class: "my-[16px] grid grid-cols-3 gap-[8px]",
                    for (tab, label) in [
                        (SetupTab::BrowserSso, t.setup_tab_browser()),
                        (SetupTab::PairingCode, t.setup_tab_pairing()),
                        (SetupTab::Password, t.setup_tab_password()),
                    ] {
                        button {
                            key: "{label}",
                            r#type: "button",
                            role: "tab",
                            aria_selected: if current_tab == tab { "true" } else { "false" },
                            disabled: working && busy() != Some(BROWSER),
                            class: tab_btn_class(current_tab == tab),
                            onclick: move |_| choose_tab(tab),
                            match tab {
                                SetupTab::BrowserSso => rsx! { IconGlobe { size: 16 } },
                                SetupTab::PairingCode => rsx! { IconQrCode { size: 16 } },
                                SetupTab::Password => rsx! { IconKeyRound { size: 16 } },
                            }
                            span { class: "truncate", "{label}" }
                        }
                    }
                }

                // Active Tab Panel
                match current_tab {
                    SetupTab::BrowserSso => rsx! {
                        SignInPlace {
                            place: BROWSER,
                            failure: failure_at(BROWSER),
                            cleartext,
                            no_browser_sign_in,
                            waiting: (busy() == Some(BROWSER))
                                .then(|| waiting_words(t, sso_provider.as_deref())),
                            waiting_room: waiting_room(t, sso_provider.as_deref()),
                            if busy() == Some(BROWSER) {
                                button {
                                    r#type: "button",
                                    class: "w-full min-h-[44px] px-[16px] rounded-[8px] bg-beet-surface-high border border-beet-border-default text-[14px] font-medium text-beet-text-primary hover:bg-beet-surface-highest transition-colors cursor-pointer",
                                    onmounted: move |evt: MountedEvent| async move {
                                        let _ = evt.set_focus(true).await;
                                    },
                                    onclick: move |_| {
                                        // The second click of a double click is no change of mind.
                                        let since = *sso_since.peek();
                                        if since.is_some_and(|since| since.elapsed() < Duration::from_millis(600)) {
                                            return;
                                        }
                                        cancel_browser_sso();
                                        focus(BROWSER_ID);
                                    },
                                    "{t.settings_cancel()}"
                                }
                            } else {
                                SignInButton {
                                    id: BROWSER_ID,
                                    label: match &sso_provider {
                                        Some(name) => t.setup_browser_btn_provider(name),
                                        None => t.setup_browser_btn().to_string(),
                                    },
                                    working_label: "",
                                    working: false,
                                    failed: failure_at(BROWSER).is_some(),
                                    disabled: working || soulbeet_url().trim().is_empty(),
                                    leading: Some(rsx! { IconGlobe { size: 16 } }),
                                    onclick: sign_in_with_browser,
                                }
                            }
                        }
                    },

                    SetupTab::PairingCode => rsx! {
                        form { onsubmit: pair,
                            p { class: "mb-[8px] text-[13px] leading-[18px] text-beet-text-secondary",
                                "{t.setup_pairing_instructions_prefix()}"
                                span { class: "font-semibold text-beet-text-primary", "{t.setup_pairing_instructions_path()}" }
                                "."
                            }
                            ui::KeptInput {
                                id: PAIRING_ID,
                                r#type: "text",
                                autocapitalize: "characters",
                                "autocorrect": "off",
                                spellcheck: "false",
                                readonly: working,
                                value: "{pairing_input}",
                                placeholder: "K7P4-M9X2",
                                aria_label: "{t.setup_pairing_input_aria()}",
                                class: "w-full h-[52px] px-[15px] rounded-[8px] bg-beet-surface-low border border-beet-border-default tabular-nums-mono text-[19px] font-semibold tracking-[0.14em] text-center text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                oninput: move |evt: FormEvent| {
                                    failure.set(None);
                                    pairing_input.set(evt.value());
                                },
                            }
                            SignInPlace {
                                place: PAIRING,
                                failure: failure_at(PAIRING),
                                cleartext,
                                pending: (busy() == Some(PAIRING)).then(|| t.setup_pairing_submitting().to_string()),
                                SignInButton {
                                    label: t.setup_pairing_submit(),
                                    working_label: t.setup_pairing_submitting(),
                                    working: busy() == Some(PAIRING),
                                    failed: failure_at(PAIRING).is_some(),
                                    disabled: busy() == Some(Place::Advanced)
                                        || (pairing_input().trim().is_empty() && failure_at(PAIRING).is_none()),
                                    leading: Some(rsx! { IconQrCode { size: 16 } }),
                                }
                            }
                        }
                    },

                    SetupTab::Password => rsx! {
                        form { onsubmit: sign_in_with_password,
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-[12px]",
                                div {
                                    label { r#for: USERNAME_ID, class: LABEL_CLASS, "{t.auth_username_label()}" }
                                    ui::KeptInput {
                                        id: USERNAME_ID,
                                        r#type: "text",
                                        value: "{login_username}",
                                        placeholder: "alice",
                                        autocomplete: "username",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        readonly: working,
                                        class: FIELD_CLASS,
                                        oninput: move |evt: FormEvent| login_username.set(evt.value()),
                                    }
                                }
                                div {
                                    label { r#for: PASSWORD_ID, class: LABEL_CLASS, "{t.auth_password_label()}" }
                                    div { class: "relative",
                                        ui::KeptInput {
                                            id: PASSWORD_ID,
                                            r#type: if show_password() { "text" } else { "password" },
                                            value: "{login_password}",
                                            placeholder: "{t.auth_password_placeholder()}",
                                            autocomplete: "current-password",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            readonly: working,
                                            class: "{FIELD_CLASS} pr-[44px]",
                                            oninput: move |evt: FormEvent| login_password.set(evt.value()),
                                        }
                                        PasswordEye { shown: show_password(), on_toggle: move |_| show_password.toggle() }
                                    }
                                }
                            }
                            SignInPlace {
                                place: PASSWORD,
                                failure: failure_at(PASSWORD),
                                cleartext,
                                pending: (busy() == Some(PASSWORD)).then(|| t.setup_password_submitting().to_string()),
                                SignInButton {
                                    label: t.setup_password_submit(),
                                    working_label: t.setup_password_submitting(),
                                    working: busy() == Some(PASSWORD),
                                    failed: failure_at(PASSWORD).is_some(),
                                    disabled: busy() == Some(Place::Advanced),
                                    leading: Some(rsx! { IconCheck { size: 16 } }),
                                }
                            }
                        }
                    },
                }

                // Always as high as when it asks to load the options again.
                div { class: "min-h-[44px] flex items-center justify-between gap-[12px]",
                    // Always there, so that a screen reader hears its words change.
                    p { role: "status", class: "min-w-0 text-[13px] leading-[18px] text-beet-text-secondary",
                        if loading_again {
                            "{t.auth_loading_options()}"
                        } else if probe() == ServerProbe::Failed {
                            "{t.auth_options_failed()}"
                        }
                    }
                    if probe() == ServerProbe::Failed || loading_again {
                        button {
                            r#type: "button",
                            class: "shrink-0 min-h-[44px] inline-flex items-center gap-[8px] text-[13px] font-medium text-beet-text-primary hover:text-beet-leaf-text aria-busy:pointer-events-none transition-colors cursor-pointer",
                            aria_busy: if loading_again { "true" } else { "false" },
                            aria_disabled: if loading_again { "true" } else { "false" },
                            onclick: move |_| {
                                if !loading_again {
                                    asked_again.set(true);
                                    ask_again.call(());
                                }
                            },
                            if loading_again {
                                IconLoader { size: 16 }
                            } else {
                                IconRefreshCw { size: 16 }
                            }
                            span { "{t.auth_retry_options()}" }
                        }
                    }
                }

                // Collapsed Advanced Disclosure (Direct music server / manual access token)
                div { class: "border-t border-beet-border-subtle",
                    button {
                        r#type: "button",
                        aria_expanded: if advanced_open() { "true" } else { "false" },
                        class: "min-h-[44px] inline-flex items-center gap-[8px] text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-secondary cursor-pointer transition-colors",
                        onclick: move |_| advanced_open.toggle(),
                        span { "{t.setup_advanced_toggle()}" }
                        IconChevronDown {
                            size: 14,
                            class: if advanced_open() {
                                "rotate-180 transition-transform duration-150".to_string()
                            } else {
                                "transition-transform duration-150".to_string()
                            },
                        }
                    }

                    if advanced_open() {
                        div { class: "mb-[8px] p-[16px] rounded-[12px] bg-beet-surface-low border border-beet-border-subtle space-y-[12px]",
                            p { class: "text-[12px] leading-[18px] text-beet-text-secondary",
                                "{t.setup_advanced_hint()}"
                            }

                        div { class: "grid grid-cols-1 sm:grid-cols-3 gap-[12px]",
                            label { class: "sm:col-span-2 block",
                                span { class: LABEL_CLASS, "{t.setup_advanced_token_label()}" }
                                ui::KeptInput {
                                    r#type: "password",
                                    autocapitalize: "none",
                                    "autocorrect": "off",
                                    spellcheck: "false",
                                    readonly: working,
                                    value: "{auth_token}",
                                    placeholder: "{t.setup_advanced_token_placeholder()}",
                                    class: FIELD_CLASS,
                                    oninput: move |evt: FormEvent| auth_token.set(evt.value()),
                                }
                            }
                            div {
                                label {
                                    r#for: "desktop-setup-auth-kind",
                                    class: LABEL_CLASS,
                                    "{t.setup_advanced_credential_type()}"
                                }
                                StudioSelect {
                                    id: "desktop-setup-auth-kind",
                                    name: "auth_kind",
                                    wrap_label: true,
                                    disabled: working,
                                    aria_label: t.setup_advanced_credential_type(),
                                    value: match auth_kind() {
                                        DesktopAuthKind::Bearer => "bearer",
                                        DesktopAuthKind::SessionCookie => "cookie",
                                    },
                                    options: vec![
                                        SelectOption::new("bearer", t.setup_advanced_access_token()),
                                        SelectOption::new("cookie", t.setup_advanced_session_cookie()),
                                    ],
                                    on_change: move |val: String| {
                                        auth_kind.set(if val == "cookie" {
                                            DesktopAuthKind::SessionCookie
                                        } else {
                                            DesktopAuthKind::Bearer
                                        });
                                    },
                                }
                            }
                        }

                        div { class: "pt-[12px] border-t border-beet-border-subtle space-y-[12px]",
                            p { class: "text-[12.5px] font-semibold text-beet-text-primary",
                                "{t.setup_advanced_direct_title()}"
                            }
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-[12px]",
                                label { class: "block",
                                    span { class: LABEL_CLASS, "{t.setup_advanced_music_server_url()}" }
                                    ui::KeptInput {
                                        r#type: "url",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        readonly: working,
                                        value: "{nav_url}",
                                        placeholder: "https://navidrome.example.com",
                                        class: FIELD_CLASS,
                                        oninput: move |evt: FormEvent| nav_url.set(evt.value()),
                                    }
                                }
                                label { class: "block",
                                    span { class: LABEL_CLASS, "{t.auth_username_label()}" }
                                    ui::KeptInput {
                                        r#type: "text",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        readonly: working,
                                        value: "{nav_user}",
                                        placeholder: "listener",
                                        class: FIELD_CLASS,
                                        oninput: move |evt: FormEvent| nav_user.set(evt.value()),
                                    }
                                }
                                label { class: "block",
                                    span { class: LABEL_CLASS, "{t.setup_advanced_server_token()}" }
                                    ui::KeptInput {
                                        r#type: "password",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        readonly: working,
                                        value: "{nav_token}",
                                        placeholder: "{t.setup_advanced_server_token_placeholder()}",
                                        class: FIELD_CLASS,
                                        oninput: move |evt: FormEvent| nav_token.set(evt.value()),
                                    }
                                }
                                label { class: "block",
                                    span { class: LABEL_CLASS, "{t.setup_advanced_server_salt()}" }
                                    ui::KeptInput {
                                        r#type: "text",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        readonly: working,
                                        value: "{nav_salt}",
                                        placeholder: "{t.setup_advanced_server_salt_placeholder()}",
                                        class: FIELD_CLASS,
                                        oninput: move |evt: FormEvent| nav_salt.set(evt.value()),
                                    }
                                }
                            }
                        }

                            div {
                                SignInPlace {
                                    place: Place::Advanced,
                                    failure: failure_at(Place::Advanced),
                                    cleartext,
                                    pending: (busy() == Some(Place::Advanced)).then(|| t.setup_advanced_verifying().to_string()),
                                    SignInButton {
                                        label: t.setup_advanced_submit(),
                                        working_label: t.setup_advanced_verifying(),
                                        working: busy() == Some(Place::Advanced),
                                        failed: failure_at(Place::Advanced).is_some(),
                                        disabled: working && busy() != Some(Place::Advanced),
                                        leading: Some(rsx! { IconCheck { size: 16 } }),
                                        onclick: connect_with_key,
                                    }
                                }
                            }
                        }
                    }
                }

                // Footer note
                div { class: "flex items-center gap-[8px] text-[12px] leading-[16px] text-beet-text-tertiary",
                    IconMusic { size: 14, class: "text-beet-leaf-text" }
                    span { "{t.setup_footer_features()}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES: [Place; 4] = [BROWSER, PAIRING, PASSWORD, Place::Advanced];

    #[test]
    fn the_cursor_goes_to_what_has_to_change() {
        for place in PLACES {
            for failure in [SignInFailure::Address, SignInFailure::NoAnswer] {
                assert_eq!(field_to_correct(place, failure), Some(URL_ID));
            }
        }
        for (place, failure, field) in [
            (PASSWORD, SignInFailure::Credentials, PASSWORD_ID),
            (PASSWORD, SignInFailure::Wait(Some(30)), PASSWORD_ID),
            (PAIRING, SignInFailure::CodeRefused, PAIRING_ID),
            (BROWSER, SignInFailure::BrowserStopped, BROWSER_ID),
        ] {
            assert_eq!(field_to_correct(place, failure), Some(field), "{failure:?}");
        }
        // Nobody judged the password, so it stays and there is nothing to change.
        assert_eq!(field_to_correct(PASSWORD, SignInFailure::Unavailable), None);
    }

    #[test]
    fn a_place_has_room_for_all_a_server_can_send_a_browser_back_with() {
        for code in [
            "failed",
            "denied",
            "not_registered",
            "account_exists",
            "conflict",
            "disabled",
            "password_change_required",
            "a code of a later server",
        ] {
            let failure = SignInFailure::of_sso_code(code);
            assert!(BROWSER.failures().contains(&failure), "{code}");
        }
        for place in PLACES {
            assert!(place.failures().contains(&SignInFailure::LocalFiles));
        }
    }

    #[test]
    fn the_browser_place_has_room_for_a_name_before_it_is_known() {
        for locale in ui::Locale::ALL {
            let t = Translator(*locale);
            let named = waiting_words(t, Some("Single Sign-On"));
            assert!(waiting_room(t, None).contains(&named), "{locale:?}");
            assert!(waiting_room(t, Some("House Login")).contains(&waiting_words(t, None)));
        }
    }

    #[test]
    fn only_an_address_that_is_used_as_open_http_is_warned_about() {
        for typed in [
            "",
            "http",
            "http://",
            "music.example.com",
            // Url takes what stands before the port for a scheme.
            "nas:9765",
            "localhost:9765",
            "music.example.com:9765",
            "https://music.example.com",
            "http://nas:9765",
            "http://192.168.1.20:9765/",
        ] {
            assert!(!is_open_http(typed), "{typed}");
        }
        for typed in ["http://music.example.com:9765", " http://music.example.com/ "] {
            assert!(is_open_http(typed), "{typed}");
        }
    }
}
