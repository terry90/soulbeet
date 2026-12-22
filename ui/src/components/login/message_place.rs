use dioxus::prelude::*;

use crate::{IconAlertCircle, IconAlertTriangle, IconInfo, IconLoader};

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
    /// Takes the room of the message without its words being in the page.
    fn ghost(&self) -> Element {
        let (class, lines) = match self {
            Self::Failure(text) | Self::Notice(text) | Self::Warning(text) => (
                "pl-[35px] pr-[11px] py-[7px] border border-transparent",
                vec![text],
            ),
            Self::Hint(text) => ("", vec![text]),
            Self::Waiting { title, text } => ("", vec![title, text]),
        };
        rsx! {
            div { class: "[grid-area:1/1] invisible {class}", aria_hidden: "true",
                for line in lines {
                    div { "data-words": "{line}", class: "{TEXT} before:content-[attr(data-words)]" }
                }
            }
        }
    }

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

/// The place above a sign-in button, always as high as the longest message of
/// `room`: nothing moves when one comes or goes.
#[component]
pub fn SignInMessagePlace(
    shown: Option<SignInMessage>,
    room: Vec<SignInMessage>,
    /// Read out while the sign-in runs. The button shows it.
    #[props(default)]
    pending: Option<String>,
) -> Element {
    rsx! {
        div { class: "grid items-end my-[8px] min-h-[52px]",
            for message in room {
                {message.ghost()}
            }
            if let Some(message) = shown {
                {message.shown()}
            }
            span { role: "status", class: "sr-only", {pending.unwrap_or_default()} }
        }
    }
}
