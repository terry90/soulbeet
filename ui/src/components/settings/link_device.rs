//! Link a Device: signs in as this listener on a phone, computer or TV that scans or types a
//! code. A code lasts 90 seconds, works once and is revoked when nobody sees it any longer.

mod session;
mod view;

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use api::{create_pairing_code, get_pairing_status, revoke_pairing_code};
use dioxus::core::spawn_forever;
use dioxus::prelude::*;
use serde_json::Value;
use shared::handoff::{
    format_manual_code, is_loopback_address, is_public_http_address, CreatePairingResponse,
    PairingRefusal, PairingStatusResponse,
};

use self::session::{Phase, Reading, Session, View};
use self::view::LinkDeviceView;
use super::panel::{SettingList, SettingRow, SettingsSection, SECONDARY_BUTTON_CLASS};
use crate::auth::{use_auth, Auth};
use crate::components::mcp_access::copy_text_to_clipboard;
use crate::{sleep_ms, use_i18n, IconQrCode};

const TICK_MS: u32 = 250;
const COPIED_MS: u32 = 2_000;
/// The second press of a double click makes no second code.
const DOUBLE_PRESS_MS: i64 = 500;
/// The window in which the server counts codes, for one that names no time.
const USUAL_WAIT_SECS: u32 = 60;
/// With its stroke the ring fills its 40 px.
const RING_RADIUS: f64 = 18.4;
const RING_CIRCUMFERENCE: f64 = 2.0 * std::f64::consts::PI * RING_RADIUS;

/// How a server that names no reason refuses an account with the password it was given.
const OLD_PASSWORD_REFUSAL: &str = "still has the default password";

/// Why a request about a code failed, for the listener's own language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingFailure {
    /// The next code is possible after these seconds.
    TooMany { seconds: u32 },
    /// The account still has the password it was given.
    ChoosePassword,
    /// The page names another account than the one signed in now.
    OtherAccount,
    SignedOut,
    Unreachable,
    /// The server does not know this code.
    Gone,
    Other,
}

impl PairingFailure {
    /// The meaning of an answer with this status, its `details` and its text.
    pub fn from_answer(status: u16, details: Option<&Value>, text: &str) -> Self {
        let refusal = details.and_then(|it| serde_json::from_value(it.clone()).ok());
        match (refusal, status) {
            (Some(PairingRefusal::Wait { seconds }), _) => Self::TooMany { seconds },
            (Some(PairingRefusal::OtherAccount), _) => Self::OtherAccount,
            (Some(PairingRefusal::ChoosePassword), _) => Self::ChoosePassword,
            (None, 401) => Self::SignedOut,
            (None, 403) if text.contains(OLD_PASSWORD_REFUSAL) => Self::ChoosePassword,
            (None, 404 | 409) => Self::Gone,
            (None, 429) => Self::TooMany {
                seconds: USUAL_WAIT_SECS,
            },
            (None, _) => Self::Other,
        }
    }

    fn from_error(error: &ServerFnError) -> Self {
        match error {
            ServerFnError::ServerError {
                code,
                details,
                message,
            } => Self::from_answer(*code, details.as_ref(), message),
            ServerFnError::Request(dioxus::fullstack::RequestError::Status(text, code)) => {
                Self::from_answer(*code, None, text)
            }
            ServerFnError::Request(_) => Self::Unreachable,
            _ => Self::Other,
        }
    }
}

pub type PairingAnswer<T> = Pin<Box<dyn Future<Output = Result<T, PairingFailure>>>>;

/// How a client asks its server about codes. The server checks the session of every request.
pub trait PairingRequests {
    fn create(&self) -> PairingAnswer<CreatePairingResponse>;
    fn status(&self, id: String) -> PairingAnswer<PairingStatusResponse>;
    fn revoke(&self, id: String) -> PairingAnswer<()>;
}

#[derive(Clone)]
pub struct PairingServer(Rc<dyn PairingRequests>);

impl PairingServer {
    pub fn new(requests: impl PairingRequests + 'static) -> Self {
        Self(Rc::new(requests))
    }
}

impl PartialEq for PairingServer {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

struct WebPairing(Auth);

fn answer<T: 'static>(
    auth: Auth,
    request: impl Future<Output = Result<T, ServerFnError>> + 'static,
) -> PairingAnswer<T> {
    Box::pin(async move {
        auth.call(request)
            .await
            .map_err(|error| PairingFailure::from_error(&error))
    })
}

