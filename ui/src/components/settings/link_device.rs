//! "Link a Device" QR pairing card and modal for Settings > Account.
//!
//! Generates a 90-second, single-use QR code and 8-character fallback code via
//! `POST /api/auth/pairing/create`, polls `GET /api/auth/pairing/status` every 2s
//! until redeemed or expired, and revokes any active pending code on close.

use api::{create_pairing_code, get_pairing_status, revoke_pairing_code};
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use shared::handoff::{format_manual_code, CreatePairingResponse, PairingState};
use soulbeet_i18n::RichSegment;

use super::panel::{
    SettingBadge, SettingList, SettingRow, SettingsSection, PRIMARY_BUTTON_CLASS,
    SECONDARY_BUTTON_CLASS,
};
use crate::auth::use_auth;
use crate::components::error_display::current_translator;
use crate::{
    friendly_error, sleep_ms, use_i18n, IconAlertTriangle, IconCheck, IconCopy, IconLoader,
    IconQrCode, IconRefreshCw, Modal,
};

const POLL_INTERVAL_MS: u32 = 2_000;
const COUNTDOWN_TICK_MS: u32 = 1_000;
const RING_RADIUS: f64 = 16.0;
const RING_CIRCUMFERENCE: f64 = 2.0 * std::f64::consts::PI * RING_RADIUS;

#[derive(Clone, PartialEq)]
enum PairingModalPhase {
    Loading,
    Active {
        data: CreatePairingResponse,
        remaining_secs: u64,
    },
    Redeemed {
        device_name: Option<String>,
    },
    Expired,
    Revoked,
    Error(String),
}

fn format_countdown(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    current_translator().settings_link_device_countdown_remaining(format!("{mins:02}:{rem:02}"))
}

fn countdown_stroke_offset(remaining_secs: u64, ttl_secs: u64) -> f64 {
    let total = ttl_secs.max(1) as f64;
    let progress = (remaining_secs as f64 / total).clamp(0.0, 1.0);
    RING_CIRCUMFERENCE * (1.0 - progress)
}

fn display_manual_code(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains('-') {
        trimmed.to_string()
    } else {
        format_manual_code(trimmed)
    }
}

