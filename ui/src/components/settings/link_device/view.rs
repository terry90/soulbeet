//! The Link a Device dialog in every state. All of them lie in the same places, so neither the
//! dialog nor its two buttons move when a code arrives, ends or links a device.

use std::rc::Rc;

use dioxus::prelude::*;
use shared::handoff::CreatePairingResponse;
use soulbeet_i18n::{RichSegment, Translator};

use super::session::{News, Phase, View, LAST_SECS};
use super::{
    countdown_stroke_offset, display_manual_code, encode_svg_data_uri, is_safe_pairing_svg,
    minutes, CopyState, PairingFailure, Place, RING_CIRCUMFERENCE, RING_RADIUS,
};
use crate::components::simple::{ChangingWords, FOCUS_RING};
use crate::{
    use_i18n, IconAlertTriangle, IconCheck, IconClock, IconCopy, IconLinkOff, IconLoader,
    IconQrCode, IconRefreshCw, Modal,
};

/// How long a code lasts, for the words of a dialog that has not had one yet.
const USUAL_SECS: u64 = 90;
/// As long to read as a time to wait gets, 0:48.
const WIDE_SECS: u64 = 48;
/// Longer words leave no room for the code on the narrowest phones.
const LONG_COPY_CHARS: usize = 9;

const QUIET: &str = "bg-beet-surface-high border-beet-border-default text-beet-text-primary";
const NEXT: &str = "bg-beet-leaf-solid border-transparent text-beet-leaf-ink";

/// The two lines at the top.
#[derive(Clone, PartialEq)]
struct Head {
    title: &'static str,
    text: Vec<RichSegment>,
}

fn failure_text(t: Translator, failure: PairingFailure, left_secs: u64) -> String {
    match failure {
        PairingFailure::TooMany { .. } if left_secs > 0 => {
            t.settings_link_device_too_many_wait(minutes(left_secs))
        }
        PairingFailure::TooMany { .. } => t.settings_link_device_too_many().to_string(),
        PairingFailure::ChoosePassword => t.settings_link_device_choose_password().to_string(),
        PairingFailure::OtherAccount => t.settings_link_device_other_account().to_string(),
        PairingFailure::SignedOut => t.errors_session_expired().to_string(),
        PairingFailure::Unreachable => t.errors_server_unreachable().to_string(),
        PairingFailure::Gone | PairingFailure::Other => t.errors_try_again().to_string(),
    }
}

fn failed_head(t: Translator, failure: PairingFailure, left_secs: u64) -> Head {
    Head {
        title: t.settings_link_device_failed_title(),
        text: vec![RichSegment::Text(failure_text(t, failure, left_secs))],
    }
}

fn head(t: Translator, view: &View, username: &str) -> Head {
    let lasts = match view.lasts_secs {
        0 => USUAL_SECS,
        secs => secs,
    };
    match &view.phase {
        Phase::Creating | Phase::Live | Phase::Checking => Head {
            title: t.settings_link_device_title(),
            text: if view.code.as_deref().is_some_and(|code| qr_source(code).is_none()) {
                t.settings_link_device_modal_subtitle_type(username)
            } else {
                t.settings_link_device_modal_subtitle(username)
            },
        },
        Phase::Linked(_) => Head {
            title: t.settings_link_device_linked_title(),
            text: t.settings_link_device_linked_desc(username),
        },
        Phase::Expired => Head {
            title: t.settings_link_device_expired_title(),
            text: t.settings_link_device_expired_desc(lasts, username),
        },
        Phase::Cancelled => Head {
            title: t.settings_link_device_revoked_title(),
            text: t.settings_link_device_revoked_desc(username),
        },
        Phase::Failed(failure) => failed_head(t, *failure, view.left_secs),
    }
}

/// What the top can say besides, which gives it its height.
fn other_heads(t: Translator, view: &View, username: &str, shown: &Head) -> Vec<Head> {
    let phases = [
        Phase::Live,
        Phase::Linked(None),
        Phase::Expired,
        Phase::Cancelled,
        Phase::Failed(PairingFailure::TooMany { seconds: 60 }),
        Phase::Failed(PairingFailure::ChoosePassword),
        Phase::Failed(PairingFailure::OtherAccount),
        Phase::Failed(PairingFailure::SignedOut),
        Phase::Failed(PairingFailure::Unreachable),
        Phase::Failed(PairingFailure::Other),
    ];
    phases
        .into_iter()
        .map(|phase| {
            let other = View {
                phase,
                code: None,
                left_secs: WIDE_SECS,
                ..view.clone()
            };
            head(t, &other, username)
        })
        .filter(|other| other != shown)
        .collect()
}

