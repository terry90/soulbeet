use api::auth::{Role, SsoLinkResult};
use api::models::user::UserSummary;
use api::{
    create_user, delete_user, get_sign_in_methods, get_users, set_user_password, set_user_role,
    unlink_sso, update_username,
};
use dioxus::prelude::*;

use super::panel::{
    BadgeTone, LoadError, Loading, Messages, SettingBadge, SettingList, SettingRow,
    SettingsSection, COMPACT_SECONDARY_BUTTON_CLASS, FORM_SECONDARY_BUTTON_CLASS, LABEL_CLASS,
    PRIMARY_BUTTON_CLASS, REMOVE_BUTTON_CLASS,
};
use super::sign_in_methods::{NavidromeSection, PasswordSection, SingleSignOnSection};
use crate::auth::use_auth;
use crate::components::error_display::current_translator;
use crate::components::friendly_error;
use crate::{use_i18n, Autofill, ConfirmModal, FieldKind, FieldLook, TextInput};
use shared::system::NavidromeStatus;

/// How an account signs in, when it is not just with a password: the
/// provider's name for its single sign-on identity, and a missing password.
fn sign_in_tags(user: &UserSummary) -> Vec<String> {
    let t = current_translator();
    let mut tags = Vec::new();
    if let Some(name) = &user.sso_name {
        tags.push(t.settings_users_tag_sso(name));
    }
    if !user.has_password {
        tags.push(t.settings_users_tag_no_password().to_string());
    }
    tags
}

/// What the Delete button asks before it deletes the account named `username`.
fn delete_prompt(username: &str) -> String {
    current_translator().settings_users_delete_confirm(username)
}

