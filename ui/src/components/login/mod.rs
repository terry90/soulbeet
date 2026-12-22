use std::future::Future;
use std::pin::Pin;

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{
    submitted_text, Autofill, ChangingWords, FieldKind, FieldLook, IconArrowRight, IconEye,
    IconEyeOff, IconLoader, IconRefreshCw, TextInput,
};

mod card;
mod failure;
mod message_place;

pub use card::{SignInButton, SignInCard};
pub use failure::SignInFailure;
pub use message_place::{SignInMessage, SignInMessagePlace};

type SignInResult = Pin<Box<dyn Future<Output = Result<(), SignInFailure>>>>;
type LoginCallback = Callback<(String, String), SignInResult>;
type ProxyLoginCallback = Callback<(), SignInResult>;

/// The keys the login form submits its fields under.
const USERNAME: &str = "username";
const PASSWORD: &str = "password";

const USERNAME_ID: &str = "login-username";
const PASSWORD_ID: &str = "login-password";
const SUBMIT_ID: &str = "login-submit";

const OTHER_WAY_CLASS: &str = "w-full min-h-[44px] px-[8px] py-[8px] rounded-[8px] bg-beet-surface-high hover:bg-beet-surface-highest border border-beet-border-default hover:border-beet-border-strong text-beet-text-primary font-medium text-[14px] leading-[20px] text-center flex justify-center items-center gap-[8px] aria-busy:pointer-events-none disabled:opacity-60 disabled:pointer-events-none transition-colors cursor-pointer";

/// What the server said about the other ways to sign in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherWays {
    Loading,
    Failed,
    Known,
}

/// Puts the cursor in a field and keeps the button below it in view, also
/// above a phone's keyboard.
fn focus_field(id: &str) {
    document::eval(&format!(
        "document.getElementById('{id}')?.focus();document.getElementById('{SUBMIT_ID}')?.scrollIntoView({{block:'nearest'}});"
    ));
}

/// No render writes to the password field, so the page empties it itself.
fn empty_password() {
    document::eval(&format!(
        "const f=document.getElementById('{PASSWORD_ID}');if(f)f.value='';"
    ));
}

#[derive(Props, PartialEq, Clone)]
pub struct Props {
    login: LoginCallback,
    other_ways: OtherWays,
    /// Asks the server for the other ways again, and for nothing else.
    on_retry_other_ways: EventHandler<()>,
    /// Name of the single sign-on provider, when one is configured
    sso_provider: Option<String>,
    /// Why the single sign-on or reverse-proxy sign-in that led here failed
    failure: Option<SignInFailure>,
    /// The authorize request to go back to once signed in
    return_to: Option<String>,
    /// Whether to say that signing in leads on: after a session ended, or on the way to a link.
    #[props(default)]
    to_continue: bool,
    /// Callback to sign in via trusted reverse-proxy headers (`POST /api/auth/proxy-login`),
    /// provided when `proxy_auth_enabled` is true.
    #[props(default)]
    proxy_login: Option<ProxyLoginCallback>,
    /// True while an automatic reverse-proxy sign-in attempt is currently in flight.
    #[props(default)]
    proxy_attempting: bool,
    /// Optional footer element rendered centered below the login card (e.g., compact language picker).
    #[props(default)]
    footer: Option<Element>,
}

