//! Songs rated one star may be deleted at a rating sync: what the desktop knows about it, the
//! switch, and the five seconds in which one star can be taken back.

use std::future::Future;
use std::sync::Arc;

use client_core::error::CoreError;
use client_core::{RefusedRating, SoulbeetCore, TransferEvent};
use dioxus::prelude::*;
use shared::events::StateDomain;
use tokio::sync::broadcast::error::RecvError;
use ui::{
    OneStarDeletion, PlayerContext, PlayerTrack, RatingEnd, RatingStep, Ratings, Translator,
    UndoHost, UndoWarning,
};

use super::{discard_error, spawn_studio_task, DesktopStudio, OutboxMutation};

/// What became of a press on the switch. It shows what the server said last.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub enum OneStarSave {
    #[default]
    Idle,
    Saving,
    Refused {
        asked: bool,
        reason: String,
    },
}

/// Why the server did not take a change, in the words the website has for the same answer.
fn refusal(t: Translator, problem: &CoreError) -> String {
    match problem {
        CoreError::ServerHttp { status: 401, .. } => t.errors_session_expired().into(),
        CoreError::ServerHttp { status: 500, .. } => t.errors_try_again().into(),
        CoreError::ServerHttp { status, body } if body.is_empty() => t.errors_server_status(status),
        CoreError::ServerHttp { body, .. } => body.clone(),
        _ => discard_error(t, problem),
    }
}

/// The song in the library, or the pick that has none yet.
fn rating_key(track: &PlayerTrack) -> &str {
    if track.id.is_empty() {
        track.discovery_track_id.as_deref().unwrap_or_default()
    } else {
        &track.id
    }
}

fn mutation(track: &PlayerTrack, rating: u8) -> OutboxMutation {
    OutboxMutation::Rate {
        song_id: track.id.clone(),
        rating,
        discovery_track_id: track.discovery_track_id.clone(),
    }
}

/// One star for the file of a song in the library, or `None`. A pick that waits in Discovery is
/// never deleted for its stars.
fn deletion_for(core: &SoulbeetCore, track: &PlayerTrack) -> Option<OneStarDeletion> {
    (!track.is_discovery && !track.id.is_empty())
        .then(|| OneStarDeletion::from(core.one_star_deletion()))
}

/// Whether the server told of a change of the settings, or may have told and was not heard.
pub(super) fn settings_may_have_changed(event: &Result<TransferEvent, RecvError>) -> bool {
    match event {
        Ok(TransferEvent::DomainChanged { domain, .. }) => *domain == StateDomain::Settings,
        Ok(TransferEvent::RevisionsSync { .. }) | Err(RecvError::Lagged(_)) => true,
        _ => false,
    }
}

/// The window closes before the five seconds are over, so the outbox takes the star along.
fn keep_while_closing(core: &SoulbeetCore, star: OutboxMutation) {
    tokio::task::block_in_place(|| {
        let kept = core.enqueue_mutation(star);
        if let Err(err) = tokio::runtime::Handle::current().block_on(kept) {
            tracing::warn!("Failed to keep a rating while closing: {err}");
        }
    });
}

/// The setting as this window shows it, and the ratings that are not in the outbox yet.
#[derive(Clone, Copy)]
pub struct OneStar {
    core: Signal<Option<Arc<SoulbeetCore>>>,
    pub(super) ratings: Ratings,
    /// What a warning goes by.
    known: Signal<OneStarDeletion>,
    /// What the switch shows.
    shown: Signal<OneStarDeletion>,
    save: Signal<OneStarSave>,
    /// The newest question to the server, and whether its answer is still out.
    question: Signal<(u64, bool)>,
}

pub(super) fn use_one_star(core: Signal<Option<Arc<SoulbeetCore>>>, undo: UndoHost) -> OneStar {
    OneStar {
        core,
        ratings: ui::use_ratings(undo),
        known: use_signal(OneStarDeletion::default),
        shown: use_signal(OneStarDeletion::default),
        save: use_signal(OneStarSave::default),
        question: use_signal(|| (0, false)),
    }
}

impl OneStar {
    /// What a warning goes by: off only while a change would be heard of.
    pub fn deletion(self) -> OneStarDeletion {
        *self.known.read()
    }

    /// What the switch shows: the last answer of the server.
    pub fn shown(self) -> OneStarDeletion {
        *self.shown.read()
    }

    pub fn save_state(self) -> OneStarSave {
        self.save.read().clone()
    }

    fn is_current(self, core: &Arc<SoulbeetCore>) -> bool {
        (self.core.peek().as_ref()).is_some_and(|active| Arc::ptr_eq(active, core))
    }