/// Defense-in-depth sanity check before rendering server-generated QR SVG markup.
fn is_safe_pairing_svg(svg: &str) -> bool {
    let trimmed = svg.trim();
    if !trimmed.starts_with("<svg") || !trimmed.ends_with("</svg>") {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !lower.contains("<script")
        && !lower.contains("javascript:")
        && !lower.contains("onload=")
        && !lower.contains("onerror=")
        && !lower.contains("<foreignobject")
}

/// Encodes an SVG payload as a browser-isolated `data:image/svg+xml;utf8,...` URI
/// so it renders inside `<img>` without injecting raw SVG markup into the document DOM.
fn encode_svg_data_uri(svg: &str) -> String {
    use std::fmt::Write as _;

    let trimmed = svg.trim();
    let mut out = String::with_capacity("data:image/svg+xml;utf8,".len() + trimmed.len() * 2);
    out.push_str("data:image/svg+xml;utf8,");
    for b in trimmed.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

/// Shown in Settings > Account so users can link Android or Desktop apps
/// with a single-use QR code or 8-character pairing code.
#[component]
pub fn LinkDevicePanel() -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut modal_open = use_signal(|| false);
    let username = auth
        .username()
        .unwrap_or_else(|| t.settings_session_your_account().to_string());

    rsx! {
        SettingsSection {
            title: t.player_devices(),
            SettingList {
                SettingRow {
                    p { class: "min-w-0 flex-1 text-[13px] leading-[1.45] text-beet-text-secondary [overflow-wrap:anywhere]",
                        "{t.settings_link_device_row_desc(&username)}"
                    }
                    button {
                        r#type: "button",
                        class: SECONDARY_BUTTON_CLASS,
                        onclick: move |_| modal_open.set(true),
                        IconQrCode { size: 16 }
                        span { "{t.settings_link_device_title()}" }
                    }
                }
            }
        }

        if modal_open() {
            LinkDeviceModal {
                username,
                on_close: move |_| modal_open.set(false),
            }
        }
    }
}

#[component]
fn LinkDeviceModal(username: String, on_close: EventHandler<()>) -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut phase = use_signal(|| PairingModalPhase::Loading);
    let mut active_pending_id = use_signal(|| None::<String>);
    let mut session_gen = use_signal(|| 0u64);
    let mut copied = use_signal(|| false);

    let mut revoke_pending = move || {
        if let Some(id) = active_pending_id.write().take() {
            spawn_forever(async move {
                let _ = revoke_pairing_code(id).await;
            });
        }
    };

    let mut start_pairing = move || {
        revoke_pending();
        let next_gen = session_gen.peek().wrapping_add(1);
        session_gen.set(next_gen);
        copied.set(false);
        phase.set(PairingModalPhase::Loading);

        spawn(async move {
            match auth.call(create_pairing_code()).await {
                Ok(resp) => {
                    if *session_gen.peek() != next_gen {
                        let id = resp.pairing_id;
                        spawn_forever(async move {
                            let _ = revoke_pairing_code(id).await;
                        });
                        return;
                    }
                    let pairing_id = resp.pairing_id.clone();
                    let ttl = resp.ttl_secs.max(1);
                    active_pending_id.set(Some(pairing_id.clone()));
                    phase.set(PairingModalPhase::Active {
                        data: resp,
                        remaining_secs: ttl,
                    });

                    // 1-second live countdown loop.
                    spawn(async move {
                        let mut left = ttl;
                        while left > 0 {
                            sleep_ms(COUNTDOWN_TICK_MS).await;
                            if *session_gen.peek() != next_gen {
                                return;
                            }
                            if !matches!(*phase.peek(), PairingModalPhase::Active { .. }) {
                                return;
                            }
                            left = left.saturating_sub(1);
                            if left == 0 {
                                active_pending_id.set(None);
                                phase.set(PairingModalPhase::Expired);
                                return;
                            }
                            if let PairingModalPhase::Active {
                                ref mut remaining_secs,
                                ..
                            } = *phase.write()
                            {
                                *remaining_secs = left;
                            }
                        }
                    });

                    // 2-second status polling loop until redeemed, expired, or closed.
                    spawn(async move {
                        let mut consecutive_errors = 0u8;
                        loop {
                            sleep_ms(POLL_INTERVAL_MS).await;
                            if *session_gen.peek() != next_gen {
                                return;
                            }
                            if !matches!(*phase.peek(), PairingModalPhase::Active { .. }) {
                                return;
                            }
                            match auth.call(get_pairing_status(pairing_id.clone())).await {
                                Ok(status) => {
                                    consecutive_errors = 0;
                                    if *session_gen.peek() != next_gen {
                                        return;
                                    }
                                    match status.state {
                                        PairingState::Pending => {}
                                        PairingState::Redeemed => {
                                            active_pending_id.set(None);
                                            phase.set(PairingModalPhase::Redeemed {
                                                device_name: status.redeemed_device_name,
                                            });
                                            return;
                                        }
                                        PairingState::Expired => {
                                            active_pending_id.set(None);
                                            phase.set(PairingModalPhase::Expired);
                                            return;
                                        }
                                        PairingState::Revoked => {
                                            active_pending_id.set(None);
                                            phase.set(PairingModalPhase::Revoked);
                                            return;
                                        }
                                    }
                                }
                                Err(err) => {
                                    consecutive_errors = consecutive_errors.saturating_add(1);
                                    if consecutive_errors >= 5 {
                                        if *session_gen.peek() == next_gen {
                                            active_pending_id.set(None);
                                            phase.set(PairingModalPhase::Error(friendly_error(
                                                &err,
                                            )));
                                        }
                                        return;
                                    }
                                }
                            }
                        }
                    });
                }
                Err(err) => {
                    if *session_gen.peek() == next_gen {
                        phase.set(PairingModalPhase::Error(friendly_error(&err)));
                    }
                }
            }
        });
    };

    // Mint the initial pairing code once when the modal mounts.
    use_hook(move || {
        start_pairing();
    });

    // If the user navigates away while the modal is open, stop polling and revoke any pending code.
    use_drop(move || {
        let next_gen = session_gen.peek().wrapping_add(1);
        session_gen.set(next_gen);
        revoke_pending();
    });

    let mut handle_close = move || {
        let next_gen = session_gen.peek().wrapping_add(1);
        session_gen.set(next_gen);
        revoke_pending();
        on_close.call(());
    };

    let current = phase.read().clone();
    let is_loading = matches!(current, PairingModalPhase::Loading);
    let is_redeemed = matches!(current, PairingModalPhase::Redeemed { .. });

    let header = rsx! {
        div { class: "space-y-1 min-w-0",
            div { class: "flex items-center gap-2 flex-wrap",
                h2 { class: "text-[18px] font-bold tracking-[-0.02em] text-beet-text-primary font-display",
                    "{t.settings_link_device_title()}"
                }
                SettingBadge { label: t.settings_link_device_badge_single_use(), mono: true }
            }
            p { class: "text-[12.5px] leading-[1.45] text-beet-text-secondary [overflow-wrap:anywhere]",
                for seg in t.settings_link_device_modal_subtitle(&username) {
                    match seg {
                        RichSegment::Text(text) | RichSegment::Link(text) => rsx! { "{text}" },
                        RichSegment::Strong(text) => rsx! { span { class: "font-semibold text-beet-text-primary", "{text}" } },
                        RichSegment::Code(text) => rsx! { code { "{text}" } },
                    }
                }
            }
        }
    };

    let footer = if is_redeemed {
        rsx! {
            div { class: "flex flex-wrap items-center justify-end gap-2",
                button {
                    r#type: "button",
                    class: SECONDARY_BUTTON_CLASS,
                    onclick: move |_| start_pairing(),
                    IconRefreshCw { size: 15 }
                    span { "{t.settings_link_device_link_another()}" }
                }
                button {
                    r#type: "button",
                    class: PRIMARY_BUTTON_CLASS,
                    onclick: move |_| handle_close(),
                    "{t.settings_common_done()}"
                }
            }
        }
    } else {
        rsx! {
            div { class: "flex flex-wrap items-center justify-between gap-2",
                button {
                    r#type: "button",
                    class: SECONDARY_BUTTON_CLASS,
                    onclick: move |_| handle_close(),
                    "{t.settings_cancel()}"
                }
                button {
                    r#type: "button",
                    disabled: is_loading,
                    class: SECONDARY_BUTTON_CLASS,
                    onclick: move |_| start_pairing(),
                    IconRefreshCw { size: 15 }
                    span { "{t.settings_link_device_generate_new()}" }
                }
            }
        }
    };

    rsx! {
        Modal {
            grows: true,
            on_close: move |_| handle_close(),
            max_width_class: Some("max-w-[560px]".to_string()),
            header,
            footer: Some(footer),
            LinkDeviceModalBody {
                phase: current,
                username,
                copied: copied(),
                on_copy: move |code: String| {
                    if let Ok(js_val) = serde_json::to_string(&code) {
                        let _ = dioxus::document::eval(&format!(
                            "navigator.clipboard && navigator.clipboard.writeText({js_val})"
                        ));
                    }
                    copied.set(true);
                    let gen = *session_gen.peek();
                    spawn(async move {
                        sleep_ms(2_000).await;
                        if *session_gen.peek() == gen {
                            copied.set(false);
                        }
                    });
                },
                on_regenerate: move |_| start_pairing(),
            }
        }
    }
}

