//! Everybody who can sign in, for an admin on the website. The server refuses every call from
//! anybody else.

use api::auth::Role;
use api::models::user::{UserSummary, LAST_ADMIN, MANAGED_OWNER};
use api::{create_user, delete_user, get_users, set_user_password, set_user_role, unlink_sso};
use dioxus::prelude::*;
use soulbeet_i18n::Translator;

use super::folder_manager::{DETAIL, TITLE};
use super::panel::{
    BadgeTone, Loading, SettingBadge, SettingList, SettingsSection, FORM_SECONDARY_BUTTON_CLASS,
    LABEL_CLASS, PRIMARY_BUTTON_CLASS,
};
use super::setting_status::{InPlaceOf, SettingStatus};
use crate::auth::{use_auth, Auth};
use crate::components::error_display::current_translator;
use crate::{
    button_classes, friendly_error, use_i18n, use_press_place, Autofill, ButtonShape, ButtonSize,
    ButtonVariant, ChangingWords, ConfirmModal, FieldKind, IconChevronRight, IconLoader, IconPlus,
    IconRefreshCw, IconTrash2, Modal, Notices, TextInput,
};

const FIELD: &str = "min-h-[44px] bg-beet-sunken text-[13px] focus:bg-beet-surface";
const ROW: &str =
    "flex items-center gap-[12px] min-h-[72px] sm:min-h-[76px] px-4 sm:px-5 py-[14px] sm:py-[16px]";
/// The right end of a row, and of the heading. Without room for the word only the icon stays.
const PILL: &str = "inline-flex shrink-0 items-center justify-center h-[44px] rounded-full text-[14px] leading-[20px] font-semibold whitespace-nowrap transition-colors cursor-pointer aria-disabled:cursor-wait";
const PART: &str = "flex flex-col gap-[12px] @min-[440px]:flex-row @min-[440px]:items-center @min-[440px]:justify-between @min-[440px]:gap-[16px]";

#[derive(Clone, PartialEq, Debug)]
enum People {
    Loading,
    Failed,
    /// What the server said last, with what was changed here since. `old` once it could not be
    /// asked again.
    Known {
        users: Vec<UserSummary>,
        old: bool,
    },
}

#[derive(Clone, PartialEq)]
enum Act {
    Role(Role),
    Unlink,
    Password(String),
    Delete,
}

/// Where the outcome of an act is told.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    New,
    Role,
    SignIn,
    Password,
    Delete,
}

impl Act {
    fn part(&self) -> Part {
        match self {
            Self::Role(_) => Part::Role,
            Self::Unlink => Part::SignIn,
            Self::Password(_) => Part::Password,
            Self::Delete => Part::Delete,
        }
    }

    async fn send(self, id: String) -> Result<(), ServerFnError> {
        match self {
            Self::Role(role) => set_user_role(id, role).await,
            Self::Unlink => unlink_sso(id).await,
            Self::Password(password) => set_user_password(id, password).await,
            Self::Delete => delete_user(id).await,
        }
    }

    /// Puts what the server confirmed into the list, which is asked for again but may not come.
    fn apply(&self, users: &mut Vec<UserSummary>, id: &str) {
        if *self == Self::Delete {
            users.retain(|user| user.id != id);
        } else if let Some(user) = users.iter_mut().find(|user| user.id == id) {
            match self {
                Self::Role(role) => user.role = *role,
                Self::Unlink => user.sso_name = None,
                Self::Password(_) => {
                    user.has_password = true;
                    user.sso_name = None;
                }
                Self::Delete => {}
            }
        }
    }

    fn said(&self, t: Translator) -> &'static str {
        match self {
            Self::Role(_) => t.settings_users_role_updated(),
            Self::Unlink => t.settings_sso_unlinked(),
            Self::Password(_) => t.settings_password_updated(),
            Self::Delete => t.settings_users_deleted(),
        }
    }
}

/// The one change that is under way, or the last one while it failed.
#[derive(Clone, PartialEq, Debug)]
struct Change {
    /// Empty for a new account.
    user: String,
    part: Part,
    failed: Option<String>,
}

fn lost_admin(error: &ServerFnError) -> bool {
    matches!(
        error,
        ServerFnError::ServerError {
            code: api::FORBIDDEN_CODE,
            ..
        }
    )
}

fn reason(error: &ServerFnError, t: Translator) -> String {
    match error {
        ServerFnError::ServerError { message, .. } if message == LAST_ADMIN => {
            t.settings_users_last_admin().to_string()
        }
        ServerFnError::ServerError { message, .. } if message == MANAGED_OWNER => {
            t.settings_users_managed_owner().to_string()
        }
        _ => friendly_error(error),
    }
}

