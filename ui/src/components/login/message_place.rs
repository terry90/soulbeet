use dioxus::prelude::*;

use crate::{ChangingWords, IconAlertCircle, IconAlertTriangle, IconInfo, IconLoader};

/// What stands above a sign-in button.
#[derive(Clone, Debug, PartialEq)]
pub enum SignInMessage {
    Failure(String),
    /// A calm word, such as why the listener is asked to sign in.
    Notice(String),
    Warning(String),
    Hint(String),
    /// The sign-in goes on in another window.
    Waiting {
        title: String,
        text: String,
    },
}

const TEXT: &str = "text-[13px] leading-[18px]";
/// 12 beside and 8 above and below the text, the border included.
const BOX: &str =
    "flex items-start gap-[8px] px-[11px] py-[7px] rounded-[8px] border text-[13px] leading-[18px]";

impl SignInMessage {
    fn shown(&self) -> Element {
        match self {
            Self::Failure(text) => rsx! {
                div { role: "alert", class: "[grid-area:1/1] {BOX} bg-beet-crimson-surface border-beet-crimson-solid/40 text-beet-crimson-text",
                    IconAlertCircle { size: 16, class: "mt-px" }
                    span { class: "min-w-0", "{text}" }
                }
            },
            Self::Notice(text) => rsx! {
                div { role: "status", class: "[grid-area:1/1] {BOX} bg-beet-surface-high border-beet-border-subtle text-beet-text-secondary",
                    IconInfo { size: 16, class: "mt-px" }
                    span { class: "min-w-0", "{text}" }
                }
            },
            Self::Warning(text) => rsx! {
                div { role: "status", class: "[grid-area:1/1] {BOX} bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
                    IconAlertTriangle { size: 16, class: "mt-px" }
                    span { class: "min-w-0", "{text}" }
                }
            },
            Self::Hint(text) => rsx! {
                p { class: "[grid-area:1/1] {TEXT} text-beet-text-tertiary", "{text}" }
            },
            Self::Waiting { title, text } => rsx! {
                div { role: "status", class: "[grid-area:1/1] {TEXT}",
                    p { class: "flex items-start gap-[8px] font-semibold text-beet-text-primary",
                        IconLoader { size: 16, class: "mt-px text-beet-leaf-text" }
                        span { class: "min-w-0", "{title}" }
                    }
                    p { class: "text-beet-text-secondary", "{text}" }
                }
            },
        }
    }
}

/// Keeps the height the longest of `messages` needs, without showing any.
fn room_of(messages: impl IntoIterator<Item = SignInMessage>) -> Element {
    let (mut boxed, mut hints, mut waiting) = (Vec::new(), Vec::new(), Vec::new());
    for message in messages {
        match message {
            SignInMessage::Failure(text)
            | SignInMessage::Notice(text)
            | SignInMessage::Warning(text) => boxed.push(text),
            SignInMessage::Hint(text) => hints.push(text),
            SignInMessage::Waiting { title, text } => waiting.push((title, text)),
        }
    }
    rsx! {
        // The icon and the sides of the box count too.
        div { class: "[grid-area:1/1] pl-[36px] pr-[12px] py-[8px] {TEXT}",
            ChangingWords { words: boxed, showing: "", align: "justify-items-start" }
        }
        div { class: "[grid-area:1/1] {TEXT}",
            ChangingWords { words: hints, showing: "", align: "justify-items-start" }
        }
        for (title, text) in waiting {
            div { class: "[grid-area:1/1] {TEXT}",
                div { class: "font-semibold",
                    ChangingWords { words: vec![], showing: "", working: title, align: "justify-items-start" }
                }
                ChangingWords { words: vec![text], showing: "", align: "justify-items-start" }
            }
        }
    }
}

/// The place above a sign-in button, always as high as the longest message of
/// `room`: nothing moves when one comes or goes.
#[component]
pub fn SignInMessagePlace(
    shown: Option<SignInMessage>,
    room: Vec<SignInMessage>,
    /// Read out while the sign-in runs. The button shows it.
    #[props(default)]
    pending: Option<String>,
    /// What fills the place while there is nothing to say.
    #[props(default)]
    rest: Option<Element>,
) -> Element {
    let others = room
        .into_iter()
        .filter(|other| Some(other) != shown.as_ref());
    rsx! {
        div { class: "grid items-end my-[8px] min-h-[52px]",
            {room_of(others)}
            if let Some(message) = &shown {
                {message.shown()}
            } else if let Some(rest) = rest {
                div { class: "[grid-area:1/1] self-center", {rest} }
            }
            span { role: "status", class: "sr-only", {pending.unwrap_or_default()} }
        }
    }
}
