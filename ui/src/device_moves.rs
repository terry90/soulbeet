//! The move of the music to or from another device that this app asked for, and the moves that
//! arrive here.

use std::future::Future;

use dioxus::prelude::*;
use shared::client::{ConnectClientMessage, ConnectDevice, PlaybackSnapshot};
use shared::device_move::{
    meet, new_move_id, on_device_tap, own_as_listed, song_of, DeviceMove, DeviceTap, KnownDevice,
    Moment, MoveAnswer, MoveArrivals, MoveEnd, MovePhase, MoveReceipt, MusicThere,
};

use crate::player_context::{music_choices, peek_music_choices};
use crate::{monotonic_ms, sleep_ms, PlaybackStatus, PlayerContext};

#[derive(Debug, Clone, PartialEq)]
struct Asked {
    music: DeviceMove,
    /// `music_choices` when it was asked. Any choice since then counts more than a late answer.
    choice: u64,
}

/// A device that was tapped and has music of its own. Nothing moves before the listener says which
/// music should play there.
#[derive(Debug, Clone, PartialEq)]
pub struct MoveQuestion {
    /// Its name stays readable when the device leaves meanwhile.
    pub device: MoveEnd,
    pub held: PlaybackSnapshot,
}

#[derive(Debug, Clone, PartialEq)]
struct OpenQuestion {
    question: MoveQuestion,
    /// `music_choices` when it was opened. It is about the music of that moment.
    choice: u64,
}

/// The song that gives way when the listener agrees to a move. Empty for a queue without one.
pub fn gives_way(held: &PlaybackSnapshot) -> String {
    song_of(held).unwrap_or_default().to_string()
}

/// What a press about the devices asks for.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceAct {
    /// The music goes to this device, which can be the one of the listener. `replaces` is what the
    /// listener agreed to lose there.
    MoveTo { device_id: String, replaces: Option<String> },
    /// The controls go to a device or come back. Nothing moves.
    Control(Option<String>),
    /// Asks a device that did not answer once more.
    Again,
    /// The music goes on where it was before the move.
    Stay,
}

impl DeviceAct {
    /// A tap on a device, before anything is known about its music.
    pub fn move_to(device_id: impl Into<String>) -> Self {
        Self::MoveTo { device_id: device_id.into(), replaces: None }
    }
}

/// At most one move is open. The listener decides about it, never a timer.
#[derive(Clone, Copy, PartialEq)]
pub struct DeviceMoves {
    asked: Signal<Option<Asked>>,
    question: Signal<Option<OpenQuestion>>,
    arrivals: Signal<MoveArrivals>,
    /// The devices this app met, in that order.
    known: Signal<Vec<KnownDevice>>,
}

/// For a component that lives as long as the player.
pub fn use_device_moves() -> DeviceMoves {
    use_hook(DeviceMoves::new)
}

impl DeviceMoves {
    fn new() -> Self {
        Self {
            asked: Signal::new(None),
            question: Signal::new(None),
            arrivals: Signal::new(MoveArrivals::default()),
            known: Signal::new(Vec::new()),
        }
    }

    /// The devices in the order in which this app met them.
    pub fn known(&self) -> Vec<KnownDevice> {
        self.known.try_peek().map(|known| known.clone()).unwrap_or_default()
    }

    fn meets(&self, devices: &[ConnectDevice], here: &str) {
        let before = self.known();
        let mut met = before.clone();
        meet(&mut met, devices, here);
        let mut known = self.known;
        if met != before {
            if let Ok(mut known) = known.try_write() {
                *known = met;
            }
        }
    }

    /// The question that is open, for the screen.
    pub fn question(&self) -> Option<MoveQuestion> {
        let choice = music_choices();
        let open = self.question.read();
        open.as_ref().filter(|open| open.choice == choice).map(|open| open.question.clone())
    }

    /// The name of the device that the listener is asked about.
    fn asked_about(&self, device_id: &str) -> Option<MoveEnd> {
        let open = self.question.try_peek().ok()?;
        let device = &open.as_ref()?.question.device;
        (device.device_id == device_id).then(|| device.clone())
    }

    /// `None` closes it without an answer.
    pub fn ask_which(&self, question: Option<MoveQuestion>) {
        let choice = peek_music_choices();
        let question = question.map(|question| OpenQuestion { question, choice });
        let mut slot = self.question;
        if slot.try_peek().is_ok_and(|open| *open != question) {
            slot.set(question);
        }
    }

    /// The open move, for the screen. Nothing once the listener has chosen something else.
    pub fn open(&self) -> Option<DeviceMove> {
        let choice = music_choices();
        self.asked.read().as_ref().filter(|asked| asked.choice == choice).map(|asked| asked.music.clone())
    }