    /// Shows what the core knows now. The core is the only one that decides about off.
    pub fn adopt(mut self) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if *self.save.peek() == OneStarSave::Saving {
            return;
        }
        let asking = self.question.peek().1 && !core.is_offline_only();
        let say = |mut signal: Signal<OneStarDeletion>, on: Option<bool>| {
            let said = match on {
                None if asking => OneStarDeletion::Checking,
                on => on.into(),
            };
            if *signal.peek() != said {
                signal.set(said);
            }
        };
        let read = core.one_star_deletion_read();
        say(self.known, core.one_star_deletion());
        say(self.shown, read);
        let arrived = matches!(*self.save.peek(), OneStarSave::Refused { asked, .. } if read == Some(asked));
        if arrived {
            self.save.set(OneStarSave::Idle);
        }
    }

    /// Asks the server again. The switch keeps its last answer meanwhile. For a warning only on
    /// stays what it was.
    pub fn check(mut self) {
        let Some(core) = self.core.peek().clone() else {
            self.known.set(OneStarDeletion::Unknown);
            self.shown.set(OneStarDeletion::Unknown);
            return;
        };
        if core.is_offline_only() {
            self.adopt();
            return;
        }
        let number = self.question.peek().0 + 1;
        self.question.set((number, true));
        if *self.save.peek() != OneStarSave::Saving {
            if *self.known.peek() != OneStarDeletion::On {
                self.known.set(OneStarDeletion::Checking);
            }
            if *self.shown.peek() == OneStarDeletion::Unknown {
                self.shown.set(OneStarDeletion::Checking);
            }
        }
        spawn_studio_task(self.core, async move {
            if let Err(err) = core.refresh_one_star_deletion().await {
                tracing::debug!("One-star deletion could not be read: {err}");
            }
            if self.is_current(&core) && self.question.peek().0 == number {
                self.question.set((number, false));
                self.adopt();
            }
        });
    }

    /// The listener opens the setting. What failed there the last time is over.
    pub fn open(mut self) {
        if matches!(*self.save.peek(), OneStarSave::Refused { .. }) {
            self.save.set(OneStarSave::Idle);
        }
        self.check();
    }

    /// Saves the switch, also when the page is left meanwhile.
    pub fn save(mut self, t: Translator, on: bool) {
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        if core.is_offline_only() || *self.save.peek() == OneStarSave::Saving {
            return;
        }
        self.save.set(OneStarSave::Saving);
        spawn_studio_task(self.core, async move {
            let saved = core.set_one_star_deletion(on).await;
            if let Err(err) = &saved {
                tracing::warn!("One-star deletion was not saved: {err}");
            }
            if self.is_current(&core) {
                self.save.set(match saved {
                    Err(problem) if core.one_star_deletion_read() == Some(!on) => {
                        OneStarSave::Refused { asked: on, reason: refusal(t, &problem) }
                    }
                    // Where nobody can say, the switch says so.
                    _ => OneStarSave::Idle,
                });
                self.adopt();
            }
        });
    }

    /// Another account has its own setting, and nothing of the last one may be sent for it.
    pub(super) fn forget(mut self) {
        self.ratings.forget_all();
        let number = self.question.peek().0 + 1;
        self.question.set((number, false));
        self.known.set(OneStarDeletion::Checking);
        self.shown.set(OneStarDeletion::Checking);
        self.save.set(OneStarSave::Idle);
    }

    /// Holds one star back for Undo. `send` hands it to the outbox after five seconds.
    fn hold<F: Future<Output = ()> + 'static>(
        self,
        core: Arc<SoulbeetCore>,
        track: &PlayerTrack,
        warning: UndoWarning,
        undone: impl FnOnce(u8) + 'static,
        send: impl FnOnce() -> F + 'static,
    ) {
        let star = mutation(track, 1);
        let leave = move || keep_while_closing(&core, star);
        self.ratings.hold(rating_key(track), warning, undone, send, leave);
    }
}

