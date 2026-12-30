//! Short clips of songs that the listener does not own. They sound beside the queue: nothing here
//! is a song of the player, and the music only waits while a clip is heard.

use dioxus::core::Task;
use dioxus::prelude::*;
use shared::clips::{
    Clip, ClipAddress, ClipAnswer, ClipAsk, ClipAttempts, ClipPhase, ClipReport, ClipRows, ClipStep,
};
use shared::member_remote::{MemberAction, MemberCommand};

use super::{
    local_member_action, music_choices, peek_music_choices, PlaybackStatus, PlayerCommand, PlayerContext,
};
use crate::components::search::Pending;
use crate::{monotonic_ms, sleep_ms};

/// What a client plays clips with. It tells how an attempt goes through [`ClipHost::report`].
/// None of these waits, and `start` runs inside the tap, as a browser asks for.
#[derive(Clone, Copy)]
pub struct ClipPlayer {
    pub start: Callback<(u64, ClipAddress)>,
    pub sound: Callback<u64>,
    pub stop: Callback<u64>,
}

/// The music as it was at the tap. Once this differs, the listener has touched it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mark {
    choice: u64,
    queue: u64,
    seek: u64,
    remote: Option<String>,
}

enum Turn {
    Tap(String, Clip),
    Report(u64, ClipReport),
    Time,
    /// None for whatever sounds.
    Leave(Option<String>),
    Cut,
}

/// The one clip of a client.
#[derive(Clone, Copy)]
pub struct ClipHost {
    attempts: Signal<ClipAttempts>,
    /// When `attempts` was looked at last.
    now: Signal<u64>,
    /// The row that was tapped and its clip, until that is over. The rows can forget it before.
    pressed: Signal<Option<(String, Clip)>>,
    mark: CopyValue<Option<Mark>>,
    is_offered: Memo<bool>,
    region: CopyValue<Option<String>>,
    player: PlayerContext,
    find: Callback<ClipAsk, Pending<Option<ClipAnswer>>>,
    turn: Callback<Turn>,
}

impl ClipHost {
    /// Whether there are clips at all: not while another device plays, and not without a server
    /// and a player that can do it.
    pub fn is_offered(&self) -> bool {
        (self.is_offered)()
    }

    /// What a view knows when it opens.
    pub(crate) fn new_rows(&self) -> ClipRows {
        ClipRows::new(self.region.peek().clone())
    }

    pub(crate) fn is_offline(&self) -> bool {
        self.player.offline_only()
    }

    pub(crate) fn find(&self, ask: ClipAsk) -> Pending<Option<ClipAnswer>> {
        self.find.call(ask)
    }

    pub fn phase(&self, key: &str) -> ClipPhase {
        self.attempts.read().phase(key, (self.now)())
    }

    /// The clip of `key` from the tap until it is over.
    pub(crate) fn pressed(&self, key: &str) -> Option<Clip> {
        let pressed = self.pressed.read();
        pressed.as_ref().filter(|(of, _)| of == key).map(|(_, clip)| clip.clone())
    }

    pub fn tap(&self, key: &str, clip: Clip) {
        self.turn.call(Turn::Tap(key.to_string(), clip));
    }

    pub fn report(&self, attempt: u64, report: ClipReport) {
        self.turn.call(Turn::Report(attempt, report));
    }

    /// The listener left the page or put the app away. The music goes on.
    pub fn leave(&self) {
        self.turn.call(Turn::Leave(None));
    }

    /// The listener stops the clip of `key`.
    pub(crate) fn stop(&self, key: &str) {
        self.turn.call(Turn::Leave(Some(key.to_string())));
    }

    /// Ends a clip that no row is shown for any more.
    pub(crate) fn leave_without(&self, is_shown: impl Fn(&str) -> bool) {
        let is_gone = self.pressed.peek().as_ref().is_some_and(|(key, _)| !is_shown(key));
        if is_gone {
            self.leave();
        }
    }