    /// The open move, for a handler or a task.
    pub fn peek(&self) -> Option<DeviceMove> {
        let choice = peek_music_choices();
        let asked = self.asked.try_peek().ok()?;
        asked.as_ref().filter(|asked| asked.choice == choice).map(|asked| asked.music.clone())
    }

    /// The music is on its way. Another tap changes nothing until that is settled.
    pub fn is_moving(&self) -> bool {
        self.peek().is_some_and(|music| music.is_moving())
    }

    /// Asked after the music has paused here. Turns to `Unanswered` by itself.
    pub fn ask(&self, music: DeviceMove) {
        let id = music.id.clone();
        self.ask_which(None);
        self.set(Some(Asked { music, choice: peek_music_choices() }));
        let moves = *self;
        self.keep_running(async move {
            if let Some(left) = moves.waits_for(&id) {
                // Timers may be a little early.
                sleep_ms(left as u32 + 20).await;
                moves.waits_for(&id);
            }
        });
    }

    /// The sheet that was tapped may close meanwhile.
    pub fn keep_running(&self, task: impl Future<Output = ()> + 'static) {
        dioxus::core::Runtime::current().in_scope(self.asked.origin_scope(), || spawn(task));
    }

    /// How long `id` still waits. Gives up on it when that is over.
    fn waits_for(&self, id: &str) -> Option<u64> {
        let music = self.peek().filter(|music| music.id == id && music.is_moving())?;
        let left = music.answer_due_in(monotonic_ms());
        if left == 0 {
            self.unanswered(id);
            return None;
        }
        Some(left)
    }

    /// The message did not leave, the other device is gone or its time is over.
    pub fn unanswered(&self, id: &str) {
        let mut slot = self.asked;
        let Ok(mut slot) = slot.try_write() else {
            return;
        };
        if let Some(asked) = slot.as_mut().filter(|asked| asked.music.id == id) {
            asked.music.phase = MovePhase::Unanswered;
        }
    }

    pub fn forget(&self) {
        self.ask_which(None);
        if self.asked.try_peek().is_ok_and(|asked| asked.is_some()) {
            self.set(None);
        }
    }

    /// Another account uses this app from now on.
    pub fn reset(&self) {
        self.forget();
        let mut arrivals = self.arrivals;
        if let Ok(mut arrivals) = arrivals.try_write() {
            *arrivals = MoveArrivals::default();
        }
        let mut known = self.known;
        if let Ok(mut known) = known.try_write() {
            known.clear();
        };
    }

    fn set(&self, asked: Option<Asked>) {
        let mut slot = self.asked;
        if let Ok(mut slot) = slot.try_write() {
            *slot = asked;
        };
    }

    /// A device tells what it plays. The move that is confirmed by this.
    pub fn heard(&self, device_id: &str, said: &PlaybackSnapshot) -> Option<DeviceMove> {
        self.learns(|music| music.heard(device_id, said))
    }

    /// The server tells who is there. The move that is confirmed by a receipt in it. A device that
    /// is gone will not answer any more.
    pub fn listed(&self, devices: &[ConnectDevice], here: &str) -> Option<DeviceMove> {
        self.meets(devices, here);
        let confirmed = self.learns(|music| music.listed(devices));
        if confirmed.is_none() {
            // The timer stands still while a computer sleeps.
            if let Some(music) = self.peek() {
                self.waits_for(&music.id);
            }
        }
        confirmed
    }

    fn learns(&self, answer: impl FnOnce(&mut DeviceMove) -> MoveAnswer) -> Option<DeviceMove> {
        let before = self.peek()?;
        let mut music = before.clone();
        let answer = answer(&mut music);
        if music != before {
            let mut slot = self.asked;
            if let Some(asked) = slot.try_write().ok()?.as_mut() {
                asked.music = music.clone();
            };
        }
        match answer {
            MoveAnswer::Confirmed => Some(music),
            MoveAnswer::Gone => {
                self.unanswered(&music.id);
                None
            }
            MoveAnswer::Overtaken => {
                self.forget();
                None
            }
            MoveAnswer::Open => None,
        }
    }

    /// Ends a confirmed move after it was shown long enough to be read. `false` when the listener
    /// has chosen something else by then.
    pub async fn finish(self, id: String) -> bool {
        let same = |moves: &Self| moves.peek().filter(|music| music.id == id);
        let Some(music) = same(&self) else {
            return false;
        };
        let left = music.shown_for(monotonic_ms());
        if left > 0 {
            sleep_ms(left as u32).await;
        }
        let open = same(&self).is_some();
        if open {
            self.forget();
        }
        open
    }