#[derive(Clone, Copy)]
struct Household {
    auth: Auth,
    notices: Option<Notices>,
    people: Signal<People>,
    /// Numbers the reads: only the answer to the last one counts.
    reads: Signal<u32>,
    reading: Signal<bool>,
    change: Signal<Option<Change>>,
    /// Whose window is open.
    open: Signal<Option<String>>,
    asks_to_delete: Signal<bool>,
    adding: Signal<bool>,
    /// The password being typed for somebody else, gone with its window.
    secret: Signal<String>,
}

impl PartialEq for Household {
    fn eq(&self, other: &Self) -> bool {
        self.people == other.people
    }
}

fn use_household() -> Household {
    Household {
        auth: use_auth(),
        notices: try_use_context(),
        people: use_signal(|| People::Loading),
        reads: use_signal(|| 0),
        reading: use_signal(|| false),
        change: use_signal(|| None),
        open: use_signal(|| None),
        asks_to_delete: use_signal(|| false),
        adding: use_signal(|| false),
        secret: use_signal(String::new),
    }
}

impl Household {
    /// Work belongs to the list, not to a window that can be closed meanwhile. It ends with the
    /// list, so an answer never reaches another account.
    fn work(self, job: impl std::future::Future<Output = ()> + 'static) {
        dioxus::core::Runtime::current().in_scope(self.people.origin_scope(), || spawn(job));
    }

    fn say(self, text: String) {
        if let Some(notices) = self.notices {
            notices.show(text);
        }
    }

    fn begin_read(mut self) -> u32 {
        if *self.people.peek() == People::Failed {
            self.people.set(People::Loading);
        }
        self.reading.set(true);
        let number = *self.reads.peek() + 1;
        self.reads.set(number);
        number
    }

    async fn read(self) {
        let number = self.begin_read();
        let answer = self.auth.call(get_users()).await;
        self.heard(number, answer);
    }

    fn heard(mut self, number: u32, answer: Result<Vec<UserSummary>, ServerFnError>) {
        if *self.reads.peek() != number {
            return;
        }
        self.reading.set(false);
        match answer {
            Ok(users) => {
                let gone = (self.open.peek().as_ref())
                    .is_some_and(|id| !users.iter().any(|user| user.id == *id));
                self.people.set(People::Known { users, old: false });
                if gone {
                    self.close();
                    self.say(current_translator().settings_users_gone().to_string());
                }
            }
            Err(error) if lost_admin(&error) => self.auth.set_role(Role::User),
            Err(_) => match &mut *self.people.write() {
                People::Known { old, .. } => *old = true,
                people => *people = People::Failed,
            },
        }
    }

    fn is_old(self) -> bool {
        matches!(*self.people.peek(), People::Known { old: true, .. })
    }

    fn is_busy(self) -> bool {
        self.change
            .read()
            .as_ref()
            .is_some_and(|change| change.failed.is_none())
    }

    /// Takes the only place for a change. A second press finds it taken.
    fn begin(mut self, user: &str, part: Part) -> bool {
        if self
            .change
            .peek()
            .as_ref()
            .is_some_and(|change| change.failed.is_none())
        {
            return false;
        }
        self.change.set(Some(Change {
            user: user.to_string(),
            part,
            failed: None,
        }));
        true
    }

    fn failed(mut self, user: String, part: Part, error: &ServerFnError) {
        let why = reason(error, current_translator());
        let seen = if part == Part::New {
            *self.adding.peek()
        } else {
            self.open.peek().as_deref() == Some(&user)
        };
        if seen {
            self.change.set(Some(Change {
                user,
                part,
                failed: Some(why),
            }));
        } else {
            self.change.set(None);
            self.say(why);
        }
    }

    fn done(mut self, act: &Act, id: &str) {
        self.change.set(None);
        if let People::Known { users, .. } = &mut *self.people.write() {
            act.apply(users, id);
        }
        if matches!(act, Act::Password(_)) {
            self.secret.set(String::new());
        }
        if *act == Act::Delete && self.open.peek().as_deref() == Some(id) {
            self.close();
        }
        self.say(act.said(current_translator()).to_string());
    }

    /// Asks for the list again and never for the change.
    async fn follow_up(self, said: Option<String>) {
        self.read().await;
        if let Some(said) = said.filter(|_| self.is_old()) {
            self.say(format!(
                "{said} · {}",
                current_translator().settings_users_list_old()
            ));
        }
    }