    /// Something else decides about the sound now. The music stays as that left it.
    pub fn cut(&self) {
        self.turn.call(Turn::Cut);
    }

    /// Somebody else chose another place in the music, which still goes on after the clip.
    fn allow_seek(mut self) {
        if let Some(mark) = self.mark.write().as_mut() {
            mark.seek = self.player.clip_mark().seek;
        }
    }
}

/// `is_offered` says whether server and player can do it. `region` is that of the device, and `find`
/// asks the server.
pub fn use_clip_host(
    player: PlayerContext,
    backend: ClipPlayer,
    is_offered: impl Fn() -> bool + 'static,
    region: Option<String>,
    find: Callback<ClipAsk, Pending<Option<ClipAnswer>>>,
) -> ClipHost {
    let mut attempts = use_signal(ClipAttempts::default);
    let mut now = use_signal(monotonic_ms);
    let is_offered = use_memo(move || is_offered() && !player.is_remote_controlled());
    let mut mark = use_hook(|| CopyValue::new(None::<Mark>));
    // The song that waits for the end of the clip.
    let mut held = use_hook(|| CopyValue::new(None::<String>));
    // A clip was heard, so music that plays now came from elsewhere.
    let mut sounded = use_hook(|| CopyValue::new(false));
    let mut pressed = use_signal(|| None::<(String, Clip)>);
    let mut sleeper = use_hook(|| CopyValue::new(None::<Task>));

    let run = move |step: ClipStep| match step {
        ClipStep::Start { attempt } => {
            let address = pressed.peek().as_ref().map(|(_, clip)| clip.address.clone());
            if let Some(address) = address {
                backend.start.call((attempt, address));
            }
        }
        ClipStep::Sound { attempt } => {
            sounded.set(true);
            backend.sound.call(attempt);
        }
        ClipStep::Stop { attempt } => backend.stop.call(attempt),
        ClipStep::PauseMusic => held.set(pause_music(player)),
        ClipStep::ResumeMusic => {
            if let Some(song) = held.take() {
                resume_music(player, &song);
            }
        }
    };

    let mut again = use_hook(|| CopyValue::new(None::<Callback<Turn>>));
    let turn = use_callback(move |turn: Turn| {
        let at = monotonic_ms();
        let is_touched = mark.peek().as_ref().is_some_and(|mark| *mark != player.clip_mark());
        let mut steps = Vec::new();
        if is_touched {
            steps = attempts.write().cut();
        }
        let concerns = match &turn {
            Turn::Tap(..) => *is_offered.peek(),
            Turn::Report(..) | Turn::Time => true,
            Turn::Leave(Some(key)) => attempts.peek().phase(key, at) != ClipPhase::Idle,
            Turn::Leave(None) | Turn::Cut => attempts.peek().wake_in(at).is_some(),
        };
        // The clip that a touch ended still has to be told.
        if !concerns && !is_touched {
            return;
        }
        if concerns {
            steps.extend(match turn {
                Turn::Tap(key, clip) => {
                    // The next clip still waits for the end of the music that the last one paused.
                    let plays = player.state.peek().status.is_active();
                    let steps = attempts.write().tap(&key, clip.seconds, plays, at);
                    pressed.set(Some((key, clip)));
                    steps
                }
                Turn::Report(attempt, report) => attempts.write().report(attempt, report, at),
                Turn::Time => attempts.write().tick(at),
                Turn::Leave(_) => attempts.write().leave(),
                Turn::Cut => attempts.write().cut(),
            });
        }
        now.set(at);
        steps.into_iter().for_each(run);
        let wake = attempts.peek().wake_in(at);
        mark.set(wake.map(|_| player.clip_mark()));
        if let Some(sleeper) = sleeper.take() {
            sleeper.cancel();
        }
        let Some(wake) = wake else {
            held.set(None);
            sounded.set(false);
            pressed.set(None);
            return;
        };
        sleeper.set(Some(spawn(async move {
            sleep_ms(wake as u32).await;
            // It is this task that the next turn would cancel.
            sleeper.set(None);
            if let Some(turn) = *again.peek() {
                turn.call(Turn::Time);
            }
        })));
    });
    use_hook(|| again.set(Some(turn)));

    // The mark is compared in there.
    use_effect(move || {
        music_choices();
        let is_loud = player.state.read().status.is_active();
        let is_offered = is_offered();
        let Some(before) = mark.peek().clone() else {
            return;
        };
        if before != player.clip_mark() || (is_loud && *sounded.peek()) {
            turn.call(Turn::Cut);
        } else if !is_offered {
            turn.call(Turn::Leave(None));
        }
    });

    use_drop(move || {
        *HOST.write() = None;
        for step in attempts.write().cut() {
            if let ClipStep::Stop { attempt } = step {
                backend.stop.call(attempt);
            }
        }
    });

    let host = use_context_provider(|| ClipHost {
        attempts,
        now,
        pressed,
        mark,
        is_offered,
        region: CopyValue::new(region),
        player,
        find,
        turn,
    });
    use_hook(|| *HOST.write() = Some(host));
    host
}