    /// Music arrives here, and that is newer than anything this app asked for. `false` when it is
    /// the same move once more.
    pub fn arrives(&self, move_id: Option<&str>, sent: &PlaybackSnapshot) -> bool {
        let asked_here = self.peek().is_some_and(|music| music.to.is_none());
        let mut slot = self.arrivals;
        let taken = slot.try_write().is_ok_and(|mut arrivals| {
            let taken = arrivals.take(move_id, sent, now());
            if taken && asked_here {
                arrivals.asked_here();
            }
            taken
        });
        if taken {
            self.forget();
        }
        taken
    }

    /// The music that this app has just taken is what the listener asked for here.
    fn asked_here(&self) {
        let mut arrivals = self.arrivals;
        if let Ok(mut arrivals) = arrivals.try_write() {
            arrivals.asked_here();
        };
    }

    /// Music that was sent here must not start by itself, see [`MoveArrivals::lost`]. For a song
    /// that is found only now.
    pub fn holds(&self) -> bool {
        self.arrivals.try_peek().is_ok_and(|arrivals| arrivals.holds())
    }

    /// The song was sent here, may start by itself and has not been heard yet.
    pub fn waits_for_sound(&self, song_id: Option<&str>) -> bool {
        let answer = self.answer(song_id, &PlaybackStatus::Loading);
        !self.holds() && answer.is_some_and(|answer| !answer.settled)
    }

    fn lost(&self, song_id: Option<&str>, status: &PlaybackStatus) -> bool {
        let mut arrivals = self.arrivals;
        let (playing, starts) = (status.is_playing(), status.is_active());
        arrivals.try_write().is_ok_and(|mut held| held.lost(song_id, playing, starts && !playing))
    }

    fn back(&self, song_id: Option<&str>, here: &str, devices: &[ConnectDevice]) -> bool {
        let mut arrivals = self.arrivals;
        arrivals.try_write().is_ok_and(|mut held| held.back(song_id, here, devices, now()))
    }

    /// What this app says about the music that was sent to it, for every state it publishes.
    pub fn answer(&self, song_id: Option<&str>, status: &PlaybackStatus) -> Option<MoveReceipt> {
        let mut arrivals = self.arrivals;
        let mut now = arrivals.try_peek().ok()?.clone();
        let (playing, held) = (status.is_playing(), matches!(status, PlaybackStatus::Paused));
        let settled = now.now(song_id, playing, held);
        let receipt = now.receipt(playing);
        if settled {
            if let Ok(mut arrivals) = arrivals.try_write() {
                *arrivals = now;
            }
        }
        receipt
    }

    /// Changes when something arrives, so that the state goes out even if nothing else changed.
    pub fn arrival_count(&self) -> u64 {
        self.arrivals.read().count()
    }
}

fn now() -> Moment {
    Moment { running_ms: monotonic_ms(), wall_ms: chrono::Utc::now().timestamp_millis() }
}

/// What a client does for a move. Everything else is the same on the website and in the desktop
/// app, and written in `MoveMusic`.
pub trait MoveHost: Clone + 'static {
    fn moves(&self) -> DeviceMoves;
    fn player(&self) -> PlayerContext;
    /// The id of this device.
    fn here(&self) -> String;
    fn devices(&self) -> Vec<ConnectDevice>;
    fn controlled(&self) -> Option<String>;
    fn is_connected(&self) -> bool;
    /// What this client shows, from here or from the device it controls.
    fn music_now(&self) -> PlaybackSnapshot;
    /// What this client holds itself, also while it shows another device.
    fn own_music(&self) -> PlaybackSnapshot;
    /// Silence. The song, its place and the queue stay, and what was heard so far is counted.
    fn pause_here(&self);
    /// Calls `unanswered` for the move `id` if the message does not leave.
    fn send(&self, id: String, message: ConnectClientMessage);
    fn control(&self, device_id: &str);
    /// The controls come back to the music of this client. Nothing moves.
    fn let_go(&self);
    /// Play for a device that this client does not control.
    fn play_there(&self, device: &MoveEnd);
    /// Neither the device that is controlled nor the one that plays takes the controls of this
    /// client by itself again.
    fn keep_out(&self);
    /// Control ends, and the music plays or waits here, by the road of music that another device
    /// sent.
    fn take_music(&self, from_device_id: String, music: PlaybackSnapshot);
    fn says_not_reached(&self, device: &str);
}

