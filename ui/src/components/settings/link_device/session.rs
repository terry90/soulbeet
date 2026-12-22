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
}

pub(super) struct Session {
    phase: Phase,
    code: Option<Rc<CreatePairingResponse>>,
    /// The id of a code whose end the server has not told yet.
    open: Option<String>,
    from: Reading,
    lasts_ms: i64,
    lasts_secs: u64,
    ticked: Reading,
    asked: Option<Reading>,
    heard: Reading,
    misses: u32,
    by_hand: bool,
}

impl Session {
    fn new(phase: Phase, now: Reading) -> Self {
        Self {
            phase,
            code: None,
            open: None,
            from: now,
            lasts_ms: 0,
            lasts_secs: 0,
            ticked: now,
            asked: None,
            heard: now,
            misses: 0,
            by_hand: false,
        }
    }

    pub fn creating(now: Reading) -> Self {
        Self::new(Phase::Creating, now)
    }

    pub fn failed(failure: PairingFailure, now: Reading) -> Self {
        let wait = match failure {
            PairingFailure::TooMany { seconds } => i64::from(seconds),
            _ => 0,
        };
        Self {
            lasts_ms: wait * 1_000,
            ..Self::new(Phase::Failed(failure), now)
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
            ..Self::new(Phase::Live, now)
        }
    }

    pub fn open(&self) -> Option<&String> {
        self.open.as_ref()
    }

    /// Whether time or the server can still change something.
    pub fn runs(&self, now: Reading) -> bool {
        self.open.is_some() || self.left_ms(now) > 0
    }

    fn left_ms(&self, now: Reading) -> i64 {
        (self.lasts_ms - now.since(self.from)).max(0)
    }

    pub fn view(&self, now: Reading) -> View {
        let unchecked = match self.phase {
            Phase::Live => self.misses > QUIET_MISSES,
            Phase::Checking => self.misses > 0,
            _ => false,
        };
        let left_ms = match self.phase {
            Phase::Live | Phase::Failed(_) => self.left_ms(now),
            _ => 0,
        };
        View {
            code: (self.phase == Phase::Live)
                .then(|| self.code.clone())
                .flatten(),
            phase: self.phase.clone(),
            left_secs: left_ms.unsigned_abs().div_ceil(1_000),
            lasts_secs: self.lasts_secs,
            unchecked,
            asking: unchecked && self.by_hand,
        }
    }

    /// Lets time pass. Says whether the server must be asked about the code now.
    pub fn tick(&mut self, now: Reading) -> bool {
        let jumped = now.jumped_since(self.ticked);
        self.ticked = now;
        if jumped && matches!(self.phase, Phase::Live | Phase::Checking) {
            self.phase = Phase::Checking;
            self.misses = 0;
            return self.ask(now);
        }
        if self.asked.is_some_and(|at| now.since(at) >= ANSWER_WAIT_MS) {
            self.asked = None;
            self.heard = now;
            self.misses += 1;
            self.by_hand = false;
        }
        let over = self.left_ms(now) == 0;
        match self.phase {
            Phase::Live if over => {
                self.end(Phase::Expired);
                return self.ask(now);
            }
            Phase::Checking if over && self.misses > 0 => self.end(Phase::Expired),
            _ => {}
        }
        self.asked.is_none() && now.since(self.heard) >= POLL_MS && self.ask(now)
    }

