//! Markup every settings panel shares.

use dioxus::prelude::*;

pub(super) const LABEL_CLASS: &str =
    "block text-[13px] leading-[1.4] font-medium text-beet-text-secondary mb-2";
/// A primary positive action button inside settings panels.
pub(super) const PRIMARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-2 px-4 py-2 min-h-[40px] text-[13px] font-semibold rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 transition-[color,background-color,border-color,filter] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-beet-leaf-solid focus-visible:ring-offset-2 focus-visible:ring-offset-beet-canvas";
/// A compact primary positive action button (no height/padding class collisions).
pub(super) const COMPACT_PRIMARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-2 px-3 py-1.5 min-h-[36px] text-[13px] font-semibold rounded-[8px] bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 transition-[color,background-color,border-color,filter] cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-beet-leaf-solid focus-visible:ring-offset-2 focus-visible:ring-offset-beet-canvas";
/// A secondary action button inside settings panels.
pub(super) const SECONDARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-2 px-3 py-1.5 min-h-[36px] text-[13px] font-medium rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-beet-leaf-solid focus-visible:ring-offset-2 focus-visible:ring-offset-beet-canvas";
/// A compact secondary action button (aligned to 36px touch-safe Studio height).
pub(super) const COMPACT_SECONDARY_BUTTON_CLASS: &str = SECONDARY_BUTTON_CLASS;
/// A tactile muted destructive button (quiet until hover, per DESIGN.md & Refactoring UI).
pub(super) const REMOVE_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-2 px-3 py-1.5 min-h-[36px] text-[13px] font-medium rounded-[8px] border border-beet-border-subtle bg-beet-surface text-beet-text-secondary hover:bg-beet-crimson-surface hover:border-beet-crimson-text/30 hover:text-beet-crimson-text transition-colors cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-beet-leaf-solid focus-visible:ring-offset-2 focus-visible:ring-offset-beet-canvas";

/// The unix time `at` in UTC, written with the chrono `format`; the bare
/// number when chrono cannot represent it.
pub(super) fn utc_time(at: i64, format: &str) -> String {
    match chrono::DateTime::from_timestamp(at, 0) {
        Some(time) => time.format(format).to_string(),
        None => at.to_string(),
    }
}

/// A settings card with its title.
#[component]
pub(super) fn Panel(title: String, children: Element) -> Element {
    rsx! {
        section {
            aria_label: "{title}",
            class: "bg-beet-surface-low border border-beet-border-subtle p-4 md:p-6 rounded-[12px]",
            h2 { class: "text-[18px] font-semibold tracking-[-0.015em] leading-[1.25] mb-4 text-beet-text-primary font-display", "{title}" }
            {children}
        }
    }
}

/// A heading inside a panel, above a list.
#[component]
pub(super) fn SectionTitle(title: String) -> Element {
    rsx! {
        h3 { class: "text-[15px] font-semibold leading-[1.35] mb-3 text-beet-text-primary font-display border-b border-beet-border-subtle pb-2",
            "{title}"
        }
    }
}

/// The outcome of the panel's last action; an empty text shows nothing.
#[component]
pub(super) fn Messages(error: String, #[props(default)] success: String) -> Element {
    rsx! {
        if !error.is_empty() {
            div {
                role: "alert",
                class: "mb-4 px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/40 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                "{error}"
            }
        }
        if !success.is_empty() {
            div {
                role: "status",
                class: "mb-4 px-4 py-3 bg-beet-leaf-surface border border-beet-leaf-solid/30 rounded-[8px] text-beet-leaf-text text-[13px] leading-[1.4]",
                "{success}"
            }
        }
    }
}

/// Shown while a panel's data loads.
#[component]
pub(super) fn Loading() -> Element {
    rsx! {
        div { class: "animate-pulse text-[13px] text-beet-text-tertiary", "Loading..." }
    }
}

/// A failed load with a way to try again.
#[component]
pub(super) fn LoadError(message: String, on_retry: EventHandler<MouseEvent>) -> Element {
    rsx! {
        div {
            role: "alert",
            class: "text-beet-crimson-text text-[13px] leading-[1.4] mb-3",
            "{message}"
        }
        button {
            r#type: "button",
            class: SECONDARY_BUTTON_CLASS,
            onclick: move |e| on_retry.call(e),
            "Retry"
        }
    }
}

/// One entry of a list in a panel.
#[component]
pub(super) fn ListRow(children: Element) -> Element {
    rsx! {
        li { class: "bg-beet-surface border border-beet-border-subtle p-3 md:p-4 rounded-[12px] hover:border-beet-border-default transition-colors",
            {children}
        }
    }
}