#[component]
fn LinkDeviceModalBody(
    phase: PairingModalPhase,
    username: String,
    copied: bool,
    on_copy: EventHandler<String>,
    on_regenerate: EventHandler<()>,
) -> Element {
    let t = use_i18n();
    match phase {
        PairingModalPhase::Loading => rsx! {
            div {
                role: "status",
                aria_live: "polite",
                class: "py-12 flex flex-col items-center justify-center gap-3 text-center text-beet-text-secondary",
                IconLoader { size: 22, class: "text-beet-leaf-text".to_string() }
                p { class: "text-[13.5px]", "{t.settings_link_device_generating()}" }
            }
        },
        PairingModalPhase::Active {
            data,
            remaining_secs,
        } => {
            let formatted_code = display_manual_code(&data.manual_code);
            let copy_code = formatted_code.clone();
            let countdown_text = format_countdown(remaining_secs);
            let dash_offset = countdown_stroke_offset(remaining_secs, data.ttl_secs);
            let qr_img_src =
                is_safe_pairing_svg(&data.qr_svg).then(|| encode_svg_data_uri(&data.qr_svg));

            rsx! {
                div { class: "space-y-3 sm:space-y-4",
                    if data.is_cleartext_public_http {
                        div {
                            role: "alert",
                            class: "flex items-start gap-2.5 p-3 rounded-[10px] bg-beet-gold-surface border border-beet-gold/35 text-beet-gold text-[12.5px] leading-[1.45]",
                            IconAlertTriangle { size: 17, class: "mt-0.5 shrink-0".to_string() }
                            span {
                                "{t.settings_link_device_http_warning()}"
                            }
                        }
                    }

                    div { class: "grid grid-cols-1 sm:grid-cols-[208px_minmax(0,1fr)] gap-3.5 sm:gap-5 items-center",
                        // High-contrast light quiet-zone card so phone cameras focus instantaneously
                        div { class: "mx-auto sm:mx-0 w-[168px] h-[168px] sm:w-[208px] sm:h-[208px] rounded-[14px] bg-[#F6F2FB] p-3 sm:p-3.5 flex items-center justify-center shadow-[inset_0_0_0_1px_rgba(15,5,24,0.08)]",
                            if let Some(src) = qr_img_src {
                                img {
                                    src: "{src}",
                                    alt: t.settings_link_device_qr_alt(),
                                    class: "w-[144px] h-[144px] sm:w-[180px] sm:h-[180px] block rounded-[4px]",
                                }
                            } else {
                                span { class: "text-[12px] text-[#0F0518] text-center px-2",
                                    "{t.settings_link_device_qr_fallback()}"
                                }
                            }
                        }

                        div { class: "min-w-0 space-y-3",
                            // Live 90s countdown ring + status
                            div { class: "flex items-center gap-3 p-3 rounded-[10px] bg-beet-sunken border border-beet-border-subtle",
                                svg {
                                    width: "40",
                                    height: "40",
                                    view_box: "0 0 40 40",
                                    class: "shrink-0",
                                    "aria-hidden": "true",
                                    circle {
                                        cx: "20",
                                        cy: "20",
                                        r: "16",
                                        fill: "none",
                                        stroke: "rgba(216,194,245,0.14)",
                                        stroke_width: "3.2",
                                    }
                                    circle {
                                        cx: "20",
                                        cy: "20",
                                        r: "16",
                                        fill: "none",
                                        stroke: "#00E58D",
                                        stroke_width: "3.2",
                                        stroke_linecap: "round",
                                        stroke_dasharray: "{RING_CIRCUMFERENCE:.2}",
                                        stroke_dashoffset: "{dash_offset:.2}",
                                        transform: "rotate(-90 20 20)",
                                    }
                                }
                                div { class: "min-w-0",
                                    div {
                                        aria_live: "off",
                                        class: "tabular-nums-mono text-[13.5px] font-bold text-beet-leaf-text",
                                        "{countdown_text}"
                                    }
                                    div { class: "text-[12px] text-beet-text-tertiary",
                                        "{t.settings_link_device_waiting_scan()}"
                                    }
                                }
                            }

                            // 8-character manual fallback code with 1-tap Copy
                            div { class: "space-y-1.5",
                                p { class: "text-[11.5px] font-semibold text-beet-text-secondary",
                                    "{t.settings_link_device_manual_code_hint()}"
                                }
                                div { class: "flex items-center justify-between gap-2 px-3.5 py-2.5 rounded-[10px] bg-beet-sunken border border-beet-border-default min-w-0",
                                    span { class: "tabular-nums-mono text-[19px] sm:text-[20px] font-bold tracking-[0.14em] text-beet-text-primary select-all truncate",
                                        "{formatted_code}"
                                    }
                                    button {
                                        r#type: "button",
                                        class: "inline-flex items-center gap-1.5 h-8 min-h-[32px] px-2.5 rounded-[7px] bg-beet-surface border border-beet-border-default text-[12px] font-medium text-beet-text-secondary hover:text-beet-text-primary hover:bg-beet-surface-high transition-colors cursor-pointer shrink-0",
                                        onclick: move |_| on_copy.call(copy_code.clone()),
                                        if copied {
                                            IconCheck { size: 14, class: "text-beet-leaf-text".to_string() }
                                            span { class: "text-beet-leaf-text", "{t.settings_common_copied()}" }
                                        } else {
                                            IconCopy { size: 14 }
                                            span { "{t.settings_common_copy()}" }
                                        }
                                    }
                                }
                            }

                            // Server address line
                            div { class: "flex items-center gap-1.5 text-[12px] text-beet-text-tertiary min-w-0",
                                span { class: "shrink-0", "{t.settings_link_device_server_label()}" }
                                span { class: "tabular-nums-mono text-beet-text-secondary truncate",
                                    "{data.server_url}"
                                }
                            }
                        }
                    }
                }
            }
        }
        PairingModalPhase::Redeemed { device_name } => {
            let connected_label = device_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|name| t.settings_link_device_connected_to(name))
                .unwrap_or_else(|| t.settings_link_device_connected_generic().to_string());
            rsx! {
                div {
                    role: "status",
                    aria_live: "polite",
                    class: "py-6 px-5 rounded-[14px] bg-beet-sunken border border-beet-leaf-solid/35 flex flex-col items-center text-center gap-3",
                    div { class: "w-14 h-14 rounded-full bg-beet-leaf-surface border border-beet-leaf-solid/40 text-beet-leaf-text flex items-center justify-center",
                        IconCheck { size: 26 }
                    }
                    div { class: "space-y-1",
                        p { class: "text-[18px] font-bold text-beet-text-primary font-display",
                            "{connected_label}"
                        }
                        p { class: "text-[13px] text-beet-text-secondary leading-[1.45] max-w-[42ch]",
                            "{t.settings_link_device_redeemed_desc(&username)}"
                        }
                    }
                }
            }
        }
        PairingModalPhase::Expired => rsx! {
            div { class: "py-6 px-5 rounded-[14px] bg-beet-sunken border border-beet-border-subtle flex flex-col items-center text-center gap-3",
                p { class: "text-[16px] font-semibold text-beet-text-primary font-display",
                    "{t.settings_link_device_expired_title()}"
                }
                p { class: "text-[13px] text-beet-text-secondary max-w-[40ch]",
                    "{t.settings_link_device_expired_desc()}"
                }
                button {
                    r#type: "button",
                    class: PRIMARY_BUTTON_CLASS,
                    onclick: move |_| on_regenerate.call(()),
                    IconRefreshCw { size: 15 }
                    span { "{t.settings_link_device_generate_new()}" }
                }
            }
        },
        PairingModalPhase::Revoked => rsx! {
            div { class: "py-6 px-5 rounded-[14px] bg-beet-sunken border border-beet-border-subtle flex flex-col items-center text-center gap-3",
                p { class: "text-[16px] font-semibold text-beet-text-primary font-display",
                    "{t.settings_link_device_revoked_title()}"
                }
                p { class: "text-[13px] text-beet-text-secondary max-w-[40ch]",
                    "{t.settings_link_device_revoked_desc()}"
                }
                button {
                    r#type: "button",
                    class: PRIMARY_BUTTON_CLASS,
                    onclick: move |_| on_regenerate.call(()),
                    IconRefreshCw { size: 15 }
                    span { "{t.settings_link_device_generate_new()}" }
                }
            }
        },
        PairingModalPhase::Error(message) => rsx! {
            div {
                role: "alert",
                class: "p-4 rounded-[12px] bg-beet-crimson-surface border border-beet-crimson-solid/35 space-y-3",
                p { class: "text-[13px] text-beet-crimson-text leading-[1.45]", "{message}" }
                button {
                    r#type: "button",
                    class: SECONDARY_BUTTON_CLASS,
                    onclick: move |_| on_regenerate.call(()),
                    IconRefreshCw { size: 15 }
                    span { "{t.settings_common_try_again()}" }
                }
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_pairing(cleartext: bool) -> CreatePairingResponse {
        CreatePairingResponse {
            pairing_id: "pair-123".into(),
            server_url: if cleartext {
                "http://music.example.com".into()
            } else {
                "https://music.example.com".into()
            },
            qr_uri: "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=abc".into(),
            qr_svg: "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 25 25\"><rect width=\"1\" height=\"1\"/></svg>".into(),
            manual_code: "K7P4-M9X2".into(),
            expires_at: 1_800_000_090,
            ttl_secs: 90,
            is_cleartext_public_http: cleartext,
        }
    }

    fn render_body(phase: PairingModalPhase, copied: bool) -> String {
        let mut dom = VirtualDom::new_with_props(
            |(phase, copied): (PairingModalPhase, bool)| {
                rsx! {
                    LinkDeviceModalBody {
                        phase,
                        username: "alice".to_string(),
                        copied,
                        on_copy: |_| {},
                        on_regenerate: |_| {},
                    }
                }
            },
            (phase, copied),
        );
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    #[test]
    fn pairing_offers_one_action_and_names_the_account_before_opening() {
        let mut dom = VirtualDom::new(|| {
            let signed_in = use_signal(|| {
                Some(api::auth::AuthResponse {
                    username: "alice".into(),
                    user_id: "u1".into(),
                    navidrome_status: Default::default(),
                    role: Default::default(),
                    rename_allowed: false,
                    password_change_required: false,
                })
            });
            use_context_provider(|| crate::auth::Auth::new(signed_in));
            rsx! { LinkDevicePanel {} }
        });
        dom.rebuild_in_place();
        let html = dioxus_ssr::render(&dom);
        assert!(html.contains("sign in as alice"), "{html}");
        assert_eq!(html.matches("Link a Device").count(), 1);
        assert!(!html.contains("Device pairing QR code"), "{html}");
    }

    #[test]
    fn countdown_and_svg_helpers_handle_boundaries() {
        assert_eq!(format_countdown(90), "01:30 remaining");
        assert_eq!(format_countdown(5), "00:05 remaining");
        assert_eq!(format_countdown(0), "00:00 remaining");
        assert_eq!(display_manual_code("K7P4M9X2"), "K7P4-M9X2");
        assert_eq!(display_manual_code("K7P4-M9X2"), "K7P4-M9X2");

        assert!(is_safe_pairing_svg("<svg><rect/></svg>"));
        assert!(!is_safe_pairing_svg("<svg><script>alert(1)</script></svg>"));
        assert!(!is_safe_pairing_svg("<svg onload=\"x()\"></svg>"));
        assert!(!is_safe_pairing_svg("<div>not svg</div>"));

        let uri = encode_svg_data_uri("<svg fill=\"#0F0518\"></svg>");
        assert!(uri.starts_with("data:image/svg+xml;utf8,%3Csvg"));
        assert!(uri.contains("%230F0518"));
        assert!(!uri.contains('<'));
        assert!(!uri.contains('#'));
    }

    #[test]
    fn active_modal_body_renders_qr_manual_code_and_cleartext_warning() {
        let html = render_body(
            PairingModalPhase::Active {
                data: sample_pairing(true),
                remaining_secs: 84,
            },
            false,
        );
        for expected in [
            "01:24 remaining",
            "K7P4-M9X2",
            "http://music.example.com",
            "unencrypted HTTP connection",
            "<img",
            "src=\"data:image/svg+xml;utf8,%3Csvg",
            "alt=\"Device pairing QR code\"",
            "Copy",
        ] {
            assert!(html.contains(expected), "missing {expected:?} in {html}");
        }
        assert!(
            !html.contains("<rect width=\"1\" height=\"1\""),
            "QR SVG must be isolated in an img data URI rather than raw inline DOM: {html}"
        );

        let https_html = render_body(
            PairingModalPhase::Active {
                data: sample_pairing(false),
                remaining_secs: 45,
            },
            true,
        );
        assert!(!https_html.contains("unencrypted HTTP connection"));
        assert!(https_html.contains("Copied"));

        let mut unsafe_pairing = sample_pairing(false);
        unsafe_pairing.qr_svg = "<svg><script>alert(1)</script></svg>".into();
        let fallback_html = render_body(
            PairingModalPhase::Active {
                data: unsafe_pairing,
                remaining_secs: 45,
            },
            false,
        );
        assert!(fallback_html.contains("Use the 8-character code instead."));
        assert!(!fallback_html.contains("data:image/svg+xml"));
    }

    #[test]
    fn redeemed_and_expired_modal_states_render_expected_copy() {
        let redeemed = render_body(
            PairingModalPhase::Redeemed {
                device_name: Some("Pixel 8".into()),
            },
            false,
        );
        assert!(redeemed.contains("Connected to Pixel 8"), "{redeemed}");
        assert!(redeemed.contains("This pairing code has been retired"));

        let expired = render_body(PairingModalPhase::Expired, false);
        assert!(expired.contains("Pairing code expired"), "{expired}");
        assert!(expired.contains("Generate New Code"), "{expired}");
    }
}