#[component]
pub fn Login(props: Props) -> Element {
    let t = use_i18n();
    let mut failure = use_signal(|| None::<SignInFailure>);
    let mut attempted = use_signal(|| false);
    let mut password_failed = use_signal(|| false);
    let mut is_submitting = use_signal(|| false);
    let mut proxy_submitting = use_signal(|| false);
    let mut show_password = use_signal(|| false);
    let mut retried = use_signal(|| false);
    let proxy_busy = props.proxy_attempting || proxy_submitting();

    // An attempt here replaces what an earlier one left behind.
    let shown_failure = failure().or(props.failure.filter(|_| !attempted()));
    let to_continue = SignInMessage::Notice(t.auth_sign_in_to_continue().to_string());
    let shown = match shown_failure {
        Some(failure) => Some(SignInMessage::Failure(failure.message(t))),
        None => (props.to_continue && !attempted()).then(|| to_continue.clone()),
    };
    let room = SignInFailure::ON_THE_WEB
        .into_iter()
        .chain(props.failure)
        .map(|failure| SignInMessage::Failure(failure.message(t)))
        .chain([to_continue])
        .collect::<Vec<_>>();

    let mut begin = move || {
        attempted.set(true);
        password_failed.set(false);
        failure.set(None);
    };

    let mut handle_login = move |user: String, pass: String| {
        if *is_submitting.peek() || proxy_busy {
            return;
        }
        if user.is_empty() || pass.is_empty() {
            focus_field(if user.is_empty() {
                USERNAME_ID
            } else {
                PASSWORD_ID
            });
            return;
        }
        is_submitting.set(true);
        begin();
        spawn(async move {
            if let Err(e) = props.login.call((user, pass)).await {
                failure.set(Some(e));
                password_failed.set(true);
                empty_password();
                focus_field(PASSWORD_ID);
            }
            is_submitting.set(false);
        });
    };

    let handle_proxy_login = move |_| {
        let Some(callback) = props.proxy_login else {
            return;
        };
        if proxy_busy || *is_submitting.peek() {
            return;
        }
        proxy_submitting.set(true);
        begin();
        spawn(async move {
            if let Err(e) = callback.call(()).await {
                failure.set(Some(e));
            }
            proxy_submitting.set(false);
        });
    };

    // The retry button is gone once the ways it asked for are here.
    let take_over_focus = move |_: MountedEvent| {
        if retried() {
            document::eval("if(document.activeElement===document.body)document.querySelector('#login-other-ways button')?.focus();");
        }
    };

    let has_other_way = props.proxy_login.is_some() || props.sso_provider.is_some();
    let known = props.other_ways == OtherWays::Known;
    let failed = props.other_ways == OtherWays::Failed;

    rsx! {
      SignInCard {
        title: "Soulbeet",
        text: t.auth_subtitle(),
        footer: props.footer,
        // A post, so a submit the app fails to catch never puts the
        // password in the address.
        form {
          method: "post",
          onsubmit: move |e: Event<FormData>| {
              e.prevent_default();
              handle_login(
                  submitted_text(&e, USERNAME).trim().to_string(),
                  submitted_text(&e, PASSWORD),
              );
          },
          label {
            class: "block text-[12px] leading-[16px] font-medium text-beet-text-secondary mb-[4px]",
            r#for: USERNAME_ID,
            "{t.auth_username_label()}"
          }
          TextInput {
            look: FieldLook::Login,
            id: USERNAME_ID,
            name: USERNAME,
            autofill: Autofill::Username,
            placeholder: t.auth_username_placeholder(),
          }
          label {
            class: "block text-[12px] leading-[16px] font-medium text-beet-text-secondary mt-[12px] mb-[4px]",
            r#for: PASSWORD_ID,
            "{t.auth_password_label()}"
          }
          div { class: "relative",
            TextInput {
              look: FieldLook::Login,
              id: PASSWORD_ID,
              name: PASSWORD,
              autofill: Autofill::CurrentPassword,
              placeholder: t.auth_password_placeholder(),
              kind: if show_password() { FieldKind::Text } else { FieldKind::Password },
              class: "pr-[44px]",
            }
            PasswordEye { shown: show_password(), on_toggle: move |_| show_password.toggle() }
          }

          SignInMessagePlace {
            shown,
            room,
            pending: is_submitting().then(|| t.auth_signing_in().to_string()),
          }

          SignInButton {
            id: SUBMIT_ID,
            label: t.auth_sign_in(),
            working_label: t.auth_signing_in(),
            working: is_submitting(),
            failed: password_failed(),
            disabled: proxy_busy,
            trailing: Some(rsx! {
              IconArrowRight { size: 16, class: "group-hover:translate-x-0.5 transition-transform" }
            }),
          }
        }

        // Two rows that are there as soon as the form is. They go only when
        // the first answer names no other way.
        if !known || has_other_way || retried() {
          div { class: "min-h-[52px] flex items-center gap-[12px]",
            if failed {
              p {
                role: "status",
                class: "flex-1 text-center text-[13px] leading-[18px] text-beet-text-secondary",
                "{t.auth_options_failed()}"
              }
            } else if !known || has_other_way {
              div { class: "flex-1 h-px bg-beet-border-subtle" }
              span { class: "text-[12px] leading-[16px] text-beet-text-tertiary uppercase tracking-wider", "{t.auth_or_divider()}" }
              div { class: "flex-1 h-px bg-beet-border-subtle" }
            }
          }
          div { id: "login-other-ways", class: "min-h-[44px] space-y-[8px]",
            if failed || (!known && retried()) {
              button {
                class: OTHER_WAY_CLASS,
                "type": "button",
                aria_busy: if failed { "false" } else { "true" },
                aria_disabled: if failed { "false" } else { "true" },
                onclick: move |_| {
                    if failed {
                        retried.set(true);
                        props.on_retry_other_ways.call(());
                    }
                },
                if failed {
                  IconRefreshCw { size: 16 }
                  span { "{t.auth_retry_options()}" }
                } else {
                  IconLoader { size: 16 }
                  span { "{t.auth_loading_options()}" }
                }
              }
            } else if !known {
              div {
                role: "status",
                class: "min-h-[44px] flex items-center justify-center gap-[8px] text-[13px] leading-[18px] text-beet-text-secondary",
                IconLoader { size: 16 }
                span { "{t.auth_loading_options()}" }
              }
            } else {
              if props.proxy_login.is_some() {
                button {
                  class: OTHER_WAY_CLASS,
                  "type": "button",
                  disabled: is_submitting(),
                  aria_busy: if proxy_busy { "true" } else { "false" },
                  aria_disabled: if proxy_busy { "true" } else { "false" },
                  onclick: handle_proxy_login,
                  onmounted: take_over_focus,
                  ChangingWords {
                    words: vec![t.auth_sso_proxy_button().to_string()],
                    showing: if proxy_busy { t.auth_sso_proxy_signing_in() } else { t.auth_sso_proxy_button() },
                    working: t.auth_sso_proxy_signing_in(),
                  }
                }
              }
              if let Some(provider) = props.sso_provider {
                // A native form, not a link: the router would handle a link
                // inside the app, and this must be a full page load so the
                // server can redirect to the provider. A post, so the browser
                // sends its Origin: on plain http at a name, the server then
                // knows to come back on http, as a password login does.
                form { method: "post", action: api::auth::OIDC_LOGIN_PATH,
                  if let Some(back) = props.return_to {
                    input { "type": "hidden", name: "return_to", value: "{back}" }
                  }
                  button {
                    class: OTHER_WAY_CLASS,
                    "type": "submit",
                    disabled: is_submitting() || proxy_busy,
                    onmounted: take_over_focus,
                    "{t.auth_sso_provider_button(&provider)}"
                  }
                }
              }
            }
          }
        }
      }
    }
}

