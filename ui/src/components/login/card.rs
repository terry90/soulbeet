use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

use crate::{ChangingWords, Logo};

const BUTTON_CLASS: &str = "group w-full min-h-[44px] px-[16px] py-[8px] rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink font-semibold text-[14px] leading-[20px] tracking-wide grid place-items-center hover:brightness-105 active:scale-[0.98] aria-busy:pointer-events-none disabled:opacity-60 disabled:pointer-events-none transition-[color,background-color,border-color,filter,transform] cursor-pointer";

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
                    p { class: "mt-[4px] text-[13px] leading-[18px] text-balance text-beet-text-secondary", "{text}" }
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
    // The shared part has the same icon before all its words. "Try again" has none and an arrow
    // stands behind its word, so these two lie over it.
    let has_arrow = trailing.is_some();
    let over = match (working, failed, trailing) {
        (true, ..) | (false, false, None) => None,
        (false, true, _) => Some(rsx! {
            span { "{t.auth_try_again()}" }
        }),
        (false, false, Some(arrow)) => Some(rsx! {
            span { "{label}" }
            {arrow}
        }),
    };
    let showing = match (working, failed) {
        (true, _) => working_label.clone(),
        (false, false) if has_arrow => String::new(),
        (false, _) => label.clone(),
    };
    let lies_over = over.is_some();
    let held = if working { vec![label] } else { vec![] };
    rsx! {
        button {
            id,
            r#type: if onclick.is_some() { "button" } else { "submit" },
            class: BUTTON_CLASS,
            disabled,
            aria_busy: if working { "true" } else { "false" },
            aria_disabled: if working { "true" } else { "false" },
            onclick: move |_| {
                if let (Some(onclick), false) = (onclick, working) {
                    onclick.call(());
                }
            },
            span {
                class: "[grid-area:1/1]",
                class: if lies_over { "invisible" },
                aria_hidden: lies_over.then_some("true"),
                ChangingWords { words: held, showing, working: working_label, icon: leading }
            }
            if let Some(over) = over {
                span { class: "[grid-area:1/1] flex justify-center items-center gap-[8px]", {over} }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LABEL: &str = "Sign in with a long provider name";
    const WORKING: &str = "Signing in...";

    fn render(working: bool, failed: bool) -> String {
        render_with(working, failed, None, None)
    }

    fn render_with(
        working: bool,
        failed: bool,
        leading: Option<Element>,
        trailing: Option<Element>,
    ) -> String {
        let mut dom = VirtualDom::new_with_props(
            SignInButton,
            SignInButtonProps {
                id: None,
                label: LABEL.into(),
                working_label: WORKING.into(),
                working,
                failed,
                disabled: false,
                leading,
                trailing,
                onclick: None,
            },
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    /// Whether one of the elements around `word` keeps it from being seen and read.
    fn is_hidden(html: &str, word: &str) -> bool {
        let before = &html[..html.find(&format!("{word}</span>")).unwrap()];
        let mut open: Vec<bool> = Vec::new();
        for tag in before.split('<').skip(1) {
            if tag.starts_with("/span") {
                open.pop();
            } else if tag.starts_with("span") {
                let tag = &tag[..tag.find('>').unwrap()];
                open.push(tag.contains("invisible") && tag.contains("aria-hidden"));
            }
        }
        open.contains(&true)
    }

    #[test]
    fn the_button_keeps_the_room_of_all_its_words() {
        for trailing in [false, true] {
            for (working, failed, seen) in [
                (false, false, LABEL),
                (true, false, WORKING),
                (false, true, "Try again"),
            ] {
                let arrow = trailing.then(|| rsx! { i { "arrow" } });
                let html = render_with(working, failed, None, arrow);
                for word in [LABEL, WORKING] {
                    assert_eq!(html.matches(word).count(), 1, "{word} in {html}");
                    assert_eq!(is_hidden(&html, word), word != seen, "{word} in {html}");
                }
                assert!(html.contains(&format!("{seen}</span>")), "{html}");
                assert_eq!(html.contains("arrow"), trailing && seen == LABEL, "{html}");
            }
        }
    }

    #[test]
    fn try_again_stands_alone_and_the_label_keeps_its_icon() {
        let icon = || Some(rsx! { i { "icon" } });
        assert!(!is_hidden(&render_with(false, false, icon(), None), LABEL));
        let failed = render_with(false, true, icon(), None);
        assert!(is_hidden(&failed, LABEL), "{failed}");
        assert!(!is_hidden(&failed, "Try again"), "{failed}");
        // The icon is held with the label, so the room is the same as before.
        assert!(failed.find("icon").unwrap() < failed.find(LABEL).unwrap());
        assert!(failed.find(LABEL).unwrap() < failed.find("Try again").unwrap());
    }

    #[test]
    fn a_working_button_says_so_and_keeps_the_focus() {
        let html = render(true, false);
        assert!(html.contains("aria-busy=\"true\""), "{html}");
        assert!(html.contains("aria-disabled=\"true\""), "{html}");
        assert!(!html.contains(" disabled=true"), "{html}");
        assert!(!render(false, false).contains("aria-disabled=\"true\""));
    }
}