    fn act(self, id: String, act: Act) {
        if !self.begin(&id, act.part()) {
            return;
        }
        self.work(async move {
            let mut said = None;
            match self.auth.call(act.clone().send(id.clone())).await {
                Ok(()) => {
                    self.done(&act, &id);
                    if act == Act::Role(Role::User)
                        && self.auth.peek_user_id().as_ref() == Some(&id)
                    {
                        let mut auth = self.auth;
                        auth.set_role(Role::User);
                        return;
                    }
                    said = Some(act.said(current_translator()).to_string());
                }
                Err(error) if lost_admin(&error) => {
                    let mut auth = self.auth;
                    auth.set_role(Role::User);
                    return;
                }
                Err(error) => self.failed(id, act.part(), &error),
            }
            self.follow_up(said).await;
        });
    }

    fn add(mut self, username: String, password: String) {
        if !self.begin("", Part::New) {
            return;
        }
        self.work(async move {
            let mut said = None;
            match self.auth.call(create_user(username, password)).await {
                Ok(user) => {
                    self.change.set(None);
                    if *self.adding.peek() {
                        self.close();
                    }
                    if let People::Known { users, .. } = &mut *self.people.write() {
                        users.push(UserSummary {
                            id: user.id,
                            username: user.username.clone(),
                            role: user.role,
                            has_password: true,
                            sso_name: None,
                        });
                    }
                    let created = current_translator().settings_users_created(&user.username);
                    self.say(created.clone());
                    said = Some(created);
                }
                Err(error) if lost_admin(&error) => {
                    self.auth.set_role(Role::User);
                    return;
                }
                Err(error) => self.failed(String::new(), Part::New, &error),
            }
            self.follow_up(said).await;
        });
    }

    fn close(mut self) {
        self.open.set(None);
        self.asks_to_delete.set(false);
        self.adding.set(false);
        self.secret.set(String::new());
        self.forget();
    }

    /// A reason that was read. What is under way stays.
    fn forget(mut self) {
        if self
            .change
            .peek()
            .as_ref()
            .is_some_and(|change| change.failed.is_some())
        {
            self.change.set(None);
        }
    }

    /// What became of the last change, for the place of a sentence of its part.
    fn status(self, user: &str, part: Part) -> Option<Element> {
        let change = self
            .change
            .read()
            .clone()
            .filter(|change| change.user == user && change.part == part)?;
        Some(match change.failed {
            None => rsx! { SettingStatus { saving: true } },
            Some(problem) => rsx! { SettingStatus { problem } },
        })
    }
}

#[component]
pub fn UserManager() -> Element {
    let auth = use_auth();
    rsx! {
        for id in auth.user_id() {
            Users { key: "{id}", own: id.clone() }
        }
    }
}

#[component]
fn Users(own: String) -> Element {
    let household = use_household();
    use_future(move || household.read());
    rsx! { UserList { household, own } }
}

#[component]
fn UserList(household: Household, own: String) -> Element {
    let mut household = household;
    let t = use_i18n();
    let people = household.people.read().clone();
    let open = (household.open)();
    let (users, old) = match &people {
        People::Known { users, old } => (users.clone(), *old),
        _ => (Vec::new(), false),
    };
    let edited = users
        .iter()
        .find(|user| Some(&user.id) == open.as_ref())
        .cloned();
    rsx! {
        SettingsSection {
            title: t.settings_users_title(),
            header_right: rsx! {
                if old {
                    HeadButton {
                        word: t.errors_retry(),
                        name: "{t.settings_users_list_old()} {t.errors_retry()}",
                        look: "bg-beet-gold-surface border border-beet-gold/30 text-beet-gold",
                        busy: (household.reading)(),
                        onclick: move |()| household.work(household.read()),
                        IconRefreshCw { size: 16 }
                    }
                } else {
                    HeadButton {
                        id: "add-user",
                        word: t.settings_users_add_title(),
                        name: t.settings_users_add_title(),
                        look: "bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105",
                        onclick: move |()| household.adding.set(true),
                        IconPlus { size: 16 }
                    }
                }
            },
            div { "data-focus-list": "true", tabindex: "-1", class: "outline-none",
                SettingList {
                    match &people {
                        People::Loading => rsx! {
                            div { role: "status", class: ROW, Loading {} }
                        },
                        People::Failed => rsx! {
                            div { class: ROW,
                                p { role: "alert", class: "{DETAIL} flex-1 min-w-0", "{t.settings_users_load_failed()}" }
                                button {
                                    r#type: "button",
                                    class: "{PILL} px-[14px] gap-[8px] bg-beet-surface-high border border-beet-border-default text-beet-text-primary",
                                    onclick: move |_| household.work(household.read()),
                                    IconRefreshCw { size: 16 }
                                    "{t.errors_retry()}"
                                }
                            }
                        },
                        People::Known { users, .. } if users.is_empty() => rsx! {
                            div { class: ROW, p { class: DETAIL, "{t.settings_users_empty()}" } }
                        },
                        People::Known { users, .. } => rsx! {
                            for user in users.iter().cloned() {
                                PersonRow {
                                    key: "{user.id}",
                                    own: user.id == own,
                                    on_manage: {
                                        let id = user.id.clone();
                                        move |()| {
                                            household.forget();
                                            household.open.set(Some(id.clone()));
                                        }
                                    },
                                    user,
                                }
                            }
                        },
                    }
                }
            }
        }
        for user in edited.clone() {
            PersonEditor { key: "{user.id}", household, own: user.id == own, user }
        }
        if let Some(user) = edited.filter(|_| (household.asks_to_delete)()) {
            DeleteQuestion { household, user }
        }
        if (household.adding)() {
            AddPerson { household }
        }
    }
}

