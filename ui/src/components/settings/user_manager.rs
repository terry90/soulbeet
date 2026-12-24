use api::auth::SsoLinkResult;
use api::{get_sign_in_methods, update_username};
use dioxus::prelude::*;

use super::panel::{
    LoadError, Loading, Messages, SettingList, SettingRow, SettingsSection,
    FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS,
};
use super::sign_in_methods::{NavidromeSection, PasswordSection, SingleSignOnSection};
use crate::auth::use_auth;
use crate::components::friendly_error;
use crate::{use_i18n, TextInput};

/// The signed-in user's own username, password and other ways to sign in,
/// for every role. `sso_notice` holds how a single sign-on link that just
/// came back from the provider ended, until it is shown.
#[component]
pub fn AccountPanel(sso_notice: Signal<Option<SsoLinkResult>>) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut sign_in_methods =
        use_resource(move || async move { auth.call(get_sign_in_methods()).await });
    let mut new_username = use_signal(|| "".to_string());
    let mut error = use_signal(|| "".to_string());
    let mut success_msg = use_signal(|| "".to_string());
    let mut saving = use_signal(|| false);

    let handle_rename = move |e: Event<FormData>| {
        e.prevent_default();
        if *saving.peek() {
            return;
        }
        error.set("".to_string());
        success_msg.set("".to_string());
        let raw_username = new_username();
        let username = raw_username.trim().to_string();
        if username.is_empty() {
            error.set(t.settings_account_username_empty().to_string());
            return;
        }
        saving.set(true);
        spawn(async move {
            match auth.call(update_username(username)).await {
                Ok(_) => {
                    success_msg.set(t.settings_account_username_updated().to_string());
                    if *new_username.peek() == raw_username {
                        new_username.set("".to_string());
                    }
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            saving.set(false);
        });
    };

    let current_username = auth
        .username()
        .unwrap_or_else(|| t.settings_account_fallback_user().to_string());
    let initial_char = current_username
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .unwrap_or_else(|| "U".to_string());
    let role = if auth.is_admin() {
        t.settings_account_role_admin()
    } else {
        t.settings_account_role_member()
    };

    rsx! {
      SettingsSection { title: t.settings_account_title(),
        Messages { error: error(), success: success_msg() }
        SettingList {
          SettingRow {
            div { class: "flex items-center gap-3 min-w-0",
              div {
                aria_hidden: "true",
                class: "w-10 h-10 rounded-full bg-beet-surface border border-beet-border-default text-beet-text-secondary inline-flex items-center justify-center font-semibold text-[15px] shrink-0",
                "{initial_char}"
              }
              div { class: "min-w-0 [overflow-wrap:anywhere]",
                p { class: "text-[15px] font-semibold text-beet-text-primary font-display leading-snug",
                  "{current_username}"
                }
                p { class: "text-[13px] text-beet-text-secondary", "{role}" }
              }
            }
          }

          if auth.rename_allowed() {
            SettingRow { stack: true,
              form {
                method: "post",
                class: "space-y-3",
                onsubmit: handle_rename,
                div { class: "max-w-sm",
                  label { r#for: "account-username", class: LABEL_CLASS, "{t.settings_account_username_label()}" }
                  TextInput {
                    id: "account-username",
                    value: new_username(),
                    oninput: move |v| new_username.set(v),
                    placeholder: t.settings_account_new_username_placeholder(),
                    no_autocorrect: true,
                    class: "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface",
                  }
                }
                button {
                  r#type: "submit",
                  class: FORM_SECONDARY_BUTTON_CLASS,
                  disabled: saving(),
                  if saving() { "{t.settings_account_renaming()}" } else { "{t.settings_account_rename_btn()}" }
                }
              }
            }
          }

          match &*sign_in_methods.read() {
            Some(Ok(methods)) => rsx! {
              div { class: "px-4 sm:px-5 py-1",
                PasswordSection {
                  proof: methods.password_proof,
                  on_change: move |_| sign_in_methods.restart(),
                }
              }
              if methods.sso_name.is_some() || methods.sso_provider.is_some() {
                SettingRow { stack: true,
                  SingleSignOnSection {
                    methods: methods.clone(),
                    notice: sso_notice,
                    on_change: move |_| sign_in_methods.restart(),
                  }
                }
              }
              if methods.navidrome {
                div { class: "px-4 sm:px-5 py-1",
                  NavidromeSection { on_change: move |_| sign_in_methods.restart() }
                }
              }
            },
            Some(Err(e)) => rsx! {
              SettingRow { stack: true,
                LoadError {
                  message: friendly_error(e),
                  on_retry: move |_| sign_in_methods.restart(),
                }
              }
            },
            None => rsx! {
              SettingRow { Loading {} }
            },
          }
        }
      }
    }
}
