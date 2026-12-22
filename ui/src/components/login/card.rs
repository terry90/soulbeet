use dioxus::prelude::*;

use crate::Logo;

/// The main button of a [`SignInCard`].
pub const SIGN_IN_BUTTON_CLASS: &str = "group w-full min-h-[44px] px-[16px] py-[8px] rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink font-semibold text-[14px] leading-[20px] tracking-wide flex justify-center items-center gap-[8px] hover:brightness-105 active:scale-[0.98] aria-busy:pointer-events-none disabled:opacity-60 disabled:pointer-events-none transition-[color,background-color,border-color,filter,transform] cursor-pointer";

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
        div { class: "flex flex-col items-center min-h-dvh px-4 pt-[max(calc(28px+env(safe-area-inset-top,0px)),calc(50svh-247px))] pb-[calc(28px+env(safe-area-inset-bottom,0px))] bg-beet-canvas text-beet-text-primary font-display",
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
