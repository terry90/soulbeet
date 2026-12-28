//! Whether a rating sync deletes the songs the listener rates one star, as far as this app knows.

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime};

use serde::Deserialize;

use crate::error::{CoreError, CoreResult};
use crate::{SoulbeetAuth, SoulbeetCore};

/// The line answers every 25 seconds. After this long it may have missed a change.
const SILENCE: Duration = Duration::from_secs(45);

#[derive(Default)]
struct Rule {
    /// Counts the sign-ins.
    session: u64,
    user_id: String,
    /// What the server said last. None: it did not say, or a change got no answer.
    on: Option<bool>,
    /// The question that `on` answers.
    read: u64,
    started: u64,
    /// Answers to questions asked before this one are older than what is known.
    floor: u64,
    /// Answers to questions asked before this one may have missed a change.
    since: u64,
    /// The open connection on which the server tells about changes, and when it was last heard.
    line: Option<(u64, SystemTime)>,
    /// Connections up to this one are over.
    ended: u64,
}

/// What the server said last, for this session only. It is never stored, so an app that starts
/// without a connection does not take an old "off" for the truth.
#[derive(Default)]
pub(crate) struct OneStarRule(Mutex<Rule>);

impl OneStarRule {
    fn rule(&self) -> MutexGuard<'_, Rule> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn ask(&self) -> u64 {
        let mut rule = self.rule();
        rule.started += 1;
        rule.started
    }

    pub(crate) fn answered(&self, question: u64, user_id: &str, on: Option<bool>) {
        let mut rule = self.rule();
        if question < rule.floor {
            return;
        }
        rule.floor = question;
        rule.read = question;
        rule.user_id = user_id.to_string();
        rule.on = on.filter(|_| !user_id.is_empty());
    }

    /// Nobody answered this question. Whose setting it is stays known, and that it was on.
    pub(crate) fn unanswered(&self, question: u64) {
        let mut rule = self.rule();
        if question > rule.floor {
            rule.floor = question;
            rule.on = rule.on.filter(|on| *on);
        }
    }

    /// The server tells about changes from here on. What was read before may be out of date.
    pub(crate) fn line_opened(&self, line: u64) {
        let mut rule = self.rule();
        if line > rule.ended {
            rule.line = Some((line, SystemTime::now()));
            rule.since = rule.started + 1;
        }
    }

    pub(crate) fn line_heard(&self, line: u64) {
        let mut rule = self.rule();
        if rule.line.is_some_and(|(open, _)| open == line) {
            rule.line = Some((line, SystemTime::now()));
        }
    }

    pub(crate) fn line_lost(&self, line: u64) {
        let mut rule = self.rule();
        rule.line = rule.line.filter(|(open, _)| *open != line);
    }

    /// No connection before `next` opens again.
    pub(crate) fn lines_ended(&self, next: u64) {
        let mut rule = self.rule();
        rule.ended = rule.ended.max(next.saturating_sub(1));
        rule.line = rule.line.filter(|(open, _)| *open >= next);
    }

    /// Only what is asked from here on is up to date. Returns the first such question.
    pub(crate) fn may_have_changed(&self) -> u64 {
        let mut rule = self.rule();
        rule.since = rule.started + 1;
        rule.since
    }

    /// Somebody else signed in, or nobody. No answer to an older question counts.
    pub(crate) fn forget(&self) {
        let mut rule = self.rule();
        rule.session += 1;
        rule.user_id.clear();
        rule.ended = rule.line.take().map_or(rule.ended, |(open, _)| rule.ended.max(open));
        rule.on = None;
        rule.outdate_questions();
    }

    /// On until the server says otherwise. Off only while a change would be heard of, and if it
    /// was read since then.
    pub(crate) fn known(&self) -> Option<bool> {
        let rule = self.rule();
        // The wall clock goes on while the computer sleeps, which the line would not notice.
        let listening = rule
            .line
            .is_some_and(|(_, heard)| heard.elapsed().is_ok_and(|silent| silent < SILENCE));
        let up_to_date = listening && rule.read >= rule.since;
        rule.on.filter(|on| *on || up_to_date)
    }

    /// The last answer, unless a read failed since or a change is on its way.
    fn said(&self) -> Option<bool> {
        self.rule().on
    }

    /// The answer to `question` or a later one.
    fn said_since(&self, question: u64) -> Option<bool> {
        let rule = self.rule();
        rule.on.filter(|_| rule.read >= question)
    }

    /// A change goes out for the account the setting was read from. Returns its number.
    fn change(&self) -> Option<(u64, String)> {
        let mut rule = self.rule();
        if rule.user_id.is_empty() {
            return None;
        }
        rule.on = None;
        Some((rule.outdate_questions(), rule.user_id.clone()))
    }

    /// The server took the change. False when somebody else signed in meanwhile.
    fn saved(&self, change: u64, session: u64, on: bool) -> bool {
        let mut rule = self.rule();
        if rule.session != session {
            return false;
        }
        if rule.since > change {
            // The server told of a change meanwhile, so what is asked now goes before this answer.
            if rule.read < rule.since {
                rule.on = Some(on);
                rule.read = change;
            }
        } else {
            rule.on = Some(on);
            rule.read = rule.outdate_questions();
        }
        true
    }
}