impl PairingRequests for WebPairing {
    fn create(&self) -> PairingAnswer<CreatePairingResponse> {
        answer(self.0, create_pairing_code(self.0.peek_user_id()))
    }

    fn status(&self, id: String) -> PairingAnswer<PairingStatusResponse> {
        answer(self.0, get_pairing_status(id))
    }

    fn revoke(&self, id: String) -> PairingAnswer<()> {
        answer(self.0, revoke_pairing_code(id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CopyState {
    Idle,
    Copied,
    Failed,
}

/// The address the other device signs in at. Kept while there is no code, so its line and the
/// warning about it stay where they are.
#[derive(Clone, PartialEq)]
struct Place {
    address: String,
    is_open: bool,
    /// Only the computer the server runs on can reach it.
    is_loopback: bool,
}

impl Place {
    fn new(address: String) -> Self {
        Self {
            is_open: is_public_http_address(&address),
            is_loopback: is_loopback_address(&address),
            address,
        }
    }

    fn named_by(&self, code: &CreatePairingResponse) -> Self {
        Self {
            is_open: self.is_open || code.is_cleartext_public_http,
            is_loopback: is_loopback_address(&code.server_url),
            address: code.server_url.clone(),
        }
    }
}

fn minutes(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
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

/// Shown in Settings > Account.
#[component]
pub fn LinkDevicePanel() -> Element {
    let auth = use_auth();
    let t = use_i18n();
    let mut modal_open = use_signal(|| false);
    let server = use_hook(|| PairingServer::new(WebPairing(auth)));
    let username = auth
        .username()
        .unwrap_or_else(|| t.settings_session_your_account().to_string());

    rsx! {
        SettingsSection {
            title: t.settings_link_device_section(),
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
                server,
                username,
                address: page_address(),
                on_close: move |_| modal_open.set(false),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn page_address() -> String {
    web_sys::window()
        .and_then(|window| window.location().origin().ok())
        .unwrap_or_default()
}

#[cfg(not(target_arch = "wasm32"))]
fn page_address() -> String {
    String::new()
}

/// One open dialog and its code. A code outlives neither: its requests run on after the dialog
/// closed, so that also one that arrives late is revoked.
#[derive(Clone)]
struct Driver {
    server: PairingServer,
    /// Counts the codes asked for. What belongs to an earlier one is ignored.
    run: Rc<Cell<u64>>,
    session: Rc<RefCell<Session>>,
    /// The last press on the button that makes a code.
    pressed: Rc<Cell<Option<Reading>>>,
    view: Signal<View>,
    place: Signal<Place>,
    copy: Signal<CopyState>,
}

impl Driver {
    /// Leaves the code there is, if any.
    fn stop(&self) -> u64 {
        self.run.set(self.run.get() + 1);
        if let Some(id) = self.session.borrow().open() {
            self.revoke(id.clone());
        }
        self.run.get()
    }

    fn revoke(&self, id: String) {
        let revoked = self.server.0.revoke(id);
        spawn_forever(async move {
            let _ = revoked.await;
        });
    }

    fn again(&self) {
        let now = Reading::now();
        let last = self.pressed.replace(Some(now));
        if last.is_none_or(|last| now.since(last) >= DOUBLE_PRESS_MS) {
            self.start();
        }
    }

    fn start(&self) {
        let run = self.stop();
        self.show(Session::creating(Reading::now()));
        let me = self.clone();
        spawn_forever(async move {
            let sent = Reading::now();
            let answer = me.server.0.create().await;
            if me.run.get() != run {
                if let Ok(code) = answer {
                    me.revoke(code.pairing_id);
                }
                return;
            }
            let mut now = Reading::now();
            let mut session = match answer {
                Ok(code) => {
                    let named = me.place.peek().named_by(&code);
                    let mut place = me.place;
                    place.set(named);
                    Session::created(code, sent, now)
                }
                // The session is fine, only this request was not understood.
                Err(PairingFailure::Gone) => Session::failed(PairingFailure::Other, now),
                Err(failure) => Session::failed(failure, now),
            };
            // Before anything is shown, because the code may have ended on its way.
            let mut must_ask = session.tick(now);
            me.show(session);
            loop {
                if must_ask {
                    me.ask(now);
                }
                if !me.session.borrow().runs() {
                    return;
                }
                sleep_ms(TICK_MS).await;
                if me.run.get() != run {
                    return;
                }
                now = Reading::now();
                must_ask = me.session.borrow_mut().tick(now);
                me.refresh();
            }
        });
    }

    fn ask(&self, sent: Reading) {
        let Some(id) = self.session.borrow().open().cloned() else {
            return;
        };
        let (me, run) = (self.clone(), self.run.get());
        spawn_forever(async move {
            let answer = me.server.0.status(id.clone()).await;
            if me.run.get() != run {
                return;
            }
            let now = Reading::now();
            if me.session.borrow_mut().answered(sent, now, answer) {
                me.revoke(id);
            }
            me.refresh();
        });
    }

    fn check_again(&self) {
        let now = Reading::now();
        if self.session.borrow_mut().check_again(now) {
            self.ask(now);
        }
        self.refresh();
    }

    fn show(&self, session: Session) {
        self.session.replace(session);
        let mut copy = self.copy;
        if *copy.peek() != CopyState::Idle {
            copy.set(CopyState::Idle);
        }
        self.refresh();
    }

    fn refresh(&self) {
        let view = self.session.borrow().view();
        let mut shown = self.view;
        if *shown.peek() != view {
            shown.set(view);
        }
    }

    fn copy_code(&self, code: String) {
        let (me, run) = (self.clone(), self.run.get());
        spawn(async move {
            let copied = copy_text_to_clipboard(&code).await;
            let is_shown = || me.run.get() == run && me.view.peek().phase == Phase::Live;
            if !is_shown() {
                return;
            }
            let mut copy = me.copy;
            copy.set(if copied { CopyState::Copied } else { CopyState::Failed });
            me.session.borrow_mut().copied(copied);
            me.refresh();
            if copied {
                sleep_ms(COPIED_MS).await;
                if is_shown() && *copy.peek() == CopyState::Copied {
                    copy.set(CopyState::Idle);
                    me.session.borrow_mut().copied_over();
                    me.refresh();
                }
            }
        });
    }
}

/// `address` is where this client finds its server, until a code names it.
#[component]
pub fn LinkDeviceModal(
    server: PairingServer,
    username: String,
    address: String,
    on_close: EventHandler<()>,
) -> Element {
    let view = use_signal(|| Session::creating(Reading::now()).view());
    let place = use_signal(|| Place::new(address));
    let copy = use_signal(|| CopyState::Idle);
    let driver = use_hook(|| {
        let driver = Driver {
            server,
            run: Rc::default(),
            session: Rc::new(RefCell::new(Session::creating(Reading::now()))),
            pressed: Rc::default(),
            view,
            place,
            copy,
        };
        driver.start();
        driver
    });
    {
        let driver = driver.clone();
        use_drop(move || {
            driver.stop();
        });
    }

    let controls = use_memo(move || {
        let view = view.read();
        (view.phase.clone(), view.unchecked)
    });
    use_effect(move || {
        controls.read();
        // The button that had focus can be gone.
        document::eval(
            r#"if (document.activeElement === document.body) {
                document.querySelector("dialog[open] [data-link-heading]")?.focus({ preventScroll: true });
            }"#,
        );
    });

    let (again, check, copier) = (driver.clone(), driver.clone(), driver);
    rsx! {
        LinkDeviceView {
            view: view(),
            username,
            place: place(),
            copy: copy(),
            on_close,
            on_again: move |_| again.again(),
            on_check: move |_| check.check_again(),
            on_copy: move |code| copier.copy_code(code),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::session::News;
    use super::*;

    fn sample_pairing() -> CreatePairingResponse {
        CreatePairingResponse {
            pairing_id: "pair-123".into(),
            server_url: "https://music.example.com".into(),
            qr_uri: "soulbeet://pair?v=1&s=https%3A%2F%2Fmusic.example.com&t=abc".into(),
            qr_svg: "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 25 25\"><rect width=\"1\" height=\"1\"/></svg>".into(),
            manual_code: "K7P4-M9X2".into(),
            expires_at: 1_800_000_090,
            ttl_secs: 90,
            is_cleartext_public_http: false,
        }
    }

    fn live(code: CreatePairingResponse, left_secs: u64) -> View {
        View {
            phase: Phase::Live,
            code: Some(Rc::new(code)),
            left_secs,
            lasts_secs: 90,
            unchecked: false,
            asking: false,
            news: News::Ready,
        }
    }

    fn without_code(phase: Phase) -> View {
        View {
            news: if phase == Phase::Creating { News::Creating } else { News::Over },
            phase,
            code: None,
            left_secs: 0,
            ..live(sample_pairing(), 0)
        }
    }

    fn render_dialog(view: View, address: &str, copy: CopyState) -> String {
        #[component]
        fn Shown(view: View, place: Place, copy: CopyState) -> Element {
            rsx! {
                LinkDeviceView {
                    view,
                    username: "alice",
                    place,
                    copy,
                    on_close: |_| {},
                    on_again: |_| {},
                    on_check: |_| {},
                    on_copy: |_| {},
                }
            }
        }
        let place = Place::new(address.to_string());
        let mut dom = VirtualDom::new_with_props(Shown, ShownProps { view, place, copy });
        dom.rebuild_in_place();
        dioxus_ssr::render(&dom)
    }

    fn render_at_home(view: View) -> String {
        render_dialog(view, "https://music.example.com", CopyState::Idle)
    }

    /// The markup without what is kept only for its size.
    fn seen(html: &str) -> String {
        let mut out = String::new();
        let mut skipped = 0;
        for part in html.split_inclusive('>') {
            let (text, tag) = part.split_at(part.rfind('<').unwrap_or(part.len()));
            if skipped == 0 {
                out.push_str(text);
            }
            let is_alone = tag.ends_with("/>");
            if tag.starts_with("</") {
                if skipped > 0 {
                    skipped -= 1;
                } else {
                    out.push_str(tag);
                }
            } else if skipped > 0 || tag.contains("aria-hidden=\"true\"") {
                skipped += usize::from(!is_alone);
            } else {
                out.push_str(tag);
            }
        }
        out
    }

    /// Everything the two buttons at the bottom say, the main one last.
    fn footer(html: &str) -> Vec<String> {
        let seen = seen(html);
        let start = seen.find("@container").expect("a footer");
        seen[start..]
            .split("<button")
            .skip(1)
            .map(|button| {
                let inside = &button[button.find('>').unwrap() + 1..button.find("</button>").unwrap()];
                inside
                    .split('<')
                    .map(|piece| piece.split_once('>').map_or(piece, |(_, text)| text))
                    .collect::<String>()
            })
            .collect()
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
        assert!(
            html.contains("sign in as alice on a phone, computer or TV"),
            "{html}"
        );
        assert_eq!(html.matches("Link a Device").count(), 1);
        assert!(!html.contains("Device pairing QR code"), "{html}");
    }

    #[test]
    fn countdown_and_svg_helpers_handle_boundaries() {
        assert_eq!(minutes(90), "1:30");
        assert_eq!(minutes(5), "0:05");
        assert_eq!(minutes(0), "0:00");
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
    fn a_running_code_can_be_scanned_typed_and_copied() {
        let html = render_at_home(live(sample_pairing(), 84));
        let shown = seen(&html);
        for expected in [
            "Open Soulbeet on a phone, computer or TV and scan or type this code",
            "1:24 remaining",
            "Waiting for your device",
            "https://music.example.com",
            "src=\"data:image/svg+xml;utf8,%3Csvg",
            "alt=\"Device pairing QR code\"",
            "It works once and until you make a new one.",
            "K 7 P 4 M 9 X 2",
            "aria-label=\"Copy\"",
        ] {
            assert!(shown.contains(expected), "missing {expected:?} in {shown}");
        }
        assert!(html.contains(">K7P4-M9X2<"), "{html}");
        assert!(
            !html.contains("<rect width=\"1\" height=\"1\""),
            "QR SVG must be isolated in an img data URI rather than raw inline DOM: {html}"
        );
        assert_eq!(footer(&html), ["Cancel", "Generate new code"]);
        assert!(!html.contains("unencrypted HTTP connection"));

        let copied = render_dialog(
            live(sample_pairing(), 45),
            "https://music.example.com",
            CopyState::Copied,
        );
        assert!(seen(&copied).contains("aria-label=\"Copied\""));
    }

    #[test]
    fn a_code_without_its_picture_is_only_typed() {
        for svg in ["", "<svg><script>alert(1)</script></svg>"] {
            let code = CreatePairingResponse {
                qr_svg: svg.into(),
                ..sample_pairing()
            };
            let html = render_at_home(live(code, 45));
            let shown = seen(&html);
            assert!(shown.contains("Use the 8\u{2011}character code instead."), "{shown}");
            assert!(shown.contains("and type this code"), "{shown}");
            assert!(!shown.contains("scan or type"), "{shown}");
            assert!(!shown.contains("No camera?"), "{shown}");
            assert!(shown.contains("It works once and until you make a new one."), "{shown}");
            assert!(!html.contains("data:image/svg+xml"));
        }
    }

    #[test]
    fn an_open_connection_is_named_from_the_start_and_as_soon_as_the_server_says_so() {
        let warning = "unencrypted HTTP connection";
        let waiting = render_dialog(
            without_code(Phase::Creating),
            "http://music.example.com",
            CopyState::Idle,
        );
        let shown = seen(&waiting);
        let first = shown.find(warning).expect("the warning is there");
        assert!(first < shown.find("No camera?").unwrap(), "{shown}");

        let home = Place::new("https://music.example.com".into());
        assert!(!home.is_open);
        let open = CreatePairingResponse {
            server_url: "http://music.example.com".into(),
            is_cleartext_public_http: true,
            ..sample_pairing()
        };
        let named = home.named_by(&open);
        assert!(named.is_open);
        assert_eq!(named.address, "http://music.example.com");
        // What was said once is not taken back by an address without a warning.
        assert!(named.named_by(&sample_pairing()).is_open);
    }

    #[test]
    fn an_address_no_other_device_can_reach_is_named_until_the_code_names_a_better_one() {
        let here = "http://localhost:9765";
        let shown = seen(&render_dialog(
            without_code(Phase::Creating),
            here,
            CopyState::Idle,
        ));
        assert!(shown.contains("works only on the computer Soulbeet runs on"), "{shown}");
        assert!(!shown.contains("unencrypted HTTP connection"), "{shown}");
        let named = Place::new(here.into()).named_by(&sample_pairing());
        assert!(!named.is_loopback && !named.is_open);
    }

    #[test]
    fn redeemed_and_expired_modal_states_render_expected_copy() {
        for (phase, words, buttons) in [
            (
                Phase::Linked(Some("Pixel 8".into())),
                ["Device linked", "Connected to Pixel 8", "This code can\u{27}t be used again."],
                ["Done", "Link another device"],
            ),
            (
                Phase::Linked(None),
                ["Device linked", "Connected to your new device", "signed in as"],
                ["Done", "Link another device"],
            ),
            (
                Phase::Expired,
                ["Pairing code expired", "Codes expire after 90 seconds.", "on another device."],
                ["Cancel", "Generate new code"],
            ),
            (
                Phase::Cancelled,
                ["Pairing code cancelled", "This code no longer works.", "on another device."],
                ["Cancel", "Generate new code"],
            ),
            (
                Phase::Failed(PairingFailure::Unreachable),
                ["Couldn\u{27}t create a code", "Could not reach the server.", "Check your connection."],
                ["Cancel", "Try again"],
            ),
        ] {
            let html = render_at_home(without_code(phase.clone()));
            let shown = seen(&html).replace("&#39;", "'").replace("&#x27;", "'");
            for expected in words {
                assert!(shown.contains(expected), "missing {expected:?} in {shown}");
            }
            assert_eq!(footer(&html), buttons, "{phase:?}");
            // The device is linked, so there is no next step.
            let is_next = !matches!(phase, Phase::Linked(_));
            let green = "bg-beet-leaf-solid border-transparent";
            assert_eq!(shown.contains(green), is_next, "{phase:?}");
            for gone in ["remaining", "Waiting for your device", "No camera?", "<img", "scan or type", "Copy"] {
                assert!(!shown.contains(gone), "{gone:?} after {phase:?} in {shown}");
            }
            assert!(!html.contains("link-device-code"), "{phase:?}");
        }
    }

    #[test]
    fn every_state_keeps_the_room_of_all_others() {
        let states = [
            without_code(Phase::Creating),
            live(sample_pairing(), 84),
            without_code(Phase::Checking),
            without_code(Phase::Linked(None)),
            without_code(Phase::Expired),
            without_code(Phase::Cancelled),
            without_code(Phase::Failed(PairingFailure::Other)),
        ];
        for view in states {
            let html = render_at_home(view.clone());
            for title in [
                "Link a Device",
                "Device linked",
                "Pairing code expired",
                "Pairing code cancelled",
            ] {
                assert!(html.contains(title), "{title} in {:?}", view.phase);
            }
            assert_eq!(html.matches("size-[168px]").count(), 1, "{:?}", view.phase);
            assert_eq!(html.matches("h-[52px]").count(), 1, "{:?}", view.phase);
            assert!(html.contains("https://music.example.com"), "{:?}", view.phase);
        }
    }

    #[test]
    fn a_new_code_cannot_be_asked_for_twice_or_before_its_time() {
        for (view, is_blocked) in [
            (without_code(Phase::Creating), true),
            (live(sample_pairing(), 84), false),
            (
                View {
                    left_secs: 42,
                    ..without_code(Phase::Failed(PairingFailure::TooMany { seconds: 60 }))
                },
                true,
            ),
            (
                without_code(Phase::Failed(PairingFailure::TooMany { seconds: 60 })),
                false,
            ),
        ] {
            let html = render_at_home(view.clone());
            assert_eq!(html.contains("aria-disabled=\"true\""), is_blocked, "{view:?}");
            if view.left_secs == 42 {
                assert!(seen(&html).contains("You can try again in 0:42."), "{html}");
            }
        }
    }

    #[test]
    fn a_check_that_failed_is_named_where_the_dialog_waited() {
        let view = View {
            unchecked: true,
            news: News::Unchecked,
            ..live(sample_pairing(), 45)
        };
        let shown = seen(&render_at_home(view)).replace("&#39;", "'");
        assert!(shown.contains("aria-label=\"Check again\""), "{shown}");
        assert!(shown.contains("check this code."), "{shown}");
        assert!(shown.contains("K 7 P 4 M 9 X 2"), "its time is not over: {shown}");
        assert!(!shown.contains("Waiting for your device"), "{shown}");
    }

    #[test]
    fn a_refused_clipboard_says_what_to_do_instead() {
        let html = render_dialog(
            live(sample_pairing(), 45),
            "https://music.example.com",
            CopyState::Failed,
        );
        let shown = seen(&html);
        assert!(shown.contains("Select and copy the code manually."), "{shown}");
        assert!(!shown.contains("No camera?"), "{shown}");
        assert!(html.contains("select-all"), "{html}");
    }

    #[test]
    fn a_failure_is_told_by_its_reason_and_never_in_the_words_of_the_server() {
        let wait = serde_json::json!({"reason": "wait", "seconds": 42});
        let other = serde_json::json!({"reason": "other_account"});
        let password = serde_json::json!({"reason": "choose_password"});
        // How a server that names no reason yet says it.
        let old = "HTTP 403: This account still has the default password. Choose a new one first.";
        for (status, details, text, failure) in [
            (403, Some(&other), "", PairingFailure::OtherAccount),
            (403, Some(&password), "", PairingFailure::ChoosePassword),
            (403, None, old, PairingFailure::ChoosePassword),
            // A proxy, or a request from another site.
            (403, None, "<html>Forbidden</html>", PairingFailure::Other),
            (401, None, "", PairingFailure::SignedOut),
            (404, None, "", PairingFailure::Gone),
            (409, None, "", PairingFailure::Gone),
            (429, Some(&wait), "", PairingFailure::TooMany { seconds: 42 }),
            (429, None, "", PairingFailure::TooMany { seconds: 60 }),
            (500, None, "", PairingFailure::Other),
        ] {
            assert_eq!(PairingFailure::from_answer(status, details, text), failure, "{status} {text}");
        }
        let lost = dioxus::fullstack::RequestError::Request("refused".into());
        assert_eq!(
            PairingFailure::from_error(&ServerFnError::Request(lost)),
            PairingFailure::Unreachable
        );
    }

    /// A server whose answers a test gives by hand.
    #[derive(Clone, Default)]
    struct ByHand {
        created: Rc<RefCell<Vec<Answering<CreatePairingResponse>>>>,
        asked: Rc<RefCell<Vec<Answering<PairingStatusResponse>>>>,
        revoked: Rc<RefCell<Vec<String>>>,
    }

    type Answering<T> = futures::channel::oneshot::Sender<Result<T, PairingFailure>>;

    fn by_hand<T: 'static>(waiting: &RefCell<Vec<Answering<T>>>) -> PairingAnswer<T> {
        let (sender, answer) = futures::channel::oneshot::channel();
        waiting.borrow_mut().push(sender);
        Box::pin(async move { answer.await.unwrap_or(Err(PairingFailure::Unreachable)) })
    }

    impl PairingRequests for ByHand {
        fn create(&self) -> PairingAnswer<CreatePairingResponse> {
            by_hand(&self.created)
        }

        fn status(&self, _: String) -> PairingAnswer<PairingStatusResponse> {
            by_hand(&self.asked)
        }

        fn revoke(&self, id: String) -> PairingAnswer<()> {
            self.revoked.borrow_mut().push(id);
            Box::pin(std::future::ready(Ok(())))
        }
    }

    fn open_dialog(server: &ByHand) -> VirtualDom {
        #[component]
        fn Settings(server: PairingServer) -> Element {
            let mut is_open = use_signal(|| true);
            rsx! {
                button { onclick: move |_| is_open.toggle(), "toggle" }
                if is_open() {
                    LinkDeviceModal {
                        server,
                        username: "alice",
                        address: "https://music.example.com",
                        on_close: move |_| is_open.set(false),
                    }
                }
            }
        }
        dioxus::html::set_event_converter(Box::new(dioxus::html::SerializedHtmlEventConverter));
        let server = PairingServer::new(server.clone());
        VirtualDom::new_with_props(Settings, SettingsProps { server })
    }

    async fn settle(dom: &mut VirtualDom, ms: u64) {
        let _ = tokio::time::timeout(std::time::Duration::from_millis(ms), async {
            loop {
                dom.wait_for_work().await;
                dom.render_immediate(&mut dioxus::core::NoOpMutations);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_code_that_arrives_after_the_dialog_closed_is_revoked() {
        let server = ByHand::default();
        let mut dom = open_dialog(&server);
        let toggle = crate::components::simple::listeners(&mut dom, "click")[0];
        settle(&mut dom, 50).await;
        assert_eq!(server.created.borrow().len(), 1);

        crate::components::simple::click(&mut dom, toggle);
        settle(&mut dom, 50).await;
        assert!(!dioxus_ssr::render(&dom).contains("<dialog"));
        let late = server.created.borrow_mut().remove(0);
        late.send(Ok(sample_pairing())).unwrap();
        settle(&mut dom, 50).await;
        assert_eq!(*server.revoked.borrow(), ["pair-123"]);
    }

    #[tokio::test]
    async fn closing_revokes_the_code_and_a_late_answer_does_not_open_it_again() {
        let server = ByHand::default();
        let mut dom = open_dialog(&server);
        let toggle = crate::components::simple::listeners(&mut dom, "click")[0];
        settle(&mut dom, 50).await;
        let first = server.created.borrow_mut().remove(0);
        first.send(Ok(sample_pairing())).unwrap();
        settle(&mut dom, 2_600).await;
        assert!(dioxus_ssr::render(&dom).contains("K7P4-M9X2"));
        assert_eq!(server.asked.borrow().len(), 1);

        crate::components::simple::click(&mut dom, toggle);
        settle(&mut dom, 50).await;
        assert_eq!(*server.revoked.borrow(), ["pair-123"]);
        crate::components::simple::click(&mut dom, toggle);
        settle(&mut dom, 50).await;
        let late = server.asked.borrow_mut().remove(0);
        let _ = late.send(Ok(PairingStatusResponse {
            state: shared::handoff::PairingState::Redeemed,
            redeemed_device_name: Some("Pixel 8".into()),
            expires_in_secs: None,
        }));
        settle(&mut dom, 50).await;
        let html = dioxus_ssr::render(&dom);
        assert!(!html.contains("Connected to Pixel 8"), "{html}");
        assert!(!html.contains("K7P4-M9X2"), "{html}");
        assert_eq!(server.created.borrow().len(), 1);
    }
}