fn qr_source(code: &CreatePairingResponse) -> Option<String> {
    is_safe_pairing_svg(&code.qr_svg).then(|| encode_svg_data_uri(&code.qr_svg))
}

/// What a screen reader hears by itself.
fn spoken(t: Translator, view: &View) -> String {
    let news = match view.news {
        News::Creating => t.settings_link_device_generating(),
        News::Ready => t.settings_link_device_ready(),
        News::LastSeconds => t.settings_link_device_expires_soon(),
        News::Unchecked => t.settings_link_device_check_failed(),
        News::Copied => t.settings_common_copied(),
        News::NotCopied => t.settings_link_device_copy_failed(),
        News::Nothing => "",
        News::Over => return outcome_words(t, view),
    };
    news.to_string()
}

fn outcome_words(t: Translator, view: &View) -> String {
    match &view.phase {
        Phase::Creating | Phase::Live | Phase::Checking => String::new(),
        Phase::Linked(device) => linked_to(t, device.as_deref()),
        Phase::Expired => t.settings_link_device_expired_title().to_string(),
        Phase::Cancelled => t.settings_link_device_revoked_title().to_string(),
        Phase::Failed(failure) => {
            let text = match failure {
                // Without the time, which would be read again every second.
                PairingFailure::TooMany { .. } if view.left_secs > 0 => String::new(),
                failure => failure_text(t, *failure, 0),
            };
            format!("{} {text}", t.settings_link_device_failed_title())
                .trim_end()
                .to_string()
        }
    }
}

fn linked_to(t: Translator, device: Option<&str>) -> String {
    match device.map(str::trim) {
        Some(name) if !name.is_empty() => t.settings_link_device_connected_to(name),
        _ => t.settings_link_device_connected_generic().to_string(),
    }
}

#[component]
pub(super) fn LinkDeviceView(
    view: View,
    username: String,
    place: Place,
    copy: CopyState,
    on_close: EventHandler<()>,
    on_again: EventHandler<()>,
    on_check: EventHandler<()>,
    on_copy: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let shown = head(t, &view, &username);
    let others = other_heads(t, &view, &username, &shown);
    let ended = !matches!(view.phase, Phase::Creating | Phase::Live | Phase::Checking);

    rsx! {
        Modal {
            on_close: move |_| on_close.call(()),
            max_width_class: Some("max-w-[560px]".to_string()),
            header: rsx! {
                div { class: "grid min-w-0",
                    HeadLines { head: shown }
                    for (index, other) in others.into_iter().enumerate() {
                        HeadLines { key: "{index}", head: other, hidden: true }
                    }
                }
            },
            footer: Some(rsx! {
                Actions { view: view.clone(), on_close, on_again }
            }),
            p { class: "sr-only", role: "status", aria_live: "polite", "{spoken(t, &view)}" }
            div { class: "grid min-w-0",
                CodeLayout {
                    view: view.clone(),
                    place,
                    copy,
                    hidden: ended,
                    on_check,
                    on_copy,
                }
                if ended {
                    Outcome { phase: view.phase.clone() }
                }
            }
        }
    }
}

#[component]
fn HeadLines(head: Head, #[props(default)] hidden: bool) -> Element {
    rsx! {
        div {
            class: "col-start-1 row-start-1 min-w-0",
            class: if hidden { "invisible" },
            aria_hidden: hidden.then_some("true"),
            h2 {
                tabindex: (!hidden).then_some("-1"),
                "data-link-heading": (!hidden).then_some(""),
                class: "outline-none text-[18px] leading-[24px] font-semibold tracking-[-0.02em] text-beet-text-primary font-display [overflow-wrap:anywhere]",
                "{head.title}"
            }
            p { class: "mt-[4px] text-[13px] leading-[1.5] text-beet-text-secondary [overflow-wrap:anywhere]",
                for segment in head.text {
                    match segment {
                        RichSegment::Text(text) | RichSegment::Link(text) => rsx! { "{text}" },
                        RichSegment::Strong(text) => rsx! { span { class: "font-semibold text-beet-text-primary", "{text}" } },
                        RichSegment::Code(text) => rsx! { code { "{text}" } },
                    }
                }
            }
        }
    }
}

