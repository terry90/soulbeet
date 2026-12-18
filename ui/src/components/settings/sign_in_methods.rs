//! How the signed-in user signs in: their password, single sign-on, and the
//! Navidrome login Soulbeet uses for them.

use api::auth::{PasswordProof, SignInMethods, SsoLinkResult};
use api::{change_password, connect_navidrome, start_sso_link, unlink_sso};
use dioxus::prelude::*;
use shared::system::NavidromeStatus;
use soulbeet_i18n::Translator;

use super::panel::{
    Messages, SecretInput, FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS, PRIMARY_BUTTON_CLASS,
    REMOVE_BUTTON_CLASS,
};
use crate::auth::use_auth;
use crate::components::friendly_error;
use crate::{submitted_text, use_i18n};

const NOTE_CLASS: &str = "text-[13px] leading-[1.4] text-beet-text-secondary";

/// The keys the password forms submit their fields under.
const CURRENT_PASSWORD: &str = "current-password";
const NEW_PASSWORD: &str = "new-password";
const CONFIRM_PASSWORD: &str = "confirm-password";

fn sso_link_result_message(result: SsoLinkResult, t: Translator) -> &'static str {
    match result {
        SsoLinkResult::Linked => t.settings_sso_result_linked(),
        SsoLinkResult::AlreadyLinked => t.settings_sso_result_already_linked(),
        SsoLinkResult::IdentityTaken => t.settings_sso_result_identity_taken(),
        SsoLinkResult::SessionChanged => t.settings_sso_result_session_changed(),
        SsoLinkResult::Denied => t.settings_sso_result_denied(),
        SsoLinkResult::Failed => t.settings_sso_result_failed(),
    }
}

fn localized_sso_unlink_advice(navidrome: bool, t: Translator) -> &'static str {
    if navidrome {
        t.settings_sso_unlink_advice_navidrome()
    } else {
        t.settings_sso_unlink_advice_no_navidrome()
    }
}

/// What the link that came back from the provider says, as the panel's
/// first error or success text.
fn link_messages(result: Option<SsoLinkResult>, t: Translator) -> (String, String) {
    match result {
        None => (String::new(), String::new()),
        Some(SsoLinkResult::Linked) => (
            String::new(),
            sso_link_result_message(SsoLinkResult::Linked, t).into(),
        ),
        Some(failed) => (sso_link_result_message(failed, t).into(), String::new()),
    }
}

/// The hint of the field that takes the account's password before a link or
/// a new password, or `None` when the account has no password to give.
fn password_placeholder(proof: PasswordProof, t: Translator) -> Option<&'static str> {
    match proof {
        PasswordProof::Password => Some(t.settings_password_current_label()),
        PasswordProof::NavidromePassword => Some(t.settings_password_navidrome_placeholder()),
        PasswordProof::NoPassword => None,
    }
}

/// The signed-in account's username, out of sight, so a password manager
/// fills in and saves the passwords beside it for that account.
#[component]
fn AccountName() -> Element {
    let username = use_auth().username().unwrap_or_default();
    rsx! {
      input {
        r#type: "text",
        hidden: true,
        readonly: true,
        autocomplete: "username",
        value: username,
      }
    }
}

