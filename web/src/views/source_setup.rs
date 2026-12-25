//! Server-wide music sources, on first use and in Connections.

use api::{SourceSetupRequest, SourceSetupState};
use dioxus::prelude::*;
use shared::backends::{BackendMeta, AIRDCPP, ARCHIVE, GDSTUDIO, SLSKD, YTDLP};
use ui::{
    submitted_text, use_auth, use_i18n, Autofill, ChangingWords, Checkbox, FieldLook,
    IconChevronDown, IconRefreshCw, SecretInput, SegmentOption, SegmentedControl, SignInButton,
    TextInput, Translator, FOCUS_RING,
};

const HINT: &str = "text-[13px] leading-[20px] text-beet-text-secondary";
const LINK: &str = "inline-flex min-h-[44px] min-w-[44px] max-w-full items-center justify-center gap-[8px] rounded-[8px] text-[13px] leading-[20px] font-semibold text-beet-leaf-text hover:underline cursor-pointer disabled:cursor-wait";
const NAME: &str = "setup-soulseek-name";
const PASSWORD: &str = "setup-soulseek-password";
const NICK: &str = "setup-direct-name";
const HUB: &str = "setup-direct-hub";

fn selected(enabled: &[String], source: BackendMeta) -> bool {
    enabled.iter().any(|id| id == source.id)
}

fn error_text(t: Translator, code: &str) -> &'static str {
    match code {
        "changed" => t.setup_account_changed(),
        "missing_login" => t.setup_missing_login(),
        "login" => t.setup_login_error(),
        "connection" => t.setup_connection_error(),
        "sharing" => t.setup_sharing_error(),
        "storage" => t.setup_storage_error(),
        "direct" => t.setup_direct_error(),
        "direct_hub" => t.setup_hub_error(),
        "unavailable" => t.setup_sources_unavailable(),
        _ => t.setup_source_error(),
    }
}

fn prepare(
    mut request: SourceSetupRequest,
    editing: bool,
) -> Result<SourceSetupRequest, &'static str> {
    let soulseek = selected(&request.enabled, SLSKD);
    request.share &= soulseek;
    if soulseek && editing {
        request.username = request.username.trim().into();
        if request.username.is_empty() || request.password.trim().is_empty() {
            return Err("missing_login");
        }
    } else {
        request.username.clear();
        request.password.clear();
    }
    if selected(&request.enabled, AIRDCPP) {
        request.nickname = request.nickname.trim().into();
        request.hub = request.hub.trim().into();
        if request.nickname.is_empty() || request.hub.is_empty() {
            return Err("direct_hub");
        }
    } else {
        request.nickname.clear();
        request.hub.clear();
    }
    Ok(request)
}