/// The listener moves the music. This client says that it plays somewhere else only after that
/// device has answered.
pub trait MoveMusic: MoveHost {
    fn does(&self, act: DeviceAct) {
        match act {
            DeviceAct::MoveTo { device_id, replaces } => self.move_to(&device_id, replaces.as_deref()),
            DeviceAct::Control(Some(id)) if id != self.here() => self.control(&id),
            DeviceAct::Control(_) => {
                self.moves().ask_which(None);
                self.let_go();
            }
            DeviceAct::Again => self.move_again(),
            DeviceAct::Stay => self.stay(),
        }
    }

    /// `replaces` is what the listener agreed to lose there, see `gives_way`. Anything else that is
    /// there by now opens the question.
    fn move_to(&self, target_id: &str, replaces: Option<&str>) {
        let controlled = self.controlled();
        if target_id == self.here() {
            return self.bring_here(replaces);
        }
        if self.moves().is_moving() || controlled.as_deref() == Some(target_id) {
            return;
        }
        let shown = self.music_now();
        let devices = self.devices();
        let to = end_of(&devices, target_id);
        match on_device_tap(target_id, &devices, song_of(&shown)) {
            DeviceTap::Control => return self.control(target_id),
            DeviceTap::Ask if self.is_connected() => {
                let there = devices.iter().find(|device| device.device_id == target_id);
                let held = there.and_then(|device| device.snapshot.as_ref());
                if let Some((held, device)) = held.zip(to.clone()) {
                    if self.asks_first(device, held, replaces) {
                        return;
                    }
                }
            }
            DeviceTap::Move if self.is_connected() => {}
            _ => {
                let known = to.or_else(|| self.moves().asked_about(target_id));
                self.moves().ask_which(None);
                return self.says_not_reached(known.as_ref().map_or("", |end| end.name.as_str()));
            }
        }
        let from = controlled.map(|id| self.controlled_end(id));
        // Music that waits for a device that did not answer still plays for the listener, and so
        // does a song that is still loading here.
        let is_playing = match self.moves().peek() {
            Some(open) => open.playing,
            None if self.controlled().is_some() => shown.is_playing,
            None => self.player().state_signal().peek().status.is_active(),
        };
        self.pause_unless_controlling();
        // Paused by now, but it goes there as it was.
        let sent = PlaybackSnapshot { is_playing, ..self.music_now() };
        let music = DeviceMove::new(self.new_id(), from, to, &sent, monotonic_ms());
        self.send_move(music, sent);
    }

    /// The listener asks once more after a move that nobody answered.
    fn move_again(&self) {
        let Some(open) = self.moves().peek().filter(|music| !music.is_moving()) else {
            return;
        };
        let Some(to) = open.to.clone() else {
            // The listener has agreed already, and the other device may have paused by now.
            let own = gives_way(&self.own_music());
            return self.bring(Some(&own), Some(open.playing));
        };
        if !self.is_connected() || end_of(&self.devices(), &to.device_id).is_none() {
            return self.says_not_reached(&to.name);
        }
        self.pause_unless_controlling();
        let sent = PlaybackSnapshot { is_playing: open.playing, ..self.music_now() };
        self.send_move(open.again(self.new_id(), monotonic_ms()), sent);
    }

    /// The listener does not wait any longer: the music goes on where it was.
    fn stay(&self) {
        let Some(open) = self.moves().peek() else {
            return;
        };
        self.moves().forget();
        match open.from {
            Some(from) if self.controlled().as_deref() != Some(from.device_id.as_str()) => {
                self.play_there(&from);
            }
            _ if self.player().state_signal().peek().status.is_active() => {}
            _ => self.player().toggle_play_pause(),
        }
    }

    /// Opens the question if the listener has not agreed to lose what is there now.
    fn asks_first(&self, device: MoveEnd, held: &PlaybackSnapshot, replaces: Option<&str>) -> bool {
        let agreed = replaces == Some(gives_way(held).as_str());
        if !agreed {
            self.moves().ask_which(Some(MoveQuestion { device, held: held.clone() }));
        }
        !agreed
    }

    /// Brings the music of the controlled device here, or of the one that plays. This client shows
    /// that device until its music arrives.
    fn bring_here(&self, replaces: Option<&str>) {
        self.bring(replaces, None);
    }

