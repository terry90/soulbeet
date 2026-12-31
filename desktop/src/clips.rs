//! Clips of songs that are not in the library, on an mpv of their own beside the one of the queue.
//! Nothing of them reaches the media keys, the mini player or the history.

use std::time::{Duration, Instant};

use dioxus::prelude::*;
use shared::clips::{
    region_of_languages, ClipAddress, ClipAnswer, ClipAsk, ClipReport, CLIP_DEADLINE_MS, CLIP_STALL_MS,
};
use tokio::sync::mpsc;
use tokio::task::spawn_blocking;
use tokio::time::sleep_until;
use ui::{ClipHost, ClipPlayer, Pending, PlayerContext};

use crate::audio_mpv::{
    MpvCommand, MpvEngine, MpvEvent, MpvInitOptions, MpvPlaybackSource, MpvPlaybackState, ReplayGainMode,
};
use crate::desktop_state::DesktopStudio;

/// From letting mpv go to the first sound out of the output, at most.
const OUTPUT_MS: u64 = 100;

#[derive(Debug, Clone, Copy)]
enum Order {
    Sound,
    Loudness { volume: f32, muted: bool },
}

/// The clip that is loaded or heard. It ends when this is dropped.
struct Live {
    attempt: u64,
    orders: mpsc::UnboundedSender<Order>,
}

/// Loads `source` silently and lets it sound when told to, unless that is too late. Ends with the
/// clip or once nobody can give an order any more.
async fn play(
    tapped: Instant,
    source: MpvPlaybackSource,
    options: MpvInitOptions,
    muted: bool,
    mut orders: mpsc::UnboundedReceiver<Order>,
    report: impl Fn(ClipReport),
) {
    let Ok(Ok(mut engine)) = spawn_blocking(move || MpvEngine::with_options(options)).await else {
        return report(ClipReport::Failed);
    };
    let Some(mut events) = engine.take_events() else {
        return;
    };
    let tell = |command| {
        let _ = engine.send_command(command);
    };
    tell(MpvCommand::SetMute(muted));
    tell(MpvCommand::LoadTrack {
        load_gen: 1,
        source,
        start_paused: true,
        start_position_secs: None,
    });
    let is_late = || tapped.elapsed() >= Duration::from_millis(CLIP_DEADLINE_MS - OUTPUT_MS);
    let mut is_released = false;
    // How far it was heard, and when it is stuck there.
    let mut heard_secs = 0.0;
    let mut stuck_at = None::<Instant>;
    let later = || Some(Instant::now() + Duration::from_millis(CLIP_STALL_MS));
    loop {
        tokio::select! {
            order = orders.recv() => match order {
                None => break,
                Some(Order::Sound) => {
                    if !is_released && !is_late() {
                        is_released = true;
                        tell(MpvCommand::Play);
                        tell(MpvCommand::WatchOutputs);
                    }
                }
                Some(Order::Loudness { volume, muted }) => {
                    tell(MpvCommand::SetVolume(volume));
                    tell(MpvCommand::SetMute(muted));
                }
            },
            event = events.recv() => match event {
                None => return report(ClipReport::Failed),
                // Before the music is paused for nothing.
                Some(MpvEvent::Ready(_)) if !is_released && is_late() => report(ClipReport::Failed),
                Some(MpvEvent::Ready(_)) if !is_released => report(ClipReport::Ready),
                Some(MpvEvent::StateChanged(MpvPlaybackState::Playing, _)) => {
                    stuck_at = later();
                    report(ClipReport::Sounding);
                }
                Some(MpvEvent::Progress { position_secs, .. }) if position_secs > heard_secs => {
                    heard_secs = position_secs;
                    stuck_at = stuck_at.and_then(|_| later());
                }
                Some(MpvEvent::OutputsChanged) => report(ClipReport::Interrupted),
                Some(MpvEvent::Failed { .. }) => report(ClipReport::Failed),
                Some(MpvEvent::TrackEnded { .. }) => report(ClipReport::Ended),
                Some(_) => {}
            },
            () = sleep_until(stuck_at.unwrap_or(tapped).into()), if stuck_at.is_some() => {
                stuck_at = None;
                report(ClipReport::Failed);
            }
        }
    }
    // It waits for its thread.
    spawn_blocking(move || drop(engine));
}

pub(crate) fn use_clips(studio: DesktopStudio, player: PlayerContext) -> ClipHost {
    let mut live = use_hook(|| CopyValue::new(None::<Live>));
    let mut slot = use_hook(|| CopyValue::new(None::<ClipHost>));
    let start = use_callback(move |(attempt, address): (u64, ClipAddress)| {
        let tapped = Instant::now();
        let Some(core) = studio.core.peek().clone() else {
            return;
        };
        let state = player.state_signal();
        let (volume, muted) = (state.peek().volume, state.peek().muted);
        let options = MpvInitOptions {
            audio_output: None,
            replaygain: ReplayGainMode::Off,
            initial_volume: volume,
        };
        let source = MpvPlaybackSource::remote(&core, address.reveal().to_string(), false);
        let (orders, inbox) = mpsc::unbounded_channel();
        live.set(Some(Live { attempt, orders }));
        spawn(play(tapped, source, options, muted, inbox, move |report| {
            if let Some(host) = *slot.peek() {
                host.report(attempt, report);
            }
        }));
    });
    let sound = use_callback(move |attempt: u64| {
        if let Some(live) = live.peek().as_ref().filter(|live| live.attempt == attempt) {
            let _ = live.orders.send(Order::Sound);
        }
    });
    let stop = use_callback(move |attempt: u64| {
        live.write().take_if(|live| live.attempt == attempt);
    });
    let find = use_callback(move |ask: ClipAsk| {
        let core = studio.core.peek().clone();
        Box::pin(async move { core?.find_clips(&ask).await.ok() }) as Pending<Option<ClipAnswer>>
    });
    let is_offered = move || {
        let is_on = studio.bootstrap.read().as_ref().is_some_and(|server| server.clips);
        is_on && studio.mpv_error.read().is_none()
    };
    let host = ui::use_clip_host(player, ClipPlayer { start, sound, stop }, is_offered, region(), find);
    use_hook(|| slot.set(Some(host)));

    use_effect(move || {
        let (volume, muted) = (player.volume(), player.muted());
        if let Some(live) = live.peek().as_ref() {
            let _ = live.orders.send(Order::Loudness { volume, muted });
        }
    });

    // A window that is out of sight.
    use_future(move || async move {
        let mut hidden = document::eval(
            "document.addEventListener('visibilitychange', () => { if (document.hidden) dioxus.send(true); });\
             await new Promise(() => {});",
        );
        while hidden.recv::<bool>().await.is_ok() {
            host.leave();
        }
    });
    host
}

/// The country in the language settings of the system.
fn region() -> Option<String> {
    let set = ["LC_ALL", "LC_MESSAGES", "LANG"].map(|name| std::env::var(name).unwrap_or_default());
    region_of_languages(set.iter().map(String::as_str).filter(|value| !value.is_empty()))
}

#[cfg(test)]
mod tests;