#[component]
pub fn SourceSetup(state: SourceSetupState, on_saved: EventHandler<SourceSetupState>) -> Element {
    let t = use_i18n();
    let auth = use_auth();
    let mut stored = use_signal(|| state.clone());
    let mut error = use_signal(|| state.error.clone());
    let mut saving = use_signal(|| false);
    let mut refreshing = use_signal(|| false);
    let enabled = use_signal(|| state.enabled.clone());
    let mut sharing = use_signal(|| state.soulseek.sharing);
    let mut editing = use_signal(|| state.soulseek.username.is_none());
    let mut before_edit = use_signal(|| false);
    let mut more = use_signal(|| {
        [YTDLP, GDSTUDIO, AIRDCPP]
            .into_iter()
            .any(|s| selected(&state.enabled, s))
    });
    let current = stored();
    let choices = enabled();
    let stopping = current.enabled.iter().any(|id| !choices.contains(id));
    let label = match (state.pending, choices.is_empty()) {
        (false, _) => t.settings_library_save_changes(),
        (true, true) => t.setup_local_only(),
        (true, false) => t.setup_start(),
    };
    let mut update = move |updated: SourceSetupState| {
        // A credential change or a folder change can withdraw a share
        // even when a different part of the save failed.
        let changed_login = stored.peek().soulseek.username != updated.soulseek.username;
        if changed_login || stored.peek().soulseek.sharing != updated.soulseek.sharing {
            sharing.set(updated.soulseek.sharing);
            before_edit.set(false);
        }
        if changed_login {
            editing.set(updated.soulseek.username.is_none());
        }
        error.set(updated.error.clone());
        stored.set(updated);
    };
    let submit = move |e: FormEvent| {
        e.prevent_default();
        if *saving.peek() || *refreshing.peek() {
            return;
        }
        let request = SourceSetupRequest {
            enabled: enabled(),
            username: submitted_text(&e, NAME),
            password: submitted_text(&e, PASSWORD),
            share: sharing(),
            expected_username: stored.peek().soulseek.username.clone(),
            expected_sharing: stored.peek().soulseek.sharing,
            nickname: submitted_text(&e, NICK),
            hub: submitted_text(&e, HUB),
        };
        let request = match prepare(request, editing()) {
            Ok(request) => request,
            Err(reason) => {
                if reason == "direct_hub" {
                    more.set(true);
                }
                error.set(Some(reason.into()));
                return;
            }
        };
        saving.set(true);
        error.set(None);
        spawn(async move {
            let result = auth.call(api::save_source_setup(request)).await;
            saving.set(false);
            match result {
                Ok(updated) if updated.error.is_none() => on_saved.call(updated),
                Ok(updated) => {
                    if matches!(updated.error.as_deref(), Some("direct" | "direct_hub")) {
                        more.set(true);
                    }
                    update(updated);
                }
                Err(_) => {
                    // The save may have reached slskd even if the reply was lost.
                    before_edit.set(false);
                    sharing.set(false);
                    error.set(Some("source".into()));
                }
            }
        });
    };
    let refresh = move |_| {
        if *saving.peek() || *refreshing.peek() {
            return;
        }
        refreshing.set(true);
        spawn(async move {
            match auth.call(api::get_source_setup()).await {
                Ok(Some(updated)) => update(updated),
                _ => error.set(Some("unavailable".into())),
            }
            refreshing.set(false);
        });
    };
    let show_youtube = current.youtube_available || selected(&current.enabled, YTDLP);
    let has_account = current.soulseek.username.is_some();
    let extra_names = [YTDLP, GDSTUDIO, AIRDCPP]
        .into_iter()
        .filter(|&source| selected(&choices, source))
        .map(|source| source.name)
        .collect::<Vec<_>>()
        .join(", ");

    rsx! {
        form {
            id: "source-setup",
            method: "post",
            aria_labelledby: "setup-source-title",
            class: "@container mx-auto w-full max-w-[640px] min-w-0 rounded-[16px] border border-beet-border-default bg-beet-surface-low font-display text-beet-text-primary [overflow-wrap:anywhere]",
            onsubmit: submit,
            oninput: move |_| error.set(None),
            div { class: "p-[16px] @min-[480px]:p-[24px]",
                h2 { id: "setup-source-title", class: "text-[22px] leading-[28px] tracking-tight font-bold text-balance @min-[480px]:text-[24px]",
                    "{t.setup_choose_sources()}"
                }
                p { class: "mt-[8px] {HINT}", "{t.setup_source_hint()}" }
                fieldset {
                    class: "mt-[16px] min-w-0 divide-y divide-beet-border-subtle border-y border-beet-border-subtle",
                    disabled: saving() || refreshing(),
                    SourceRow {
                        source: SLSKD, enabled, hint: t.setup_soulseek_hint(),
                        on_disable: move |_| {
                            sharing.set(false);
                            before_edit.set(false);
                        },
                        online: has_account.then_some(current.soulseek.connected),
                        SoulseekLogin {
                            key: "{current.soulseek.username:?}",
                            editing: editing(),
                            on_method_change: move |_| sharing.set(false),
                            on_toggle: move |_| {
                                // Consent belongs to the login it was given for.
                                // Cancelling must never reinstate a withdrawn grant.
                                if editing() {
                                    sharing.set(before_edit() && stored.peek().soulseek.sharing);
                                } else {
                                    before_edit.set(sharing());
                                    sharing.set(false);
                                }
                                editing.toggle();
                                if matches!(error.peek().as_deref(), Some("login" | "missing_login" | "connection")) {
                                    error.set(None);
                                }
                            },
                            username: current.soulseek.username.clone(),
                            connected: current.soulseek.connected,
                        }
                        Choice {
                            id: "setup-soulseek-share",
                            label: t.setup_share(),
                            hint: t.setup_share_hint(),
                            checked: sharing(),
                            on_change: move |yes| sharing.set(yes),
                        }
                        if has_account {
                            div { class: "flex flex-wrap items-center justify-between gap-x-[12px]",
                                p { id: "setup-soulseek-sharing", role: "status", class: "{HINT}",
                                    class: if current.soulseek.sharing != sharing() { "invisible" },
                                    if !current.soulseek.sharing {
                                        "{t.setup_sharing_off()}"
                                    } else if let Some(count) = current.soulseek.shared_files {
                                        "{t.setup_sharing_count(count)}"
                                    } else {
                                        "{t.setup_indexing()}"
                                    }
                                }
                                button {
                                    r#type: "button", class: "{LINK} {FOCUS_RING}",
                                    onclick: refresh,
                                    IconRefreshCw { size: 16, class: if refreshing() { "animate-spin" } else { "" } }
                                    "{t.settings_common_refresh()}"
                                }
                            }
                        }
                    }
                    SourceRow {
                        source: ARCHIVE, enabled, hint: t.setup_archive_hint(),
                        link: t.settings_backends_archive_link(),
                    }
                    div {
                        button {
                            id: "setup-more-sources", r#type: "button",
                            class: "flex min-h-[48px] w-full items-center gap-[12px] text-start text-[14px] leading-[20px] font-semibold text-beet-text-secondary hover:text-beet-text-primary cursor-pointer {FOCUS_RING}",
                            aria_expanded: if more() { "true" } else { "false" },
                            aria_controls: "setup-extra-sources",
                            onclick: move |_| more.toggle(),
                            IconChevronDown { size: 20, class: if more() { "shrink-0 rotate-180" } else { "shrink-0" } }
                            span { class: "min-w-0", "{t.setup_more_sources()}" }
                            if !more() && !extra_names.is_empty() {
                                span { class: "ml-auto min-w-0 text-[13px] font-normal text-end text-beet-leaf-text", "{extra_names}" }
                            }
                        }
                        div { id: "setup-extra-sources", hidden: !more(), class: "divide-y divide-beet-border-subtle",
                            if show_youtube {
                                SourceRow {
                                    source: YTDLP, enabled, hint: t.setup_youtube_hint(),
                                    link: t.settings_backends_ytdlp_link(),
                                }
                            }
                            SourceRow {
                                source: GDSTUDIO, enabled, hint: t.setup_netease_hint(),
                                link: t.settings_backends_gdstudio_link(),
                            }
                            if current.direct_available || selected(&current.enabled, AIRDCPP) {
                                SourceRow {
                                    source: AIRDCPP, enabled, hint: t.settings_backends_airdcpp_about_3(),
                                    online: current.direct.hub.is_some().then_some(current.direct.connected),
                                    div { class: "grid grid-cols-1 gap-[12px] @min-[480px]:grid-cols-2",
                                        SetupField { id: NICK, label: t.setup_nickname(), initial: current.direct.nickname.clone() }
                                        SetupField { id: HUB, label: t.setup_hub(), initial: current.direct.hub.clone(), placeholder: "adcs://hub.example.org:411" }
                                    }
                                }
                            }
                        }
                    }
                }
                if stopping {
                    p { class: "mt-[16px] text-[13px] leading-[20px] text-beet-gold", "{t.setup_stopping()}" }
                }
                div { class: "mt-[20px]",
                    SignInButton {
                        id: "setup-save-sources",
                        label,
                        working_label: t.settings_common_saving(),
                        working: saving(),
                        disabled: refreshing(),
                    }
                }
                if let Some(code) = error() {
                    p {
                        role: "alert", tabindex: "-1",
                        class: "mt-[12px] text-[14px] leading-[20px] text-beet-crimson-text",
                        onmounted: move |event| async move {
                            let _ = event.set_focus(true).await;
                        },
                        "{error_text(t, &code)}"
                    }
                }
            }
        }
    }
}