impl Rule {
    /// No answer to a question that is under way counts any more.
    fn outdate_questions(&mut self) -> u64 {
        self.started += 1;
        self.floor = self.started;
        self.started
    }
}

#[derive(Deserialize)]
struct Saved {
    user_id: String,
    auto_delete_enabled: bool,
}

impl SoulbeetCore {
    /// None while nobody can say: not read yet, a failed read, a change that may have been missed,
    /// no connection, an old server, Offline Only. It does not mean off.
    pub fn one_star_deletion(&self) -> Option<bool> {
        let known = self.sync.one_star.known();
        known.filter(|on| *on || !self.is_offline_only())
    }

    /// What the setting itself shows: the last answer, also while nobody would tell of a change.
    /// None after a failed read. A warning needs `one_star_deletion`.
    pub fn one_star_deletion_read(&self) -> Option<bool> {
        let said = self.sync.one_star.said();
        said.filter(|on| *on || !self.is_offline_only())
    }

    /// Asks the server. None when it does not know the setting, or off could not be relied on.
    pub async fn refresh_one_star_deletion(&self) -> CoreResult<Option<bool>> {
        self.sync.one_star.may_have_changed();
        let asked = self.refresh_discovery_history().await;
        match self.one_star_deletion() {
            None => asked.map(|_| None),
            known => Ok(known),
        }
    }

    /// Writes this one setting, for the account it was read from. An answer that got lost is asked
    /// for. After an error `one_star_deletion_read` knows whether the server refused the change,
    /// for the reason in the error, or whether nobody can say.
    pub async fn set_one_star_deletion(&self, on: bool) -> CoreResult<()> {
        if self.is_offline_only() {
            return Err(CoreError::Offline(
                "one-star deletion requires a connection".into(),
            ));
        }
        let base = self
            .config
            .soulbeet_base_url
            .as_deref()
            .ok_or(CoreError::NotConfigured("soulbeet_base_url"))?;
        let rule = &self.sync.one_star;
        let (auth, session) = {
            let current = self.soulbeet_auth.read().await;
            (current.clone(), rule.rule().session)
        };
        let (change, user_id) = rule.change().ok_or_else(changed)?;
        let sent = self.send_one_star(base, auth, &user_id, on).await;
        let problem = match sent {
            Ok(()) if rule.saved(change, session, on) => return Ok(()),
            Ok(()) => return Err(changed()),
            Err(_) if rule.rule().session != session => return Err(changed()),
            Err(problem) => problem,
        };
        tracing::warn!("One-star deletion got no good answer: {problem}");
        let asked = rule.may_have_changed();
        self.refresh_discovery_history().await?;
        match rule.said_since(asked) {
            Some(has) if has == on => Ok(()),
            Some(_) => Err(problem),
            None => Err(changed()),
        }
    }

    async fn send_one_star(
        &self,
        base: &str,
        auth: Option<SoulbeetAuth>,
        user_id: &str,
        on: bool,
    ) -> CoreResult<()> {
        let mut request = self
            .sync
            .http
            .post(format!("{base}/api/settings"))
            .timeout(Duration::from_secs(10))
            .json(&serde_json::json!({
                "update": { "expected_user_id": user_id, "auto_delete_enabled": on }
            }));
        if let Some(auth) = &auth {
            let (name, value) = auth.header_name_and_value();
            request = request.header(name, value);
        }
        let response = request.send().await?;
        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(CoreError::ServerHttp {
                status: status.as_u16(),
                body: words_for_the_listener(status.as_u16(), &body),
            });
        }
        let Ok(saved) = response.json::<Saved>().await else {
            return Err(changed());
        };
        if saved.user_id == user_id && saved.auto_delete_enabled == on {
            Ok(())
        } else {
            Err(changed())
        }
    }
}

