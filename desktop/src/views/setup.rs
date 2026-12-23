//! First-run and server connection setup view for Soulbeet Desktop.
//!
//! Offers a clean 3-way front door (Browser Sign-In, Pairing Code, and Password)
//! with automatic server sign-in detection and a collapsed Advanced disclosure
//! for direct music server overrides.

use client_core::models::NavidromeCredentials;
use dioxus::prelude::*;
use tokio::sync::oneshot;
use ui::{
    use_player, IconAlertTriangle, IconCheck, IconChevronDown, IconGlobe, IconKeyRound,
    IconLoader, IconMusic, IconQrCode, Logo, SelectOption, StudioSelect,
};

use crate::auth_handoff::{
    apply_native_exchange_to_config, fetch_login_options, normalize_server_url,
    redeem_pairing_input, run_desktop_browser_sign_in, DesktopLoginOptions,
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

#[derive(Debug, Clone, PartialEq, Eq)]
enum ServerProbeState {
    Idle,
    Checking,
    Ready(DesktopLoginOptions),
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
    let mut advanced_open = use_signal(|| false);
    let mut auth_token = use_signal(move || init_auth_tok);
    let mut auth_kind = use_signal(move || init_auth_kind);
    let mut nav_url = use_signal(move || init_nav_url);
    let mut nav_user = use_signal(move || init_nav_user);
    let mut nav_token = use_signal(move || init_nav_token);
    let mut nav_salt = use_signal(move || init_nav_salt);

    let mut probe_state = use_signal(|| ServerProbeState::Idle);
    let mut probe_gen = use_signal(|| 0u64);
    let mut busy = use_signal(|| false);
    let mut sso_waiting = use_signal(|| false);
    let mut sso_gen = use_signal(|| 0u64);
    let mut sso_cancel = use_signal(|| None::<oneshot::Sender<()>>);
    let mut form_error = use_signal(|| None::<String>);

    // Cancel any active loopback listener if SetupView unmounts.
    use_drop(move || {
        let next_gen = sso_gen.peek().wrapping_add(1);
        sso_gen.set(next_gen);
        if let Some(tx) = sso_cancel.write().take() {
            let _ = tx.send(());
        }
    });

    // Debounced detection of server sign-in options whenever the server URL changes.
    use_effect(move || {
        let raw_url = soulbeet_url();
        let next_gen = probe_gen.peek().wrapping_add(1);
        probe_gen.set(next_gen);

        let Ok(normalized) = normalize_server_url(&raw_url) else {
            probe_state.set(ServerProbeState::Idle);
            return;
        };

        probe_state.set(ServerProbeState::Checking);
        spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            if *probe_gen.peek() != next_gen {
                return;
            }
            match fetch_login_options(&normalized).await {
                Ok(opts) => {
                    if *probe_gen.peek() != next_gen {
                        return;
                    }
                    let has_sso = opts.sso_provider.is_some();
                    probe_state.set(ServerProbeState::Ready(opts));
                    if has_sso && !*user_chose_tab.peek() && pairing_input.peek().trim().is_empty()
                    {
                        active_tab.set(SetupTab::BrowserSso);
                    }
                }
                Err(_) => {
                    if *probe_gen.peek() == next_gen {
                        probe_state.set(ServerProbeState::Idle);
                    }
                }
            }
        });
    });

    let mut cancel_browser_sso = move || {
        let next_gen = sso_gen.peek().wrapping_add(1);
        sso_gen.set(next_gen);
        if let Some(tx) = sso_cancel.write().take() {
            let _ = tx.send(());
        }
        sso_waiting.set(false);
        busy.set(false);
    };

    let sso_provider = match probe_state() {
        ServerProbeState::Ready(ref opts) => opts.sso_provider.clone(),
        _ => None,
    };
    let sso_checked_and_absent = matches!(
        probe_state(),
        ServerProbeState::Ready(ref opts) if opts.sso_provider.is_none()
    );
    let cleartext_warning = is_open_http(&soulbeet_url());
    let core_err = studio.core_error.read().clone();
    let current_tab = active_tab();

    let tab_btn_class = |selected: bool| {
        if selected {
            "h-9 min-w-0 px-2 sm:px-3 rounded-[9px] bg-beet-surface-high border border-beet-border-strong text-beet-text-primary text-[12.5px] sm:text-[13px] font-semibold inline-flex items-center justify-center gap-1.5 cursor-pointer transition-colors"
        } else {
            "h-9 min-w-0 px-2 sm:px-3 rounded-[9px] bg-beet-surface-low border border-beet-border-subtle text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface text-[12.5px] sm:text-[13px] font-medium inline-flex items-center justify-center gap-1.5 cursor-pointer transition-colors"
        }
    };

    let primary_btn_class = "w-full inline-flex items-center justify-center gap-2 h-11 min-h-[44px] px-5 rounded-[12px] bg-beet-leaf-solid text-beet-leaf-ink text-[14px] font-semibold hover:brightness-105 disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none cursor-pointer transition-[filter]";

    rsx! {
        div { class: "flex-1 min-h-0 w-full bg-beet-canvas text-beet-text-primary flex items-start justify-center p-6 overflow-y-auto studio-scrollbar",
            div { class: "w-full max-w-xl my-auto rounded-[18px] bg-beet-surface border border-beet-border-default p-6 sm:p-8 space-y-5 shadow-2xl",
                // Header
                div { class: "flex items-start justify-between gap-3",
                    div { class: "flex items-center gap-3.5 min-w-0",
                        Logo { size: 48 }
                        div { class: "min-w-0",
                            h1 { class: "text-[23px] font-bold tracking-[-0.025em] text-beet-text-primary leading-tight font-display",
                                "{t.setup_title()}"
                            }
                            p { class: "text-[13px] text-beet-text-secondary mt-1",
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

                if let Some(err) = form_error().or(core_err) {
                    div {
                        role: "alert",
                        class: "p-3 rounded-[10px] bg-beet-crimson-surface border border-beet-crimson-text/30 text-[13px] text-beet-crimson-text leading-[1.45]",
                        "{err}"
                    }
                }

                // Shared Server Address
                div { class: "space-y-2",
                    div { class: "flex items-center justify-between gap-2 flex-wrap",
                        label {
                            r#for: "desktop-server-url",
                            class: "text-[12.5px] font-semibold text-beet-text-secondary",
                            "{t.setup_server_address_label()}"
                        }
                        if let Some(ref provider) = sso_provider {
                            span { class: "inline-flex items-center h-[22px] px-2.5 rounded-full bg-beet-accent-surface border border-beet-accent-solid/35 tabular-nums-mono text-[10px] font-semibold uppercase tracking-[0.06em] text-beet-accent-text",
                                "{t.setup_provider_detected(provider)}"
                            }
                        } else if matches!(probe_state(), ServerProbeState::Checking) {
                            span { class: "inline-flex items-center gap-1.5 tabular-nums-mono text-[11px] text-beet-text-tertiary",
                                IconLoader { size: 12 }
                                span { "{t.setup_checking_server()}" }
                            }
                        }
                    }
                    input {
                        id: "desktop-server-url",
                        r#type: "url",
                        autocapitalize: "none",
                        "autocorrect": "off",
                        spellcheck: "false",
                        disabled: busy(),
                        value: "{soulbeet_url}",
                        placeholder: "https://music.example.com",
                        class: "w-full h-11 px-3.5 rounded-[10px] bg-beet-surface-low border border-beet-border-default tabular-nums-mono text-[13.5px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-60",
                        oninput: move |evt| {
                            form_error.set(None);
                            soulbeet_url.set(evt.value());
                        },
                    }
                    if cleartext_warning {
                        div {
                            role: "alert",
                            class: "flex items-start gap-2 p-2.5 rounded-[10px] bg-beet-gold-surface border border-beet-gold/35 text-beet-gold text-[12px] leading-[1.45]",
                            IconAlertTriangle { size: 15, class: "mt-0.5 shrink-0".to_string() }
                            span {
                                "{t.setup_cleartext_warning()}"
                            }
                        }
                    }
                }

                // 3-Way Mode Switcher
                div {
                    role: "tablist",
                    aria_label: "{t.setup_method_aria()}",
                    class: "grid grid-cols-3 gap-1.5",
                    button {
                        r#type: "button",
                        role: "tab",
                        aria_selected: if current_tab == SetupTab::BrowserSso { "true" } else { "false" },
                        disabled: busy() && !sso_waiting(),
                        class: tab_btn_class(current_tab == SetupTab::BrowserSso),
                        onclick: move |_| {
                            if sso_waiting() {
                                cancel_browser_sso();
                            }
                            form_error.set(None);
                            user_chose_tab.set(true);
                            active_tab.set(SetupTab::BrowserSso);
                        },
                        IconGlobe { size: 15 }
                        span { class: "truncate", "{t.setup_tab_browser()}" }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        aria_selected: if current_tab == SetupTab::PairingCode { "true" } else { "false" },
                        disabled: busy() && !sso_waiting(),
                        class: tab_btn_class(current_tab == SetupTab::PairingCode),
                        onclick: move |_| {
                            if sso_waiting() {
                                cancel_browser_sso();
                            }
                            form_error.set(None);
                            user_chose_tab.set(true);
                            active_tab.set(SetupTab::PairingCode);
                        },
                        IconQrCode { size: 15 }
                        span { class: "truncate", "{t.setup_tab_pairing()}" }
                    }
                    button {
                        r#type: "button",
                        role: "tab",
                        aria_selected: if current_tab == SetupTab::Password { "true" } else { "false" },
                        disabled: busy() && !sso_waiting(),
                        class: tab_btn_class(current_tab == SetupTab::Password),
                        onclick: move |_| {
                            if sso_waiting() {
                                cancel_browser_sso();
                            }
                            form_error.set(None);
                            user_chose_tab.set(true);
                            active_tab.set(SetupTab::Password);
                        },
                        IconKeyRound { size: 15 }
                        span { class: "truncate", "{t.setup_tab_password()}" }
                    }
                }

                // Active Tab Panel
                match current_tab {
                    SetupTab::BrowserSso => {
                        let provider_label = sso_provider.clone();
                        let button_text = match &provider_label {
                            Some(name) => t.setup_browser_btn_provider(name),
                            None => t.setup_browser_btn().to_string(),
                        };
                        let waiting_copy = match &provider_label {
                            Some(name) => t.setup_browser_waiting_provider_body(name),
                            None => t.setup_browser_waiting_body().to_string(),
                        };
                        rsx! {
                            if sso_waiting() {
                                div {
                                    role: "status",
                                    aria_live: "polite",
                                    class: "p-4 rounded-[12px] bg-beet-surface-low border border-beet-border-default text-center space-y-3",
                                    div { class: "inline-flex items-center gap-2 text-[14.5px] font-semibold text-beet-text-primary",
                                        IconLoader { size: 16, class: "text-beet-leaf-text".to_string() }
                                        span { "{t.setup_browser_waiting_title()}" }
                                    }
                                    p { class: "text-[12.5px] text-beet-text-secondary leading-[1.45]",
                                        "{waiting_copy}"
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center justify-center h-9 px-4 rounded-[9px] bg-beet-surface border border-beet-border-default text-[13px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high cursor-pointer",
                                        onclick: move |_| cancel_browser_sso(),
                                        "{t.settings_cancel()}"
                                    }
                                }
                            } else {
                                div { class: "space-y-3",
                                    button {
                                        r#type: "button",
                                        disabled: busy() || soulbeet_url().trim().is_empty(),
                                        class: "{primary_btn_class}",
                                        onclick: move |_| {
                                            if busy() {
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
                                            form_error.set(None);
                                            busy.set(true);
                                            sso_waiting.set(true);

                                            spawn(async move {
                                                let result = run_desktop_browser_sign_in(&url, &device_name, rx, active_locale).await;
                                                if *sso_gen.peek() != my_gen {
                                                    return;
                                                }
                                                sso_cancel.set(None);
                                                sso_waiting.set(false);
                                                busy.set(false);
                                                match result {
                                                    Ok((resolved_base, exchanged)) => {
                                                        if exchanged.password_change_required {
                                                            form_error.set(Some(
                                                                t.setup_default_password_error().to_string(),
                                                            ));
                                                            return;
                                                        }
                                                        let (next_cfg, boot) = apply_native_exchange_to_config(
                                                            base_cfg,
                                                            resolved_base,
                                                            exchanged,
                                                        );
                                                        studio.connect_with_config(next_cfg, Some(boot), player);
                                                    }
                                                    Err(err) => {
                                                        form_error.set(Some(err));
                                                    }
                                                }
                                            });
                                        },
                                        IconGlobe { size: 17 }
                                        span { "{button_text}" }
                                    }
                                    p { class: "text-[12.5px] text-beet-text-tertiary leading-[1.45]",
                                        "{t.setup_browser_hint()}"
                                    }
                                    if sso_checked_and_absent {
                                        p { class: "text-[12px] text-beet-gold leading-[1.45]",
                                            "{t.setup_browser_not_detected()}"
                                        }
                                    }
                                }
                            }
                        }
                    }

                    SetupTab::PairingCode => rsx! {
                        form {
                            class: "space-y-3",
                            onsubmit: move |evt: Event<FormData>| {
                                evt.prevent_default();
                                if busy() {
                                    return;
                                }
                                let url_hint = soulbeet_url();
                                let raw_code = pairing_input();
                                let base_cfg = studio.config.peek().clone();
                                let device_name = base_cfg.device_name.clone();
                                form_error.set(None);
                                busy.set(true);

                                spawn(async move {
                                    let res = redeem_pairing_input(&url_hint, &raw_code, &device_name).await;
                                    busy.set(false);
                                    match res {
                                        Ok((resolved_base, exchanged)) => {
                                            if exchanged.password_change_required {
                                                form_error.set(Some(
                                                    t.setup_default_password_pair_error().to_string(),
                                                ));
                                                return;
                                            }
                                            let (next_cfg, boot) = apply_native_exchange_to_config(
                                                base_cfg,
                                                resolved_base,
                                                exchanged,
                                            );
                                            studio.connect_with_config(next_cfg, Some(boot), player);
                                        }
                                        Err(err) => {
                                            form_error.set(Some(err));
                                        }
                                    }
                                });
                            },
                            p { class: "text-[13px] text-beet-text-secondary leading-[1.45]",
                                "{t.setup_pairing_instructions_prefix()}"
                                span { class: "font-semibold text-beet-text-primary", "{t.setup_pairing_instructions_path()}" }
                                "."
                            }
                            input {
                                r#type: "text",
                                autocapitalize: "characters",
                                "autocorrect": "off",
                                spellcheck: "false",
                                disabled: busy(),
                                value: "{pairing_input}",
                                placeholder: "K7P4-M9X2",
                                aria_label: "{t.setup_pairing_input_aria()}",
                                class: "w-full h-[52px] px-4 rounded-[10px] bg-beet-surface-low border border-beet-border-default tabular-nums-mono text-[19px] font-semibold tracking-[0.14em] text-center text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none disabled:opacity-60",
                                oninput: move |evt| {
                                    form_error.set(None);
                                    pairing_input.set(evt.value());
                                },
                            }
                            button {
                                r#type: "submit",
                                disabled: busy() || pairing_input().trim().is_empty(),
                                class: "{primary_btn_class}",
                                if busy() {
                                    IconLoader { size: 16 }
                                    span { "{t.setup_pairing_submitting()}" }
                                } else {
                                    IconQrCode { size: 17 }
                                    span { "{t.setup_pairing_submit()}" }
                                }
                            }
                            p { class: "text-[12px] text-beet-text-tertiary leading-[1.4]",
                                "{t.setup_pairing_hint()}"
                            }
                        }
                    },

                    SetupTab::Password => rsx! {
                        form {
                            class: "space-y-3",
                            onsubmit: move |evt: Event<FormData>| {
                                evt.prevent_default();
                                if busy() {
                                    return;
                                }
                                let sb_url = soulbeet_url().trim().trim_end_matches('/').to_string();
                                let uname = login_username().trim().to_string();
                                let pass = login_password();
                                let base_cfg = studio.config.peek().clone();

                                if sb_url.is_empty() || uname.is_empty() || pass.is_empty() {
                                    form_error.set(Some(
                                        t.setup_password_missing_fields().to_string(),
                                    ));
                                    return;
                                }

                                form_error.set(None);
                                busy.set(true);
                                spawn(async move {
                                    let mut next = base_cfg;
                                    match login_with_password(&sb_url, &uname, &pass).await {
                                        Ok(res) => {
                                            if res.password_change_required {
                                                form_error.set(Some(
                                                    t.setup_default_password_error().to_string(),
                                                ));
                                                busy.set(false);
                                                return;
                                            }
                                            next.soulbeet_base_url = Some(sb_url);
                                            next.auth_kind = DesktopAuthKind::SessionCookie;
                                            next.auth_token = Some(res.session_cookie);
                                            next.navidrome = None;
                                        }
                                        Err(err) => {
                                            form_error.set(Some(err));
                                            busy.set(false);
                                            return;
                                        }
                                    }

                                    match verify_desktop_config(&next).await {
                                        Ok(boot) => {
                                            busy.set(false);
                                            studio.connect_with_config(next, boot, player);
                                        }
                                        Err(err) => {
                                            form_error.set(Some(err));
                                            busy.set(false);
                                        }
                                    }
                                });
                            },
                            div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2.5",
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "{t.auth_username_label()}" }
                                    input {
                                        r#type: "text",
                                        value: "{login_username}",
                                        placeholder: "alice",
                                        autocomplete: "username",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        disabled: busy(),
                                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                        oninput: move |evt| login_username.set(evt.value()),
                                    }
                                }
                                label { class: "block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "{t.auth_password_label()}" }
                                    input {
                                        r#type: "password",
                                        value: "{login_password}",
                                        placeholder: "••••••••",
                                        autocomplete: "current-password",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        disabled: busy(),
                                        class: "w-full h-10 px-3 rounded-[8px] bg-beet-surface-low border border-beet-border-default text-[14px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                        oninput: move |evt| login_password.set(evt.value()),
                                    }
                                }
                            }
                            button {
                                r#type: "submit",
                                disabled: busy(),
                                class: "{primary_btn_class}",
                                if busy() {
                                    IconLoader { size: 16 }
                                    span { "{t.setup_password_submitting()}" }
                                } else {
                                    IconCheck { size: 16 }
                                    span { "{t.setup_password_submit()}" }
                                }
                            }
                        }
                    },
                }

                // Collapsed Advanced Disclosure (Direct music server / manual access token)
                div { class: "border-t border-beet-border-subtle pt-3.5 space-y-3",
                    button {
                        r#type: "button",
                        aria_expanded: if advanced_open() { "true" } else { "false" },
                        class: "inline-flex items-center gap-1.5 text-[12px] font-medium text-beet-text-tertiary hover:text-beet-text-secondary cursor-pointer transition-colors",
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
                        div { class: "p-4 rounded-[12px] bg-beet-surface-low border border-beet-border-subtle space-y-4",
                            p { class: "text-[12px] text-beet-text-secondary leading-[1.45]",
                                "{t.setup_advanced_hint()}"
                            }

                            div { class: "grid grid-cols-1 sm:grid-cols-3 gap-2.5",
                                label { class: "sm:col-span-2 block space-y-1",
                                    span { class: "text-[12px] text-beet-text-secondary", "{t.setup_advanced_token_label()}" }
                                    input {
                                        r#type: "password",
                                        autocapitalize: "none",
                                        "autocorrect": "off",
                                        spellcheck: "false",
                                        disabled: busy(),
                                        value: "{auth_token}",
                                        placeholder: "{t.setup_advanced_token_placeholder()}",
                                        class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled focus:border-beet-leaf-solid outline-none",
                                        oninput: move |evt| auth_token.set(evt.value()),
                                    }
                                }
                                div { class: "space-y-1",
                                    label {
                                        r#for: "desktop-setup-auth-kind",
                                        class: "block text-[12px] text-beet-text-secondary",
                                        "{t.setup_advanced_credential_type()}"
                                    }
                                    StudioSelect {
                                        id: "desktop-setup-auth-kind",
                                        name: "auth_kind",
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

                            div { class: "pt-3 border-t border-beet-border-subtle space-y-2.5",
                                p { class: "text-[12.5px] font-semibold text-beet-text-primary",
                                    "{t.setup_advanced_direct_title()}"
                                }
                                div { class: "grid grid-cols-1 sm:grid-cols-2 gap-2.5",
                                    label { class: "block space-y-1",
                                        span { class: "text-[12px] text-beet-text-secondary", "{t.setup_advanced_music_server_url()}" }
                                        input {
                                            r#type: "url",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            disabled: busy(),
                                            value: "{nav_url}",
                                            placeholder: "https://navidrome.example.com",
                                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                            oninput: move |evt| nav_url.set(evt.value()),
                                        }
                                    }
                                    label { class: "block space-y-1",
                                        span { class: "text-[12px] text-beet-text-secondary", "{t.auth_username_label()}" }
                                        input {
                                            r#type: "text",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            disabled: busy(),
                                            value: "{nav_user}",
                                            placeholder: "listener",
                                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                            oninput: move |evt| nav_user.set(evt.value()),
                                        }
                                    }
                                    label { class: "block space-y-1",
                                        span { class: "text-[12px] text-beet-text-secondary", "{t.setup_advanced_server_token()}" }
                                        input {
                                            r#type: "password",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            disabled: busy(),
                                            value: "{nav_token}",
                                            placeholder: "{t.setup_advanced_server_token_placeholder()}",
                                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                            oninput: move |evt| nav_token.set(evt.value()),
                                        }
                                    }
                                    label { class: "block space-y-1",
                                        span { class: "text-[12px] text-beet-text-secondary", "{t.setup_advanced_server_salt()}" }
                                        input {
                                            r#type: "text",
                                            autocapitalize: "none",
                                            "autocorrect": "off",
                                            spellcheck: "false",
                                            disabled: busy(),
                                            value: "{nav_salt}",
                                            placeholder: "{t.setup_advanced_server_salt_placeholder()}",
                                            class: "w-full h-9 px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default text-[13px] text-beet-text-primary placeholder:text-beet-text-disabled outline-none",
                                            oninput: move |evt| nav_salt.set(evt.value()),
                                        }
                                    }
                                }
                            }

                            button {
                                r#type: "button",
                                disabled: busy(),
                                class: "w-full inline-flex items-center justify-center gap-2 h-10 px-4 rounded-[10px] bg-beet-surface-high border border-beet-border-default text-[13px] font-semibold text-beet-text-primary hover:bg-beet-surface-highest cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed",
                                onclick: move |_| {
                                    if busy() {
                                        return;
                                    }
                                    let sb_url = soulbeet_url().trim().trim_end_matches('/').to_string();
                                    let raw_tok = auth_token();
                                    let akind = auth_kind();
                                    let nu = nav_url().trim().trim_end_matches('/').to_string();
                                    let nuser = nav_user().trim().to_string();
                                    let ntok = nav_token().trim().to_string();
                                    let nsalt = nav_salt().trim().to_string();
                                    let base_cfg = studio.config.peek().clone();

                                    form_error.set(None);
                                    busy.set(true);
                                    spawn(async move {
                                        let mut next = base_cfg;
                                        let normalized_tok = normalize_auth_token(&raw_tok, akind);
                                        next.soulbeet_base_url =
                                            (!sb_url.is_empty()).then_some(sb_url);
                                        next.auth_token =
                                            (!normalized_tok.is_empty()).then_some(normalized_tok);
                                        next.auth_kind = akind;
                                        next.navidrome = if !nu.is_empty() && !nuser.is_empty() {
                                            Some(NavidromeCredentials {
                                                base_url: nu,
                                                username: nuser,
                                                subsonic_salt: nsalt,
                                                subsonic_token: ntok,
                                                api_version: "1.16.1".to_string(),
                                                client_name: "Soulbeet".to_string(),
                                            })
                                        } else {
                                            None
                                        };

                                        if !next.is_configured() {
                                            form_error.set(Some(
                                                t.setup_advanced_missing_fields().to_string(),
                                            ));
                                            busy.set(false);
                                            return;
                                        }

                                        match verify_desktop_config(&next).await {
                                            Ok(boot) => {
                                                busy.set(false);
                                                studio.connect_with_config(next, boot, player);
                                            }
                                            Err(err) => {
                                                form_error.set(Some(err));
                                                busy.set(false);
                                            }
                                        }
                                    });
                                },
                                if busy() {
                                    IconLoader { size: 15 }
                                    span { "{t.setup_advanced_verifying()}" }
                                } else {
                                    IconCheck { size: 15 }
                                    span { "{t.setup_advanced_submit()}" }
                                }
                            }
                        }
                    }
                }

                // Footer note
                div { class: "flex items-center gap-2 text-[12px] text-beet-text-tertiary pt-1",
                    IconMusic { size: 14, class: "text-beet-leaf-text".to_string() }
                    span { "{t.setup_footer_features()}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_open_http;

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