#[component]
fn HeadButton(
    #[props(default)] id: Option<&'static str>,
    word: &'static str,
    #[props(into)] name: String,
    look: &'static str,
    #[props(default)] busy: bool,
    onclick: EventHandler<()>,
    /// The icon.
    children: Element,
) -> Element {
    // A long word does not fit beside the heading of a narrow phone.
    let short = if word.chars().count() > 8 {
        "max-[389px]:w-[44px] max-[389px]:px-0"
    } else {
        ""
    };
    let hidden = if short.is_empty() {
        ""
    } else {
        "max-[389px]:hidden"
    };
    rsx! {
        button {
            id,
            r#type: "button",
            aria_label: "{name}",
            title: "{name}",
            aria_busy: busy.then_some("true"),
            class: "{PILL} gap-[8px] px-[16px] {look} {short}",
            onclick: move |_| if !busy { onclick.call(()) },
            if busy { IconLoader { size: 16 } } else { {children} }
            span { class: hidden, "{word}" }
        }
    }
}

/// How an account signs in, when it is not just with a password.
fn sign_in_tags(user: &UserSummary) -> Vec<String> {
    let t = current_translator();
    let sso = user
        .sso_name
        .as_ref()
        .map(|name| t.settings_users_tag_sso(name));
    let none = (!user.has_password).then(|| t.settings_users_tag_no_password().to_string());
    sso.into_iter().chain(none).collect()
}

fn role_name(role: Role, t: Translator) -> (&'static str, BadgeTone) {
    if role.is_admin() {
        (t.settings_account_role_admin(), BadgeTone::Accent)
    } else {
        (t.settings_account_role_member(), BadgeTone::Muted)
    }
}

#[component]
fn PersonRow(user: UserSummary, own: bool, on_manage: EventHandler<()>) -> Element {
    let t = use_i18n();
    let letter = user
        .username
        .chars()
        .next()
        .map_or_else(|| "U".to_string(), |c| c.to_uppercase().to_string());
    let look = if user.role.is_admin() {
        "bg-beet-accent-surface border-beet-accent-solid/35 text-beet-accent-text"
    } else {
        "bg-beet-leaf-surface border-beet-leaf-solid/30 text-beet-leaf-text"
    };
    let (role, tone) = role_name(user.role, t);
    let name = t.settings_users_manage_for(&user.username);
    rsx! {
        div { "data-focus-row": "true", class: ROW,
            div { aria_hidden: "true", class: "w-[36px] h-[36px] rounded-full border inline-flex items-center justify-center font-semibold text-[13px] shrink-0 {look}",
                "{letter}"
            }
            div { class: "flex-1 min-w-0 flex flex-col items-start gap-[4px] sm:flex-row sm:flex-wrap sm:items-center sm:gap-[8px]",
                span { class: "min-w-0 text-[14px] leading-[20px] font-semibold font-display text-beet-text-primary [overflow-wrap:anywhere]", "{user.username}" }
                span { class: "min-w-0 flex flex-wrap items-center gap-[8px]",
                    SettingBadge { label: role, tone, mono: true }
                    if own {
                        SettingBadge { label: t.settings_users_badge_you(), tone: BadgeTone::Leaf }
                    }
                    for tag in sign_in_tags(&user) {
                        SettingBadge { label: tag, tone: BadgeTone::Muted }
                    }
                }
            }
            button {
                r#type: "button",
                aria_label: "{name}",
                title: "{name}",
                class: "{PILL} gap-[6px] px-[14px] max-[359px]:w-[44px] max-[359px]:px-0 bg-beet-surface-high border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-highest",
                onclick: move |_| on_manage.call(()),
                span { class: "max-[359px]:hidden", "{t.settings_users_manage()}" }
                IconChevronRight { size: 16, class: "shrink-0" }
            }
        }
    }
}

/// A password for somebody else. Autofill is off: the browser must neither fill in the admin's
/// own password nor save this one as theirs.
#[component]
fn OtherAccountPassword(value: String, oninput: EventHandler<String>, id: String) -> Element {
    rsx! {
        TextInput { id, value, oninput, placeholder: "", autofill: Autofill::Off, kind: FieldKind::Password, class: FIELD }
    }
}

