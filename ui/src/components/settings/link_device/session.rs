//! What becomes of one pairing code, by this device's clocks and the answers of its server. The
//! code leaves the state the moment it may have ended, so nothing can show it any longer.

use std::rc::Rc;

use shared::handoff::{CreatePairingResponse, PairingState, PairingStatusResponse};

use super::PairingFailure;

const POLL_MS: i64 = 2_000;
/// An answer that takes longer counts as none.
const ANSWER_WAIT_MS: i64 = 5_000;
/// How many answers may be missing before the listener reads about it.
const QUIET_MISSES: u32 = 2;
/// The server counts whole seconds, so a code can end up to one second early.
const ROUNDING_MS: i64 = 1_000;
const CLOCK_JUMP_MS: i64 = 2_000;
pub(super) const LAST_SECS: u64 = 30;
/// Later than this, 30 seconds would not be true any longer.
const LAST_SECS_SAID_UNTIL: u64 = 28;

/// The time by two clocks: the one on the wall can be set, the other stands still while some
/// computers sleep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Reading {
    pub wall_ms: i64,
    pub steady_ms: i64,
}

impl Reading {
    #[cfg(target_arch = "wasm32")]
    pub fn now() -> Self {
        let steady = web_sys::window().and_then(|window| window.performance());
        Self {
            wall_ms: js_sys::Date::now() as i64,
            steady_ms: steady.map_or(0, |clock| clock.now() as i64),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn now() -> Self {
        use std::{sync::LazyLock, time::Instant};
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        Self {
            wall_ms: chrono::Utc::now().timestamp_millis(),
            steady_ms: START.elapsed().as_millis() as i64,
        }
    }

    /// The longer of both, so neither sleep nor a clock set back makes a code last longer.
    pub fn since(self, earlier: Self) -> i64 {
        (self.wall_ms - earlier.wall_ms)
            .max(self.steady_ms - earlier.steady_ms)
            .max(0)
    }

    fn jumped_since(self, earlier: Self) -> bool {
        let wall = self.wall_ms - earlier.wall_ms;
        let steady = self.steady_ms - earlier.steady_ms;
        (wall - steady).abs() > CLOCK_JUMP_MS
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Phase {
    Creating,
    Live,
    /// The clocks disagree about the time that passed. The code is hidden until the server says
    /// that it still works.
    Checking,
    Linked(Option<String>),
    Expired,
    Cancelled,
    Failed(PairingFailure),
}

/// The last news, which a screen reader hears by itself. None of it comes twice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum News {
    Creating,
    Ready,
    LastSeconds,
    Unchecked,
    Copied,
    NotCopied,
    /// The code ended or never came. What became of it is in the phase.
    Over,
    Nothing,
}

/// What the dialog shows now.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct View {
    pub phase: Phase,
    /// Only there while it works.
    pub code: Option<Rc<CreatePairingResponse>>,
    /// Until the code ends, or until the next one may be made.
    pub left_secs: u64,
    pub lasts_secs: u64,
    /// The server did not say how the code is.
    pub unchecked: bool,
    /// The listener asked for that check.
    pub asking: bool,
    pub news: News,
}

pub(super) struct Session {
    phase: Phase,
    code: Option<Rc<CreatePairingResponse>>,
    /// The id of a code whose end the server has not told yet.
    open: Option<String>,
    from: Reading,
    lasts_ms: i64,
    lasts_secs: u64,
    /// When something happened last. Everything shown is from then.
    now: Reading,
    ticked: Reading,
    asked: Option<Reading>,
    heard: Reading,
    misses: u32,
    by_hand: bool,
    news: News,
    last_secs_said: bool,
}

impl Session {
    fn new(phase: Phase, news: News, now: Reading) -> Self {
        Self {
            phase,
            code: None,
            open: None,
            from: now,
            lasts_ms: 0,
            lasts_secs: 0,
            now,
            ticked: now,
            asked: None,
            heard: now,
            misses: 0,
            by_hand: false,
            news,
            last_secs_said: false,
        }
    }

    pub fn creating(now: Reading) -> Self {
        Self::new(Phase::Creating, News::Creating, now)
    }

    pub fn failed(failure: PairingFailure, now: Reading) -> Self {
        let wait = match failure {
            PairingFailure::TooMany { seconds } => i64::from(seconds),
            _ => 0,
        };
        Self {
            lasts_ms: wait * 1_000,
            ..Self::new(Phase::Failed(failure), News::Over, now)
        }
    }

    /// Counts from when the code was asked for, because the way back takes time too.
    pub fn created(code: CreatePairingResponse, sent: Reading, now: Reading) -> Self {
        Self {
            open: Some(code.pairing_id.clone()),
            from: sent,
            lasts_ms: lifetime_ms(code.ttl_secs),
            lasts_secs: code.ttl_secs,
            ticked: sent,
            heard: now,
            code: Some(Rc::new(code)),
            ..Self::new(Phase::Live, News::Ready, now)
        }
    }

    pub fn open(&self) -> Option<&String> {
        self.open.as_ref()
    }

    /// Whether time or the server can still change something.
    pub fn runs(&self) -> bool {
        self.open.is_some() || self.left_ms() > 0
    }

    fn left_ms(&self) -> i64 {
        (self.lasts_ms - self.now.since(self.from)).max(0)
    }

    fn left_secs(&self) -> u64 {
        self.left_ms().unsigned_abs().div_ceil(1_000)
    }

    fn is_unchecked(&self) -> bool {
        match self.phase {
            Phase::Live => self.misses > QUIET_MISSES,
            Phase::Checking => self.misses > 0,
            _ => false,
        }
    }

    pub fn view(&self) -> View {
        let unchecked = self.is_unchecked();
        View {
            code: (self.phase == Phase::Live)
                .then(|| self.code.clone())
                .flatten(),
            phase: self.phase.clone(),
            left_secs: match self.phase {
                Phase::Live | Phase::Failed(_) => self.left_secs(),
                _ => 0,
            },
            lasts_secs: self.lasts_secs,
            unchecked,
            asking: unchecked && self.by_hand,
            news: self.news,
        }
    }

    /// Whether the code was copied when the listener asked for it.
    pub fn copied(&mut self, is_copied: bool) {
        self.news = if is_copied { News::Copied } else { News::NotCopied };
    }

    /// The words about that are gone again.
    pub fn copied_over(&mut self) {
        self.forget(News::Copied);
    }

    fn forget(&mut self, news: News) {
        if self.news == news {
            self.news = News::Nothing;
        }
    }

    fn missed(&mut self) {
        let was_unchecked = self.is_unchecked();
        self.misses += 1;
        self.by_hand = false;
        if self.is_unchecked() && !was_unchecked {
            self.news = News::Unchecked;
        }
    }

    fn heard_again(&mut self) {
        self.misses = 0;
        self.by_hand = false;
        self.forget(News::Unchecked);
    }

    /// Lets time pass. Says whether the server must be asked about the code now.
    pub fn tick(&mut self, now: Reading) -> bool {
        let jumped = now.jumped_since(self.ticked);
        self.ticked = now;
        self.now = now;
        if jumped && matches!(self.phase, Phase::Live | Phase::Checking) {
            self.phase = Phase::Checking;
            self.heard_again();
            return self.ask(now);
        }
        if self.asked.is_some_and(|at| now.since(at) >= ANSWER_WAIT_MS) {
            self.asked = None;
            self.heard = now;
            self.missed();
        }
        let left_secs = self.left_secs();
        match self.phase {
            Phase::Live if left_secs == 0 => {
                self.end(Phase::Expired);
                return self.ask(now);
            }
            Phase::Live if left_secs <= LAST_SECS && !self.last_secs_said => {
                self.last_secs_said = true;
                if left_secs >= LAST_SECS_SAID_UNTIL {
                    self.news = News::LastSeconds;
                }
            }
            Phase::Checking if left_secs == 0 && self.misses > 0 => self.end(Phase::Expired),
            _ => {}
        }
        self.asked.is_none() && now.since(self.heard) >= POLL_MS && self.ask(now)
    }

    /// The listener wants to know now.
    pub fn check_again(&mut self, now: Reading) -> bool {
        self.now = now;
        self.by_hand = true;
        self.ask(now)
    }

    fn ask(&mut self, now: Reading) -> bool {
        if self.open.is_none() {
            return false;
        }
        self.asked = Some(now);
        true
    }

    fn end(&mut self, phase: Phase) {
        if self.phase != phase {
            self.news = News::Over;
        }
        self.phase = phase;
        self.code = None;
        self.misses = 0;
        self.by_hand = false;
    }

    fn settle(&mut self, phase: Phase) {
        self.end(phase);
        self.open = None;
        self.lasts_ms = 0;
    }

    /// Takes the answer to a question sent at `sent`. Says whether the code must be revoked,
    /// because it still works although nobody sees it any longer.
    pub fn answered(
        &mut self,
        sent: Reading,
        now: Reading,
        answer: Result<PairingStatusResponse, PairingFailure>,
    ) -> bool {
        if self.open.is_none() {
            return false;
        }
        self.now = now;
        let latest = self.asked == Some(sent);
        if latest {
            self.asked = None;
            self.heard = now;
        }
        let expired = self.phase == Phase::Expired;
        match answer {
            Ok(status) => match status.state {
                PairingState::Redeemed => self.settle(Phase::Linked(status.redeemed_device_name)),
                PairingState::Expired => self.settle(Phase::Expired),
                PairingState::Revoked if expired => self.open = None,
                PairingState::Revoked => self.settle(Phase::Cancelled),
                PairingState::Pending if expired => return true,
                PairingState::Pending if latest => {
                    self.still_works(sent, status.expires_in_secs);
                }
                // From before the last question, so it knows nothing about a jump since then.
                PairingState::Pending => {}
            },
            Err(PairingFailure::SignedOut) => {
                self.settle(Phase::Failed(PairingFailure::SignedOut));
            }
            Err(PairingFailure::Gone) if expired || self.left_ms() == 0 => {
                self.settle(Phase::Expired);
            }
            Err(PairingFailure::Gone) => self.settle(Phase::Cancelled),
            Err(_) if latest => {
                self.missed();
                if expired && self.misses > QUIET_MISSES {
                    self.open = None;
                    return true;
                }
            }
            Err(_) => {}
        }
        false
    }

    fn still_works(&mut self, sent: Reading, expires_in_secs: Option<u64>) {
        self.heard_again();
        if let Some(secs) = expires_in_secs {
            let lasts_ms = lifetime_ms(secs);
            let sooner = lasts_ms - self.now.since(sent) < self.left_ms();
            if self.phase == Phase::Checking || sooner {
                self.from = sent;
                self.lasts_ms = lasts_ms;
            }
        }
        if self.phase == Phase::Checking && self.left_ms() > 0 {
            self.phase = Phase::Live;
        }
    }
}

fn lifetime_ms(secs: u64) -> i64 {
    i64::try_from(secs)
        .unwrap_or(0)
        .saturating_mul(1_000)
        .saturating_sub(ROUNDING_MS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// The Android app runs against the same cases.
    const CASES: &str = include_str!("../../../../../lib/shared/tests/link_device_session.json");

    fn code() -> CreatePairingResponse {
        CreatePairingResponse {
            pairing_id: "pair-1".into(),
            server_url: "https://music.example.com".into(),
            qr_uri: String::new(),
            qr_svg: String::new(),
            manual_code: "0000-0000".into(),
            expires_at: 0,
            ttl_secs: 90,
            is_cleartext_public_http: false,
        }
    }

    /// One case and the clocks it runs by. The one on the wall can be `wall` off.
    struct Case<'a> {
        name: &'a str,
        session: Session,
        ms: i64,
        wall: i64,
        questions: Vec<Reading>,
    }

    impl<'a> Case<'a> {
        fn new(case: &'a Value) -> Self {
            let sent = reading(0, 0);
            let ms = case["arrives_at"].as_i64().unwrap_or(100);
            let session = match case["refused_for"].as_u64() {
                Some(seconds) => Session::failed(
                    PairingFailure::TooMany { seconds: seconds as u32 },
                    sent,
                ),
                None => Session::created(code(), sent, reading(ms, 0)),
            };
            let name = case["name"].as_str().unwrap();
            Self { name, session, ms, wall: 0, questions: Vec::new() }
        }

        fn now(&self) -> Reading {
            reading(self.ms, self.wall)
        }

        /// Says whether the server had to be asked, as the cases write it.
        fn asks(&mut self, must_ask: bool) -> &'static str {
            if must_ask {
                self.questions.push(self.now());
                "asks"
            } else {
                ""
            }
        }

        fn tick(&mut self) -> &'static str {
            let must_ask = self.session.tick(self.now());
            self.asks(must_ask)
        }

        fn answer(&mut self, step: &Value) -> &'static str {
            let pending = |state| {
                Ok(PairingStatusResponse {
                    state,
                    redeemed_device_name: (state == PairingState::Redeemed).then(|| "Pixel 8".into()),
                    expires_in_secs: step["expires_in"].as_u64(),
                })
            };
            let word = step["answer"].as_str().or(step["answers"].as_str()).unwrap();
            let answer = match word {
                "pending" => pending(PairingState::Pending),
                "redeemed" => pending(PairingState::Redeemed),
                "expired" => pending(PairingState::Expired),
                "revoked" => pending(PairingState::Revoked),
                "gone" => Err(PairingFailure::Gone),
                "signed_out" => Err(PairingFailure::SignedOut),
                "unreachable" => Err(PairingFailure::Unreachable),
                other => panic!("{other}"),
            };
            let nth = step["to"].as_u64().map_or(self.questions.len(), |nth| nth as usize);
            let sent = self.questions[nth - 1];
            let must_revoke = self.session.answered(sent, self.now(), answer);
            if must_revoke { "revoke" } else { "" }
        }