    /// `played` is what the listener heard when this was asked for the first time.
    fn bring(&self, replaces: Option<&str>, played: Option<bool>) {
        if self.moves().is_moving() {
            return;
        }
        let here = self.here();
        let devices = self.devices();
        let playing = devices.iter().find(|device| device.is_active && device.device_id != here);
        let active = playing.map(|device| device.device_id.clone());
        let (from, music) = match (self.controlled(), playing) {
            (Some(device_id), _) => (self.controlled_end(device_id), self.music_now()),
            (None, Some(ConnectDevice { device_id, name, snapshot: Some(snapshot), .. })) => {
                (MoveEnd { device_id: device_id.clone(), name: name.clone() }, snapshot.clone())
            }
            _ => return,
        };
        if song_of(&music).is_none() {
            return self.let_go();
        }
        let music = PlaybackSnapshot { is_playing: played.unwrap_or(music.is_playing), ..music };
        let own = own_as_listed(self.own_music(), &here, &devices);
        if matches!(MusicThere::in_state(&own, song_of(&music)), MusicThere::Own { .. }) {
            let name = end_of(&devices, &here).map(|end| end.name).unwrap_or_default();
            if self.asks_first(MoveEnd { device_id: here.clone(), name }, &own, replaces) {
                return;
            }
        }
        if active.as_deref() != Some(from.device_id.as_str()) {
            // `ClaimActive` would bring the music of the active device, not the one that is shown.
            self.take_music(from.device_id, music);
            return self.moves().asked_here();
        }
        self.keep_out();
        let id = self.new_id();
        self.player().music_chosen();
        self.moves().ask(DeviceMove::new(id.clone(), Some(from), None, &music, monotonic_ms()));
        self.send(id, ConnectClientMessage::ClaimActive);
    }

    /// A device tells what it plays. True while a move is open, so that nothing else follows a
    /// device meanwhile.
    fn heard(&self, device_id: &str, said: &PlaybackSnapshot) -> bool {
        self.confirm(self.moves().heard(device_id, said));
        self.moves().peek().is_some()
    }

    /// The server tells who is there. An empty list only means that the connection is new.
    fn listed(&self, devices: &[ConnectDevice]) -> bool {
        if !devices.is_empty() {
            self.confirm(self.moves().listed(devices, &self.here()));
            let (song, status) = self.loaded_here();
            if self.moves().back(song.as_deref(), &self.here(), devices) && !status.is_active() {
                self.player().toggle_play_pause();
                // Only the real start is an answer to the device that waits.
                let mut state = self.player().state_signal();
                if state.peek().status.is_playing() {
                    state.write().status = PlaybackStatus::Loading;
                }
            }
        }
        self.moves().peek().is_some()
    }

    /// The connection to the other devices is lost. A song that was sent here and has not started
    /// yet waits until somebody says that it is still wanted.
    fn loses_the_others(&self) {
        let (song, status) = self.loaded_here();
        if self.moves().lost(song.as_deref(), &status) {
            self.player().toggle_play_pause();
        }
    }

    /// The song in the player of this device, and nothing while that shows another device.
    fn loaded_here(&self) -> (Option<String>, PlaybackStatus) {
        if self.controlled().is_some() {
            return (None, PlaybackStatus::Paused);
        }
        let player = self.player().state_signal();
        let player = player.peek();
        (player.current_track.as_ref().map(|song| song.id.clone()), player.status.clone())
    }

    fn confirm(&self, confirmed: Option<DeviceMove>) {
        let Some((id, to)) = confirmed.and_then(|music| Some((music.id, music.to?))) else {
            return;
        };
        let host = self.clone();
        self.moves().keep_running(async move {
            if host.moves().finish(id).await {
                host.control(&to.device_id);
            }
        });
    }

    fn send_move(&self, music: DeviceMove, snapshot: PlaybackSnapshot) {
        let Some(to) = music.to.clone() else {
            return;
        };
        let id = music.id.clone();
        // Songs that are still looked up for an earlier press must not start here any more.
        self.player().music_chosen();
        self.moves().ask(music);
        let message = ConnectClientMessage::TransferTo {
            target_device_id: to.device_id,
            snapshot: PlaybackSnapshot { receipt: None, ..snapshot },
            move_id: Some(id.clone()),
        };
        self.send(id, message);
    }

    /// A controlled device can be away, its name and its music are still on the screen.
    fn controlled_end(&self, device_id: String) -> MoveEnd {
        let name = self.player().state_signal().peek().remote_device_name.clone();
        MoveEnd { device_id, name: name.unwrap_or_default() }
    }

    /// While another device is controlled, the server pauses that one.
    fn pause_unless_controlling(&self) {
        if self.controlled().is_none() {
            self.pause_here();
        }
    }

    fn new_id(&self) -> String {
        new_move_id(&self.here(), chrono::Utc::now().timestamp_millis())
    }
}

impl<H: MoveHost> MoveMusic for H {}

