use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{IconLoader, Logo};

const BUTTON_CLASS: &str = "group w-full min-h-[44px] px-[16px] py-[8px] rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink font-semibold text-[14px] leading-[20px] tracking-wide flex justify-center items-center gap-[8px] hover:brightness-105 active:scale-[0.98] aria-busy:pointer-events-none disabled:opacity-60 disabled:pointer-events-none transition-[color,background-color,border-color,filter,transform] cursor-pointer";

/// The card a listener meets before signing in. Its top stays where the
/// password form at rest is centred, so whatever comes later only grows down.
#[component]
pub fn SignInCard(
    title: String,
    text: String,
    children: Element,
    /// Centred below the card, such as the language picker.
    #[props(default)]
    footer: Option<Element>,
) -> Element {
    rsx! {
        div { class: "flex flex-col items-center min-h-dvh px-4 pt-[max(calc(28px+env(safe-area-inset-top,0px)),calc(50svh-296px))] pb-[calc(28px+env(safe-area-inset-bottom,0px))] bg-beet-canvas text-beet-text-primary font-display",
            div { class: "w-full max-w-[400px] bg-beet-surface-low border border-beet-border-subtle rounded-[16px] p-[24px] md:p-[28px]",
                div { class: "flex flex-col items-center text-center mb-[24px]",
                    Logo { size: 48, class: "mb-[12px]" }
                    h1 { class: "text-[22px] leading-[28px] md:text-[24px] font-bold tracking-tight text-beet-text-primary",
                        "{title}"
                    }
                    p { class: "mt-[4px] text-[13px] leading-[18px] text-beet-text-secondary", "{text}" }
                }
                {children}
            }
            if let Some(footer) = footer {
                div { class: "mt-[16px] flex justify-center", {footer} }
            }
        }
    }
}

/// The main button of a sign-in. Its size never follows its words, and while
/// it works it stays whole and takes no second press.
#[component]
pub fn SignInButton(
    #[props(default)] id: Option<&'static str>,
    label: String,
    working_label: String,
    working: bool,
    /// The last attempt with this button failed.
    #[props(default)]
    failed: bool,
    #[props(default)] disabled: bool,
    #[props(default)] leading: Option<Element>,
    #[props(default)] trailing: Option<Element>,
    /// Without it the button submits its form.
    #[props(default)]
    onclick: Option<EventHandler<()>>,
) -> Element {
    let t = use_i18n();
    rsx! {
        button {
            id,
            r#type: if onclick.is_some() { "button" } else { "submit" },
            class: BUTTON_CLASS,
            disabled,
            aria_busy: if working { "true" } else { "false" },
            onclick: move |_| {
                if let (Some(onclick), false) = (onclick, working) {
                    onclick.call(());
                }
            },
            if working {
                IconLoader { size: 16 }
                span { "{working_label}" }
            } else if failed {
                span { "{t.auth_try_again()}" }
            } else {
                {leading}
                span { "{label}" }
                {trailing}
            }
        }
    }
}