/// What became of the code, in the middle of what can be seen of the room it left.
#[component]
fn Outcome(phase: Phase) -> Element {
    let t = use_i18n();
    let (icon, look) = match &phase {
        Phase::Linked(_) => (
            rsx! { IconCheck { size: 26 } },
            "bg-beet-leaf-surface border-beet-leaf-solid/40 text-beet-leaf-text",
        ),
        Phase::Expired => (
            rsx! { IconClock { size: 26 } },
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
        ),
        Phase::Failed(_) => (
            rsx! { IconAlertTriangle { size: 26 } },
            "bg-beet-gold-surface border-beet-gold/35 text-beet-gold",
        ),
        _ => (
            rsx! { IconLinkOff { size: 26 } },
            "bg-beet-surface-high border-beet-border-default text-beet-text-secondary",
        ),
    };
    rsx! {
        div {
            class: "col-start-1 row-start-1 min-w-0 self-start sticky top-[50%] -translate-y-1/2 flex flex-col items-center gap-[12px] text-center",
            "data-testid": "link-device-outcome",
            "data-link-ended": "",
            div { class: "size-[56px] rounded-full border flex items-center justify-center {look}", {icon} }
            if let Phase::Linked(device) = &phase {
                p { class: "text-[16px] leading-[1.4] font-semibold text-beet-text-primary [overflow-wrap:anywhere]",
                    "{linked_to(t, device.as_deref())}"
                }
            }
        }
    }
}