fn end_of(devices: &[ConnectDevice], id: &str) -> Option<MoveEnd> {
    let device = devices.iter().find(|device| device.device_id == id)?;
    Some(MoveEnd { device_id: id.to_string(), name: device.name.clone() })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use shared::client::DevicePlatform;
    use shared::device_move::{MOVE_ANSWER_MS, MOVE_SHOWN_MS};

    use super::*;

    fn plays(song: &str) -> PlaybackSnapshot {
        serde_json::from_value(serde_json::json!({
            "song_id": song, "is_playing": true, "position_ms": 104_000, "duration_ms": 252_000,
            "queue_song_ids": [song], "queue_index": 0, "volume": 0.5, "updated_at_unix": 1
        }))
        .unwrap()
    }

    fn settled(id: &str) -> PlaybackSnapshot {
        let receipt = Some(MoveReceipt { move_id: id.into(), settled: true });
        PlaybackSnapshot { receipt, ..plays("s1") }
    }

    fn device(id: &str, snapshot: Option<PlaybackSnapshot>) -> ConnectDevice {
        ConnectDevice {
            device_id: id.into(),
            name: id.into(),
            platform: DevicePlatform::Web,
            is_active: true,
            last_seen_unix: 0,
            snapshot,
        }
    }

    fn to_kitchen(id: &str) -> DeviceMove {
        let kitchen = MoveEnd { device_id: "kitchen".into(), name: "Kitchen".into() };
        DeviceMove::new(id.into(), None, Some(kitchen), &plays("s1"), monotonic_ms())
    }

    /// Runs inside a component, where signals and tasks live.
    fn app() -> (VirtualDom, DeviceMoves, PlayerContext) {
        thread_local! {
            static OUT: std::cell::RefCell<Option<(DeviceMoves, PlayerContext)>> = const { std::cell::RefCell::new(None) };
        }
        fn root() -> Element {
            let moves = use_device_moves();
            let dispatcher = use_callback(|_| {});
            let player = PlayerContext::new(
                use_signal(Default::default),
                use_signal(|| 0.0),
                use_signal(|| 0.0),
                use_memo(|| false),
                dispatcher,
            );
            use_hook(|| OUT.with_borrow_mut(|out| *out = Some((moves, player))));
            rsx! {}
        }
        let mut dom = VirtualDom::new(root);
        dom.rebuild_in_place();
        let (moves, player) = OUT.with_borrow_mut(Option::take).unwrap();
        (dom, moves, player)
    }

    async fn pass(dom: &mut VirtualDom, ms: u64) {
        let wait = tokio::time::sleep(std::time::Duration::from_millis(ms));
        tokio::pin!(wait);
        loop {
            tokio::select! {
                _ = &mut wait => break,
                _ = dom.wait_for_work() => dom.render_immediate(&mut dioxus::core::NoOpMutations),
            }
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_move_without_an_answer_waits_for_the_listener_and_a_late_answer_still_counts() {
        let (mut dom, moves, _) = app();
        dom.in_scope(ScopeId::ROOT, || moves.ask(to_kitchen("m1")));
        pass(&mut dom, MOVE_ANSWER_MS - 100).await;
        assert!(dom.in_scope(ScopeId::ROOT, || moves.is_moving()));
        pass(&mut dom, 200).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert!(!moves.is_moving(), "its time is over");
            assert_eq!(moves.peek().unwrap().phase, MovePhase::Unanswered);
        });
        pass(&mut dom, 10 * MOVE_ANSWER_MS).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert_eq!(moves.open().unwrap().phase, MovePhase::Unanswered, "nothing starts again");
            assert!(moves.heard("kitchen", &plays("s2")).is_none());
            assert_eq!(moves.heard("kitchen", &settled("m1")).unwrap().id, "m1");
        });
    }

    #[tokio::test(start_paused = true)]
    async fn whatever_the_listener_chooses_counts_more_than_a_late_answer() {
        let (mut dom, moves, player) = app();
        dom.in_scope(ScopeId::ROOT, || {
            moves.ask(to_kitchen("m1"));
            player.set_volume(0.2);
            assert!(moves.is_moving(), "the volume is no choice of music");
            player.toggle_play_pause();
            assert!(moves.peek().is_none() && moves.open().is_none());
            assert!(moves.heard("kitchen", &settled("m1")).is_none());
        });
        pass(&mut dom, 2 * MOVE_ANSWER_MS).await;
        dom.in_scope(ScopeId::ROOT, || assert!(moves.peek().is_none()));
    }

    #[tokio::test(start_paused = true)]
    async fn a_confirmed_move_can_be_read_before_it_ends() {
        let (mut dom, moves, player) = app();
        let ended = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let finish = |dom: &mut VirtualDom, id: &str| {
            let (ended, id) = (ended.clone(), id.to_string());
            dom.in_scope(ScopeId::ROOT, || {
                spawn(async move {
                    let open = moves.finish(id.clone()).await;
                    ended.borrow_mut().push((id, open));
                });
            });
        };
        dom.in_scope(ScopeId::ROOT, || moves.ask(to_kitchen("m1")));
        finish(&mut dom, "m1");
        pass(&mut dom, MOVE_SHOWN_MS - 50).await;
        assert!(ended.borrow().is_empty());
        assert!(dom.in_scope(ScopeId::ROOT, || moves.is_moving()));
        pass(&mut dom, 100).await;
        assert_eq!(*ended.borrow(), [("m1".to_string(), true)]);
        assert!(dom.in_scope(ScopeId::ROOT, || moves.peek().is_none()));

        dom.in_scope(ScopeId::ROOT, || moves.ask(to_kitchen("m2")));
        finish(&mut dom, "m2");
        pass(&mut dom, 100).await;
        dom.in_scope(ScopeId::ROOT, || player.next());
        pass(&mut dom, MOVE_SHOWN_MS).await;
        assert_eq!(ended.borrow()[1], ("m2".to_string(), false), "the listener was faster");
    }

    #[tokio::test(start_paused = true)]
    async fn a_device_that_leaves_ends_the_waiting_at_once() {
        let (mut dom, moves, _) = app();
        dom.in_scope(ScopeId::ROOT, || {
            moves.ask(to_kitchen("m1"));
            assert!(moves.listed(&[device("kitchen", Some(plays("s1")))], "browser").is_none());
            assert!(moves.is_moving(), "a list proves nothing");
            assert!(moves.listed(&[device("browser", None)], "browser").is_none());
            assert_eq!(moves.peek().unwrap().phase, MovePhase::Unanswered);
            assert!(moves.listed(&[device("kitchen", Some(settled("m1")))], "browser").is_some(), "back again");
        });
        pass(&mut dom, 1).await;
    }

    #[test]
    fn a_move_of_somebody_else_to_the_same_device_confirms_this_one_or_ends_it_quietly() {
        for (song, same) in [("s1", true), ("s7", false)] {
            let (dom, moves, _) = app();
            dom.in_scope(ScopeId::ROOT, || {
                let says = |id: &str, settled: bool, song: &str| {
                    let receipt = Some(MoveReceipt { move_id: id.into(), settled });
                    moves.heard("kitchen", &PlaybackSnapshot { receipt, ..plays(song) }).is_some()
                };
                moves.ask(to_kitchen("m1"));
                assert!(!says("m1", false, "s1"), "the server has passed it on");
                assert!(!says("m2", false, song), "and then the one of the other client");
                assert!(moves.is_moving());
                assert_eq!(says("m2", true, song), same);
                assert_eq!(moves.peek().is_some(), same, "and nobody reads that it did not answer");
            });
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_list_that_comes_after_the_ten_seconds_ends_the_waiting() {
        let (dom, moves, _) = app();
        // The clock starts when it is first asked, which can be a moment after this one stood still.
        monotonic_ms();
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        dom.in_scope(ScopeId::ROOT, || moves.ask(to_kitchen("m1")));
        tokio::time::advance(std::time::Duration::from_millis(MOVE_ANSWER_MS)).await;
        dom.in_scope(ScopeId::ROOT, || {
            assert!(moves.is_moving(), "its timer has slept");
            moves.listed(&[device("kitchen", None)], "browser");
            assert!(!moves.is_moving());
        });
    }

    /// A client that only writes down what it is asked for.
    #[derive(Clone)]
    struct Client {
        moves: DeviceMoves,
        player: PlayerContext,
        devices: Rc<RefCell<Vec<ConnectDevice>>>,
        controlled: Rc<RefCell<Option<String>>>,
        did: Rc<RefCell<Vec<String>>>,
    }

    impl MoveHost for Client {
        fn moves(&self) -> DeviceMoves {
            self.moves
        }
        fn player(&self) -> PlayerContext {
            self.player
        }
        fn here(&self) -> String {
            "here".into()
        }
        fn devices(&self) -> Vec<ConnectDevice> {
            self.devices.borrow().clone()
        }
        fn controlled(&self) -> Option<String> {
            self.controlled.borrow().clone()
        }
        fn is_connected(&self) -> bool {
            true
        }
        fn music_now(&self) -> PlaybackSnapshot {
            let shown = self.controlled().unwrap_or_else(|| self.here());
            let devices = self.devices.borrow();
            let shown = devices.iter().find(|device| device.device_id == shown);
            shown.and_then(|device| device.snapshot.clone()).unwrap_or_default()
        }
        fn own_music(&self) -> PlaybackSnapshot {
            PlaybackSnapshot::default()
        }
        fn pause_here(&self) {
            self.did.borrow_mut().push("pause".into());
        }
        fn send(&self, _: String, message: ConnectClientMessage) {
            self.did.borrow_mut().push(match message {
                ConnectClientMessage::ClaimActive => "claim".into(),
                other => format!("{other:?}"),
            });
        }
        fn control(&self, device_id: &str) {
            self.did.borrow_mut().push(format!("control {device_id}"));
        }
        fn let_go(&self) {
            self.did.borrow_mut().push("let go".into());
        }
        fn play_there(&self, device: &MoveEnd) {
            self.did.borrow_mut().push(format!("play on {}", device.name));
        }
        fn keep_out(&self) {}
        fn take_music(&self, from: String, music: PlaybackSnapshot) {
            let plays = if music.is_playing { "plays" } else { "holds" };
            self.did.borrow_mut().push(format!("{plays} the music of {from}"));
        }
        fn says_not_reached(&self, device: &str) {
            self.did.borrow_mut().push(format!("{device} not reached"));
        }
    }

    #[test]
    fn a_device_that_left_during_its_question_is_still_named() {
        let (dom, moves, player) = app();
        let mut kitchen = device("k", Some(plays("s8")));
        kitchen.name = "Kitchen speaker".into();
        let here = device("here", Some(plays("s1")));
        let client = Client {
            moves,
            player,
            devices: Rc::new(RefCell::new(vec![here.clone(), kitchen])),
            controlled: Rc::default(),
            did: Rc::default(),
        };
        dom.in_scope(ScopeId::ROOT, || {
            client.move_to("k", None);
            assert_eq!(moves.question().map(|asked| asked.device.name).as_deref(), Some("Kitchen speaker"));
            *client.devices.borrow_mut() = vec![here];
            client.move_to("k", Some("s8"));
            assert!(moves.question().is_none());
        });
        assert_eq!(*client.did.borrow(), ["Kitchen speaker not reached"]);
    }

    #[test]
    fn music_that_played_still_plays_when_the_listener_asks_for_it_once_more() {
        let (dom, moves, player) = app();
        let kitchen = |plays_there: bool, is_active: bool| {
            let held = PlaybackSnapshot { is_playing: plays_there, ..plays("s1") };
            ConnectDevice { is_active, ..device("kitchen", Some(held)) }
        };
        let client = Client {
            moves,
            player,
            devices: Rc::new(RefCell::new(vec![kitchen(true, true)])),
            controlled: Rc::new(RefCell::new(Some("kitchen".into()))),
            did: Rc::default(),
        };
        dom.in_scope(ScopeId::ROOT, || {
            client.bring_here(None);
            // The server has paused it, and then the connection was cut.
            *client.devices.borrow_mut() = vec![kitchen(false, false)];
            moves.unanswered(&moves.peek().unwrap().id);
            client.move_again();
        });
        assert_eq!(*client.did.borrow(), ["claim", "plays the music of kitchen"]);
    }

    #[test]
    fn this_app_answers_when_the_song_plays_or_is_held() {
        let (dom, moves, _) = app();
        dom.in_scope(ScopeId::ROOT, || {
            let answer = |song: &str, status: PlaybackStatus| {
                let receipt = moves.answer(Some(song), &status)?;
                Some((receipt.move_id, receipt.settled))
            };
            let open = Some(("m1".to_string(), false));
            assert_eq!(answer("s1", PlaybackStatus::Playing), None);
            assert!(moves.arrives(Some("m1"), &plays("s1")));
            assert_eq!(answer("s9", PlaybackStatus::Playing), None, "the song from before");
            assert_eq!(answer("s1", PlaybackStatus::Loading), open);
            assert_eq!(answer("s1", PlaybackStatus::Paused), open);
            assert_eq!(answer("s1", PlaybackStatus::Playing), Some(("m1".into(), true)));
            assert!(!moves.arrives(Some("m1"), &plays("s1")));

            let paused = PlaybackSnapshot { is_playing: false, ..plays("s1") };
            assert!(moves.arrives(Some("m2"), &paused));
            assert_eq!(answer("s1", PlaybackStatus::Loading), Some(("m2".into(), false)));
            assert_eq!(answer("s1", PlaybackStatus::Paused), Some(("m2".into(), true)));
        });
    }
}