/// Shows and hides the typed password, at the right end of its field.
#[component]
pub fn PasswordEye(shown: bool, on_toggle: EventHandler<()>) -> Element {
    let t = use_i18n();
    rsx! {
      button {
        r#type: "button",
        aria_label: "{t.auth_show_password()}",
        aria_pressed: if shown { "true" } else { "false" },
        title: if shown { t.auth_hide_password() } else { t.auth_show_password() },
        class: "absolute right-0 top-0 w-[44px] h-[44px] rounded-[8px] inline-flex items-center justify-center text-beet-text-tertiary hover:text-beet-text-primary transition-colors cursor-pointer",
        onclick: move |_| on_toggle.call(()),
        if shown {
          IconEyeOff { size: 18 }
        } else {
          IconEye { size: 18 }
        }
      }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opening_tag as tag;
    use dioxus::core::{ElementId, Mutation};
    use std::cell::{Cell, RefCell};

    #[derive(Props, PartialEq, Clone)]
    struct Page {
        #[props(default = OtherWays::Known)]
        other_ways: OtherWays,
        sso_provider: Option<String>,
        return_to: Option<String>,
        failure: Option<SignInFailure>,
        to_continue: bool,
        proxy: bool,
        proxy_attempting: bool,
        /// What the server answers; `None` never answers.
        answer: Option<Result<(), SignInFailure>>,
    }

    fn page() -> Page {
        Page {
            other_ways: OtherWays::Known,
            sso_provider: None,
            return_to: None,
            failure: None,
            to_continue: false,
            proxy: false,
            proxy_attempting: false,
            answer: Some(Ok(())),
        }
    }

    thread_local! {
        static SENT: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
        static PROXY_CALLS: Cell<usize> = const { Cell::new(0) };
        static OPTION_CALLS: Cell<usize> = const { Cell::new(0) };
        static OTHER_WAYS: Cell<OtherWays> = const { Cell::new(OtherWays::Known) };
    }

    fn answered(answer: Option<Result<(), SignInFailure>>) -> SignInResult {
        match answer {
            Some(answer) => Box::pin(async move { answer }),
            None => Box::pin(std::future::pending()),
        }
    }

    #[allow(non_snake_case)]
    fn Harness(page: Page) -> Element {
        let answer = page.answer;
        let login: LoginCallback = use_callback(move |sent| {
            SENT.with(|s| s.borrow_mut().push(sent));
            answered(answer)
        });
        let proxy: ProxyLoginCallback = use_callback(move |()| {
            PROXY_CALLS.set(PROXY_CALLS.get() + 1);
            answered(answer)
        });
        rsx! {
          Login {
            login,
            other_ways: OTHER_WAYS.get(),
            on_retry_other_ways: move |_| OPTION_CALLS.set(OPTION_CALLS.get() + 1),
            sso_provider: page.sso_provider,
            failure: page.failure,
            return_to: page.return_to,
            to_continue: page.to_continue,
            proxy_login: page.proxy.then_some(proxy),
            proxy_attempting: page.proxy_attempting,
          }
        }
    }

    fn open(page: Page) -> VirtualDom {
        SENT.take();
        PROXY_CALLS.set(0);
        OPTION_CALLS.set(0);
        OTHER_WAYS.set(page.other_ways);
        VirtualDom::new_with_props(Harness, page)
    }

    /// What takes a submit and what takes a click, each in document order.
    fn handlers(dom: &mut VirtualDom) -> (Vec<ElementId>, Vec<ElementId>) {
        let (mut submits, mut clicks) = (Vec::new(), Vec::new());
        for edit in dom.rebuild_to_vec().edits {
            match edit {
                Mutation::NewEventListener { name, id } if name == "submit" => submits.push(id),
                Mutation::NewEventListener { name, id } if name == "click" => clicks.push(id),
                _ => {}
            }
        }
        (submits, clicks)
    }

    fn show_other_ways(dom: &mut VirtualDom, other_ways: OtherWays) -> String {
        OTHER_WAYS.set(other_ways);
        dom.mark_all_dirty();
        crate::settle_and_find(dom, "click");
        dioxus_ssr::render(dom)
    }

    fn render(page: Page) -> String {
        let mut dom = open(page);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// The page without the words that only keep their room.
    fn seen(html: &str) -> String {
        let (mut page, mut rest) = (String::new(), html);
        while let Some(at) = rest.find("invisible\" aria-hidden=\"true\">") {
            page.push_str(&rest[..rest[..at].rfind("<span").unwrap()]);
            rest = &rest[at..];
            // A spinner's room is a span inside it.
            let mut open = 1;
            while open > 0 {
                let close = rest.find("</span>").unwrap();
                match rest.find("<span") {
                    Some(inner) if inner < close => {
                        open += 1;
                        rest = &rest[inner + "<span".len()..];
                    }
                    _ => {
                        open -= 1;
                        rest = &rest[close + "</span>".len()..];
                    }
                }
            }
        }
        page + rest
    }

    /// The words of every failure a listener sees or hears.
    fn alerts(html: &str) -> Vec<&str> {
        html.split("role=\"alert\"")
            .skip(1)
            .map(|rest| {
                let words = &rest[rest.find("<span").unwrap()..];
                let start = words.find('>').unwrap() + 1;
                &words[start..words.find("</span>").unwrap()]
            })
            .collect()
    }

    #[test]
    fn the_single_sign_on_button_posts_with_the_authorize_request() {
        // A post, so the browser sends its Origin: the server reads plain
        // http at a name from it, as for a password login.
        let provider = |return_to: Option<&str>| {
            render(Page {
                sso_provider: Some("Pocket ID".into()),
                return_to: return_to.map(Into::into),
                ..page()
            })
        };
        let html = provider(Some("/oauth/authorize?client_id=c&state=s"));
        let form = format!(
            "<form method=\"post\" action=\"{}\">\
             <input type=\"hidden\" name=\"return_to\" value=\"/oauth/authorize?client_id=c&#38;state=s\"/>\
             <button ",
            api::auth::OIDC_LOGIN_PATH
        );
        assert!(html.contains(&form), "{html}");
        assert!(html.contains("Sign in with Pocket ID"));

        let html = provider(None);
        assert!(html.contains(&format!(
            "<form method=\"post\" action=\"{}\"><button ",
            api::auth::OIDC_LOGIN_PATH
        )));
        assert!(!html.contains("return_to"));

        assert!(!render(page()).contains(api::auth::OIDC_LOGIN_PATH));
    }

    #[test]
    fn the_fields_tell_a_password_manager_what_they_hold() {
        let html = render(page());
        // A post, so the browser's own submit never puts them in the address.
        assert_eq!(html.matches("<form ").count(), 1, "{html}");
        assert!(tag(&html, "<form ").contains("method=\"post\""), "{html}");
        for (id, name, kind, autocomplete) in [
            (USERNAME_ID, USERNAME, "text", "username"),
            (PASSWORD_ID, PASSWORD, "password", "current-password"),
        ] {
            assert!(html.contains(&format!(" for=\"{id}\">")), "{html}");
            let field = tag(&html, &format!("id=\"{id}\""));
            for attribute in [
                format!("name=\"{name}\""),
                format!("type=\"{kind}\""),
                format!("autocomplete=\"{autocomplete}\""),
                "autocapitalize=\"none\"".to_string(),
                "autocorrect=\"off\"".to_string(),
                "spellcheck=\"false\"".to_string(),
            ] {
                assert!(field.contains(&attribute), "{attribute} in {field}");
            }
        }
        // No value for a render to write back over what was filled in.
        assert!(!html.contains("value="), "{html}");
    }

    #[test]
    fn a_sign_in_sends_what_the_form_holds_when_submitted() {
        let mut dom = open(page());
        let submits = crate::listeners(&mut dom, "submit");
        assert_eq!(submits.len(), 1);

        // Filled in by a password manager: no input event reached the fields.
        let browser_submits = crate::submit_form(
            &mut dom,
            submits[0],
            &[(USERNAME, "ann"), (PASSWORD, "from the vault")],
        );

        assert_eq!(
            SENT.take(),
            [("ann".to_string(), "from the vault".to_string())]
        );
        // The app signs in, not the browser's own form post.
        assert!(!browser_submits);
    }

    #[test]
    fn a_sign_in_trims_username_and_keeps_password_spaces() {
        let mut dom = open(page());
        let submits = crate::listeners(&mut dom, "submit");
        crate::submit_form(
            &mut dom,
            submits[0],
            &[(USERNAME, "  ann  "), (PASSWORD, " from the vault ")],
        );
        assert_eq!(
            SENT.take(),
            [("ann".to_string(), " from the vault ".to_string())]
        );
    }

    #[test]
    fn an_empty_field_is_never_sent() {
        let mut dom = open(page());
        let submits = crate::listeners(&mut dom, "submit");
        for (user, pass) in [("ann", ""), ("", "pw"), ("  ", "pw")] {
            crate::submit_form(&mut dom, submits[0], &[(USERNAME, user), (PASSWORD, pass)]);
        }
        assert!(SENT.take().is_empty());
        assert!(alerts(&dioxus_ssr::render(&dom)).is_empty());
    }

    #[test]
    fn a_running_sign_in_keeps_the_button_whole_and_takes_no_second_press() {
        let mut dom = open(Page {
            proxy: true,
            answer: None,
            ..page()
        });
        let (submits, clicks) = handlers(&mut dom);
        let before = seen(&dioxus_ssr::render(&dom));
        assert!(!before.contains("Signing in..."), "{before}");

        let form = &[(USERNAME, "ann"), (PASSWORD, "pw")];
        crate::submit_form(&mut dom, submits[0], form);
        let during = seen(&dioxus_ssr::render(&dom));
        assert!(during.contains("Signing in...</span>"), "{during}");
        let button = tag(&during, "id=\"login-submit\"");
        assert!(button.contains("aria-busy=\"true\""), "{button}");
        assert!(!button.contains("disabled=true"), "{button}");

        // Neither a second press nor another way in starts while one runs.
        crate::submit_form(&mut dom, submits[0], form);
        assert_eq!(SENT.take().len(), 1);
        for click in clicks {
            crate::click(&mut dom, click);
        }
        assert_eq!(PROXY_CALLS.get(), 0);
    }

    #[test]
    fn a_failed_sign_in_says_so_once_and_offers_another_try() {
        for (failure, words) in [
            (SignInFailure::Credentials, "Invalid username or password"),
            (
                SignInFailure::Unavailable,
                "Soulbeet couldn\u{2019}t sign you in right now. Try again in a moment.",
            ),
        ] {
            let mut dom = open(Page {
                answer: Some(Err(failure)),
                ..page()
            });
            let submits = crate::listeners(&mut dom, "submit");
            crate::submit_form(&mut dom, submits[0], &[(USERNAME, "ann"), (PASSWORD, "pw")]);
            let after = dioxus_ssr::render(&dom);
            assert_eq!(alerts(&after), [words], "{after}");
            assert!(after.contains("Try again</span>"), "{after}");
            let button = tag(&after, "id=\"login-submit\"");
            assert!(button.contains("aria-busy=\"false\""), "{button}");
            assert!(!button.contains("disabled=true"), "{button}");
            // The message sits between the password and the button.
            let place = after.find("role=\"alert\"").unwrap();
            assert!(after.find(PASSWORD_ID).unwrap() < place, "{after}");
            assert!(place < after.find(SUBMIT_ID).unwrap(), "{after}");
            assert!(!after.contains("value="), "{after}");
        }
    }

    #[test]
    fn a_new_attempt_replaces_what_an_earlier_one_left() {
        use api::auth::SsoError;
        let mut dom = open(Page {
            failure: Some(SignInFailure::Sso(SsoError::Denied)),
            to_continue: true,
            answer: Some(Err(SignInFailure::Credentials)),
            ..page()
        });
        let submits = crate::listeners(&mut dom, "submit");
        let first = dioxus_ssr::render(&dom);
        assert_eq!(
            alerts(&first),
            ["The sign-in was cancelled or refused by the provider."]
        );
        // No password was sent yet, so there is nothing to try again.
        assert!(seen(&first).contains("Sign in</span>"), "{first}");
        crate::submit_form(&mut dom, submits[0], &[(USERNAME, "ann"), (PASSWORD, "pw")]);
        assert_eq!(
            alerts(&dioxus_ssr::render(&dom)),
            ["Invalid username or password"]
        );
    }

    #[test]
    fn a_listener_on_the_way_somewhere_is_asked_calmly() {
        let shown = "Sign in to continue</span>";
        assert!(!seen(&render(page())).contains(shown));
        let html = seen(&render(Page {
            to_continue: true,
            ..page()
        }));
        assert!(html.contains(shown), "{html}");
        assert!(alerts(&html).is_empty());
    }

    #[test]
    fn every_state_keeps_the_same_room_for_a_message() {
        let place = |html: &str| {
            let start = html.find("min-h-[52px]").unwrap();
            html[start..html.find("id=\"login-submit\"").unwrap()].to_string()
        };
        let room = |html: &str| place(html).matches("invisible\" aria-hidden").count();
        let rest = render(page());
        assert_eq!(room(&rest), SignInFailure::ON_THE_WEB.len() + 1);
        let mut dom = open(Page {
            answer: Some(Err(SignInFailure::Wait(Some(30)))),
            ..page()
        });
        let submits = crate::listeners(&mut dom, "submit");
        crate::submit_form(&mut dom, submits[0], &[(USERNAME, "ann"), (PASSWORD, "pw")]);
        let after = dioxus_ssr::render(&dom);
        assert_eq!(room(&after), room(&rest));
        assert_eq!(
            alerts(&after),
            ["Too many attempts. Try again in 30 seconds."]
        );
    }

    #[test]
    fn a_button_keeps_the_room_of_all_its_words() {
        let words = [
            "Sign in with Single Sign-On",
            "Signing in with Single Sign-On...",
        ];
        for proxy_attempting in [false, true] {
            let html = render(Page {
                proxy: true,
                proxy_attempting,
                ..page()
            });
            let ways = &html[html.find("id=\"login-other-ways\"").unwrap()..];
            for word in words {
                assert_eq!(ways.matches(word).count(), 1, "{word} in {ways}");
            }
            let seen = seen(ways);
            assert!(
                seen.contains(words[usize::from(proxy_attempting)]),
                "{seen}"
            );
            assert!(
                !seen.contains(words[usize::from(!proxy_attempting)]),
                "{seen}"
            );
        }
    }

    #[test]
    fn the_reverse_proxy_button_is_there_only_when_enabled() {
        let proxied = |proxy_attempting: bool, sso_provider: Option<&str>| {
            render(Page {
                proxy: true,
                proxy_attempting,
                sso_provider: sso_provider.map(Into::into),
                ..page()
            })
        };
        assert!(!render(page()).contains("Sign in with Single Sign-On"));

        let enabled = seen(&proxied(false, None));
        assert!(enabled.contains("Sign in with Single Sign-On"));
        assert!(!enabled.contains(api::auth::OIDC_LOGIN_PATH));

        let busy = seen(&proxied(true, None));
        assert!(busy.contains("Signing in with Single Sign-On..."));
        // The password form waits for it.
        assert!(tag(&busy, "id=\"login-submit\"").contains("disabled=true"));

        let both = seen(&proxied(false, Some("Authelia")));
        assert!(both.contains("Sign in with Single Sign-On"));
        assert!(both.contains("Sign in with Authelia"));
    }

    #[test]
    fn the_form_stands_while_the_other_ways_load_fail_and_come_back() {
        const FAILED: &str = "Other sign-in options couldn\u{2019}t load";
        let mut dom = open(Page {
            other_ways: OtherWays::Loading,
            sso_provider: None,
            ..page()
        });
        dom.rebuild_in_place();
        let loading = dioxus_ssr::render(&dom);
        assert!(loading.contains("Loading sign-in options..."), "{loading}");
        assert!(loading.contains(PASSWORD_ID), "{loading}");
        assert!(!loading.contains(FAILED), "{loading}");

        let mut dom = open(Page {
            other_ways: OtherWays::Failed,
            ..page()
        });
        let (_, clicks) = handlers(&mut dom);
        let failed = dioxus_ssr::render(&dom);
        assert!(failed.contains(FAILED), "{failed}");
        assert!(failed.contains("Retry options"), "{failed}");
        assert!(alerts(&failed).is_empty(), "{failed}");
        let retry = *clicks.last().unwrap();

        crate::click(&mut dom, retry);
        assert_eq!(OPTION_CALLS.get(), 1);
        assert!(SENT.take().is_empty());

        let again = show_other_ways(&mut dom, OtherWays::Loading);
        assert!(again.contains("Loading sign-in options..."), "{again}");
        crate::click(&mut dom, retry);
        assert_eq!(OPTION_CALLS.get(), 1, "one question for one press");

        // No other way after all: the rows keep their place.
        let none = show_other_ways(&mut dom, OtherWays::Known);
        assert!(none.contains("id=\"login-other-ways\""), "{none}");
        assert!(!none.contains("Retry options"), "{none}");
        // Known from the start, they are not there at all.
        assert!(!render(page()).contains("login-other-ways"));
    }

    #[test]
    fn password_visibility_toggle_preserves_uncontrolled_input_and_flips_type() {
        let mut dom = open(page());
        let [_submit, eye] = crate::listeners(&mut dom, "click")[..] else {
            panic!("the form has more or fewer buttons than these two");
        };

        let before = dioxus_ssr::render(&dom);
        assert!(before.contains("aria-label=\"Show password\""), "{before}");
        assert!(before.contains("aria-pressed=\"false\""), "{before}");
        let pw_before = tag(&before, "id=\"login-password\"");
        assert!(pw_before.contains("type=\"password\""), "{pw_before}");
        assert!(!before.contains("value="), "{before}");

        crate::click(&mut dom, eye);
        let after = dioxus_ssr::render(&dom);
        assert!(after.contains("aria-label=\"Show password\""), "{after}");
        assert!(after.contains("aria-pressed=\"true\""), "{after}");
        let pw_after = tag(&after, "id=\"login-password\"");
        assert!(pw_after.contains("type=\"text\""), "{pw_after}");
        assert!(!after.contains("value="), "{after}");
    }
}