#[component]
fn SourceRow(
    source: BackendMeta,
    mut enabled: Signal<Vec<String>>,
    hint: &'static str,
    #[props(default)] on_disable: Option<EventHandler<()>>,
    #[props(default)] online: Option<bool>,
    #[props(default)] link: Option<&'static str>,
    #[props(default)] children: Element,
) -> Element {
    let active = selected(&enabled.read(), source);
    let health = try_use_context::<ui::Health>();
    let connected = if source == SLSKD || source == AIRDCPP {
        online
    } else {
        health
            .and_then(|h| h.downloader(source.id))
            .map(|d| d.online)
    };
    rsx! {
        div { class: "min-w-0 py-[8px]",
            Choice {
                id: format!("setup-source-{}", source.id),
                label: source.name, hint, checked: active,
                online: connected.filter(|_| active),
                on_change: move |yes| {
                    if yes {
                        enabled.write().push(source.id.into());
                    } else {
                        if let Some(disable) = on_disable {
                            disable.call(());
                        }
                        enabled.write().retain(|id| id != source.id);
                    }
                },
            }
            if active {
                div { class: "min-w-0 pb-[4px] @min-[480px]:pl-[32px]",
                    if let (Some(label), Some((_, url))) = (link, source.link) {
                        a {
                            class: "{LINK} {FOCUS_RING}", href: url, target: "_blank",
                            rel: "noopener noreferrer", "{label}"
                        }
                    }
                    {children}
                }
            }
        }
    }
}

