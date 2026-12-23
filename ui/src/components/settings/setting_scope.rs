//! What a setting counts for, said above its rows, and the rows of playback on the website and in
//! the desktop app. They follow the room they have, not the width of the window.

use dioxus::prelude::*;

use super::folder_manager::TITLE;
use crate::{ChangingWords, IconChevronRight};

const INSET: &str = "px-4 sm:px-5";

/// Rows that count for the same thing: this device, or the account on every device.
#[component]
pub fn SettingScope(
    label: &'static str,
    #[props(default = INSET)] inset: &'static str,
    children: Element,
) -> Element {
    rsx! {
        div {
            role: "group",
            aria_label: label,
            class: "@container min-w-0 [&>*+*+*]:border-t [&>*+*+*]:border-beet-border-subtle [&>*:nth-child(2)]:pt-[12px]",
            ScopeLabel { label, class: "{inset} pt-[14px] sm:pt-[16px]" }
            {children}
        }
    }
}

#[component]
pub fn ScopeLabel(label: &'static str, #[props(default, into)] class: String) -> Element {
    rsx! {
        p { class: "text-[13px] leading-[20px] font-semibold text-beet-text-secondary {class}", "{label}" }
    }
}

/// Opens the page with more about a setting. What it can say lies in one place, so the arrow stays.
#[component]
pub fn SettingLink(
    #[props(default)] id: Option<&'static str>,
    #[props(into)] aria_label: String,
    showing: &'static str,
    #[props(default)] or: Option<&'static str>,
    onclick: EventHandler<()>,
) -> Element {
    rsx! {
        button {
            id,
            r#type: "button",
            aria_label,
            class: "inline-flex min-w-0 items-center gap-[4px] min-h-[44px] text-left text-[13px] leading-[20px] font-medium text-beet-text-secondary hover:text-beet-text-primary cursor-pointer",
            onclick: move |_| onclick.call(()),
            ChangingWords {
                words: or.map(str::to_string).into_iter().collect(),
                showing,
                align: "items-center justify-items-start @min-[480px]:justify-items-end",
            }
            IconChevronRight { size: 16, class: "shrink-0" }
        }
    }
}

/// A switch with a link to more. The link lies under the words, or before the switch where there
/// is room.
#[component]
pub fn SettingSwitchRow(
    title: String,
    #[props(default)] detail: Option<Element>,
    link: Element,
    #[props(default = INSET)] inset: &'static str,
    /// The switch.
    children: Element,
) -> Element {
    rsx! {
        div { class: "grid grid-cols-[minmax(0,1fr)_auto] @min-[480px]:grid-cols-[minmax(0,1fr)_auto_auto] items-center gap-x-[16px] {inset} py-4",
            div { class: "min-w-0 space-y-[4px]",
                p { class: TITLE, "{title}" }
                {detail}
            }
            div { class: "col-start-1 row-start-2 min-w-0 -mt-[8px] -mb-[12px] @min-[480px]:col-start-2 @min-[480px]:row-start-1 @min-[480px]:-mt-[12px]",
                {link}
            }
            div { class: "col-start-2 row-start-1 -my-[12px] @min-[480px]:col-start-3", {children} }
        }
    }
}

/// A choice without words of its own under the title. Its `status` lies in the place of the title
/// where the choice needs the whole width, and under the title beside it.
#[component]
pub fn SettingChoiceRow(
    title: String,
    /// Kept and shown, but it does nothing now.
    #[props(default)]
    held: bool,
    #[props(default)] status: Option<Element>,
    /// See `InPlaceOf`.
    #[props(default)]
    late: bool,
    #[props(default = INSET)] inset: &'static str,
    /// The control.
    children: Element,
) -> Element {
    let half = if held { "opacity-50" } else { "" };
    let (below, above) = match (&status, late) {
        (None, _) => ("", ""),
        (Some(_), true) => (
            "beet-gives-way @min-[480px]:animate-none",
            "beet-comes-late",
        ),
        (Some(_), false) => ("invisible @min-[480px]:visible", ""),
    };
    rsx! {
        div { class: "flex flex-col gap-[8px] @min-[480px]:flex-row @min-[480px]:items-center @min-[480px]:justify-between @min-[480px]:gap-[16px] {inset} py-4",
            // A line of the status is a quarter of a pixel higher than the title.
            div { class: "relative min-w-0 min-h-[20px] grid grid-cols-[minmax(0,1fr)]",
                p { class: "{TITLE} col-start-1 row-start-1 {half} {below}", "{title}" }
                if let Some(status) = status {
                    div { class: "col-start-1 row-start-1 min-w-0 @min-[480px]:absolute @min-[480px]:top-full @min-[480px]:left-0 @min-[480px]:w-max {above}",
                        {status}
                    }
                }
            }
            div { class: "min-w-0 {half}", {children} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn html(app: fn() -> Element) -> String {
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn a_choice_that_is_held_back_stays_with_its_title() {
        let held =
            html(|| rsx! { SettingChoiceRow { title: "Music variety", held: true, "Balanced" } });
        assert!(
            held.contains("Music variety") && held.contains("Balanced"),
            "{held}"
        );
        assert_eq!(held.matches("opacity-50").count(), 2, "{held}");
    }

    #[test]
    fn a_status_covers_the_title_and_leaves_its_room() {
        let failed = html(
            || rsx! { SettingChoiceRow { title: "Music variety", status: rsx! { "Not saved" }, "Balanced" } },
        );
        assert!(
            failed.contains("Music variety") && failed.contains("Not saved"),
            "{failed}"
        );
        assert!(
            failed.contains("invisible @min-[480px]:visible"),
            "{failed}"
        );
    }

    #[test]
    fn rows_are_named_after_what_they_count_for() {
        let group = html(|| rsx! { SettingScope { label: "This browser", p { "Row" } } });
        assert!(
            group.contains("role=\"group\"") && group.contains("aria-label=\"This browser\""),
            "{group}"
        );
    }
}
