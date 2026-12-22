//! Shared settings controls keep a 44px touch target and wrap long labels.

use dioxus::prelude::*;
use soulbeet_i18n::use_i18n;

pub(super) const LABEL_CLASS: &str =
    "block text-[12px] leading-[1.4] font-medium text-beet-text-secondary mb-1.5";
pub(super) const SETTINGS_INPUT_CLASS: &str = "w-full min-w-0 min-h-[44px] px-3 rounded-[8px] bg-beet-sunken border border-beet-border-default focus:border-beet-leaf-solid focus:bg-beet-surface text-beet-text-primary text-[13px] placeholder:text-beet-text-tertiary transition-colors disabled:opacity-50 disabled:cursor-not-allowed";
pub(super) const PRIMARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-2 px-4 py-1.5 min-h-[44px] text-[13px] font-semibold rounded-full bg-beet-leaf-solid text-beet-leaf-ink not-aria-disabled:hover:brightness-105 not-aria-disabled:active:scale-[0.98] transition-[color,background-color,border-color,filter,transform] duration-150 cursor-pointer aria-disabled:cursor-wait max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";
pub(super) const COMPACT_PRIMARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 min-h-[44px] text-[12.5px] font-semibold rounded-full bg-beet-leaf-solid text-beet-leaf-ink hover:brightness-105 active:scale-[0.98] transition-[color,background-color,border-color,filter,transform] duration-150 cursor-pointer max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";
pub(super) const FORM_SECONDARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 min-h-[44px] text-[13px] font-medium rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-primary not-aria-disabled:hover:bg-beet-surface-high not-aria-disabled:hover:border-beet-border-strong transition-colors duration-150 cursor-pointer aria-disabled:cursor-wait max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";
pub(super) const SECONDARY_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 min-h-[44px] text-[12.5px] font-medium rounded-[8px] bg-beet-surface border border-beet-border-default text-beet-text-primary hover:bg-beet-surface-high hover:border-beet-border-strong transition-colors duration-150 cursor-pointer max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";
pub(super) const COMPACT_SECONDARY_BUTTON_CLASS: &str = SECONDARY_BUTTON_CLASS;
pub(super) const FORM_REMOVE_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-1.5 px-3.5 py-1.5 min-h-[44px] text-[13px] font-medium rounded-[8px] border border-beet-border-subtle bg-transparent text-beet-text-tertiary hover:bg-beet-crimson-surface hover:border-beet-crimson-text/35 hover:text-beet-crimson-text active:scale-[0.98] transition-[color,background-color,border-color,transform] duration-150 cursor-pointer max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";
pub(super) const REMOVE_BUTTON_CLASS: &str = "inline-flex items-center justify-center gap-1.5 px-3 py-1.5 min-h-[44px] text-[12.5px] font-medium rounded-[8px] border border-beet-border-subtle bg-transparent text-beet-text-tertiary hover:bg-beet-crimson-surface hover:border-beet-crimson-text/35 hover:text-beet-crimson-text active:scale-[0.98] transition-[color,background-color,border-color,transform] duration-150 cursor-pointer max-w-full whitespace-normal [overflow-wrap:anywhere] disabled:opacity-50 disabled:cursor-not-allowed disabled:pointer-events-none";

/// Semantic color tone for settings badges.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum BadgeTone {
    #[default]
    Muted,
    Leaf,
    Accent,
    Gold,
    Crimson,
}

impl BadgeTone {
    fn classes(self) -> &'static str {
        match self {
            Self::Muted => "bg-beet-surface border-beet-border-subtle text-beet-text-tertiary",
            Self::Leaf => "bg-beet-leaf-surface border-beet-leaf-solid/25 text-beet-leaf-text",
            Self::Accent => {
                "bg-beet-accent-surface border-beet-accent-solid/35 text-beet-accent-text"
            }
            Self::Gold => "bg-beet-gold-surface border-beet-gold/30 text-beet-gold",
            Self::Crimson => {
                "bg-beet-crimson-surface border-beet-crimson-solid/35 text-beet-crimson-text"
            }
        }
    }

    fn dot_class(self) -> &'static str {
        match self {
            Self::Muted => "bg-beet-text-tertiary",
            Self::Leaf => "bg-beet-leaf-solid",
            Self::Accent => "bg-beet-accent-text",
            Self::Gold => "bg-beet-gold",
            Self::Crimson => "bg-beet-crimson-text",
        }
    }
}