fn sign_in_words(user: &UserSummary, t: Translator) -> String {
    match (&user.sso_name, user.has_password) {
        (Some(name), true) => t.settings_users_by_both(name),
        (Some(name), false) => t.settings_users_by_sso(name),
        (None, true) => t.settings_users_by_password().to_string(),
        (None, false) => t.settings_users_by_nothing().to_string(),
    }
}

fn longer(a: &'static str, b: &'static str) -> &'static str {
    if a.chars().count() < b.chars().count() {
        b
    } else {
        a
    }
}

/// Everything about one account. Nothing in it moves while it is open, so the red button at its
/// end never comes to lie under a finger.
#[component]
fn PersonEditor(household: Household, user: UserSummary, own: bool) -> Element {
    let mut household = household;
    let t = use_i18n();
    let mut password = household.secret;
    let mut no_password = use_signal(|| false);
    let mut role_place = use_press_place();
    let was = use_hook(|| user.clone());
    let id = use_signal(|| user.id.clone());
    let busy = household.is_busy();
    let held = busy.then_some("true");
    let (role, tone) = role_name(user.role, t);
    let is_admin = user.role.is_admin();
    let (role_note, other_role, role_action) = if is_admin {
        (
            t.settings_users_role_admin_note(),
            Role::User,
            t.settings_users_make_user(),
        )
    } else {
        (
            t.settings_users_role_member_note(),
            Role::Admin,
            t.settings_users_make_admin(),
        )
    };
    let deletes = busy && household.status(&user.id, Part::Delete).is_some();
    let password_status = if no_password() {
        Some(rsx! { SettingStatus { problem: t.settings_password_empty_error() } })
    } else {
        household.status(&user.id, Part::Password)
    };
    let set_password = move |e: Event<FormData>| {
        e.prevent_default();
        if household.is_busy() {
            return;
        }
        no_password.set(password.peek().is_empty());
        if !password.peek().is_empty() {
            household.act(id(), Act::Password(password()));
        }
    };
    rsx! {
        Modal {
            on_close: move |()| household.close(),
            header: rsx! { h2 { class: "[overflow-wrap:anywhere]", "{t.settings_users_manage_for(&user.username)}" } },
            div { class: "@container space-y-[20px]",
                section { aria_label: t.settings_users_role_title(), class: PART,
                    div { class: "min-w-0 space-y-[4px]",
                        div { class: "flex items-center gap-[8px]",
                            h3 { class: TITLE, "{t.settings_users_role_title()}" }
                            SettingBadge { label: role, tone, mono: true }
                        }
                        // As high as the longer sentence, so the change of a role moves nothing.
                        InPlaceOf {
                            sentence: longer(t.settings_users_role_admin_note(), t.settings_users_role_member_note()),
                            status: household.status(&user.id, Part::Role).unwrap_or_else(|| rsx! { p { class: DETAIL, "{role_note}" } }),
                        }
                    }
                    button {
                        id: "user-role",
                        r#type: "button",
                        aria_disabled: held,
                        class: "{FORM_SECONDARY_BUTTON_CLASS} self-start @min-[440px]:self-center shrink-0",
                        // The way back stands in the same place.
                        onclick: move |_| if role_place.press() && !busy { household.act(id(), Act::Role(other_role)) },
                        ChangingWords {
                            words: vec![t.settings_users_make_user().to_string(), t.settings_users_make_admin().to_string()],
                            showing: role_action,
                        }
                    }
                }
                section { aria_label: t.settings_account_title(), class: "{PART} pt-[20px] border-t border-beet-border-subtle",
                    div { class: "min-w-0 space-y-[4px]",
                        h3 { class: TITLE, "{t.settings_account_title()}" }
                        div { class: DETAIL,
                            ChangingWords {
                                words: vec![sign_in_words(&was, t), t.settings_users_by_password().to_string(), t.settings_users_by_nothing().to_string()],
                                showing: sign_in_words(&user, t),
                                align: "items-start justify-items-start",
                            }
                        }
                        if was.sso_name.is_some() {
                            div { class: if user.sso_name.is_none() { "invisible" },
                                InPlaceOf { sentence: t.settings_users_unlink_note(), status: household.status(&user.id, Part::SignIn) }
                            }
                        }
                    }
                    if was.sso_name.is_some() {
                        button {
                            id: "user-unlink",
                            r#type: "button",
                            aria_disabled: held,
                            class: "{FORM_SECONDARY_BUTTON_CLASS} self-start @min-[440px]:self-center shrink-0",
                            class: if user.sso_name.is_none() { "invisible" },
                            onclick: move |_| if !busy { household.act(id(), Act::Unlink) },
                            "{t.settings_sso_unlink_btn()}"
                        }
                    }
                }
                if own {
                    section { aria_label: t.settings_password_section(), class: "pt-[20px] border-t border-beet-border-subtle space-y-[4px]",
                        h3 { class: TITLE, "{t.settings_password_section()}" }
                        p { class: DETAIL, "{t.settings_users_own_password()}" }
                    }
                } else {
                    form {
                        method: "post",
                        class: "pt-[20px] border-t border-beet-border-subtle space-y-[8px]",
                        onsubmit: set_password,
                        label { r#for: "reset-user-password", class: "block {TITLE}", "{t.settings_users_new_password_for_aria(&user.username)}" }
                        div { class: "flex gap-[8px]",
                            div { class: "flex-1 min-w-0",
                                OtherAccountPassword {
                                    id: "reset-user-password",
                                    value: password(),
                                    oninput: move |value| {
                                        no_password.set(false);
                                        password.set(value);
                                    },
                                }
                            }
                            button { r#type: "submit", aria_disabled: held, class: "{FORM_SECONDARY_BUTTON_CLASS} shrink-0", "{t.settings_save()}" }
                        }
                        InPlaceOf { sentence: t.settings_users_reset_note(), status: password_status }
                    }
                }
                section { aria_label: t.settings_users_delete_title(), class: "{PART} pt-[20px] border-t border-beet-border-default",
                    div { class: "min-w-0 space-y-[4px]",
                        h3 { class: TITLE, "{t.settings_users_delete_title()}" }
                        InPlaceOf {
                            sentence: if own { t.settings_users_delete_own() } else { t.settings_users_delete_note() },
                            status: household.status(&user.id, Part::Delete).filter(|_| !deletes),
                        }
                    }
                    if !own {
                        button {
                            id: "user-delete",
                            r#type: "button",
                            aria_disabled: held,
                            aria_busy: deletes.then_some("true"),
                            class: "{button_classes(ButtonVariant::Danger, ButtonSize::Lg, ButtonShape::Rounded)} self-start @min-[440px]:self-center shrink-0 aria-disabled:opacity-50 aria-disabled:cursor-default",
                            onclick: move |_| if !busy {
                                household.forget();
                                household.asks_to_delete.set(true);
                            },
                            if deletes { IconLoader { size: 16 } } else { IconTrash2 { size: 16 } }
                            "{t.settings_common_delete()}"
                        }
                    }
                }
            }
        }
    }
}

/// Names the account and what goes with it. Enter deletes nothing: the focus is on the text.
#[component]
fn DeleteQuestion(household: Household, user: UserSummary) -> Element {
    let mut household = household;
    let t = use_i18n();
    let mut place = use_press_place();
    // The press that asked is the first one here.
    use_hook(|| {
        place.press();
    });
    rsx! {
        ConfirmModal {
            title: t.settings_users_delete_question(&user.username),
            message: t.settings_users_delete_confirm(),
            confirm_label: t.settings_common_delete(),
            danger: true,
            on_confirm: move |()| if place.press() {
                household.asks_to_delete.set(false);
                household.act(user.id.clone(), Act::Delete);
            },
            // The second of two quick presses falls beside the window and would close it.
            on_cancel: move |()| if place.press() { household.asks_to_delete.set(false) },
        }
    }
}

#[component]
fn AddPerson(household: Household) -> Element {
    let t = use_i18n();
    let mut username = use_signal(String::new);
    let mut password = household.secret;
    let mut incomplete = use_signal(|| false);
    let busy = household.is_busy();
    let status = if incomplete() {
        Some(rsx! { SettingStatus { problem: t.settings_users_required_fields() } })
    } else {
        household.status("", Part::New)
    };
    let create = move |e: Event<FormData>| {
        e.prevent_default();
        let name = username.peek().trim().to_string();
        incomplete.set(name.is_empty() || password.peek().is_empty());
        if !*incomplete.peek() {
            household.add(name, password());
        }
    };
    rsx! {
        Modal {
            on_close: move |()| household.close(),
            header: rsx! { h2 { "{t.settings_users_add_title()}" } },
            footer: rsx! {
                div { class: "flex justify-end gap-[8px]",
                    button { r#type: "button", class: FORM_SECONDARY_BUTTON_CLASS, onclick: move |_| household.close(), "{t.settings_cancel()}" }
                    button {
                        r#type: "submit",
                        form: "add-user-form",
                        aria_disabled: busy.then_some("true"),
                        class: PRIMARY_BUTTON_CLASS,
                        ChangingWords {
                            words: vec![t.settings_users_create_btn().to_string()],
                            working: t.settings_users_creating(),
                            showing: if busy { t.settings_users_creating() } else { t.settings_users_create_btn() },
                        }
                    }
                }
            },
            form { id: "add-user-form", method: "post", class: "space-y-[16px]", onsubmit: create,
                div {
                    label { r#for: "new-user-username", class: LABEL_CLASS, "{t.settings_users_new_username_label()}" }
                    TextInput {
                        id: "new-user-username",
                        value: username(),
                        oninput: move |value| { incomplete.set(false); username.set(value); },
                        placeholder: "",
                        no_autocorrect: true,
                        class: FIELD,
                    }
                }
                div {
                    label { r#for: "new-user-password", class: LABEL_CLASS, "{t.settings_users_new_password_label()}" }
                    OtherAccountPassword {
                        id: "new-user-password",
                        value: password(),
                        oninput: move |value| { incomplete.set(false); password.set(value); },
                    }
                }
                InPlaceOf { sentence: t.settings_users_add_note(), status }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn person(id: &str, role: Role, sso: Option<&str>) -> UserSummary {
        UserSummary {
            id: id.into(),
            username: format!("listener-{id}"),
            role,
            has_password: true,
            sso_name: sso.map(str::to_string),
        }
    }

    fn two() -> Vec<UserSummary> {
        vec![
            person("a", Role::Admin, None),
            person("b", Role::User, Some("b@id")),
        ]
    }

    fn refused(code: u16, message: &str) -> ServerFnError {
        ServerFnError::ServerError {
            message: message.into(),
            code,
            details: None,
        }
    }

    /// The list as the admin `a` sees it, and what it runs on.
    struct Screen(VirtualDom, Household);

    impl Screen {
        fn new() -> Self {
            let mut dom = VirtualDom::new(|| {
                let state = use_signal(|| {
                    Some(api::auth::AuthResponse {
                        username: "listener-a".into(),
                        user_id: "a".into(),
                        navidrome_status: Default::default(),
                        role: Role::Admin,
                        rename_allowed: false,
                        password_change_required: false,
                    })
                });
                use_context_provider(|| Auth::new(state));
                let notices = crate::use_notices();
                let household = use_household();
                use_hook(|| dioxus::core::provide_root_context(household));
                rsx! {
                    crate::FloatingNotice { notices }
                    UserList { household, own: "a" }
                }
            });
            dom.rebuild_in_place();
            let household = dom.in_scope(ScopeId::ROOT, consume_context::<Household>);
            Self(dom, household)
        }

        fn known() -> Self {
            let mut screen = Self::new();
            screen.answer(Ok(two()));
            screen
        }

        fn on(&mut self, act: impl FnOnce(Household)) {
            let household = self.1;
            self.0.in_scope(ScopeId::APP, || act(household));
            self.0.render_immediate(&mut dioxus::core::NoOpMutations);
        }

        fn answer(&mut self, answer: Result<Vec<UserSummary>, ServerFnError>) {
            self.on(|household| {
                let number = household.begin_read();
                household.heard(number, answer);
            });
        }

        fn html(&self) -> String {
            dioxus_ssr::render(&self.0)
        }
    }

    #[tokio::test]
    async fn before_an_answer_nobody_is_counted_or_missed() {
        let mut screen = Screen::new();
        assert!(screen.html().contains("Loading..."), "{}", screen.html());
        screen.answer(Err(refused(503, "")));
        let html = screen.html();
        assert!(
            html.contains("Couldn’t load household users") && html.contains("Retry"),
            "{html}"
        );
        assert!(
            !html.contains("No users found") && !html.contains("0 account"),
            "{html}"
        );
        // Only an empty answer is an empty household.
        screen.answer(Ok(Vec::new()));
        assert!(
            screen.html().contains("No users found"),
            "{}",
            screen.html()
        );
    }

    #[tokio::test]
    async fn a_list_that_cannot_be_read_again_stays_and_says_so() {
        let mut screen = Screen::known();
        screen.answer(Err(refused(503, "")));
        let html = screen.html();
        assert!(
            html.contains("listener-a") && html.contains("listener-b"),
            "{html}"
        );
        assert!(
            html.contains("The list may be old. Retry") && !html.contains("add-user"),
            "{html}"
        );
        screen.answer(Ok(two()));
        assert!(screen.html().contains("add-user"), "{}", screen.html());
    }

    #[tokio::test]
    async fn only_the_answer_to_the_last_question_counts() {
        let mut screen = Screen::known();
        screen.on(|household| {
            let early = household.begin_read();
            let late = household.begin_read();
            household.heard(late, Ok(two()));
            household.heard(early, Ok(Vec::new()));
        });
        assert!(screen.html().contains("listener-b"), "{}", screen.html());
    }

    #[tokio::test]
    async fn a_change_is_sent_once_and_shown_before_the_list_comes() {
        let mut screen = Screen::known();
        screen.on(|household| {
            assert!(household.begin("b", Part::Role));
            assert!(!household.begin("b", Part::Role) && !household.begin("a", Part::Delete));
            household.done(&Act::Role(Role::Admin), "b");
            assert!(household.begin("b", Part::Role));
            household.done(&Act::Delete, "b");
        });
        let html = screen.html();
        assert!(
            !html.contains("listener-b") && html.contains("listener-a"),
            "{html}"
        );
    }

    #[tokio::test]
    async fn everybody_has_one_button_and_a_window_with_their_name() {
        let mut screen = Screen::known();
        let html = screen.html();
        assert_eq!(
            html.matches("aria-label=\"Manage listener-").count(),
            2,
            "{html}"
        );
        assert_eq!(html.matches("<button").count(), 3, "{html}");
        screen.on(|mut household| household.open.set(Some("b".into())));
        let html = screen.html();
        for id in [
            "user-role",
            "user-unlink",
            "reset-user-password",
            "user-delete",
        ] {
            assert!(html.contains(&format!("id=\"{id}\"")), "{id}: {html}");
        }
        // The question names who is meant in its title.
        screen.on(|mut household| household.asks_to_delete.set(true));
        let asked = screen.html();
        assert!(
            asked.contains(">Delete listener-b?</h2>")
                && !asked.contains(">Delete listener-b? This"),
            "{asked}"
        );
        screen.on(|mut household| household.asks_to_delete.set(false));
        // The own account has no password of its own to reset here, and is not to be deleted.
        screen.on(|mut household| household.open.set(Some("a".into())));
        let html = screen.html();
        assert!(
            !html.contains("reset-user-password") && !html.contains("user-delete"),
            "{html}"
        );
        assert!(html.contains("Another admin can."), "{html}");
    }

    #[tokio::test]
    async fn a_refusal_is_told_in_the_part_that_was_pressed() {
        let mut screen = Screen::known();
        screen.on(|mut household| {
            household.open.set(Some("a".into()));
            assert!(household.begin("a", Part::Role));
            household.failed(
                "a".into(),
                Part::Role,
                &refused(api::REFUSAL_CODE, LAST_ADMIN),
            );
        });
        let html = screen.html();
        assert!(
            html.contains("Make somebody else an admin first."),
            "{html}"
        );
        assert!(html.contains("listener-a"), "{html}");
    }

    #[tokio::test]
    async fn a_protected_owner_is_not_told_to_promote_another_admin() {
        let mut screen = Screen::known();
        screen.on(|mut household| {
            household.open.set(Some("a".into()));
            assert!(household.begin("a", Part::Role));
            household.failed(
                "a".into(),
                Part::Role,
                &refused(api::REFUSAL_CODE, MANAGED_OWNER),
            );
        });
        let html = screen.html();
        assert!(
            html.contains("The server owner must stay an admin"),
            "{html}"
        );
    }

    #[tokio::test]
    async fn an_account_that_is_gone_closes_its_window_and_forgets_the_password() {
        let mut screen = Screen::known();
        screen.on(|mut household| {
            household.open.set(Some("b".into()));
            household.secret.set("a-typed-secret".into());
        });
        assert!(screen.html().contains("a-typed-secret"));
        screen.answer(Ok(vec![person("a", Role::Admin, None)]));
        let html = screen.html();
        assert!(
            !html.contains("reset-user-password") && !html.contains("a-typed-secret"),
            "{html}"
        );
        assert!(html.contains("This account no longer exists."), "{html}");
        screen.on(|household| assert!(household.secret.peek().is_empty()));
    }

    #[tokio::test]
    async fn who_is_no_admin_any_more_keeps_no_administration_open() {
        let mut screen = Screen::known();
        screen.answer(Err(refused(api::FORBIDDEN_CODE, "")));
        screen.on(|household| assert!(!household.auth.is_admin()));
    }

    #[test]
    fn a_password_for_another_account_is_not_the_admins_to_fill_or_save() {
        let mut dom = VirtualDom::new(|| {
            rsx! { OtherAccountPassword { id: "new-user-password", value: "", oninput: |_| {} } }
        });
        dom.rebuild_in_place();
        let field = dioxus_ssr::render(&dom);
        assert!(
            field.contains("autocomplete=\"off\"") && field.contains("type=\"password\""),
            "{field}"
        );
    }

    #[test]
    fn the_list_tags_the_linked_identity_and_missing_passwords() {
        let mut user = person("b", Role::User, Some("b@id"));
        assert_eq!(sign_in_tags(&user), ["single sign-on: b@id"]);
        user.has_password = false;
        assert_eq!(sign_in_tags(&user), ["single sign-on: b@id", "no password"]);
        assert!(sign_in_tags(&person("a", Role::User, None)).is_empty());
    }
}