impl DesktopStudio {
    pub fn rate_track(&mut self, player: PlayerContext, track: PlayerTrack, rating: u8) {
        if self.says_device_is_away(player, &track) {
            return;
        }
        let Some(core) = self.core.peek().clone() else {
            return;
        };
        let rating = rating.min(5);
        let deletion = deletion_for(&core, &track);

        // Pure 1-5 rating everywhere (never promotes or drops discovery tracks!)
        let one_star = self.one_star;
        let step = one_star.ratings.press(rating_key(&track), track.rating, rating, deletion);
        if step == RatingStep::Same {
            return;
        }
        self.show_rating(player, &track, rating);
        match (step, deletion) {
            (RatingStep::Wait, _) => {}
            (RatingStep::Hold, Some(deletion)) => {
                let mut studio = *self;
                let undone = track.clone();
                let warning = deletion.warning(self.settings_translator(), &track.title);
                one_star.hold(
                    core.clone(),
                    &track.clone(),
                    warning,
                    move |before| studio.show_rating(player, &undone, before),
                    move || studio.send_rating(player, core, track),
                );
            }
            _ => spawn_studio_task(self.core, self.send_rating(player, core, track)),
        }
    }

    /// The rating chosen here that the server does not have yet, first of all a star that waits
    /// for Undo.
    pub(super) fn waiting_rating(&self, song_id: &str) -> Option<u8> {
        self.one_star.ratings.shown(song_id)
    }