/// Status badge for settings headers and rows.
#[component]
pub fn SettingBadge(
    label: String,
    #[props(default)] tone: BadgeTone,
    #[props(default)] dot: bool,
    #[props(default)] mono: bool,
) -> Element {
    let tone_cls = tone.classes();
    let dot_cls = tone.dot_class();
    let font_cls = if mono { "tabular-nums-mono" } else { "" };
    rsx! {
        span {
            class: "inline-flex items-center justify-center gap-1.5 min-h-[22px] max-w-full px-2.5 rounded-full border text-[10px] font-semibold uppercase tracking-[0.06em] leading-tight text-center [overflow-wrap:anywhere] {tone_cls} {font_cls}",
            if dot {
                span { class: "w-1.5 h-1.5 rounded-full shrink-0 {dot_cls}" }
            }
            "{label}"
        }
    }
}

/// Top-level Settings section: heading directly on the canvas (no nested outer box),
/// optional right-aligned badge/status, optional concise subtitle, followed by content.
#[component]
pub fn SettingsSection(
    title: String,
    #[props(default)] subtitle: Option<String>,
    #[props(default)] header_right: Option<Element>,
    /// Lies in what is left of the heading line, whatever it says. While it shows something the
    /// line stays in view over a section longer than the screen.
    #[props(default)]
    status: Option<Element>,
    children: Element,
) -> Element {
    let (wrap, in_view) = if status.is_some() {
        ("", "z-10 -mt-[8px] mb-[4px] py-[8px] bg-beet-canvas has-[[data-status]]:sticky has-[[data-status]]:-top-6")
    } else {
        ("flex-wrap", "")
    };
    rsx! {
        section {
            aria_label: "{title}",
            class: "min-w-0 space-y-3",
            div { class: "space-y-1 {in_view}",
                div { class: "flex {wrap} items-center justify-between gap-x-3 gap-y-2 min-h-[24px]",
                    h2 { class: "min-w-0 text-[16px] font-semibold tracking-[-0.015em] leading-[1.3] text-beet-text-primary font-display [overflow-wrap:anywhere]",
                        "{title}"
                    }
                    if let Some(right) = header_right {
                        div { class: "flex flex-wrap items-center gap-2 max-w-full", {right} }
                    }
                    if let Some(status) = status {
                        div { class: "flex-1 min-w-0", {status} }
                    }
                }
                if let Some(sub) = subtitle {
                    p { class: "text-[13px] leading-[1.45] text-beet-text-secondary max-w-[64ch] [overflow-wrap:anywhere]",
                        "{sub}"
                    }
                }
            }
            {children}
        }
    }
}

/// Single elevated surface container with hairline dividers between rows.
#[component]
pub fn SettingList(#[props(default)] allow_popover: bool, children: Element) -> Element {
    let overflow = if allow_popover {
        "overflow-visible"
    } else {
        "overflow-hidden"
    };
    rsx! {
        div { class: "min-w-0 bg-beet-surface-low border border-beet-border-subtle rounded-[12px] divide-y divide-beet-border-subtle {overflow}",
            {children}
        }
    }
}