    /// The listener wants to know now.
    pub fn check_again(&mut self, now: Reading) -> bool {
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
                    self.still_works(sent, status.expires_in_secs, now);
                }
                // From before the last question, so it knows nothing about a jump since then.
                PairingState::Pending => {}
            },
            Err(PairingFailure::SignedOut) => {
                self.settle(Phase::Failed(PairingFailure::SignedOut));
            }
            Err(PairingFailure::Gone) if expired || self.left_ms(now) == 0 => {
                self.settle(Phase::Expired);
            }
            Err(PairingFailure::Gone) => self.settle(Phase::Cancelled),
            Err(_) if latest => {
                self.misses += 1;
                self.by_hand = false;
                if expired && self.misses > QUIET_MISSES {
                    self.open = None;
                    return true;
                }
            }
            Err(_) => {}
        }
        false
    }

    fn still_works(&mut self, sent: Reading, expires_in_secs: Option<u64>, now: Reading) {
        self.misses = 0;
        self.by_hand = false;
        if let Some(secs) = expires_in_secs {
            let lasts_ms = lifetime_ms(secs);
            let sooner = lasts_ms - now.since(sent) < self.left_ms(now);
            if self.phase == Phase::Checking || sooner {
                self.from = sent;
                self.lasts_ms = lasts_ms;
            }
        }
        if self.phase == Phase::Checking && self.left_ms(now) > 0 {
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

    const HOUR: i64 = 3_600_000;

    /// Both clocks after `ms`.
    fn at(ms: i64) -> Reading {
        set(ms, 0)
    }

    /// The same moment on a wall clock that is `off`.
    fn set(ms: i64, off: i64) -> Reading {
        Reading {
            wall_ms: 1_800_000_000_000 + ms + off,
            steady_ms: 500 + ms,
        }
    }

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

    fn live() -> Session {
        Session::created(code(), at(0), at(100))
    }

    fn says(
        state: PairingState,
        expires_in_secs: Option<u64>,
    ) -> Result<PairingStatusResponse, PairingFailure> {
        Ok(PairingStatusResponse {
            state,
            redeemed_device_name: (state == PairingState::Redeemed).then(|| "Pixel 8".into()),
            expires_in_secs,
        })
    }

    /// Lets time pass as the dialog does, with a server that is never heard.
    fn run(session: &mut Session, from: i64, to: i64) {
        for ms in (from..=to).step_by(250) {
            session.tick(at(ms));
        }
    }

    fn assert_hidden(session: &Session, now: Reading, phase: Phase) {
        let view = session.view(now);
        assert_eq!(view.phase, phase);
        assert!(view.code.is_none());
    }

    #[test]
    fn a_code_ends_before_it_does_on_the_server() {
        let mut session = live();
        assert_eq!(session.view(at(100)).left_secs, 89);
        run(&mut session, 250, 88_750);
        assert_eq!(session.view(at(88_750)).left_secs, 1);
        assert!(session.view(at(88_750)).code.is_some());
        assert!(session.tick(at(89_000)), "asks for the last word at once");
        assert_hidden(&session, at(89_000), Phase::Expired);
    }

    #[test]
    fn a_device_linked_in_the_last_second_still_counts() {
        let mut session = live();
        session.tick(at(500));
        run(&mut session, 750, 89_000);
        let sent = session.asked.unwrap();
        assert!(!session.answered(sent, at(89_200), says(PairingState::Redeemed, None)));
        assert_hidden(&session, at(89_200), Phase::Linked(Some("Pixel 8".into())));
        assert!(!session.runs(at(89_200)));
    }

    #[test]
    fn a_code_nobody_sees_any_longer_is_revoked() {
        let mut session = live();
        run(&mut session, 250, 89_000);
        let sent = session.asked.unwrap();
        assert!(session.answered(sent, at(89_200), says(PairingState::Pending, Some(1))));
        assert!(session.tick(at(91_250)), "looks once more after revoking");
        let sent = session.asked.unwrap();
        assert!(!session.answered(sent, at(91_300), says(PairingState::Revoked, None)));
        assert_hidden(&session, at(91_300), Phase::Expired);
        assert!(!session.runs(at(91_300)));
    }

    #[test]
    fn after_sleep_the_code_is_hidden_until_the_server_was_asked() {
        let mut session = live();
        session.tick(at(1_000));
        // Ten minutes that only the clock on the wall counted.
        let woken = set(1_250, 600_000);
        assert!(session.tick(woken));
        assert_hidden(&session, woken, Phase::Checking);
        assert!(!session.answered(woken, set(1_400, 600_000), says(PairingState::Expired, None)));
        assert_hidden(&session, set(1_400, 600_000), Phase::Expired);
    }

    #[test]
    fn a_code_that_cannot_be_checked_after_sleep_does_not_come_back() {
        let mut session = live();
        session.tick(at(1_000));
        let woken = set(1_250, 600_000);
        session.tick(woken);
        session.answered(woken, set(1_300, 600_000), Err(PairingFailure::Unreachable));
        session.tick(set(1_500, 600_000));
        assert_hidden(&session, set(1_500, 600_000), Phase::Expired);
    }

    #[test]
    fn a_clock_that_was_set_neither_ends_a_code_nor_makes_it_last_longer() {
        for off in [-HOUR, HOUR] {
            let mut session = live();
            session.tick(at(30_000));
            let changed = set(30_250, off);
            assert!(session.tick(changed));
            assert_hidden(&session, changed, Phase::Checking);
            session.answered(changed, set(30_400, off), says(PairingState::Pending, Some(60)));
            let view = session.view(set(30_400, off));
            assert_eq!(view.phase, Phase::Live);
            assert!(view.code.is_some());
            assert_eq!(view.left_secs, 59);
            // Later answers do not make the time jump either.
            assert!(!session.tick(set(30_500, off)));
            session.tick(set(89_000, off));
            session.tick(set(89_300, off));
            assert_hidden(&session, set(89_300, off), Phase::Expired);
        }
    }

    #[test]
    fn a_clock_set_back_does_not_help_with_a_server_that_names_no_time() {
        let mut session = live();
        session.tick(at(60_000));
        let changed = set(60_250, -HOUR);
        session.tick(changed);
        session.answered(changed, set(60_300, -HOUR), says(PairingState::Pending, None));
        assert_eq!(session.view(set(60_300, -HOUR)).left_secs, 29);
    }

    #[test]
    fn an_answer_from_before_a_jump_does_not_show_the_code_again() {
        let mut session = live();
        let before = at(2_100);
        assert!(session.tick(before));
        let woken = set(2_350, 45_000);
        assert!(session.tick(woken));
        session.answered(before, woken, says(PairingState::Pending, Some(88)));
        assert_hidden(&session, woken, Phase::Checking);
        // What cannot change any more counts whenever it was asked.
        session.answered(before, woken, says(PairingState::Redeemed, None));
        assert_hidden(&session, woken, Phase::Linked(Some("Pixel 8".into())));
    }

    #[test]
    fn a_server_that_cannot_be_reached_is_named_and_the_code_stays_open() {
        let mut session = live();
        for nth in 1..=6 {
            let now = at(nth * 2_250);
            assert!(session.tick(now), "{nth}");
            assert!(!session.answered(now, now, Err(PairingFailure::Unreachable)));
            let view = session.view(now);
            assert_eq!(view.unchecked, nth > 2, "{nth}");
            assert!(view.code.is_some(), "its time is not over");
            assert_eq!(session.open().map(String::as_str), Some("pair-1"));
        }
        assert!(session.check_again(at(14_000)));
        assert!(session.view(at(14_000)).asking);
        session.answered(at(14_000), at(14_100), says(PairingState::Pending, Some(76)));
        let view = session.view(at(14_100));
        assert!(!view.unchecked && !view.asking);
        assert_eq!(view.left_secs, 75);
    }

    #[test]
    fn a_question_without_an_answer_is_asked_again() {
        let mut session = live();
        assert!(session.tick(at(2_100)));
        assert!(!session.tick(at(4_300)));
        assert!(!session.tick(at(7_100)), "waited long enough");
        assert!(session.tick(at(9_100)));
        assert!(!session.tick(at(14_100)));
        assert!(session.tick(at(16_100)));
        session.tick(at(21_100));
        assert!(session.view(at(21_100)).unchecked);
    }

    #[test]
    fn a_code_the_server_does_not_know_is_cancelled_or_expired() {
        let mut session = live();
        session.tick(at(2_100));
        session.answered(at(2_100), at(2_200), Err(PairingFailure::Gone));
        assert_hidden(&session, at(2_200), Phase::Cancelled);

        let mut session = live();
        session.tick(at(1_000));
        let woken = set(1_250, 3 * HOUR);
        session.tick(woken);
        session.answered(woken, woken, Err(PairingFailure::Gone));
        assert_hidden(&session, woken, Phase::Expired);
    }

    #[test]
    fn the_end_of_the_session_takes_the_code_away() {
        let mut session = live();
        session.tick(at(2_100));
        session.answered(at(2_100), at(2_200), Err(PairingFailure::SignedOut));
        assert_hidden(&session, at(2_200), Phase::Failed(PairingFailure::SignedOut));
        assert!(session.open().is_none());
    }

    #[test]
    fn a_code_that_arrives_after_its_time_is_never_shown() {
        let mut session = Session::created(code(), at(0), at(95_000));
        session.tick(at(95_000));
        assert_hidden(&session, at(95_000), Phase::Expired);
        assert_eq!(session.open().map(String::as_str), Some("pair-1"));

        let woken = set(300, 600_000);
        let mut session = Session::created(code(), at(0), woken);
        assert!(session.tick(woken));
        assert_hidden(&session, woken, Phase::Checking);
    }

    #[test]
    fn too_many_codes_count_down_to_the_next_try() {
        let mut session = Session::failed(PairingFailure::TooMany { seconds: 42 }, at(0));
        assert_eq!(session.view(at(0)).left_secs, 42);
        assert!(session.runs(at(41_500)));
        assert!(!session.tick(at(42_000)));
        assert_eq!(session.view(at(42_000)).left_secs, 0);
        assert!(!session.runs(at(42_000)));
        assert!(!Session::failed(PairingFailure::Other, at(0)).runs(at(0)));
    }
}