/// The server writes for the listener only when it refuses. Its other errors are for its log.
fn words_for_the_listener(status: u16, body: &str) -> String {
    if !matches!(status, 403 | 409 | 429) {
        return String::new();
    }
    let answer: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    (answer.pointer("/data/ServerError/message"))
        .or_else(|| answer.get("message"))
        .and_then(|words| words.as_str())
        .map(|words| words.trim().to_string())
        .unwrap_or_default()
}

fn changed() -> CoreError {
    CoreError::InvalidInput("One-star deletion is not known for this account".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{ClientConfig, DevicePlatform, SoulbeetAuth};
    use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
    use serde_json::{json, Value};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use tempfile::TempDir;
    use tokio::sync::Notify;

    type Refusal = (StatusCode, Json<Value>);

    /// Answers with `reply` and notes what is written.
    #[derive(Default)]
    struct Server {
        reply: Mutex<Option<Value>>,
        bootstrap: Mutex<Value>,
        writes: Mutex<Vec<Value>>,
        hold: Mutex<Option<Arc<Notify>>>,
        /// It takes a change, but its answer gets lost.
        loses_answers: AtomicBool,
        refuses: Mutex<Option<(StatusCode, Value)>>,
    }

    impl Server {
        fn says(&self, reply: Option<Value>) {
            *self.reply.lock().unwrap() = reply;
        }
    }

    fn settings(on: bool) -> Value {
        json!({
            "user_id": "u1",
            "auto_delete_enabled": on, "listenbrainz_token": "must-stay-private"
        })
    }

    async fn read(State(server): State<Arc<Server>>) -> Result<Json<Value>, StatusCode> {
        let reply = server.reply.lock().unwrap().clone();
        let hold = server.hold.lock().unwrap().clone();
        if let Some(hold) = hold {
            hold.notified().await;
        }
        reply.map(Json).ok_or(StatusCode::BAD_GATEWAY)
    }

    async fn write(
        State(server): State<Arc<Server>>,
        Json(body): Json<Value>,
    ) -> Result<Json<Value>, Refusal> {
        server.writes.lock().unwrap().push(body);
        if server.loses_answers.load(Ordering::SeqCst) {
            return Err((StatusCode::GATEWAY_TIMEOUT, Json(Value::Null)));
        }
        if let Some((status, body)) = server.refuses.lock().unwrap().clone() {
            return Err((status, Json(body)));
        }
        let reply = server.reply.lock().unwrap().clone();
        reply.map(Json).ok_or((StatusCode::BAD_GATEWAY, Json(Value::Null)))
    }

    async fn core() -> (Arc<SoulbeetCore>, Arc<Server>, TempDir) {
        let server = Arc::new(Server::default());
        let routes = Router::new()
            .route("/api/settings", get(read).post(write))
            .route(
                "/api/client/bootstrap",
                get(|State(server): State<Arc<Server>>| async move {
                    Json(server.bootstrap.lock().unwrap().clone())
                }),
            )
            .with_state(server.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, routes).await.unwrap() });
        let dir = TempDir::new().unwrap();
        let core = SoulbeetCore::init(ClientConfig {
            db_path: dir.path().join("mirror.db"),
            cache_dir: dir.path().join("cache"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_base_url: Some(base),
            soulbeet_auth: Some(SoulbeetAuth::SessionCookie("one".into())),
            navidrome: None,
            device_id: "device-1".into(),
            device_name: "Device".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: Default::default(),
        })
        .await
        .unwrap();
        core.sync.one_star.line_opened(1);
        (Arc::new(core), server, dir)
    }

    #[tokio::test]
    async fn it_is_off_only_while_the_server_says_so() {
        let (core, server, _dir) = core().await;
        assert_eq!(core.one_star_deletion(), None, "not read yet");
        server.says(Some(settings(false)));
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), Some(false));
        assert_eq!(core.one_star_deletion(), Some(false));

        server.says(None);
        assert!(core.refresh_one_star_deletion().await.is_err());
        assert_eq!(core.one_star_deletion(), None, "a failed read");

        server.says(Some(json!({"user_id": "u1"})));
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), None);
        assert_eq!(core.one_star_deletion(), None, "an old server");

        assert!(core.set_one_star_deletion(true).await.is_err());
        server.writes.lock().unwrap().clear();

        server.says(Some(settings(true)));
        core.refresh_one_star_deletion().await.unwrap();
        server.says(None);
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), Some(true));
        assert_eq!(core.one_star_deletion(), Some(true), "on until the server says otherwise");
        core.set_offline_only(true);
        assert_eq!(core.one_star_deletion(), Some(true));
        core.set_offline_only(false);
        core.replace_auth(Some(SoulbeetAuth::SessionCookie("two".into())))
            .await
            .unwrap();
        assert_eq!(core.one_star_deletion(), None, "another sign-in");
        assert!(core.set_one_star_deletion(false).await.is_err());
        assert!(server.writes.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn off_counts_only_while_a_change_would_be_heard_of() {
        let (core, server, _dir) = core().await;
        let rule = core.sync.one_star.clone();
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(false));

        rule.line_lost(1);
        assert_eq!(core.one_star_deletion(), None, "nobody would tell");
        core.refresh_one_star_deletion().await.unwrap();
        assert_eq!(core.one_star_deletion(), None, "read, but without the line");
        rule.line_opened(1);
        assert_eq!(core.one_star_deletion(), None, "read before the line opened");
        core.refresh_one_star_deletion().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(false));

        rule.may_have_changed();
        assert_eq!(core.one_star_deletion(), None, "the server told of a change");
        core.fetch_bootstrap().await.unwrap_err();
        core.refresh_one_star_deletion().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(false));
        core.fetch_bootstrap().await.unwrap_err();
        assert_eq!(core.one_star_deletion(), None, "a failed read at the start or a sync");

        core.refresh_one_star_deletion().await.unwrap();
        rule.rule().line = Some((1, SystemTime::now() - Duration::from_secs(60)));
        assert_eq!(core.one_star_deletion(), None, "the computer slept");
        rule.line_heard(1);
        assert_eq!(core.one_star_deletion(), Some(false));
        rule.lines_ended(2);
        rule.line_opened(1);
        assert_eq!(rule.rule().line, None, "a line that is over does not open again");
        assert_eq!(core.one_star_deletion(), None);

        server.says(Some(settings(true)));
        core.refresh_one_star_deletion().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(true), "on needs no line");
    }

    #[tokio::test]
    async fn the_setting_shows_what_was_read_last_also_without_the_line() {
        let (core, server, _dir) = core().await;
        core.sync.one_star.line_lost(1);
        assert_eq!(core.one_star_deletion_read(), None, "not read yet");
        for on in [true, false] {
            server.says(Some(settings(on)));
            core.refresh_one_star_deletion().await.unwrap();
            assert_eq!(core.one_star_deletion_read(), Some(on));
        }
        assert_eq!(core.one_star_deletion(), None, "a warning needs more");
        core.sync.one_star.may_have_changed();
        assert_eq!(core.one_star_deletion_read(), Some(false), "while it is read again");
        core.set_offline_only(true);
        assert_eq!(core.one_star_deletion_read(), None);
        core.set_offline_only(false);

        server.says(None);
        core.refresh_one_star_deletion().await.unwrap_err();
        assert_eq!(core.one_star_deletion_read(), None, "the read failed");
    }

    #[tokio::test]
    async fn a_refused_change_says_why_in_the_words_of_the_server() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        let body = json!({
            "message": "error running server function: Busy (details: None)",
            "code": 409,
            "data": { "ServerError": { "message": "Busy", "code": 409, "details": null } }
        });
        for (status, words) in [(409, "Busy"), (429, "Busy"), (500, ""), (502, "")] {
            let refusal = (StatusCode::from_u16(status).unwrap(), body.clone());
            *server.refuses.lock().unwrap() = Some(refusal);
            match core.set_one_star_deletion(true).await {
                Err(CoreError::ServerHttp { status: got, body }) => {
                    assert_eq!((got, body.as_str()), (status, words));
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(core.one_star_deletion_read(), Some(false));
        }
    }

    #[tokio::test]
    async fn a_lost_answer_is_asked_for_and_is_no_refusal() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        server.loses_answers.store(true, Ordering::SeqCst);
        server.says(Some(settings(true)));
        core.set_one_star_deletion(true).await.expect("it was saved");
        assert_eq!(core.one_star_deletion(), Some(true));
        let refused = core.set_one_star_deletion(false).await.expect_err("it was not");
        assert!(matches!(refused, CoreError::ServerHttp { status: 504, .. }), "{refused}");
        assert_eq!(core.one_star_deletion(), Some(true));

        core.sync.one_star.line_lost(1);
        server.says(Some(settings(false)));
        core.set_one_star_deletion(false).await.unwrap();
        assert_eq!(core.one_star_deletion(), None, "saved, but nobody would tell of a change");
        assert_eq!(core.one_star_deletion_read(), Some(false));

        server.says(None);
        assert!(core.set_one_star_deletion(true).await.is_err());
        assert_eq!(core.one_star_deletion_read(), None, "nobody can say");
        assert_eq!(server.writes.lock().unwrap().len(), 4, "asked for, never sent twice");
    }

    #[tokio::test]
    async fn a_change_that_is_told_while_one_is_saved_is_read_again() {
        let (core, server, _dir) = core().await;
        let rule = &core.sync.one_star;
        server.says(Some(settings(true)));
        core.refresh_one_star_deletion().await.unwrap();
        let session = rule.rule().session;
        let (change, _) = rule.change().unwrap();
        rule.may_have_changed();
        assert!(rule.saved(change, session, false));
        assert_eq!(core.one_star_deletion(), None, "the other change may be newer");
        assert_eq!(core.refresh_one_star_deletion().await.unwrap(), Some(true));

        let (change, _) = rule.change().unwrap();
        rule.may_have_changed();
        let asked = rule.ask();
        rule.answered(asked, "u1", Some(true));
        assert!(rule.saved(change, session, false));
        assert_eq!(core.one_star_deletion(), Some(true), "a newer answer stands");
        assert!(!rule.saved(change, session + 1, false));
    }

    #[tokio::test]
    async fn it_stays_known_while_another_answer_is_being_stored() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        let _storing = core.soulbeet_auth.write().await;
        assert_eq!(core.one_star_deletion(), Some(false));
    }

    #[tokio::test]
    async fn the_start_of_the_app_tells_it_too_and_a_missing_word_is_no_answer() {
        let (core, server, _dir) = core().await;
        let mut start = json!({
            "user_id": "u1", "username": "listener", "is_admin": false, "navidrome": null
        });
        *server.bootstrap.lock().unwrap() = start.clone();
        let boot = core.fetch_bootstrap().await.unwrap().unwrap();
        assert_eq!(boot.auto_delete_enabled, None);
        assert_eq!(core.one_star_deletion(), None);
        start["auto_delete_enabled"] = json!(true);
        *server.bootstrap.lock().unwrap() = start;
        core.fetch_bootstrap().await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(true));
    }

    #[tokio::test]
    async fn a_change_writes_one_setting_and_leaves_a_doubt_when_it_gets_no_answer() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        server.says(Some(settings(true)));
        core.set_one_star_deletion(true).await.unwrap();
        assert_eq!(core.one_star_deletion(), Some(true));
        assert_eq!(
            *server.writes.lock().unwrap(),
            [json!({"update": {"expected_user_id": "u1", "auto_delete_enabled": true}})]
        );

        server.says(None);
        assert!(core.set_one_star_deletion(false).await.is_err());
        assert_eq!(core.one_star_deletion(), None, "it may have been saved");
        server.says(Some(settings(false)));
        core.set_one_star_deletion(false).await.expect("Retry");
        assert_eq!(core.one_star_deletion(), Some(false));
        core.set_one_star_deletion(true).await.expect_err("not what was asked for");
        assert_eq!(core.one_star_deletion(), Some(false));
    }

    #[tokio::test]
    async fn an_answer_from_before_the_change_does_not_undo_it() {
        let (core, server, _dir) = core().await;
        server.says(Some(settings(false)));
        core.refresh_one_star_deletion().await.unwrap();
        let hold = Arc::new(Notify::new());
        *server.hold.lock().unwrap() = Some(hold.clone());
        let late = tokio::spawn({
            let core = core.clone();
            async move { core.refresh_one_star_deletion().await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        server.says(Some(settings(true)));
        core.set_one_star_deletion(true).await.unwrap();
        hold.notify_one();
        assert_eq!(late.await.unwrap().unwrap(), Some(true));
        assert_eq!(core.one_star_deletion(), Some(true));
    }
}