/// Standard hairline-divided row inside a `SettingList` (`px-5 py-4`).
#[component]
pub fn SettingRow(
    #[props(default)] stack: bool,
    #[props(default)] class: String,
    children: Element,
) -> Element {
    let layout = if stack {
        "flex flex-col gap-3"
    } else {
        "flex flex-col sm:flex-row sm:items-center justify-between gap-3 sm:gap-5"
    };
    rsx! {
        div { class: "min-w-0 px-4 sm:px-5 py-4 {layout} {class}",
            {children}
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct SegmentOption {
    pub value: String,
    pub label: String,
}

impl SegmentOption {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

#[component]
pub fn SegmentedControl(
    #[props(into)] aria_label: String,
    #[props(default, into)] aria_describedby: Option<String>,
    value: String,
    options: Vec<SegmentOption>,
    on_change: EventHandler<String>,
    #[props(default)] disabled: bool,
    #[props(default)] full_width_mobile: bool,
) -> Element {
    // Fit the choices even when the parent is a stretching column.
    let width = if full_width_mobile {
        "w-full sm:w-fit"
    } else {
        "w-fit"
    };
    rsx! {
        div {
            role: "radiogroup",
            aria_label: "{aria_label}",
            aria_describedby: aria_describedby,
            class: "inline-flex flex-wrap items-stretch min-w-0 max-w-full p-[3px] rounded-[10px] bg-beet-sunken/70 border border-beet-border-subtle gap-0.5 {width}",
            for opt in options {
                {
                    let active = opt.value == value;
                    let val = opt.value.clone();
                    let btn_cls = if active {
                        "border-beet-leaf-solid/45 bg-beet-leaf-surface text-beet-leaf-text font-semibold"
                    } else {
                        "border-transparent text-beet-text-secondary hover:bg-beet-surface hover:text-beet-text-primary font-medium"
                    };
                    rsx! {
                        button {
                            key: "{opt.value}",
                            r#type: "button",
                            role: "radio",
                            aria_checked: if active { "true" } else { "false" },
                            disabled,
                            class: "inline-flex flex-[1_1_min-content] sm:flex-auto items-center justify-center min-h-[44px] min-w-[44px] max-w-full py-1.5 px-2 sm:px-3 rounded-[7px] border text-[12.5px] leading-tight whitespace-normal [overflow-wrap:break-word] transition-colors duration-150 cursor-pointer disabled:opacity-50 disabled:cursor-not-allowed {btn_cls}",
                            onclick: move |_| {
                                if !active {
                                    on_change.call(val.clone());
                                }
                            },
                            "{opt.label}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
pub fn NumberStepper(
    #[props(default, into)] id: Option<String>,
    #[props(into)] aria_label: String,
    #[props(default, into)] aria_labelledby: Option<String>,
    value: i64,
    min: i64,
    max: i64,
    #[props(default, into)] unit: String,
    #[props(default)] disabled: bool,
    #[props(default)] full_width_mobile: bool,
    on_change: EventHandler<i64>,
) -> Element {
    let t = use_i18n();
    let at_min = disabled || value <= min;
    let at_max = disabled || value >= max;
    let display = if unit.is_empty() {
        value.to_string()
    } else {
        format!("{value}{unit}")
    };
    let outer_w = if full_width_mobile {
        "w-full xl:w-auto"
    } else {
        "shrink-0"
    };
    let val_w = if full_width_mobile {
        "flex-1 min-w-0 xl:flex-initial xl:min-w-[60px]"
    } else {
        "min-w-[60px]"
    };
    rsx! {
        div {
            id: id,
            role: "group",
            aria_label: if aria_labelledby.is_none() { Some(aria_label.clone()) } else { None },
            aria_labelledby: aria_labelledby,
            class: "inline-flex items-stretch max-w-full rounded-[8px] bg-beet-sunken border border-beet-border-default overflow-hidden {outer_w}",
            button {
                r#type: "button",
                aria_label: t.settings_stepper_decrease(&aria_label),
                disabled: at_min,
                class: "inline-flex items-center justify-center w-[44px] min-h-[44px] shrink-0 text-[15px] font-semibold text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed",
                onclick: move |_| on_change.call((value - 1).clamp(min, max)),
                "-"
            }
            span {
                class: "inline-flex items-center justify-center px-2.5 border-x border-beet-border-subtle tabular-nums-mono text-[13px] font-semibold text-beet-text-primary select-none whitespace-nowrap {val_w}",
                "{display}"
            }
            button {
                r#type: "button",
                aria_label: t.settings_stepper_increase(&aria_label),
                disabled: at_max,
                class: "inline-flex items-center justify-center w-[44px] min-h-[44px] shrink-0 text-[15px] font-semibold text-beet-text-secondary hover:bg-beet-surface-high hover:text-beet-text-primary transition-colors cursor-pointer disabled:opacity-35 disabled:cursor-not-allowed",
                onclick: move |_| on_change.call((value + 1).clamp(min, max)),
                "+"
            }
        }
    }
}

#[component]
pub fn SecretInput(
    #[props(default, into)] id: Option<String>,
    #[props(default, into)] name: Option<String>,
    #[props(default, into)] value: Option<String>,
    #[props(default, into)] placeholder: Option<String>,
    #[props(default, into)] aria_label: Option<String>,
    #[props(default, into)] aria_describedby: Option<String>,
    #[props(default)] autocomplete: Option<&'static str>,
    #[props(default)] mono: bool,
    #[props(default)] disabled: bool,
    #[props(default)] oninput: Option<EventHandler<String>>,
    #[props(default)] onchange: Option<EventHandler<String>>,
) -> Element {
    let t = use_i18n();
    let mut revealed = use_signal(|| false);
    let input_type = if revealed() { "text" } else { "password" };
    let font_cls = if mono { "tabular-nums-mono" } else { "" };
    let toggle_label = if revealed() {
        t.settings_secret_hide()
    } else {
        t.settings_secret_show()
    };

    rsx! {
        div { class: "relative flex items-center w-full",
            input {
                id: id,
                name: name,
                r#type: input_type,
                value: value,
                placeholder: placeholder,
                aria_label: aria_label,
                aria_describedby: aria_describedby,
                autocomplete: autocomplete,
                autocapitalize: "none",
                "autocorrect": "off",
                spellcheck: "false",
                disabled,
                class: "{SETTINGS_INPUT_CLASS} pr-[48px] {font_cls}",
                oninput: move |e: Event<FormData>| {
                    if let Some(handler) = oninput {
                        handler.call(e.value());
                    }
                },
                onchange: move |e: Event<FormData>| {
                    if let Some(handler) = onchange {
                        handler.call(e.value());
                    }
                },
            }
            button {
                r#type: "button",
                aria_label: toggle_label,
                aria_pressed: if revealed() { "true" } else { "false" },
                disabled,
                class: "absolute right-0 inline-flex items-center justify-center w-[44px] h-[44px] rounded-[6px] text-beet-text-tertiary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer disabled:opacity-40",
                onclick: move |_| revealed.toggle(),
                if revealed() {
                    svg {
                        width: "15",
                        height: "15",
                        view_box: "0 0 24 24",
                        fill: "none",
                        stroke: "currentColor",
                        stroke_width: "1.75",
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        path { d: "M9.88 9.88a3 3 0 1 0 4.24 4.24" }
                        path { d: "M10.73 5.08A10.43 10.43 0 0 1 12 5c7 0 10 7 10 7a13.16 13.16 0 0 1-1.67 2.68" }
                        path { d: "M6.61 6.61A13.526 13.526 0 0 0 2 12s3 7 10 7a9.74 9.74 0 0 0 5.39-1.61" }
                        line { x1: "2", x2: "22", y1: "2", y2: "22" }
                    }
                } else {
                    svg {
                        width: "15",
                        height: "15",
                        view_box: "0 0 24 24",
                        fill: "none",
                        stroke: "currentColor",
                        stroke_width: "1.75",
                        stroke_linecap: "round",
                        stroke_linejoin: "round",
                        path { d: "M2 12s3-7 10-7 10 7 10 7-3 7-10 7-10-7-10-7Z" }
                        circle { cx: "12", cy: "12", r: "3" }
                    }
                }
            }
        }
    }
}

/// The unix time `at` in UTC, written with the chrono `format`; the bare
/// number when chrono cannot represent it.
pub(super) fn utc_time(at: i64, format: &str) -> String {
    match chrono::DateTime::from_timestamp(at, 0) {
        Some(time) => time.format(format).to_string(),
        None => at.to_string(),
    }
}

/// A flat single-layer Settings section card (heading on canvas + elevated `bg-beet-surface-low` body).
#[component]
pub(super) fn Panel(title: String, children: Element) -> Element {
    rsx! {
        section {
            aria_label: "{title}",
            class: "space-y-3",
            h2 { class: "text-[16px] font-semibold tracking-[-0.015em] leading-[1.3] text-beet-text-primary font-display",
                "{title}"
            }
            div { class: "bg-beet-surface-low border border-beet-border-subtle p-4 sm:p-5 rounded-[12px]",
                {children}
            }
        }
    }
}

/// A subtle subsection heading inside a panel.
#[component]
pub(super) fn SectionTitle(title: String) -> Element {
    rsx! {
        h3 { class: "text-[14px] font-semibold leading-[1.35] mb-3 text-beet-text-primary font-display pb-2 border-b border-beet-border-subtle",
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
                class: "mb-4 px-4 py-3 bg-beet-crimson-surface border border-beet-crimson-solid/35 rounded-[8px] text-beet-crimson-text text-[13px] leading-[1.4]",
                "{error}"
            }
        }
        if !success.is_empty() {
            div {
                role: "status",
                class: "mb-4 px-4 py-3 bg-beet-leaf-surface border border-beet-leaf-solid/25 rounded-[8px] text-beet-leaf-text text-[13px] leading-[1.4]",
                "{success}"
            }
        }
    }
}

/// Shown while a panel's data loads.
#[component]
pub(super) fn Loading() -> Element {
    let t = use_i18n();
    rsx! {
        div { class: "animate-pulse motion-reduce:animate-none text-[13px] text-beet-text-tertiary py-1",
            "{t.settings_loading()}"
        }
    }
}

/// A failed load with a way to try again.
#[component]
pub(super) fn LoadError(message: String, on_retry: EventHandler<MouseEvent>) -> Element {
    let t = use_i18n();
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
            "{t.errors_retry()}"
        }
    }
}

/// One hairline-divided entry of a list in a panel (zero nested card borders).
#[component]
pub(super) fn ListRow(children: Element) -> Element {
    rsx! {
        li { class: "py-3 border-b border-beet-border-subtle last:border-b-0",
            {children}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_secret_help_describes_the_input() {
        let mut dom = VirtualDom::new(|| {
            rsx! { SecretInput { aria_describedby: "saved-secret-hint" } }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        let (_, field) = html.split_once("<input").unwrap();
        let (input, _) = field.split_once('>').unwrap();
        assert!(input.contains(r#"type="password""#));
        assert!(input.contains(r#"aria-describedby="saved-secret-hint""#));
    }
}