#[component]
fn Choice(
    id: String,
    label: &'static str,
    hint: &'static str,
    checked: bool,
    #[props(default)] online: Option<bool>,
    on_change: EventHandler<bool>,
) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            id: "{id}", r#type: "button", role: "checkbox",
            aria_checked: if checked { "true" } else { "false" },
            aria_label: label,
            aria_describedby: if online.is_some() {
                format!("{id}-hint {id}-status")
            } else {
                format!("{id}-hint")
            },
            class: "flex min-h-[44px] w-full items-start gap-[12px] text-start py-[8px] rounded-[8px] hover:text-beet-leaf-text cursor-pointer {FOCUS_RING}",
            onclick: move |_| on_change.call(!checked),
            Checkbox { is_selected: checked }
            span { class: "min-w-0",
                span { class: "flex flex-wrap items-center gap-x-[12px] text-[15px] leading-[20px] font-semibold",
                    "{label}"
                    if let Some(connected) = online {
                        span {
                            id: "{id}-status",
                            class: "text-[12px] font-medium",
                            class: if connected { "text-beet-leaf-text" } else { "text-beet-gold" },
                            if connected { "{t.settings_status_online()}" } else { "{t.settings_status_offline()}" }
                        }
                    }
                }
                span { id: "{id}-hint", class: "block mt-[4px] {HINT}", "{hint}" }
            }
        }
    }
}