/// Changes the signed-in user's password once they enter the one the login
/// form takes (`proof`), as a link asks: a session left open is not enough.
/// An account without one is told to ask an admin. `on_change` runs once the
/// password is changed: the account may now unlink single sign-on.
#[component]
pub(super) fn PasswordSection(proof: PasswordProof, on_change: EventHandler<()>) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut error = use_signal(String::new);
    let mut success = use_signal(String::new);
    let mut saving = use_signal(|| false);
    // Counts changed passwords: each one mounts the form again, empty.
    let mut changed = use_signal(|| 0u32);

    // Read from the form, which holds what a password manager filled in
    // without an input event.
    let change = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving.peek() {
            return;
        }
        let current = submitted_text(&e, CURRENT_PASSWORD);
        let password = submitted_text(&e, NEW_PASSWORD);
        let confirm = submitted_text(&e, CONFIRM_PASSWORD);
        error.set(String::new());
        success.set(String::new());
        if password.is_empty() {
            error.set(t.settings_password_empty_error().to_string());
            return;
        }
        if confirm.is_empty() {
            error.set(t.settings_password_confirm_error().to_string());
            return;
        }
        if confirm != password {
            error.set(t.settings_password_mismatch_error().to_string());
            return;
        }
        saving.set(true);
        spawn(async move {
            match auth.call(change_password(current, password)).await {
                Ok(()) => {
                    success.set(t.settings_password_updated().to_string());
                    changed += 1;
                    on_change.call(());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    rsx! {
      div { class: "space-y-3",
        div { class: "space-y-0.5",
          h3 { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_password_section()}" }
          p { class: "text-[12.5px] text-beet-text-secondary leading-[1.4]",
            "{t.settings_password_desc()}"
          }
        }
        Messages { error: error(), success: success() }
        if let Some(placeholder) = password_placeholder(proof, t) {
          for count in [changed()] {
            form { key: "{count}", method: "post", class: "space-y-3.5", onsubmit: change,
              AccountName {}
              div { class: "max-w-sm",
                label { r#for: "account-current-password", class: LABEL_CLASS, "{t.settings_password_current_label()}" }
                SecretInput {
                  id: "account-current-password",
                  name: CURRENT_PASSWORD,
                  placeholder,
                  aria_label: t.settings_password_current_label(),
                  autocomplete: "current-password",
                }
              }
              div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                div {
                  label { r#for: "account-new-password", class: LABEL_CLASS, "{t.settings_password_new_label()}" }
                  SecretInput {
                    id: "account-new-password",
                    name: NEW_PASSWORD,
                    placeholder: t.settings_password_new_label(),
                    aria_label: t.settings_password_new_label(),
                    autocomplete: "new-password",
                  }
                }
                div {
                  label { r#for: "account-confirm-password", class: LABEL_CLASS, "{t.settings_password_confirm_label()}" }
                  SecretInput {
                    id: "account-confirm-password",
                    name: CONFIRM_PASSWORD,
                    placeholder: t.settings_password_repeat_placeholder(),
                    aria_label: t.settings_password_confirm_label(),
                    autocomplete: "new-password",
                  }
                }
              }
              button {
                class: FORM_SECONDARY_BUTTON_CLASS,
                r#type: "submit",
                disabled: saving(),
                if saving() { "{t.settings_desktop_password_updating()}" } else { "{t.settings_password_change_btn()}" }
              }
            }
          }
        } else {
          p { class: NOTE_CLASS, "{t.settings_sso_no_password()}" }
        }
      }
    }
}

/// Links the account to the single sign-on provider, or removes the link.
/// Shows nothing while single sign-on is off and the account has no link.
/// `notice` holds how a link that just came back from the provider ended;
/// the section takes it, so it is shown once.
#[component]
pub(super) fn SingleSignOnSection(
    methods: SignInMethods,
    notice: Signal<Option<SsoLinkResult>>,
    on_change: EventHandler<()>,
) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut notice = notice;
    let result = use_hook(move || notice.write().take());
    let mut error = use_signal(|| link_messages(result, t).0);
    let mut success = use_signal(|| link_messages(result, t).1);
    let mut leaving = use_signal(|| false);

    let link = move |e: Event<FormData>| {
        e.prevent_default();
        if *leaving.peek() {
            return;
        }
        let password = submitted_text(&e, CURRENT_PASSWORD);
        error.set(String::new());
        success.set(String::new());
        leaving.set(true);
        spawn(async move {
            match auth.call(start_sso_link(password)).await {
                // A full page load: the provider's sign-in page, then back.
                Ok(url) => {
                    #[cfg(target_arch = "wasm32")]
                    if let Some(window) = web_sys::window() {
                        let _ = window.location().set_href(&url);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    let _ = url;
                }
                Err(e) => {
                    error.set(friendly_error(&e));
                    leaving.set(false);
                }
            }
        });
    };

    let unlink = move |_| async move {
        error.set(String::new());
        success.set(String::new());
        let Some(user_id) = auth.user_id() else {
            return;
        };
        match auth.call(unlink_sso(user_id)).await {
            Ok(()) => {
                success.set(t.settings_sso_unlinked().to_string());
                on_change.call(());
            }
            Err(e) => error.set(friendly_error(&e)),
        }
    };

    if methods.sso_name.is_none() && methods.sso_provider.is_none() {
        return rsx! {};
    }
    let provider = methods
        .sso_provider
        .clone()
        .unwrap_or_else(|| t.settings_sso_provider_fallback().to_string());

    rsx! {
      div { class: "space-y-3",
        h3 { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_sso_section()}" }
        Messages { error: error(), success: success() }
        if let Some(name) = methods.sso_name.clone() {
          div { class: "flex flex-col sm:flex-row sm:items-center justify-between gap-3",
            p { class: NOTE_CLASS, "{t.settings_sso_linked_to(&name, &provider)}" }
            if methods.password_proof != PasswordProof::NoPassword {
              button {
                r#type: "button",
                class: REMOVE_BUTTON_CLASS,
                onclick: unlink,
                "{t.settings_sso_unlink_btn()}"
              }
            }
          }
          if methods.password_proof == PasswordProof::NoPassword {
            p { class: NOTE_CLASS, "{localized_sso_unlink_advice(methods.navidrome, t)}" }
          }
        } else if let Some(placeholder) = password_placeholder(methods.password_proof, t) {
          p { class: NOTE_CLASS,
            "{t.settings_sso_link_prompt(&provider)}"
          }
          form { method: "post", class: "space-y-3", onsubmit: link,
            AccountName {}
            div { class: "max-w-sm",
              SecretInput {
                name: CURRENT_PASSWORD,
                placeholder,
                aria_label: t.settings_sso_password_aria(),
                autocomplete: "current-password",
              }
            }
            button {
              class: PRIMARY_BUTTON_CLASS,
              r#type: "submit",
              disabled: leaving(),
              "{t.settings_sso_link_btn()}"
            }
          }
        } else {
          p { class: NOTE_CLASS, "{t.settings_sso_no_password()}" }
        }
      }
    }
}

/// Connects the account to Navidrome with its Navidrome password, for
/// discovery and rating sync. Also how an account made through single
/// sign-on gets Navidrome, and how any account stores a changed password.
/// `on_change` runs once a password is stored: the account may now unlink
/// single sign-on.
#[component]
pub(super) fn NavidromeSection(on_change: EventHandler<()>) -> Element {
    let mut auth = use_auth();
    let t = use_i18n();
    let mut password = use_signal(String::new);
    let mut error = use_signal(String::new);
    let mut success = use_signal(String::new);
    let mut connecting = use_signal(|| false);

    let connect = move |e: Event<FormData>| {
        e.prevent_default();
        if *connecting.peek() {
            return;
        }
        error.set(String::new());
        success.set(String::new());
        connecting.set(true);
        spawn(async move {
            match auth.call(connect_navidrome(password())).await {
                Ok(()) => {
                    auth.set_navidrome_status(NavidromeStatus::Connected);
                    password.set(String::new());
                    success.set(t.settings_navidrome_creds_connected_msg().to_string());
                    on_change.call(());
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            connecting.set(false);
        });
    };

    let is_connected = auth.navidrome_status() == NavidromeStatus::Connected;
    let note = if is_connected {
        t.settings_navidrome_creds_note_connected()
    } else {
        t.settings_navidrome_creds_note_unlinked()
    };

    rsx! {
      div { class: "space-y-3",
        div { class: "space-y-0.5",
          h3 { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_navidrome_creds_section()}" }
          p { class: NOTE_CLASS, "{note}" }
        }
        Messages { error: error(), success: success() }
        form { method: "post", class: "flex flex-col sm:flex-row sm:items-end gap-3", onsubmit: connect,
          div { class: "flex-1 max-w-sm",
            label { r#for: "account-navidrome-password", class: LABEL_CLASS, "{t.settings_navidrome_creds_password_label()}" }
            SecretInput {
              id: "account-navidrome-password",
              value: password(),
              oninput: move |v| password.set(v),
              placeholder: t.settings_navidrome_creds_password_label(),
              aria_label: t.settings_navidrome_creds_password_label(),
            }
          }
          button {
            r#type: "submit",
            class: if is_connected { FORM_SECONDARY_BUTTON_CLASS } else { PRIMARY_BUTTON_CLASS },
            disabled: connecting(),
            if connecting() {
              "{t.settings_navidrome_creds_connecting()}"
            } else if is_connected {
              "{t.settings_navidrome_creds_update_btn()}"
            } else {
              "{t.settings_navidrome_creds_connect_btn()}"
            }
          }
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening_tag;
    use api::auth::sso_unlink_advice;

    /// `copies` sections, one after the other, sharing one notice
    /// `result`, as Settings mounts the section again on each visit.
    fn render_times(
        methods: SignInMethods,
        result: Option<SsoLinkResult>,
        copies: usize,
    ) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(methods, result, copies): (SignInMethods, Option<SsoLinkResult>, usize)| {
                let signed_out = use_signal(|| None);
                use_context_provider(|| crate::auth::Auth::new(signed_out));
                let notice = use_signal(|| result);
                rsx! {
                    for _ in 0..copies {
                        SingleSignOnSection { methods: methods.clone(), notice, on_change: |_| {} }
                    }
                }
            },
            (methods, result, copies),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render(methods: SignInMethods, result: Option<SsoLinkResult>) -> String {
        render_times(methods, result, 1)
    }

    fn offered() -> SignInMethods {
        SignInMethods {
            sso_provider: Some("Pocket ID".into()),
            ..SignInMethods::default()
        }
    }

    #[test]
    fn an_unlinked_account_is_offered_the_link_for_its_password() {
        let html = render(offered(), None);
        assert!(html.contains("Link this account to Pocket ID"), "{html}");
        let field = opening_tag(&html, "aria-label=\"Password to link single sign-on\"");
        for attribute in [
            "name=\"current-password\"",
            "autocomplete=\"current-password\"",
            "placeholder=\"Current password\"",
        ] {
            assert!(field.contains(attribute), "{attribute} in {field}");
        }
        assert!(!field.contains("value"), "{field}");
        // A form, so the browser fills it in apart from the other fields.
        assert!(
            opening_tag(&html, "<form").contains("method=\"post\""),
            "{html}"
        );
        assert!(
            opening_tag(&html, "autocomplete=\"username\"").contains("hidden"),
            "{html}"
        );
        assert!(html.contains("Link single sign-on"), "{html}");
        assert!(!html.contains("Unlink"), "{html}");

        // An account whose only password is its Navidrome one.
        let html = render(
            SignInMethods {
                password_proof: PasswordProof::NavidromePassword,
                ..offered()
            },
            None,
        );
        assert!(
            html.contains("placeholder=\"Your Navidrome password\""),
            "{html}"
        );
        assert!(html.contains("Link single sign-on"), "{html}");
    }

    /// What the advice to get a password from an admin says it costs.
    const LINK_AGAIN: &str =
        "If single sign-on is linked, that removes the link, so link it again from Settings after.";

    #[test]
    fn an_account_without_a_password_is_told_to_ask_an_admin() {
        let html = render(
            SignInMethods {
                password_proof: PasswordProof::NoPassword,
                ..offered()
            },
            None,
        );
        assert!(html.contains("Ask an admin to set one"), "{html}");
        assert!(html.contains(LINK_AGAIN), "{html}");
        assert!(!html.contains("Link single sign-on<"), "{html}");
        assert!(!html.contains("Current password"), "{html}");
    }

    #[test]
    fn nothing_shows_while_single_sign_on_is_off_and_unused() {
        assert_eq!(render(SignInMethods::default(), None), "");
    }

    #[test]
    fn a_linked_account_unlinks_only_when_it_keeps_a_way_in() {
        let linked = SignInMethods {
            sso_name: Some("ann@id".into()),
            password_proof: PasswordProof::NoPassword,
            ..offered()
        };
        let html = render(linked.clone(), None);
        // The identity the provider vouched for, so the user can check it.
        assert!(html.contains("Linked to ann@id at Pocket ID."), "{html}");
        // An account that cannot unlink has no password, so it is told what
        // it can do: connect Navidrome only when that is set up.
        assert!(html.contains(sso_unlink_advice(false)), "{html}");
        assert!(!html.contains(">Unlink<"), "{html}");
        let html = render(
            SignInMethods {
                navidrome: true,
                ..linked.clone()
            },
            None,
        );
        assert!(html.contains(sso_unlink_advice(true)), "{html}");
        assert!(!html.contains(">Unlink<"), "{html}");

        // A password the login form takes is the way in that unlinking keeps.
        for password_proof in [PasswordProof::Password, PasswordProof::NavidromePassword] {
            let html = render(
                SignInMethods {
                    password_proof,
                    navidrome: true,
                    ..linked.clone()
                },
                None,
            );
            assert!(html.contains(">Unlink<"), "{html}");
            assert!(!html.contains("To unlink single sign-on"), "{html}");
        }
    }

    fn signed_in_as_ann(status: NavidromeStatus) -> Signal<Option<api::auth::AuthResponse>> {
        use_signal(|| {
            Some(api::auth::AuthResponse {
                username: "ann".into(),
                user_id: "u1".into(),
                navidrome_status: status,
                role: Default::default(),
                rename_allowed: false,
                password_change_required: false,
            })
        })
    }

    fn password_dom(proof: PasswordProof) -> VirtualDom {
        VirtualDom::new_with_props(
            |proof: PasswordProof| {
                let signed_in = signed_in_as_ann(NavidromeStatus::NotLinked);
                use_context_provider(|| crate::auth::Auth::new(signed_in));
                rsx! {
                    PasswordSection { proof, on_change: |_| {} }
                }
            },
            proof,
        )
    }

    fn render_password(proof: PasswordProof) -> String {
        let mut dom = password_dom(proof);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_new_password_takes_the_current_one() {
        let html = render_password(PasswordProof::Password);
        // A password manager fills in the current one and offers to save the
        // new one, both for the signed-in account.
        assert!(
            opening_tag(&html, "<form").contains("method=\"post\""),
            "{html}"
        );
        let account = opening_tag(&html, "autocomplete=\"username\"");
        assert!(account.contains("value=\"ann\""), "{account}");
        assert!(account.contains("hidden"), "{account}");
        assert!(account.contains("type=\"text\""), "{account}");
        for (label, name, autocomplete) in [
            ("Current password", CURRENT_PASSWORD, "current-password"),
            ("New password", NEW_PASSWORD, "new-password"),
        ] {
            let field = opening_tag(&html, &format!("aria-label=\"{label}\""));
            for attribute in [
                format!("name=\"{name}\""),
                format!("autocomplete=\"{autocomplete}\""),
                format!("placeholder=\"{label}\""),
                "type=\"password\"".to_string(),
            ] {
                assert!(field.contains(&attribute), "{attribute} in {field}");
            }
            assert!(!field.contains("value"), "{field}");
        }
        assert!(html.contains(">Change Password<"), "{html}");

        let html = render_password(PasswordProof::NavidromePassword);
        assert!(
            html.contains("placeholder=\"Your Navidrome password\""),
            "{html}"
        );
        assert!(html.contains(">Change Password<"), "{html}");

        // Without one, an admin sets it, which costs the account its single
        // sign-on link.
        let html = render_password(PasswordProof::NoPassword);
        assert!(
            html.contains("This account has no password. Ask an admin to set one"),
            "{html}"
        );
        assert!(html.contains(LINK_AGAIN), "{html}");
        assert!(!html.contains("Change Password"), "{html}");
        assert!(!html.contains("New password"), "{html}");
    }

    #[test]
    fn a_change_reads_the_form_when_submitted() {
        let mut dom = password_dom(PasswordProof::Password);
        let submits = crate::listeners(&mut dom, "submit");
        assert_eq!(submits.len(), 1);
        // A current password filled in, no new one: refused before any request.
        let browser_submits = crate::submit_form(
            &mut dom,
            submits[0],
            &[(CURRENT_PASSWORD, "from the vault"), (NEW_PASSWORD, "")],
        );
        assert!(!browser_submits);
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Password cannot be empty"), "{html}");
    }

    fn render_navidrome(status: NavidromeStatus) -> String {
        let mut dom = VirtualDom::new_with_props(
            |status: NavidromeStatus| {
                let signed_in = signed_in_as_ann(status);
                use_context_provider(|| crate::auth::Auth::new(signed_in));
                rsx! {
                    NavidromeSection { on_change: |_| {} }
                }
            },
            status,
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn an_account_without_navidrome_is_asked_for_its_navidrome_password() {
        let html = render_navidrome(NavidromeStatus::NotLinked);
        assert!(
            html.contains("Enter your Navidrome password to use discovery"),
            "{html}"
        );
        assert!(html.contains("aria-label=\"Navidrome password\""), "{html}");
        assert!(html.contains(">Connect Navidrome<"), "{html}");

        let html = render_navidrome(NavidromeStatus::Connected);
        assert!(html.contains("Connected."), "{html}");
        assert!(html.contains(">Update Credentials<"), "{html}");
    }

    #[test]
    fn the_outcome_of_a_link_is_shown() {
        let html = render(offered(), Some(SsoLinkResult::IdentityTaken));
        assert!(
            html.contains(SsoLinkResult::IdentityTaken.message()),
            "{html}"
        );
        let linked = SignInMethods {
            sso_name: Some("ann@id".into()),
            ..offered()
        };
        let html = render(linked, Some(SsoLinkResult::Linked));
        assert!(html.contains(SsoLinkResult::Linked.message()), "{html}");
    }

    #[test]
    fn the_outcome_of_a_link_is_shown_once() {
        let message = SsoLinkResult::IdentityTaken.message();
        let html = render_times(offered(), Some(SsoLinkResult::IdentityTaken), 2);
        assert_eq!(html.matches(message).count(), 1, "{html}");
    }

    #[test]
    fn section_headings_are_h3_not_unassociated_labels() {
        let has_unassociated_label = |html: &str| {
            html.match_indices("<label").any(|(idx, _)| {
                let tag = &html[idx..html[idx..].find('>').map_or(html.len(), |end| idx + end)];
                !tag.contains("for=")
            })
        };

        let pw_html = render_password(PasswordProof::Password);
        assert!(pw_html.contains("<h3"), "{pw_html}");
        assert!(!has_unassociated_label(&pw_html), "{pw_html}");

        let sso_html = render(offered(), None);
        assert!(sso_html.contains("<h3"), "{sso_html}");
        assert!(!has_unassociated_label(&sso_html), "{sso_html}");

        let nd_html = render_navidrome(NavidromeStatus::NotLinked);
        assert!(nd_html.contains("<h3"), "{nd_html}");
        assert!(!has_unassociated_label(&nd_html), "{nd_html}");
    }
}