    pub(super) fn show_waiting_ratings<'a>(&self, tracks: impl Iterator<Item = &'a mut PlayerTrack>) {
        for track in tracks {
            if let Some(rating) = self.waiting_rating(&track.id) {
                track.rating = rating;
            }
        }
    }

    /// Shows the rating that a song kept, unless the listener has chosen another one here since.
    pub(super) fn show_kept_rating(&mut self, player: PlayerContext, song: &RefusedRating) {
        if self.waiting_rating(&song.song_id).is_none() {
            let track = PlayerTrack {
                id: song.song_id.clone(),
                ..PlayerTrack::default()
            };
            self.show_rating(player, &track, song.has);
        }
    }

    /// Shows a rating everywhere in this window. Nothing is stored.
    fn show_rating(&mut self, player: PlayerContext, track: &PlayerTrack, rating: u8) {
        self.change_players(player, |state| {
            state.apply_curation_update(&track.id, None, Some(rating), false);
        });
        {
            let mut inspected = self.inspected_track.write();
            if let Some(t) = inspected.as_mut() {
                let matches = (!track.id.is_empty() && t.id == track.id)
                    || (track.discovery_track_id.is_some()
                        && t.discovery_track_id == track.discovery_track_id);
                if matches {
                    t.rating = rating;
                }
            }
        }
        self.push_mini_snapshot(player);
    }

    /// Hands the rating to the outbox, which keeps it until the server has it.
    async fn send_rating(
        mut self,
        player: PlayerContext,
        core: Arc<SoulbeetCore>,
        track: PlayerTrack,
    ) {
        let key = rating_key(&track).to_string();
        let ratings = self.one_star.ratings;
        while self.is_current_core(&core) {
            let Some(rating) = ratings.send(&key) else {
                return;
            };
            let kept = match ratings.replaced(&key) {
                Some(saw) if rating == 1 => core.enqueue_rating(mutation(&track, rating), saw).await,
                _ => core.enqueue_mutation(mutation(&track, rating)).await,
            };
            if !self.is_current_core(&core) {
                return;
            }
            let end = match &kept {
                Ok(_) => ratings.answered(&key, rating, rating),
                Err(_) => ratings.refused(&key, rating),
            };
            match (kept, end) {
                (Err(err), RatingEnd::Back(before)) => {
                    tracing::warn!("A rating was not kept: {err}");
                    self.show_rating(player, &track, before);
                    let t = self.settings_translator();
                    let reason = t.errors_try_again();
                    self.notices.show(t.player_rating_failed(&track.title, reason));
                }
                (Ok(_), _) => self.finish_curation(&core).await,
                (Err(_), _) => {}
            }
            if end != RatingEnd::Again {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use client_core::models::{CachePolicy, ClientConfig, DevicePlatform, SoulbeetAuth};
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Mutex;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    #[derive(Clone, Copy, PartialEq)]
    enum Mood {
        Fine,
        /// Takes a change, but its answer gets lost.
        LosesAnswers,
        TakesNothing,
        Silent,
    }

    /// A server that knows this one setting. It has no socket for updates.
    struct Server {
        on: Mutex<bool>,
        mood: Mutex<Mood>,
    }

    impl Server {
        async fn answer(&self, mut socket: TcpStream) {
            let mut asked = vec![0; 8192];
            let read = socket.read(&mut asked).await.unwrap_or(0);
            let asked = String::from_utf8_lossy(&asked[..read]).into_owned();
            let mood = *self.mood.lock().unwrap();
            if mood == Mood::Silent {
                return;
            }
            let mut status = "200 OK";
            if asked.starts_with("POST /api/settings") {
                match mood {
                    Mood::TakesNothing => status = "503 Service Unavailable",
                    _ => *self.on.lock().unwrap() = asked.contains("\"auto_delete_enabled\":true"),
                }
                if mood == Mood::LosesAnswers {
                    return;
                }
            }
            let body = format!(
                r#"{{"user_id":"u1","auto_delete_enabled":{}}}"#,
                self.on.lock().unwrap()
            );
            let reply = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(reply.as_bytes()).await;
        }
    }

    async fn server(on: bool) -> (Arc<Server>, String) {
        let server = Arc::new(Server {
            on: Mutex::new(on),
            mood: Mutex::new(Mood::Fine),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let answering = server.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                answering.answer(socket).await;
            }
        });
        (server, base)
    }

    async fn core(dir: &tempfile::TempDir, base: Option<String>) -> Arc<SoulbeetCore> {
        let config = ClientConfig {
            db_path: dir.path().join("client.db"),
            cache_dir: dir.path().join("audio"),
            cover_art_dir: dir.path().join("covers"),
            soulbeet_auth: (base.is_some()).then(|| SoulbeetAuth::SessionCookie("one".into())),
            soulbeet_base_url: base,
            navidrome: None,
            device_id: "desktop-1".into(),
            device_name: "Desktop".into(),
            platform: DevicePlatform::Desktop,
            offline_only: false,
            cache_policy: CachePolicy::default(),
        };
        Arc::new(SoulbeetCore::init(config).await.unwrap())
    }

    #[derive(Clone)]
    struct Parts {
        core: Arc<SoulbeetCore>,
        made: Rc<Cell<Option<(OneStar, UndoHost)>>>,
    }

    struct Window {
        dom: VirtualDom,
        one_star: OneStar,
        undo: UndoHost,
    }

    impl Window {
        fn open(core: Arc<SoulbeetCore>) -> Self {
            let parts = Parts { core, made: Rc::default() };
            let mut dom = VirtualDom::new(|| {
                let parts = use_context::<Parts>();
                let core = use_signal(|| Some(parts.core));
                let undo = ui::use_undo_host();
                parts.made.set(Some((use_one_star(core, undo), undo)));
                rsx! {}
            })
            .with_root_context(parts.clone());
            dom.rebuild_in_place();
            let (one_star, undo) = parts.made.get().unwrap();
            Self { dom, one_star, undo }
        }

        fn run<T>(&self, action: impl FnOnce(OneStar) -> T) -> T {
            self.dom.in_scope(ScopeId::ROOT, || action(self.one_star))
        }

        async fn until(&mut self, what: &str, done: impl Fn(OneStar) -> bool) {
            let waiting = async {
                while !self.run(&done) {
                    // Nothing is drawn from the setting here, so its change is no work.
                    let work = self.dom.wait_for_work();
                    let _ = tokio::time::timeout(Duration::from_millis(10), work).await;
                    self.dom.render_immediate(&mut dioxus::core::NoOpMutations);
                }
            };
            tokio::time::timeout(Duration::from_secs(10), waiting).await.expect(what);
        }

        /// Gives a song one star that waits for Undo.
        fn hold_a_star(&self, core: &Arc<SoulbeetCore>) {
            let track = song();
            self.run(|one_star| {
                let deletion = deletion_for(core, &track);
                let step = one_star.ratings.press("s1", 4, 1, deletion);
                assert_eq!(step, RatingStep::Hold);
                let warning = deletion.unwrap().warning(Default::default(), "Song");
                one_star.hold(core.clone(), &track, warning, |_| {}, || async {});
            });
        }
    }

    fn song() -> PlayerTrack {
        PlayerTrack {
            id: "s1".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn one_star_is_held_back_while_a_change_of_the_setting_could_be_missed() {
        let dir = tempfile::tempdir().unwrap();
        let (_server, base) = server(false).await;
        let core = core(&dir, Some(base)).await;
        core.refresh_one_star_deletion().await.unwrap();
        let deletion = deletion_for(&core, &song());
        assert_eq!(deletion, Some(OneStarDeletion::Unknown), "off, but nobody would tell");
        assert!(deletion.unwrap().may_delete());
        let pick = PlayerTrack { is_discovery: true, ..song() };
        assert_eq!(deletion_for(&core, &pick), None);
    }

    #[test]
    fn a_change_that_was_told_or_missed_is_asked_for() {
        use shared::events::DomainRevisions;
        let told = |domain| {
            Ok(TransferEvent::DomainChanged {
                domain,
                rev: 1,
                curation_patch: None,
                resource_id: None,
            })
        };
        assert!(settings_may_have_changed(&told(StateDomain::Settings)));
        assert!(!settings_may_have_changed(&told(StateDomain::Playlists)));
        assert!(settings_may_have_changed(&Ok(TransferEvent::RevisionsSync {
            server_epoch: "one".into(),
            revisions: DomainRevisions::default(),
        })));
        assert!(settings_may_have_changed(&Err(RecvError::Lagged(3))));
        assert!(!settings_may_have_changed(&Err(RecvError::Closed)));
    }

    #[tokio::test]
    async fn the_switch_follows_what_the_server_says_when_it_is_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let (server, base) = server(true).await;
        let mut window = Window::open(core(&dir, Some(base)).await);
        window.run(OneStar::check);
        window.until("on", |one_star| one_star.shown() == OneStarDeletion::On).await;

        *server.on.lock().unwrap() = false;
        window.run(OneStar::check);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::On, "until it answers");
        window.until("off", |one_star| one_star.shown() == OneStarDeletion::Off).await;
        assert_eq!(
            window.run(OneStar::deletion),
            OneStarDeletion::Unknown,
            "a warning needs the socket for updates"
        );
        window.run(OneStar::check);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::Off, "while it is read again");

        *server.mood.lock().unwrap() = Mood::Silent;
        window.run(OneStar::check);
        window.until("not known", |one| one.shown() == OneStarDeletion::Unknown).await;
        *server.mood.lock().unwrap() = Mood::Fine;
        window.run(OneStar::check);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::Checking, "Retry");
        window.until("off again", |one| one.shown() == OneStarDeletion::Off).await;
    }

    #[tokio::test]
    async fn only_a_change_that_the_server_does_not_have_was_refused() {
        let dir = tempfile::tempdir().unwrap();
        let (server, base) = server(false).await;
        let core = core(&dir, Some(base)).await;
        core.refresh_one_star_deletion().await.unwrap();
        let mut window = Window::open(core);

        *server.mood.lock().unwrap() = Mood::LosesAnswers;
        let t = Translator::default();
        window.run(|one_star| one_star.save(t, true));
        assert_eq!(window.run(OneStar::save_state), OneStarSave::Saving);
        window.until("an answer", |one| one.save_state() != OneStarSave::Saving).await;
        assert_eq!(window.run(OneStar::save_state), OneStarSave::Idle);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::On);

        *server.mood.lock().unwrap() = Mood::TakesNothing;
        window.run(|one_star| one_star.save(t, false));
        window.until("an answer", |one| one.save_state() != OneStarSave::Saving).await;
        let refused = OneStarSave::Refused {
            asked: false,
            reason: "Server error (503). Try again.".into(),
        };
        assert_eq!(window.run(OneStar::save_state), refused);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::On);
        window.run(OneStar::open);
        assert_eq!(window.run(OneStar::save_state), OneStarSave::Idle, "opened again");
    }

    #[test]
    fn a_refusal_has_the_words_of_the_website() {
        let t = Translator::default();
        let http = |status, body: &str| CoreError::ServerHttp { status, body: body.into() };
        for (problem, said) in [
            (http(401, ""), t.errors_session_expired().to_string()),
            (http(500, ""), t.errors_try_again().to_string()),
            (http(409, "Busy"), "Busy".into()),
            (http(502, ""), t.errors_server_status(502)),
            (CoreError::Offline("no route".into()), t.errors_server_unreachable().into()),
            (CoreError::InvalidInput("raw".into()), t.errors_try_again().into()),
        ] {
            assert_eq!(refusal(t, &problem), said, "{problem}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_star_that_waits_is_kept_once_when_the_window_closes() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(&dir, None).await;
        let window = Window::open(core.clone());
        window.hold_a_star(&core);
        assert!(core.pending_outbox().await.unwrap().is_empty());
        window.run(|_| window.undo.leave()).await;
        window.run(|_| window.undo.leave()).await;
        assert_eq!(core.pending_outbox().await.unwrap().len(), 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn nothing_of_the_last_account_is_kept_or_sent() {
        let dir = tempfile::tempdir().unwrap();
        let core = core(&dir, None).await;
        let window = Window::open(core.clone());
        window.hold_a_star(&core);
        window.run(OneStar::forget);
        window.run(|_| window.undo.leave()).await;
        assert!(core.pending_outbox().await.unwrap().is_empty());
        assert_eq!(window.run(OneStar::deletion), OneStarDeletion::Checking);
        assert_eq!(window.run(OneStar::shown), OneStarDeletion::Checking);
    }
}