#[component]
fn SetupField(
    id: &'static str,
    label: &'static str,
    #[props(default)] initial: Option<String>,
    #[props(default)] placeholder: &'static str,
) -> Element {
    rsx! {
        div { class: "min-w-0",
            label { r#for: id, class: "block mb-[4px] text-[13px] leading-[20px] font-medium", "{label}" }
            TextInput {
                id, name: id, look: FieldLook::Tall, class: "min-w-0",
                starts_with: initial, placeholder, autofill: Autofill::Off,
            }
        }
    }
}

#[component]
fn SoulseekLogin(
    editing: bool,
    on_toggle: EventHandler<()>,
    on_method_change: EventHandler<()>,
    username: Option<String>,
    connected: bool,
) -> Element {
    let t = use_i18n();
    let mut existing = use_signal(|| username.is_some());
    let mut password = use_signal(String::new);
    rsx! {
        div { class: "grid min-w-0 gap-[12px] pb-[8px]",
            p { class: "{HINT}", "{t.setup_soulseek_privacy()}" }
            if let Some(name) = &username {
                div { class: "flex flex-wrap items-center justify-between gap-x-[12px]",
                    p { id: "setup-soulseek-status", class: "{HINT}", "data-connected": "{connected}",
                        if connected { "{t.settings_session_signed_in_as(name)}" } else { "{name}" }
                    }
                    button {
                        id: "setup-soulseek-login", r#type: "button", class: "{LINK} {FOCUS_RING}",
                        onclick: move |_| {
                            on_toggle.call(());
                            password.set(String::new());
                        },
                        if editing { "{t.settings_cancel()}" } else { "{t.setup_change_login()}" }
                    }
                }
            }
            if editing {
                SegmentedControl {
                    aria_label: t.setup_method_aria(), full_width_mobile: true,
                    options: vec![
                        SegmentOption::new("new", t.setup_new_login()),
                        SegmentOption::new("existing", t.setup_existing_login()),
                    ],
                    value: if existing() { "existing" } else { "new" },
                    on_change: move |value| {
                        on_method_change.call(());
                        existing.set(value == "existing");
                        password.set(String::new());
                    },
                }
                p { class: "{HINT}",
                    if existing() { "{t.setup_existing_hint()}" } else { "{t.setup_new_hint()}" }
                }
                div { class: "grid grid-cols-1 gap-[12px] @min-[480px]:grid-cols-2",
                    SetupField {
                        key: "{existing}",
                        id: NAME, label: t.setup_nickname(),
                        initial: if existing() { username.clone() } else { None },
                    }
                    div { class: "min-w-0",
                        label { r#for: PASSWORD, class: "block mb-[4px] text-[13px] leading-[20px] font-medium", "{t.setup_soulseek_password()}" }
                        SecretInput {
                            id: PASSWORD, name: PASSWORD, value: password(),
                            autocomplete: Some(if existing() { "off" } else { "new-password" }),
                            oninput: move |value| password.set(value),
                        }
                        if !existing() {
                            PasswordAction { password }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn PasswordAction(mut password: Signal<String>) -> Element {
    let t = use_i18n();
    let mut copied = use_signal(|| None::<bool>);
    let mut failed = use_signal(|| false);
    use_effect(move || {
        let _ = password.read();
        copied.set(None);
        failed.set(false);
    });
    let generate = password.read().is_empty();
    let showing = match (generate, copied()) {
        (true, _) => t.setup_make_password(),
        (false, Some(true)) => t.settings_common_copied(),
        _ => t.settings_common_copy(),
    };
    rsx! {
        button {
            id: "setup-generate-password", r#type: "button", class: "{LINK} {FOCUS_RING}",
            aria_live: "polite",
            onclick: move |_| {
                failed.set(false);
                copied.set(None);
                spawn(async move {
                    let before = password();
                    if before.is_empty() {
                        let value = document::eval(
                            "const data = crypto.getRandomValues(new Uint8Array(18)); return btoa(String.fromCharCode(...data)).replaceAll('+','-').replaceAll('/','_');"
                        ).join::<String>().await;
                        match value {
                            Ok(secret) if password.peek().is_empty() => password.set(secret),
                            Ok(_) => {}
                            Err(_) => failed.set(true),
                        }
                    } else {
                        let ok = ui::copy_text_to_clipboard(&before).await;
                        if *password.peek() == before {
                            copied.set(Some(ok));
                        }
                    }
                });
            },
            ChangingWords {
                words: vec![t.setup_make_password().into(), t.settings_common_copy().into(), t.settings_common_copied().into()],
                showing,
            }
        }
        if failed() {
            p { role: "alert", class: "{HINT}", "{t.setup_generation_failed()}" }
        } else if copied() == Some(false) {
            p { role: "alert", class: "{HINT}", "{t.home_onboarding_mcp_copy_failed()}" }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(sources: &[BackendMeta]) -> SourceSetupRequest {
        SourceSetupRequest {
            enabled: sources.iter().map(|s| s.id.into()).collect(),
            username: "  my-name ".into(),
            password: "  keep spaces  ".into(),
            share: true,
            expected_username: None,
            expected_sharing: false,
            nickname: "  listener  ".into(),
            hub: " adcs://hub.example.org:411 ".into(),
        }
    }

    #[test]
    fn disabled_sources_never_send_autofill_or_share() {
        for request in [draft(&[]), draft(&[ARCHIVE])] {
            let ready = prepare(request, true).unwrap();
            assert!(ready.username.is_empty() && ready.password.is_empty());
            assert!(ready.nickname.is_empty() && ready.hub.is_empty());
            assert!(!ready.share);
        }
    }

    #[test]
    fn sharing_changes_do_not_replace_a_saved_login() {
        let ready = prepare(draft(&[SLSKD]), false).unwrap();
        assert!(ready.username.is_empty() && ready.password.is_empty());
        assert!(ready.share);
    }

    #[test]
    fn only_trim_names_and_addresses() {
        let ready = prepare(draft(&[SLSKD, AIRDCPP]), true).unwrap();
        assert_eq!(ready.username, "my-name");
        assert_eq!(ready.password, "  keep spaces  ");
        assert_eq!(ready.nickname, "listener");
        assert_eq!(ready.hub, "adcs://hub.example.org:411");
    }

    #[test]
    fn incomplete_connections_cannot_be_submitted() {
        let mut request = draft(&[SLSKD, AIRDCPP]);
        request.password = "  ".into();
        assert_eq!(prepare(request.clone(), true).err(), Some("missing_login"));
        request.hub.clear();
        assert_eq!(prepare(request, false).err(), Some("direct_hub"));
    }

    #[test]
    fn never_display_unexpected_server_details() {
        let t = Translator::default();
        assert_eq!(error_text(t, "private detail"), t.setup_source_error());
    }
}