/// The code and everything about it. While there is none, only its places are.
#[component]
fn CodeLayout(
    view: View,
    place: Place,
    copy: CopyState,
    hidden: bool,
    on_check: EventHandler<()>,
    on_copy: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let code = view.code.clone();

    rsx! {
        div {
            class: "col-start-1 row-start-1 min-w-0",
            class: if hidden { "invisible" },
            aria_hidden: hidden.then_some("true"),
            // Before the code, so that no phone is too small to show it.
            if place.is_open {
                Warning { text: t.settings_link_device_http_warning() }
            }
            if place.is_loopback {
                Warning { text: t.settings_link_device_loopback() }
            }
            div { class: "grid grid-cols-1 sm:grid-cols-[208px_minmax(0,1fr)] gap-[16px] sm:gap-[20px] items-start",
                QrTile { code: code.clone(), waiting: !hidden }
                div { class: "min-w-0 flex flex-col gap-[16px]",
                    Countdown { view: view.clone(), on_check }
                    CodeBox { code: code.clone(), copy, on_copy }
                    p { class: "text-[13px] leading-[1.5] text-beet-text-tertiary",
                        "{t.settings_link_device_server_label()} "
                        span { class: "tabular-nums-mono text-beet-text-secondary [overflow-wrap:anywhere]",
                            "{place.address}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Warning(text: &'static str) -> Element {
    rsx! {
        div {
            role: "alert",
            class: "mb-[16px] flex items-start gap-[10px] p-[12px] rounded-[10px] bg-beet-gold-surface border border-beet-gold/35 text-beet-gold text-[13px] leading-[1.5]",
            IconAlertTriangle { size: 17, class: "mt-px".to_string() }
            span { "{text}" }
        }
    }
}

/// Light around the squares, so that cameras find them at once.
#[component]
fn QrTile(code: Option<Rc<CreatePairingResponse>>, waiting: bool) -> Element {
    let t = use_i18n();
    let is_waiting = waiting && code.is_none();
    let source = code.as_deref().and_then(qr_source);
    let look = if source.is_some() {
        "bg-[#F6F2FB]"
    } else {
        "bg-beet-sunken text-beet-leaf-text"
    };
    rsx! {
        div { class: "mx-auto sm:mx-0 size-[168px] sm:size-[208px] rounded-[14px] flex items-center justify-center {look}",
            if let Some(source) = source {
                img {
                    src: "{source}",
                    alt: t.settings_link_device_qr_alt(),
                    class: "size-[144px] sm:size-[180px] block rounded-[4px]",
                }
            } else if is_waiting {
                IconLoader { size: 20 }
            } else if code.is_some() {
                span { class: "px-[16px] text-[13px] leading-[1.5] text-center text-beet-text-secondary",
                    "{t.settings_link_device_qr_fallback()}"
                }
            }
        }
    }
}

#[component]
fn Countdown(view: View, on_check: EventHandler<()>) -> Element {
    let t = use_i18n();
    let runs = view.phase == Phase::Live;
    let color = if view.left_secs > LAST_SECS {
        "text-beet-leaf-text"
    } else {
        "text-beet-gold"
    };
    let lines = [t.settings_link_device_waiting(), t.settings_link_device_check_failed()];
    let line = match view.phase {
        Phase::Live | Phase::Checking if view.unchecked => Some(lines[1]),
        Phase::Live => Some(lines[0]),
        _ => None,
    };
    rsx! {
        div { class: "flex items-center gap-[12px] {color}",
            svg {
                width: "40",
                height: "40",
                view_box: "0 0 40 40",
                class: "shrink-0",
                "aria-hidden": "true",
                circle { cx: "20", cy: "20", r: "{RING_RADIUS}", fill: "none", stroke: "rgba(216,194,245,0.14)", stroke_width: "3.2" }
                if runs {
                    circle {
                        cx: "20",
                        cy: "20",
                        r: "{RING_RADIUS}",
                        fill: "none",
                        stroke: "currentColor",
                        stroke_width: "3.2",
                        stroke_linecap: "round",
                        stroke_dasharray: "{RING_CIRCUMFERENCE:.2}",
                        stroke_dashoffset: "{countdown_stroke_offset(view.left_secs, view.lasts_secs):.2}",
                        transform: "rotate(-90 20 20)",
                    }
                }
            }
            // Time and line are one block, so that its middle is that of the ring.
            div { class: "grid min-w-0 flex-1 items-center",
                for text in lines {
                    div {
                        key: "{text}",
                        class: "col-start-1 row-start-1 min-w-0",
                        class: if line != Some(text) { "invisible" },
                        aria_hidden: (line != Some(text)).then_some("true"),
                        p { class: "h-[20px] text-[14px] leading-[20px] font-semibold tabular-nums-mono",
                            if runs {
                                "{t.settings_link_device_countdown_remaining(minutes(view.left_secs))}"
                            }
                        }
                        p { class: "text-[13px] leading-[18px] text-beet-text-tertiary", "{text}" }
                    }
                }
            }
            div { class: "size-[44px] -my-[2px] -mr-[14px] shrink-0",
                if view.unchecked {
                    button {
                        r#type: "button",
                        class: "size-full rounded-full flex items-center justify-center text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer {FOCUS_RING}",
                        aria_label: t.settings_link_device_check_again(),
                        title: t.settings_link_device_check_again(),
                        onclick: move |_| on_check.call(()),
                        IconRefreshCw {
                            size: 16,
                            class: if view.asking { "animate-spin motion-reduce:animate-none" } else { "" },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn CodeBox(
    code: Option<Rc<CreatePairingResponse>>,
    copy: CopyState,
    on_copy: EventHandler<String>,
) -> Element {
    let t = use_i18n();
    let rules = t.settings_link_device_code_rules();
    let hints = [
        format!("{} {rules}", t.settings_link_device_manual_code_hint()),
        rules.to_string(),
        t.settings_link_device_copy_failed().to_string(),
    ];
    let hint = if copy == CopyState::Failed {
        2
    } else {
        usize::from(code.as_deref().is_some_and(|code| qr_source(code).is_none()))
    };
    let words = [t.settings_common_copy(), t.settings_common_copied()];
    let copied = copy == CopyState::Copied;
    let word = words[usize::from(copied)];
    let is_long = words.iter().any(|word| word.chars().count() > LONG_COPY_CHARS);

    rsx! {
        div { class: "min-w-0",
            p {
                class: "text-[13px] leading-[1.5]",
                class: if copy == CopyState::Failed { "text-beet-gold" } else { "text-beet-text-secondary" },
                ChangingWords {
                    showing: hints[hint].clone(),
                    words: hints.to_vec(),
                    align: "justify-items-start items-end",
                }
            }
            div { class: "mt-[4px] h-[52px] pl-[12px] pr-[4px] flex items-center justify-between gap-[8px] rounded-[10px] bg-beet-sunken border border-beet-border-default",
                if let Some(code) = code {
                    {
                        let text = display_manual_code(&code.manual_code);
                        let icon = if copied {
                            rsx! { IconCheck { size: 16 } }
                        } else {
                            rsx! { IconCopy { size: 16 } }
                        };
                        rsx! {
                            span { class: "sr-only", "{apart(&text)}" }
                            span {
                                class: "tabular-nums-mono text-[20px] font-bold tracking-[0.08em] text-beet-text-primary select-all whitespace-nowrap",
                                "data-testid": "link-device-code",
                                aria_hidden: "true",
                                "{text}"
                            }
                            button {
                                r#type: "button",
                                class: "shrink-0 min-w-[44px] h-[44px] px-[12px] inline-flex items-center justify-center rounded-[8px] text-[13px] font-semibold hover:bg-beet-surface-high transition-colors cursor-pointer {FOCUS_RING}",
                                class: if copied { "text-beet-leaf-text" } else { "text-beet-text-secondary hover:text-beet-text-primary" },
                                aria_label: word,
                                title: word,
                                onclick: move |_| on_copy.call(text.clone()),
                                span { class: if is_long { "max-[359px]:hidden" },
                                    ChangingWords {
                                        words: words.map(str::to_string).to_vec(),
                                        showing: word,
                                        icon: icon.clone(),
                                        align: "place-items-center justify-items-start",
                                    }
                                }
                                if is_long {
                                    span { class: "min-[360px]:hidden", {icon} }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Read character by character, not as a word.
fn apart(code: &str) -> String {
    let characters: Vec<String> = code
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(String::from)
        .collect();
    characters.join(" ")
}

/// The left button always leaves and the right one always makes a code, so a press on its way when
/// a device links or a code ends does what it was meant to.
#[component]
fn Actions(view: View, on_close: EventHandler<()>, on_again: EventHandler<()>) -> Element {
    let t = use_i18n();
    let is_linked = matches!(view.phase, Phase::Linked(_));
    let is_failed = matches!(view.phase, Phase::Failed(_));
    let blocked = view.phase == Phase::Creating || (is_failed && view.left_secs > 0);
    let leave = [t.settings_cancel(), t.settings_common_done()];
    let make = [
        t.settings_link_device_generate_new(),
        t.downloads_try_again(),
        t.settings_link_device_link_another(),
    ];
    let (makes, tone) = match view.phase {
        Phase::Creating | Phase::Live | Phase::Checking => (make[0], QUIET),
        Phase::Linked(_) => (make[2], QUIET),
        Phase::Expired | Phase::Cancelled => (make[0], NEXT),
        Phase::Failed(_) => (make[1], NEXT),
    };
    let icon = if is_linked {
        rsx! { IconQrCode { size: 16 } }
    } else {
        rsx! { IconRefreshCw { size: 16 } }
    };
    let press = if blocked {
        "opacity-50 cursor-default"
    } else {
        "cursor-pointer hover:brightness-110"
    };

    rsx! {
        div { class: "@container",
            div { class: "flex items-center justify-between gap-[8px] text-[14px] @max-[310px]:text-[13px] font-semibold",
                button {
                    r#type: "button",
                    class: "-ml-[12px] shrink-0 min-h-[44px] px-[12px] rounded-full text-beet-text-secondary hover:text-beet-text-primary transition-colors cursor-pointer {FOCUS_RING}",
                    onclick: move |_| on_close.call(()),
                    ChangingWords {
                        words: leave.map(str::to_string).to_vec(),
                        showing: leave[usize::from(is_linked)],
                        align: "justify-items-start",
                    }
                }
                button {
                    r#type: "button",
                    class: "min-w-min [overflow-wrap:normal] min-h-[44px] px-[16px] @max-[340px]:px-[14px] @max-[310px]:px-[12px] @max-[310px]:[&_.inline-grid]:hidden inline-flex items-center justify-center rounded-full border transition-[color,background-color,border-color,filter] {tone} {press} {FOCUS_RING}",
                    aria_disabled: blocked.then_some("true"),
                    onclick: move |_| if !blocked { on_again.call(()) },
                    ChangingWords {
                        words: make.map(str::to_string).to_vec(),
                        showing: makes,
                        icon,
                    }
                }
            }
        }
    }
}