/// What an admin's new password for the account `user` does besides.
fn reset_note(user: &UserSummary) -> Option<&'static str> {
    let t = current_translator();
    user.sso_name
        .is_some()
        .then_some(t.settings_users_reset_sso_note())
}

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
    let role_badge = if auth.is_admin() {
        (t.settings_account_role_admin(), BadgeTone::Accent)
    } else {
        (t.settings_account_role_member(), BadgeTone::Muted)
    };
    let navi_badge = match auth.navidrome_status() {
        NavidromeStatus::Connected => Some((t.settings_account_navi_linked(), BadgeTone::Leaf, true)),
        NavidromeStatus::InvalidCredentials => {
            Some((t.settings_account_navi_auth_issue(), BadgeTone::Gold, true))
        }
        NavidromeStatus::NotLinked => {
            Some((t.settings_account_navi_not_linked(), BadgeTone::Muted, false))
        }
        _ => None,
    };

    rsx! {
      SettingsSection { title: t.settings_account_title(),
        Messages { error: error(), success: success_msg() }
        SettingList {
          SettingRow {
            div { class: "flex items-center gap-3.5 min-w-0",
              div { class: "w-10 h-10 rounded-full bg-beet-accent-surface border border-beet-accent-solid/35 text-beet-accent-text inline-flex items-center justify-center font-bold text-[15px] shrink-0",
                "{initial_char}"
              }
              div { class: "min-w-0 space-y-1",
                div { class: "flex items-center gap-2 flex-wrap",
                  span { class: "text-[15px] font-semibold text-beet-text-primary font-display leading-snug",
                    "{current_username}"
                  }
                  SettingBadge { label: role_badge.0, tone: role_badge.1, mono: true }
                  if let Some((lbl, tone, dot)) = navi_badge {
                    SettingBadge { label: lbl, tone, dot }
                  }
                }
                p { class: "text-[12.5px] text-beet-text-secondary leading-[1.4]",
                  "{t.settings_account_subtitle()}"
                }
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
              SettingRow { stack: true,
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
                SettingRow { stack: true,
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

/// A password the admin sets for another account. Autofill is off: the
/// browser must neither fill in the admin's own password nor save this one
/// as theirs.
#[component]
fn OtherAccountPassword(
    value: String,
    oninput: EventHandler<String>,
    placeholder: &'static str,
    #[props(default)] look: FieldLook,
    #[props(default, into)] id: Option<String>,
    #[props(default, into)] aria_label: Option<String>,
) -> Element {
    rsx! {
      TextInput {
        look,
        id,
        aria_label,
        value,
        oninput,
        placeholder,
        autofill: Autofill::Off,
        kind: FieldKind::Password,
        class: "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface",
      }
    }
}

/// Account administration. The server refuses every call from a non-admin;
/// the Users tab only mounts this for admins.
#[component]
pub fn UserManager() -> Element {
    let mut new_username = use_signal(|| "".to_string());
    let mut new_password = use_signal(|| "".to_string());
    let mut users = use_signal(Vec::new);
    let mut users_loading = use_signal(|| true);

    let mut editing_user_id = use_signal(|| None::<String>);
    let mut edit_user_password = use_signal(|| "".to_string());
    let mut pending_delete = use_signal(|| None::<UserSummary>);
    let mut creating = use_signal(|| false);
    let busy_user = use_signal(|| None::<String>);

    let mut error = use_signal(|| "".to_string());
    let mut success_msg = use_signal(|| "".to_string());
    let auth = use_auth();
    let t = use_i18n();

    let fetch_users = move || async move {
        match auth.call(get_users()).await {
            Ok(fetched_users) => users.set(fetched_users),
            Err(e) => error.set(friendly_error(&e)),
        }
        users_loading.set(false);
    };

    use_future(move || async move {
        fetch_users().await;
    });

    let handle_create_user = move |e: Event<FormData>| {
        e.prevent_default();
        if *creating.peek() {
            return;
        }
        error.set("".to_string());
        success_msg.set("".to_string());

        let raw_username = new_username();
        let username = raw_username.trim().to_string();
        let password = new_password();
        if username.is_empty() || password.is_empty() {
            error.set(t.settings_users_required_fields().to_string());
            return;
        }

        creating.set(true);
        spawn(async move {
            match auth
                .call(create_user(username.clone(), password.clone()))
                .await
            {
                Ok(_) => {
                    success_msg.set(t.settings_users_created(&username));
                    if *new_username.peek() == raw_username {
                        new_username.set("".to_string());
                    }
                    if *new_password.peek() == password {
                        new_password.set("".to_string());
                    }
                    fetch_users().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            creating.set(false);
        });
    };

    let handle_delete_user = move |id: String| {
        if busy_user.peek().is_some() {
            return;
        }
        let mut busy_user = busy_user;
        let mut error = error;
        let mut success_msg = success_msg;
        busy_user.set(Some(id.clone()));
        error.set("".to_string());
        success_msg.set("".to_string());
        spawn(async move {
            match auth.call(delete_user(id)).await {
                Ok(_) => {
                    success_msg.set(t.settings_users_deleted().to_string());
                    fetch_users().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            busy_user.set(None);
        });
    };

    let handle_set_role = move |id: String, role: Role| {
        if busy_user.peek().is_some() {
            return;
        }
        let mut busy_user = busy_user;
        let mut error = error;
        let mut success_msg = success_msg;
        busy_user.set(Some(id.clone()));
        error.set("".to_string());
        success_msg.set("".to_string());
        spawn(async move {
            match auth.call(set_user_role(id, role)).await {
                Ok(_) => {
                    success_msg.set(t.settings_users_role_updated().to_string());
                    fetch_users().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            busy_user.set(None);
        });
    };

    let handle_unlink_sso = move |id: String| {
        if busy_user.peek().is_some() {
            return;
        }
        let mut busy_user = busy_user;
        let mut error = error;
        let mut success_msg = success_msg;
        busy_user.set(Some(id.clone()));
        error.set("".to_string());
        success_msg.set("".to_string());
        spawn(async move {
            match auth.call(unlink_sso(id)).await {
                Ok(_) => {
                    success_msg.set(t.settings_sso_unlinked().to_string());
                    fetch_users().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            busy_user.set(None);
        });
    };

    let handle_update_password = move |id: String| {
        if busy_user.peek().is_some() {
            return;
        }
        let mut busy_user = busy_user;
        let mut error = error;
        let mut success_msg = success_msg;
        let mut editing_user_id = editing_user_id;
        let mut edit_user_password = edit_user_password;
        error.set("".to_string());
        success_msg.set("".to_string());
        let password = edit_user_password();
        if password.is_empty() {
            error.set(t.settings_password_empty_error().to_string());
            return;
        }
        busy_user.set(Some(id.clone()));
        spawn(async move {
            match auth.call(set_user_password(id, password)).await {
                Ok(_) => {
                    success_msg.set(t.settings_password_updated().to_string());
                    editing_user_id.set(None);
                    edit_user_password.set("".to_string());
                    // It may have removed a single sign-on link.
                    fetch_users().await;
                }
                Err(e) => error.set(friendly_error(&e)),
            }
            busy_user.set(None);
        });
    };

    rsx! {
      SettingsSection {
        title: t.settings_users_title(),
        header_right: Some(rsx! {
          SettingBadge {
            label: t.settings_users_accounts_count(users.read().len() as u64),
            tone: BadgeTone::Muted,
            mono: true,
          }
        }),
        Messages { error: error(), success: success_msg() }

        SettingList {
          if users_loading() {
            SettingRow { Loading {} }
          } else if users.read().is_empty() {
            SettingRow {
              p { class: "text-[13px] text-beet-text-tertiary", "{t.settings_users_empty()}" }
            }
          } else {
            {
                let row_busy = busy_user().is_some();
                users
                    .read()
                    .clone()
                    .into_iter()
                    .map(move |user| {
                        let id_pw = user.id.clone();
                        let id_edit_pw = user.id.clone();
                        let id_role = user.id.clone();
                        let to_delete = user.clone();
                        let id_unlink = user.id.clone();
                        let tags = sign_in_tags(&user);
                        let reset_note = reset_note(&user);
                        let own = auth.user_id().as_deref() == Some(user.id.as_str());
                        let avatar_letter = user
                            .username
                            .chars()
                            .next()
                            .map(|c| c.to_ascii_uppercase().to_string())
                            .unwrap_or_else(|| "U".to_string());
                        let (role_label, role_tone, other_role, role_action) = if user.role.is_admin() {
                            (
                                t.settings_account_role_admin(),
                                BadgeTone::Accent,
                                Role::User,
                                t.settings_users_make_user(),
                            )
                        } else {
                            (
                                t.settings_account_role_member(),
                                BadgeTone::Muted,
                                Role::Admin,
                                t.settings_users_make_admin(),
                            )
                        };
                        let avatar_cls = if user.role.is_admin() {
                            "bg-beet-accent-surface border-beet-accent-solid/35 text-beet-accent-text"
                        } else {
                            "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text"
                        };
                        rsx! {
                          SettingRow { stack: true,
                            if editing_user_id() == Some(user.id.clone()) {
                              form {
                                method: "post",
                                class: "w-full flex flex-col gap-3",
                                onsubmit: move |e: Event<FormData>| {
                                    e.prevent_default();
                                    handle_update_password(id_pw.clone());
                                },
                                label {
                                  r#for: "reset-user-password",
                                  class: "font-semibold text-beet-text-primary font-display text-[14px]",
                                  "{t.settings_users_reset_password_for(&user.username)}"
                                }
                                div { class: "max-w-sm",
                                  OtherAccountPassword {
                                    id: "reset-user-password",
                                    aria_label: t.settings_users_new_password_for_aria(&user.username),
                                    look: FieldLook::Form,
                                    value: edit_user_password(),
                                    oninput: move |v| edit_user_password.set(v),
                                    placeholder: t.settings_password_new_label(),
                                  }
                                }
                                if let Some(note) = reset_note {
                                  p { class: "text-[12.5px] text-beet-text-tertiary leading-[1.4]", "{note}" }
                                }
                                div { class: "flex gap-2.5",
                                  button {
                                    r#type: "submit",
                                    class: PRIMARY_BUTTON_CLASS,
                                    disabled: row_busy,
                                    "{t.settings_save()}"
                                  }
                                  button {
                                    r#type: "button",
                                    class: FORM_SECONDARY_BUTTON_CLASS,
                                    disabled: row_busy,
                                    onclick: move |_| editing_user_id.set(None),
                                    "{t.settings_cancel()}"
                                  }
                                }
                              }
                            } else {
                              div { class: "flex flex-col xl:flex-row xl:items-center justify-between gap-3",
                                div { class: "flex items-center gap-3 min-w-0 flex-1",
                                  div { class: "w-9 h-9 rounded-full border inline-flex items-center justify-center font-semibold text-[13px] shrink-0 {avatar_cls}",
                                    "{avatar_letter}"
                                  }
                                  div { class: "min-w-0 space-y-1",
                                    div { class: "flex items-center flex-wrap gap-2",
                                      span { class: "font-semibold text-beet-text-primary font-display text-[14px]", "{user.username}" }
                                      SettingBadge { label: role_label, tone: role_tone, mono: true }
                                      if own {
                                        SettingBadge { label: t.settings_users_badge_you(), tone: BadgeTone::Leaf }
                                      }
                                      for tag in tags {
                                        SettingBadge { label: tag, tone: BadgeTone::Muted }
                                      }
                                    }
                                  }
                                }
                                div { class: "flex flex-wrap items-center gap-2",
                                  button {
                                    r#type: "button",
                                    class: COMPACT_SECONDARY_BUTTON_CLASS,
                                    disabled: row_busy,
                                    onclick: move |_| handle_set_role(id_role.clone(), other_role),
                                    "{role_action}"
                                  }
                                  if !own {
                                    button {
                                      r#type: "button",
                                      class: COMPACT_SECONDARY_BUTTON_CLASS,
                                      disabled: row_busy,
                                      onclick: move |_| {
                                          editing_user_id.set(Some(id_edit_pw.clone()));
                                          edit_user_password.set("".to_string());
                                      },
                                      "{t.settings_password_section()}"
                                    }
                                  }
                                  if user.sso_name.is_some() {
                                    button {
                                      r#type: "button",
                                      class: COMPACT_SECONDARY_BUTTON_CLASS,
                                      disabled: row_busy,
                                      onclick: move |_| handle_unlink_sso(id_unlink.clone()),
                                      "{t.settings_users_unlink_sso_btn()}"
                                    }
                                  }
                                  button {
                                    r#type: "button",
                                    class: REMOVE_BUTTON_CLASS,
                                    disabled: row_busy,
                                    onclick: move |_| pending_delete.set(Some(to_delete.clone())),
                                    "{t.settings_common_delete()}"
                                  }
                                }
                              }
                            }
                          }
                        }
                    })
            }
          }

          SettingRow { stack: true,
            p { class: "text-[14px] font-medium text-beet-text-primary", "{t.settings_users_add_title()}" }
            form { method: "post", class: "space-y-3.5", onsubmit: handle_create_user,
              div { class: "grid grid-cols-1 sm:grid-cols-2 gap-3.5",
                div {
                  label { r#for: "new-user-username", class: LABEL_CLASS, "{t.settings_users_new_username_label()}" }
                  TextInput {
                    id: "new-user-username",
                    value: new_username(),
                    oninput: move |v| new_username.set(v),
                    placeholder: t.settings_account_username_label(),
                    no_autocorrect: true,
                    class: "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface",
                  }
                }
                div {
                  label { r#for: "new-user-password", class: LABEL_CLASS, "{t.settings_users_new_password_label()}" }
                  OtherAccountPassword {
                    id: "new-user-password",
                    value: new_password(),
                    oninput: move |v| new_password.set(v),
                    placeholder: t.settings_password_section(),
                  }
                }
              }
              button {
                r#type: "submit",
                class: PRIMARY_BUTTON_CLASS,
                disabled: creating(),
                if creating() { "{t.settings_users_creating()}" } else { "{t.settings_users_create_btn()}" }
              }
            }
          }
        }
      }
      if let Some(user) = pending_delete() {
        ConfirmModal {
          message: delete_prompt(&user.username),
          confirm_label: t.settings_common_delete(),
          danger: true,
          on_confirm: move |_| {
              let id = user.id.clone();
              pending_delete.set(None);
              handle_delete_user(id);
          },
          on_cancel: move |_| pending_delete.set(None),
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(has_password: bool, sso_name: Option<&str>) -> UserSummary {
        UserSummary {
            id: "u".into(),
            username: "ann".into(),
            role: Role::User,
            has_password,
            sso_name: sso_name.map(str::to_string),
        }
    }

    #[test]
    fn a_password_for_another_account_is_not_the_admins_to_fill_or_save() {
        for look in [FieldLook::Form, FieldLook::Compact] {
            let mut dom = VirtualDom::new_with_props(
                |look: FieldLook| {
                    rsx! {
                        OtherAccountPassword {
                            look,
                            id: "new-user-password",
                            aria_label: "New password for ann",
                            value: "",
                            oninput: |_| {},
                            placeholder: "Password",
                        }
                    }
                },
                look,
            );
            dom.rebuild_in_place();
            let field = dioxus_ssr::render(&dom);
            assert!(field.contains("autocomplete=\"off\""), "{field}");
            assert!(field.contains("type=\"password\""), "{field}");
            assert!(field.contains("id=\"new-user-password\""), "{field}");
            assert!(
                field.contains("aria-label=\"New password for ann\""),
                "{field}"
            );
        }
    }

    #[test]
    fn deleting_a_user_asks_first_and_says_what_goes() {
        assert_eq!(
            delete_prompt("ann"),
            "Delete ann? This removes the account with its folder entries, settings, download \
             jobs and connected apps, and deletes its pending discovery tracks from disk. The \
             music in its folders stays."
        );
    }

    #[test]
    fn a_password_for_another_linked_account_says_it_removes_the_link() {
        assert!(reset_note(&summary(true, Some("ann@id")))
            .is_some_and(|note| note.contains("removes this account's single sign-on link")));
        assert_eq!(reset_note(&summary(true, None)), None);
    }

    #[test]
    fn the_list_tags_the_linked_identity_and_missing_passwords() {
        assert!(sign_in_tags(&summary(true, None)).is_empty());
        assert_eq!(
            sign_in_tags(&summary(true, Some("ann@id"))),
            ["single sign-on: ann@id"]
        );
        assert_eq!(
            sign_in_tags(&summary(false, Some("ann@id"))),
            ["single sign-on: ann@id", "no password"]
        );
    }

    #[test]
    fn user_manager_shows_loading_instead_of_empty_state_before_first_fetch() {
        let mut dom = VirtualDom::new(|| {
            let signed_out = use_signal(|| None);
            use_context_provider(|| crate::auth::Auth::new(signed_out));
            rsx! { UserManager {} }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("Loading..."), "{html}");
        assert!(!html.contains("No users found."), "{html}");
    }
}