        fn run(&mut self, step: &Value) {
            let name = format!("{}: {step}", self.name);
            self.ms = step["at"].as_i64().unwrap_or(self.ms);
            self.wall = step["wall"].as_i64().unwrap_or(self.wall);
            if let Some(end) = step["pass_to"].as_i64() {
                while self.ms / 250 < end / 250 {
                    self.ms = (self.ms / 250 + 1) * 250;
                    if self.tick() == "asks" && step["answers"].is_string() {
                        self.answer(step);
                    }
                }
            }
            if let Some(expected) = step["tick"].as_str() {
                assert_eq!(self.tick(), expected, "{name}");
            }
            if let Some(expected) = step["check_again"].as_str() {
                let must_ask = self.session.check_again(self.now());
                assert_eq!(self.asks(must_ask), expected, "{name}");
            }
            if step["answer"].is_string() {
                let then = step["then"].as_str().unwrap_or_default();
                assert_eq!(self.answer(step), then, "{name}");
            }
            for (what, expected) in step["see"].as_object().into_iter().flatten() {
                assert_eq!(&self.sees(what), expected, "{name}, {what}");
            }
        }

        fn sees(&self, what: &str) -> Value {
            let view = self.session.view();
            let phase = match &view.phase {
                Phase::Creating => "creating",
                Phase::Live => "live",
                Phase::Checking => "checking",
                Phase::Linked(_) => "linked",
                Phase::Expired => "expired",
                Phase::Cancelled => "cancelled",
                Phase::Failed(PairingFailure::TooMany { .. }) => "too_many",
                Phase::Failed(PairingFailure::SignedOut) => "signed_out",
                Phase::Failed(_) => "failed",
            };
            assert_eq!(view.code.is_some(), phase == "live", "{}", self.name);
            match what {
                "phase" => phase.into(),
                "device" => match view.phase {
                    Phase::Linked(device) => device.into(),
                    _ => Value::Null,
                },
                "left" => view.left_secs.into(),
                "unchecked" => view.unchecked.into(),
                "asking" => view.asking.into(),
                "runs" => self.session.runs().into(),
                "said" => match view.news {
                    News::Creating => "creating",
                    News::Ready => "ready",
                    News::LastSeconds => "soon",
                    News::Unchecked => "unchecked",
                    News::Copied => "copied",
                    News::NotCopied => "not_copied",
                    News::Over => "over",
                    News::Nothing => "nothing",
                }
                .into(),
                other => panic!("{other}"),
            }
        }
    }

    fn reading(ms: i64, wall: i64) -> Reading {
        Reading {
            wall_ms: 1_800_000_000_000 + ms + wall,
            steady_ms: 500 + ms,
        }
    }

    #[test]
    fn a_code_lives_and_ends_as_every_client_agrees() {
        let cases: Vec<Value> = serde_json::from_str(CASES).unwrap();
        assert!(!cases.is_empty());
        for case in &cases {
            let mut run = Case::new(case);
            for step in case["steps"].as_array().unwrap() {
                run.run(step);
            }
        }
    }

    #[test]
    fn copying_is_said_once_and_does_not_bring_back_what_was_said_before() {
        let mut session = Session::created(code(), reading(0, 0), reading(100, 0));
        session.tick(reading(59_000, 0));
        assert_eq!(session.view().news, News::LastSeconds);
        session.copied(true);
        assert_eq!(session.view().news, News::Copied);
        session.copied_over();
        session.tick(reading(60_000, 0));
        assert_eq!(session.view().news, News::Nothing);
        session.copied(false);
        session.tick(reading(89_000, 0));
        assert_eq!(session.view().news, News::Over);
        session.copied_over();
        assert_eq!(session.view().news, News::Over);
    }
}