/// For what ends a clip from outside the pages.
static HOST: GlobalSignal<Option<ClipHost>> = Signal::global(|| None);

pub(super) fn leave_clip() {
    if let Some(host) = *HOST.peek() {
        host.leave();
    }
}

/// For what opens over the page.
pub(crate) fn use_clip_ends_below() {
    use_effect(leave_clip);
}

impl PlayerContext {
    /// Another device wants silence here. Music that waits for the end of a clip does not go on.
    pub fn stay_silent(&self) {
        if let Some(host) = *HOST.peek() {
            host.cut();
        }
    }

    /// What a member pressed goes for the music that they saw last. `apply` never passes it on to
    /// another device.
    pub fn take_member_command(&self, command: MemberCommand, apply: impl FnOnce(PlayerCommand)) {
        let (action, is_late_pause) = {
            let state = self.state.peek();
            let is_same = state.song_to_move() == Some(command.song_id.as_str())
                && state.queue_index.is_some_and(|index| index as u64 == command.queue_index);
            let is_late_pause = is_same && command.action == MemberAction::Pause;
            let (position, duration) = (*self.position_secs.peek(), *self.duration_secs.peek());
            (local_member_action(&state, position, duration, command), is_late_pause)
        };
        match action {
            Some(action @ PlayerCommand::SetVolume(_)) => apply(action),
            Some(action @ PlayerCommand::Seek(_)) => {
                apply(action);
                if let Some(host) = *HOST.peek() {
                    host.allow_seek();
                }
            }
            Some(action) => {
                self.stay_silent();
                apply(action);
            }
            // The music began to wait for a clip while the pause was on its way.
            None if is_late_pause => self.stay_silent(),
            None => {}
        }
    }

    fn clip_mark(&self) -> Mark {
        let state = self.state.peek();
        Mark {
            choice: peek_music_choices(),
            queue: state.queue_epoch,
            seek: state.seek_revision,
            remote: state.remote_device_id.clone(),
        }
    }
}

/// The song that waits from now on. Past `dispatch`, because the listener chose no other music.
fn pause_music(player: PlayerContext) -> Option<String> {
    let (status, song) = {
        let state = player.state.peek();
        (state.status.clone(), state.current_track.as_ref()?.id.clone())
    };
    if status.is_active() {
        player.dispatcher.call(PlayerCommand::TogglePlayPause);
    } else if status != PlaybackStatus::Paused {
        return None;
    }
    // Paused already: a browser may do that by itself when the clip loads.
    Some(song)
}

fn resume_music(player: PlayerContext, song: &str) {
    let waits = {
        let state = player.state.peek();
        state.status == PlaybackStatus::Paused
            && state.current_track.as_ref().is_some_and(|track| track.id == song)
    };
    if waits {
        player.dispatcher.call(PlayerCommand::TogglePlayPause);
    }
}

#[cfg(test)]
mod tests;
