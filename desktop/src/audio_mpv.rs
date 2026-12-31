//! Native `libmpv` audio playback engine for Soulbeet Desktop.
//!
//! Runs `libmpv2` on a dedicated worker thread communicating over bounded `tokio::sync::mpsc`
//! commands and emitting structured progress, gapless transition, and live audio telemetry events.
//! Supports seamless playback of both local offline cached files (`PlaybackSource::LocalFile`)
//! and Navidrome OpenSubsonic HTTP range streams (`PlaybackSource::RemoteStream`) with
//! gapless next-track preloading (`gapless-audio=yes`, `prefetch-playlist=yes`) and ReplayGain.

mod stream;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc as std_mpsc, Arc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use libmpv2::events::{Event, PropertyData};
use libmpv2::{mpv_end_file_reason, Format, Mpv};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use ui::PlaybackFailure;

/// Forces `LC_NUMERIC=C` on Unix before initializing `libmpv`.
///
/// GTK3 (`dioxus-desktop`) initializes the process locale from the user's environment
/// (e.g. `fr_FR.UTF-8`, `de_DE.UTF-8`), which causes `mpv_initialize()` to fail unless
/// `LC_NUMERIC` is reset to `"C"`.
pub fn ensure_c_numeric_locale() {
    #[cfg(unix)]
    unsafe {
        libc::setlocale(libc::LC_NUMERIC, c"C".as_ptr());
    }
}

/// ReplayGain loudness normalization mode configured in `libmpv`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplayGainMode {
    #[default]
    Track,
    Album,
    Off,
}

impl ReplayGainMode {
    pub const fn as_mpv_value(self) -> &'static str {
        match self {
            Self::Track => "track",
            Self::Album => "album",
            Self::Off => "no",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Track => "Track",
            Self::Album => "Album",
            Self::Off => "Off",
        }
    }

    pub const fn cycle(self) -> Self {
        match self {
            Self::Track => Self::Album,
            Self::Album => Self::Off,
            Self::Off => Self::Track,
        }
    }
}

/// Source passed to `MpvEngine` for immediate playback or gapless prefetching.
#[derive(Debug, Clone)]
pub enum MpvPlaybackSource {
    LocalFile { path: String },
    Remote(Arc<stream::Stream>),
}

impl MpvPlaybackSource {
    pub fn remote(core: &Arc<client_core::SoulbeetCore>, url: String, session: bool) -> Self {
        Self::Remote(stream::Stream::new(core, url, session))
    }

    fn uri(&self) -> &str {
        match self {
            Self::LocalFile { path } => path,
            Self::Remote(source) => source.uri(),
        }
    }

    pub fn is_local(&self) -> bool {
        matches!(self, Self::LocalFile { .. })
    }
}

/// Live audio decoder & output telemetry queried directly from `libmpv`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioTelemetry {
    pub codec_name: Option<String>,
    pub sample_rate_hz: Option<u32>,
    pub sample_format: Option<String>,
    pub bitrate_bps: Option<u64>,
    pub replaygain_mode: ReplayGainMode,
    pub is_local_cache: bool,
}

impl AudioTelemetry {
    /// Returns true when the active decoder codec is lossless.
    pub fn is_lossless(&self) -> bool {
        let Some(raw_codec) = self.codec_name.as_deref().map(str::trim) else {
            return false;
        };
        if raw_codec.is_empty() {
            return false;
        }
        let lower = raw_codec.to_ascii_lowercase();
        matches!(
            lower.as_str(),
            "flac" | "alac" | "wav" | "wavpack" | "ape" | "tta" | "dsd_lsbf" | "dsd_msbf"
        ) || lower.starts_with("pcm")
    }

    /// Formats a crisp Commit Mono badge for the player bar and Track Inspector:
    /// - Lossless codecs (`flac`, `alac`, `wav`, `pcm_*`, `wavpack`, `ape`): e.g. `FLAC · 24/96`, `FLAC · 16/44.1`
    /// - Lossy codecs (`opus`, `mp3`, `aac`, `vorbis`): e.g. `OPUS 160`, `MP3 320`
    pub fn format_codec_badge(&self) -> Option<String> {
        let raw_codec = self.codec_name.as_deref()?.trim();
        if raw_codec.is_empty() {
            return None;
        }
        let lower = raw_codec.to_ascii_lowercase();
        let display_codec = normalize_codec_label(&lower);

        if self.is_lossless() {
            let bit_depth = self
                .sample_format
                .as_deref()
                .and_then(parse_bit_depth_from_mpv_format);
            let khz = self.sample_rate_hz.map(format_khz);
            match (bit_depth, khz) {
                (Some(bits), Some(rate)) => Some(format!("{display_codec} · {bits}/{rate}")),
                (None, Some(rate)) => Some(format!("{display_codec} · {rate}kHz")),
                (Some(bits), None) => Some(format!("{display_codec} · {bits}-bit")),
                (None, None) => Some(display_codec.to_string()),
            }
        } else if let Some(bps) = self.bitrate_bps.filter(|&b| b >= 1_000) {
            let kbps = (bps + 500) / 1_000;
            Some(format!("{display_codec} {kbps}"))
        } else if let Some(rate) = self.sample_rate_hz.map(format_khz) {
            Some(format!("{display_codec} · {rate}kHz"))
        } else {
            Some(display_codec.to_string())
        }
    }

    /// Formats a detailed signal-chain summary for the Track Inspector drawer.
    pub fn format_signal_chain(&self) -> String {
        let mut parts = Vec::new();
        if let Some(badge) = self.format_codec_badge() {
            parts.push(badge);
        }
        if let Some(bps) = self.bitrate_bps.filter(|&b| b >= 1_000) {
            parts.push(format!("{} kbps", (bps + 500) / 1_000));
        }
        parts.push(format!("Volume: {}", self.replaygain_mode.label()));
        parts.push(if self.is_local_cache {
            "Cached offline".to_string()
        } else {
            "Direct stream".to_string()
        });
        parts.join(" · ")
    }
}

/// Lifecycle playback states emitted by the `libmpv` worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MpvPlaybackState {
    Idle,
    Loading,
    Buffering,
    Playing,
    Paused,
}

/// Commands accepted by [`MpvEngine`] over its bounded command channel.
#[derive(Debug, Clone)]
pub enum MpvCommand {
    LoadTrack {
        load_gen: u64,
        source: MpvPlaybackSource,
        start_paused: bool,
        start_position_secs: Option<f64>,
    },
    PrefetchNext {
        load_gen: u64,
        track_id: String,
        source: MpvPlaybackSource,
    },
    RetainPrefetch(Option<String>),
    Play,
    Pause,
    Seek(f64),
    SetVolume(f32),
    SetMute(bool),
    SetReplayGain(ReplayGainMode),
    /// Tells from now on when an output comes or goes.
    WatchOutputs,
    Stop,
    Shutdown,
}

/// Events emitted by [`MpvEngine`] to the desktop coordinator / UI bridge.
#[derive(Debug, Clone, PartialEq)]
pub enum MpvEvent {
    Progress {
        load_gen: u64,
        position_secs: f64,
        duration_secs: f64,
    },
    Telemetry(AudioTelemetry),
    StateChanged(MpvPlaybackState, u64),
    /// Decoder and output are ready, so sound comes at once, also of a source that was loaded paused.
    Ready(u64),
    OutputsChanged,
    /// Emitted when a track naturally reaches EOF or gaplessly advances to the prefetched next item.
    TrackEnded {
        load_gen: u64,
        state: MpvPlaybackState,
        /// The track mpv actually started, if any. Queue edits may have changed the next track.
        advanced_to: Option<String>,
    },
    /// The source of this load is gone. Nothing of it is left in mpv.
    Failed {
        load_gen: u64,
        failure: PlaybackFailure,
    },
}

/// Initialization options for [`MpvEngine`].
#[derive(Debug, Clone)]
pub struct MpvInitOptions {
    /// Override `ao` (e.g. `Some("null".into())` for headless tests, `None` for OS default output).
    pub audio_output: Option<String>,
    pub replaygain: ReplayGainMode,
    pub initial_volume: f32,
}

impl Default for MpvInitOptions {
    fn default() -> Self {
        Self {
            audio_output: None,
            replaygain: ReplayGainMode::Track,
            initial_volume: 0.85,
        }
    }
}

/// Minimal backend trait allowing UI/state bridges to be driven by real [`MpvEngine`] or fakes.
#[allow(dead_code)]
pub trait AudioBackend: Send + Sync {
    fn send(&self, cmd: MpvCommand) -> Result<(), String>;
}

/// Dedicated-thread native `libmpv` audio player handle.
pub struct MpvEngine {
    cmd_tx: mpsc::Sender<MpvCommand>,
    shutdown_flag: Arc<AtomicBool>,
    event_rx: Option<mpsc::UnboundedReceiver<MpvEvent>>,
    worker: Option<JoinHandle<()>>,
}

impl AudioBackend for MpvEngine {
    fn send(&self, cmd: MpvCommand) -> Result<(), String> {
        self.send_command(cmd)
    }
}

impl MpvEngine {
    /// Spawns the `libmpv` worker thread using the OS default audio output.
    pub fn new(replaygain: ReplayGainMode, initial_volume: f32) -> Result<Self, String> {
        Self::with_options(MpvInitOptions {
            audio_output: None,
            replaygain,
            initial_volume,
        })
    }

    /// Spawns a headless `libmpv` worker (`ao=null`) suitable for CI and automated smoke tests.
    #[cfg(test)]
    pub fn new_headless(replaygain: ReplayGainMode) -> Result<Self, String> {
        Self::with_options(MpvInitOptions {
            audio_output: Some("null".to_string()),
            replaygain,
            initial_volume: 1.0,
        })
    }

    /// Spawns the `libmpv` worker thread with explicit initialization options.
    pub fn with_options(options: MpvInitOptions) -> Result<Self, String> {
        ensure_c_numeric_locale();
        let (cmd_tx, cmd_rx) = mpsc::channel::<MpvCommand>(64);
        let (event_tx, event_rx) = mpsc::unbounded_channel::<MpvEvent>();
        let (ready_tx, ready_rx) = std_mpsc::sync_channel::<Result<(), String>>(1);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let worker_shutdown = shutdown_flag.clone();

        let worker = thread::Builder::new()
            .name("soulbeet-mpv".to_string())
            .spawn(move || {
                run_mpv_worker(options, cmd_rx, worker_shutdown, event_tx, ready_tx);
            })
            .map_err(|e| format!("failed to spawn libmpv worker thread: {e}"))?;

        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                cmd_tx,
                shutdown_flag,
                event_rx: Some(event_rx),
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                let _ = worker.join();
                Err(err)
            }
            Err(err) => {
                let _ = worker.join();
                Err(format!("libmpv worker exited before initialization: {err}"))
            }
        }
    }

    /// Takes ownership of the event stream receiver (typically once at app startup).
    pub fn take_events(&mut self) -> Option<mpsc::UnboundedReceiver<MpvEvent>> {
        self.event_rx.take()
    }

    /// Returns a cloneable bounded command sender for driving playback from UI callbacks.
    pub fn command_sender(&self) -> mpsc::Sender<MpvCommand> {
        self.cmd_tx.clone()
    }

    /// Sends a command non-blockingly to the `libmpv` worker.
    #[allow(dead_code)]
    pub fn send_command(&self, cmd: MpvCommand) -> Result<(), String> {
        self.cmd_tx
            .try_send(cmd)
            .map_err(|e| format!("failed to enqueue mpv command: {e}"))
    }

    /// Explicitly requests shutdown (via lock-free `AtomicBool` + best-effort command)
    /// and joins the worker thread cleanly without deadlocking even if the command channel is full.
    pub fn shutdown(&mut self) {
        self.shutdown_flag.store(true, Ordering::SeqCst);
        let _ = self.cmd_tx.try_send(MpvCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn normalize_codec_label(lower: &str) -> &'static str {
    match lower {
        "flac" => "FLAC",
        "opus" => "OPUS",
        "mp3" => "MP3",
        "aac" => "AAC",
        "vorbis" => "OGG",
        "alac" => "ALAC",
        "wavpack" => "WV",
        "ape" => "APE",
        "wav" => "WAV",
        s if s.starts_with("pcm") => "PCM",
        s if s.starts_with("dsd") => "DSD",
        _ => "AUDIO",
    }
}

fn parse_bit_depth_from_mpv_format(fmt: &str) -> Option<u8> {
    let lower = fmt.trim().to_ascii_lowercase();
    if lower.starts_with("s16") || lower.starts_with("u16") {
        Some(16)
    } else if lower.starts_with("s24") || lower.starts_with("s32") || lower.starts_with("float") {
        Some(24)
    } else if lower.starts_with("u8") || lower.starts_with("s8") {
        Some(8)
    } else {
        None
    }
}

fn format_khz(hz: u32) -> String {
    if hz == 0 {
        return "0".to_string();
    }
    if hz.is_multiple_of(1_000) {
        format!("{}", hz / 1_000)
    } else {
        let khz = f64::from(hz) / 1_000.0;
        format!("{khz:.1}")
    }
}

const PROP_TIME_POS: u64 = 1;
const PROP_DURATION: u64 = 2;
const PROP_PAUSE: u64 = 3;
const PROP_CORE_IDLE: u64 = 4;
const PROP_PAUSED_FOR_CACHE: u64 = 5;
const PROP_PLAYLIST_POS: u64 = 6;
const PROP_AUDIO_CODEC: u64 = 7;
const PROP_SAMPLE_RATE: u64 = 8;
const PROP_SAMPLE_FMT: u64 = 9;
const PROP_BITRATE: u64 = 10;
const PROP_OUTPUTS: u64 = 11;

/// Maximum duration to suppress stale pre-seek `time-pos` ticks while an async HTTP Range seek
/// settles in `libmpv`.
const PENDING_SEEK_TIMEOUT: Duration = Duration::from_secs(2);
/// Distance (in seconds) within which a `time-pos` tick confirms an in-flight seek has landed.
const PENDING_SEEK_TOLERANCE_SECS: f64 = 1.0;

/// Evaluates whether an incoming `PROP_TIME_POS` update should be accepted while an async seek
/// is in flight. Clears `pending_seek` once the position lands near the target or times out.
fn accept_time_pos_for_pending_seek(
    pending_seek: &mut Option<(f64, Instant)>,
    pos: f64,
    now: Instant,
) -> bool {
    let Some((target, started_at)) = *pending_seek else {
        return true;
    };
    let arrived = (pos - target).abs() <= PENDING_SEEK_TOLERANCE_SECS;
    let timed_out = now.saturating_duration_since(started_at) >= PENDING_SEEK_TIMEOUT;
    if arrived || timed_out {
        *pending_seek = None;
        true
    } else {
        false
    }
}

struct PrefetchedTrack {
    track_id: String,
    source: MpvPlaybackSource,
}

struct WorkerTrackState {
    load_gen: u64,
    position_secs: f64,
    duration_secs: f64,
    paused: bool,
    core_idle: bool,
    buffering: bool,
    loading: bool,
    has_active_track: bool,
    /// Suppress stale terminal events between a replacement command and its StartFile.
    awaiting_start: bool,
    pending_start_seek_secs: Option<f64>,
    /// Tracks an in-flight async `mpv.command("seek", ...)` target + timestamp so stale pre-seek
    /// `PROP_TIME_POS` ticks cannot snap the scrubber back during HTTP Range seeks.
    pending_seek: Option<(f64, Instant)>,
    current: Option<MpvPlaybackSource>,
    next: Option<PrefetchedTrack>,
    /// `current` is over and mpv starts `next`, but has not reported the change yet.
    handing_over: bool,
    last_state: MpvPlaybackState,
    last_progress_emit: Instant,
    telemetry: AudioTelemetry,
    /// The outputs mpv sees, once somebody asked for changes.
    outputs: Option<String>,
}

impl WorkerTrackState {
    fn new(replaygain: ReplayGainMode) -> Self {
        Self {
            load_gen: 0,
            position_secs: 0.0,
            duration_secs: 0.0,
            paused: false,
            core_idle: true,
            buffering: false,
            loading: false,
            has_active_track: false,
            awaiting_start: false,
            pending_start_seek_secs: None,
            pending_seek: None,
            current: None,
            next: None,
            handing_over: false,
            last_state: MpvPlaybackState::Idle,
            last_progress_emit: Instant::now() - Duration::from_secs(1),
            telemetry: AudioTelemetry {
                replaygain_mode: replaygain,
                ..Default::default()
            },
            outputs: None,
        }
    }

    fn compute_state(&self) -> MpvPlaybackState {
        if !self.has_active_track {
            MpvPlaybackState::Idle
        } else if self.loading {
            MpvPlaybackState::Loading
        } else if self.buffering {
            MpvPlaybackState::Buffering
        } else if self.paused {
            MpvPlaybackState::Paused
        } else if self.core_idle {
            MpvPlaybackState::Loading
        } else {
            MpvPlaybackState::Playing
        }
    }

    fn emit_state_if_changed(&mut self, tx: &mpsc::UnboundedSender<MpvEvent>) {
        let next = self.compute_state();
        if next != self.last_state {
            self.last_state = next;
            let _ = tx.send(MpvEvent::StateChanged(next, self.load_gen));
        }
    }

    fn emit_progress(&mut self, tx: &mpsc::UnboundedSender<MpvEvent>, force: bool) {
        let now = Instant::now();
        if force || now.duration_since(self.last_progress_emit) >= Duration::from_millis(120) {
            self.last_progress_emit = now;
            let _ = tx.send(MpvEvent::Progress {
                load_gen: self.load_gen,
                position_secs: self.position_secs.max(0.0),
                duration_secs: self.duration_secs.max(0.0),
            });
        }
    }
}

fn init_mpv_handle(options: &MpvInitOptions) -> Result<Mpv, String> {
    ensure_c_numeric_locale();
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("vid", "no")?;
        init.set_option("tls-verify", "yes")?;
        init.set_option("audio-display", "no")?;
        init.set_option("gapless-audio", "yes")?;
        init.set_option("prefetch-playlist", "yes")?;
        init.set_option("replaygain", options.replaygain.as_mpv_value())?;
        init.set_option("cache", "yes")?;
        init.set_option("demuxer-max-bytes", "64MiB")?;
        init.set_option("audio-client-name", "Soulbeet")?;
        init.set_option("keep-open", "no")?;
        if let Some(ref ao) = options.audio_output {
            init.set_option("ao", ao.as_str())?;
        }
        Ok(())
    })
    .map_err(|e| format!("libmpv initialization failed: {e:?}"))?;

    stream::register(&mpv)?;
    let vol = f64::from(options.initial_volume.clamp(0.0, 1.0) * 100.0);
    let _ = mpv.set_property("volume", vol);

    // Observe playback & audiophile telemetry properties
    let _ = mpv.observe_property("time-pos", Format::Double, PROP_TIME_POS);
    let _ = mpv.observe_property("duration", Format::Double, PROP_DURATION);
    let _ = mpv.observe_property("pause", Format::Flag, PROP_PAUSE);
    let _ = mpv.observe_property("core-idle", Format::Flag, PROP_CORE_IDLE);
    let _ = mpv.observe_property("paused-for-cache", Format::Flag, PROP_PAUSED_FOR_CACHE);
    let _ = mpv.observe_property("playlist-pos", Format::Int64, PROP_PLAYLIST_POS);
    let _ = mpv.observe_property("audio-codec-name", Format::String, PROP_AUDIO_CODEC);
    let _ = mpv.observe_property("audio-params/samplerate", Format::Int64, PROP_SAMPLE_RATE);
    let _ = mpv.observe_property("audio-params/format", Format::String, PROP_SAMPLE_FMT);
    let _ = mpv.observe_property("audio-bitrate", Format::Int64, PROP_BITRATE);

    Ok(mpv)
}

fn query_telemetry_snapshot(mpv: &Mpv, st: &mut WorkerTrackState) {
    st.telemetry.codec_name = mpv
        .get_property::<String>("audio-codec-name")
        .ok()
        .filter(|s| !s.trim().is_empty());
    st.telemetry.sample_rate_hz = mpv
        .get_property::<i64>("audio-params/samplerate")
        .ok()
        .and_then(|v| u32::try_from(v).ok())
        .filter(|&v| v > 0);
    st.telemetry.sample_format = mpv
        .get_property::<String>("audio-params/format")
        .ok()
        .filter(|s| !s.trim().is_empty());
    st.telemetry.bitrate_bps = mpv
        .get_property::<i64>("audio-bitrate")
        .ok()
        .and_then(|v| u64::try_from(v).ok())
        .filter(|&v| v > 0);
    st.telemetry.is_local_cache = st.current.as_ref().is_some_and(MpvPlaybackSource::is_local);
}

fn finish_track(st: &mut WorkerTrackState, tx: &mpsc::UnboundedSender<MpvEvent>) {
    st.loading = false;
    st.has_active_track = false;
    st.current = None;
    st.next = None;
    st.handing_over = false;
    st.emit_state_if_changed(tx);
    let _ = tx.send(MpvEvent::TrackEnded {
        load_gen: st.load_gen,
        state: st.compute_state(),
        advanced_to: None,
    });
}

fn retain_prefetch(
    mpv: &Mpv,
    st: &mut WorkerTrackState,
    keep: Option<&str>,
    tx: &mpsc::UnboundedSender<MpvEvent>,
) {
    let Some(next) = &st.next else { return };
    if keep == Some(next.track_id.as_str()) {
        return;
    }

    // playlist-clear retains the playing entry atomically. If mpv already switched
    // to the discarded tail, stop it and let the coordinator resolve the edited queue.
    let front = mpv.get_property::<i64>("playlist/0/id").ok();
    if let Err(err) = mpv.command("playlist-clear", &[]) {
        tracing::warn!("Failed to clear prefetch: {err:?}");
        return;
    }
    st.next = None;
    if front.is_none() || front != mpv.get_property::<i64>("playlist/0/id").ok() {
        let _ = mpv.command("stop", &[]);
        finish_track(st, tx);
    }
}

fn failed_load(mpv: &Mpv, st: &mut WorkerTrackState, tx: &mpsc::UnboundedSender<MpvEvent>) {
    if !st.has_active_track || st.awaiting_start {
        return;
    }
    let _ = mpv.command("stop", &[]);
    if st.handing_over {
        // The next song failed. It gets a load of its own, and fails there under its own name.
        finish_track(st, tx);
        return;
    }
    let failure = match &st.current {
        Some(MpvPlaybackSource::Remote(stream)) => stream.failure(),
        _ => None,
    };
    st.current = None;
    st.next = None;
    st.has_active_track = false;
    st.pending_start_seek_secs = None;
    st.pending_seek = None;
    st.buffering = false;
    st.loading = false;
    st.last_state = st.compute_state();
    let _ = tx.send(MpvEvent::Failed {
        load_gen: st.load_gen,
        failure: failure.unwrap_or(PlaybackFailure::Load),
    });
}

fn run_mpv_worker(
    options: MpvInitOptions,
    mut cmd_rx: mpsc::Receiver<MpvCommand>,
    shutdown_flag: Arc<AtomicBool>,
    event_tx: mpsc::UnboundedSender<MpvEvent>,
    ready_tx: std_mpsc::SyncSender<Result<(), String>>,
) {
    let mpv = match init_mpv_handle(&options) {
        Ok(m) => {
            let _ = ready_tx.send(Ok(()));
            m
        }
        Err(err) => {
            let _ = ready_tx.send(Err(err));
            return;
        }
    };

    let mut st = WorkerTrackState::new(options.replaygain);

    'worker: loop {
        if shutdown_flag.load(Ordering::SeqCst) {
            break 'worker;
        }

        // A second replace before StartFile can cause mpv to skip the first
        // entry without an event. Wait for the start (not the network load)
        // so an old EndFile cannot clear the new track or mask its failure.
        while !st.awaiting_start {
            if shutdown_flag.load(Ordering::SeqCst) {
                break 'worker;
            }
            match cmd_rx.try_recv() {
                Ok(cmd) => {
                    if !handle_command(&mpv, cmd, &mut st, &event_tx) {
                        break 'worker;
                    }
                }
                Err(mpsc::error::TryRecvError::Empty) => break,
                Err(mpsc::error::TryRecvError::Disconnected) => break 'worker,
            }
        }

        // 2. Poll libmpv events with a short timeout (20ms) so commands & shutdown stay instant.
        match mpv.wait_event(0.02) {
            None => continue,
            Some(Ok(event)) => {
                if !handle_mpv_event(&mpv, event, &mut st, &event_tx) {
                    break 'worker;
                }
            }
            // libmpv2 returns Err for EndFile when the loader or decoder supplied a negative error.
            Some(Err(libmpv2::Error::Raw(code))) if code <= libmpv2::mpv_error::LoadingFailed => {
                failed_load(&mpv, &mut st, &event_tx);
            }
            Some(Err(err)) => {
                tracing::warn!("libmpv event error: {err:?}");
            }
        }
    }

    let _ = mpv.command("stop", &[]);
}

fn handle_command(
    mpv: &Mpv,
    cmd: MpvCommand,
    st: &mut WorkerTrackState,
    event_tx: &mpsc::UnboundedSender<MpvEvent>,
) -> bool {
    match cmd {
        MpvCommand::LoadTrack {
            load_gen,
            source,
            start_paused,
            start_position_secs,
        } => {
            // Events do not name their song, so none of an earlier song may be left to read.
            st.has_active_track = false;
            while let Some(event) = mpv.wait_event(0.0) {
                if event.is_ok_and(|event| !handle_mpv_event(mpv, event, st, event_tx)) {
                    return false;
                }
            }
            st.load_gen = load_gen;
            st.next = None;
            st.handing_over = false;
            st.current = Some(source.clone());
            st.has_active_track = true;
            st.loading = true;
            st.buffering = false;
            st.paused = start_paused;
            st.awaiting_start = true;
            st.pending_start_seek_secs = start_position_secs.filter(|s| s.is_finite() && *s > 0.0);
            st.pending_seek = None;
            st.position_secs = st.pending_start_seek_secs.unwrap_or(0.0);
            st.duration_secs = 0.0;
            st.telemetry.codec_name = None;
            st.telemetry.sample_rate_hz = None;
            st.telemetry.sample_format = None;
            st.telemetry.bitrate_bps = None;
            st.telemetry.is_local_cache =
                st.current.as_ref().is_some_and(MpvPlaybackSource::is_local);

            let _ = mpv.set_property("pause", start_paused);
            if let Err(err) = mpv.command("loadfile", &[source.uri(), "replace"]) {
                st.loading = false;
                st.has_active_track = false;
                st.awaiting_start = false;
                st.pending_start_seek_secs = None;
                st.current = None;
                st.last_state = st.compute_state();
                tracing::warn!("mpv refused a source: {err:?}");
                let _ = event_tx.send(MpvEvent::Failed {
                    load_gen,
                    failure: PlaybackFailure::Load,
                });
            }
            st.emit_state_if_changed(event_tx);
        }
        MpvCommand::PrefetchNext {
            load_gen,
            track_id,
            source,
        } => {
            if !st.has_active_track || st.load_gen != load_gen {
                return true;
            }
            retain_prefetch(mpv, st, Some(&track_id), event_tx);
            if !st.has_active_track || st.next.is_some() {
                return true;
            }
            if let Err(err) = mpv.command("loadfile", &[source.uri(), "append"]) {
                tracing::debug!("gapless prefetch append failed: {err:?}");
            } else {
                st.next = Some(PrefetchedTrack { track_id, source });
            }
        }
        MpvCommand::RetainPrefetch(keep) => {
            retain_prefetch(mpv, st, keep.as_deref(), event_tx);
        }
        MpvCommand::Play => {
            st.paused = false;
            if let Err(err) = mpv.set_property("pause", false) {
                tracing::warn!("mpv did not resume: {err:?}");
            }
            st.emit_state_if_changed(event_tx);
        }
        MpvCommand::Pause => {
            st.paused = true;
            if let Err(err) = mpv.set_property("pause", true) {
                tracing::warn!("mpv did not pause: {err:?}");
            }
            st.emit_state_if_changed(event_tx);
        }
        MpvCommand::Seek(secs) => {
            if secs.is_finite() {
                let clamped = secs.max(0.0);
                if st.loading {
                    st.pending_start_seek_secs = Some(clamped);
                    st.position_secs = clamped;
                    st.emit_progress(event_tx, true);
                } else {
                    let target = format!("{clamped:.3}");
                    if let Err(err) = mpv.command("seek", &[target.as_str(), "absolute"]) {
                        tracing::debug!("mpv seek failed: {err:?}");
                    } else {
                        st.position_secs = clamped;
                        st.pending_seek = Some((clamped, Instant::now()));
                        st.emit_progress(event_tx, true);
                    }
                }
            }
        }
        MpvCommand::SetVolume(vol) => {
            if vol.is_finite() {
                let mpv_vol = f64::from(vol.clamp(0.0, 1.0) * 100.0);
                let _ = mpv.set_property("volume", mpv_vol);
            }
        }
        MpvCommand::SetMute(muted) => {
            let _ = mpv.set_property("mute", muted);
        }
        MpvCommand::SetReplayGain(mode) => {
            st.telemetry.replaygain_mode = mode;
            if let Err(err) = mpv.set_property("replaygain", mode.as_mpv_value()) {
                tracing::warn!("failed to set replaygain={}: {err:?}", mode.as_mpv_value());
            } else if st.has_active_track {
                let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
            }
        }
        MpvCommand::WatchOutputs => {
            let _ = mpv.observe_property("audio-device-list", Format::String, PROP_OUTPUTS);
        }
        MpvCommand::Stop => {
            st.has_active_track = false;
            st.loading = false;
            st.buffering = false;
            st.next = None;
            st.handing_over = false;
            st.current = None;
            st.awaiting_start = false;
            st.pending_start_seek_secs = None;
            st.pending_seek = None;
            st.position_secs = 0.0;
            st.duration_secs = 0.0;
            let _ = mpv.command("stop", &[]);
            st.emit_state_if_changed(event_tx);
            st.emit_progress(event_tx, true);
        }
        MpvCommand::Shutdown => return false,
    }
    true
}

fn handle_mpv_event(
    mpv: &Mpv,
    event: Event<'_>,
    st: &mut WorkerTrackState,
    event_tx: &mpsc::UnboundedSender<MpvEvent>,
) -> bool {
    match event {
        Event::Shutdown => return false,
        Event::StartFile
        | Event::FileLoaded
        | Event::AudioReconfig
        | Event::PlaybackRestart
        | Event::EndFile(_)
            if !st.has_active_track =>
        {
            return true
        }
        Event::StartFile => {
            st.pending_seek = None;
            st.awaiting_start = false;
            st.loading = true;
            st.emit_state_if_changed(event_tx);
        }
        // A previous file can finish loading after the replacement command was accepted.
        _ if st.awaiting_start => return true,
        Event::FileLoaded => {
            st.loading = false;
            if let Ok(idle) = mpv.get_property::<bool>("core-idle") {
                st.core_idle = idle;
            }
            if let Ok(dur) = mpv.get_property::<f64>("duration") {
                if dur.is_finite() && dur >= 0.0 {
                    st.duration_secs = dur;
                }
            }
            if let Some(seek_to) = st.pending_start_seek_secs.take() {
                let clamped = if st.duration_secs > 0.0 {
                    seek_to.clamp(0.0, (st.duration_secs - 0.1).max(0.0))
                } else {
                    seek_to.max(0.0)
                };
                let target = format!("{clamped:.3}");
                if mpv.command("seek", &[target.as_str(), "absolute"]).is_ok() {
                    st.position_secs = clamped;
                    st.pending_seek = Some((clamped, Instant::now()));
                }
            } else if let Ok(pos) = mpv.get_property::<f64>("time-pos") {
                if pos.is_finite() && pos >= 0.0 {
                    st.position_secs = pos;
                }
            }
            query_telemetry_snapshot(mpv, st);
            let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
            st.emit_progress(event_tx, true);
            st.emit_state_if_changed(event_tx);
        }
        Event::AudioReconfig => {
            st.loading = false;
            query_telemetry_snapshot(mpv, st);
            let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
            st.emit_state_if_changed(event_tx);
        }
        Event::PlaybackRestart => {
            st.loading = false;
            st.pending_seek = None;
            if let Ok(pos) = mpv.get_property::<f64>("time-pos") {
                if pos.is_finite() && pos >= 0.0 {
                    st.position_secs = pos;
                    st.emit_progress(event_tx, true);
                }
            }
            query_telemetry_snapshot(mpv, st);
            let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
            st.emit_state_if_changed(event_tx);
            let _ = event_tx.send(MpvEvent::Ready(st.load_gen));
        }
        Event::EndFile(reason) => {
            st.pending_seek = None;
            if reason == mpv_end_file_reason::Eof {
                if matches!(&st.current, Some(MpvPlaybackSource::Remote(stream)) if stream.failure().is_some())
                {
                    failed_load(mpv, st, event_tx);
                    return true;
                }
                let playlist_count = mpv.get_property::<i64>("playlist-count").unwrap_or(0);
                if st.next.is_none()
                    || playlist_count < 2
                    || mpv.get_property::<i64>("playlist-pos").unwrap_or(-1) < 0
                {
                    finish_track(st, event_tx);
                } else {
                    st.handing_over = true;
                }
            } else if reason == mpv_end_file_reason::Error {
                failed_load(mpv, st, event_tx);
            }
        }
        Event::PropertyChange {
            reply_userdata,
            change,
            ..
        } => match (reply_userdata, change) {
            (PROP_TIME_POS | PROP_DURATION | PROP_PLAYLIST_POS, _) if !st.has_active_track => {}
            (PROP_TIME_POS, PropertyData::Double(pos)) => {
                if pos.is_finite()
                    && pos >= 0.0
                    && accept_time_pos_for_pending_seek(&mut st.pending_seek, pos, Instant::now())
                {
                    st.position_secs = pos;
                    st.emit_progress(event_tx, false);
                }
            }
            (PROP_DURATION, PropertyData::Double(dur)) => {
                if dur.is_finite() && dur >= 0.0 {
                    st.duration_secs = dur;
                    st.emit_progress(event_tx, true);
                }
            }
            (PROP_PAUSE, PropertyData::Flag(paused)) => {
                st.paused = paused;
                st.emit_state_if_changed(event_tx);
            }
            (PROP_CORE_IDLE, PropertyData::Flag(idle)) => {
                st.core_idle = idle;
                st.emit_state_if_changed(event_tx);
            }
            (PROP_PAUSED_FOR_CACHE, PropertyData::Flag(buffering)) => {
                st.buffering = buffering;
                st.emit_state_if_changed(event_tx);
            }
            (PROP_PLAYLIST_POS, PropertyData::Int64(pos)) => {
                // A notification for a removed tail can arrive after a new append.
                if pos == 1 && matches!(mpv.get_property::<i64>("playlist-pos"), Ok(1)) {
                    let Some(next) = st.next.take() else {
                        return true;
                    };
                    st.current = Some(next.source);
                    st.handing_over = false;
                    st.pending_seek = None;
                    st.position_secs = 0.0;
                    let _ = mpv.command("playlist-remove", &["0"]);
                    query_telemetry_snapshot(mpv, st);
                    let _ = event_tx.send(MpvEvent::TrackEnded {
                        load_gen: st.load_gen,
                        state: st.compute_state(),
                        advanced_to: Some(next.track_id),
                    });
                    let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
                }
            }
            (PROP_OUTPUTS, PropertyData::Str(outputs)) => {
                // The first list is the one that is there already.
                if st.outputs.replace(outputs.to_string()).is_some_and(|before| before != outputs) {
                    let _ = event_tx.send(MpvEvent::OutputsChanged);
                }
            }
            (PROP_AUDIO_CODEC, PropertyData::Str(codec)) => {
                if !codec.trim().is_empty() && st.telemetry.codec_name.as_deref() != Some(codec) {
                    st.telemetry.codec_name = Some(codec.to_string());
                    let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
                }
            }
            (PROP_SAMPLE_RATE, PropertyData::Int64(rate)) => {
                if let Ok(hz) = u32::try_from(rate) {
                    if hz > 0 && st.telemetry.sample_rate_hz != Some(hz) {
                        st.telemetry.sample_rate_hz = Some(hz);
                        let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
                    }
                }
            }
            (PROP_SAMPLE_FMT, PropertyData::Str(fmt)) => {
                if !fmt.trim().is_empty() && st.telemetry.sample_format.as_deref() != Some(fmt) {
                    st.telemetry.sample_format = Some(fmt.to_string());
                    let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
                }
            }
            (PROP_BITRATE, PropertyData::Int64(bps)) => {
                if let Ok(b) = u64::try_from(bps) {
                    if b > 0 && st.telemetry.bitrate_bps != Some(b) {
                        st.telemetry.bitrate_bps = Some(b);
                        let _ = event_tx.send(MpvEvent::Telemetry(st.telemetry.clone()));
                    }
                }
            }
            _ => {}
        },
        _ => {}
    }
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;

    /// Generates a valid uncompressed PCM 16-bit 44.1kHz stereo WAV file of silence.
    pub(crate) fn write_silent_wav(path: &std::path::Path, duration_secs: u32) {
        let sample_rate: u32 = 44_100;
        let channels: u16 = 2;
        let bits_per_sample: u16 = 16;
        let byte_rate = sample_rate * u32::from(channels) * u32::from(bits_per_sample / 8);
        let block_align = channels * (bits_per_sample / 8);
        let data_size = byte_rate * duration_secs;
        let chunk_size = 36 + data_size;

        let mut file = std::fs::File::create(path).expect("create wav");
        file.write_all(b"RIFF").unwrap();
        file.write_all(&chunk_size.to_le_bytes()).unwrap();
        file.write_all(b"WAVE").unwrap();
        file.write_all(b"fmt ").unwrap();
        file.write_all(&16u32.to_le_bytes()).unwrap();
        file.write_all(&1u16.to_le_bytes()).unwrap(); // PCM
        file.write_all(&channels.to_le_bytes()).unwrap();
        file.write_all(&sample_rate.to_le_bytes()).unwrap();
        file.write_all(&byte_rate.to_le_bytes()).unwrap();
        file.write_all(&block_align.to_le_bytes()).unwrap();
        file.write_all(&bits_per_sample.to_le_bytes()).unwrap();
        file.write_all(b"data").unwrap();
        file.write_all(&data_size.to_le_bytes()).unwrap();
        file.write_all(&vec![0u8; data_size as usize]).unwrap();
        file.flush().unwrap();
    }

    #[test]
    fn an_output_that_comes_or_goes_is_told_after_the_first_list() {
        let options = MpvInitOptions { audio_output: Some("null".into()), ..Default::default() };
        let mpv = init_mpv_handle(&options).expect("init headless mpv");
        let mut st = WorkerTrackState::new(ReplayGainMode::Off);
        let (tx, mut rx) = mpsc::unbounded_channel();
        for (outputs, told) in [("[a]", false), ("[a]", false), ("[a,b]", true), ("[a]", true)] {
            let change = Event::PropertyChange {
                name: "audio-device-list",
                change: PropertyData::Str(outputs),
                reply_userdata: PROP_OUTPUTS,
            };
            handle_mpv_event(&mpv, change, &mut st, &tx);
            assert_eq!(rx.try_recv().ok(), told.then_some(MpvEvent::OutputsChanged), "{outputs}");
        }
    }

    #[test]
    fn telemetry_property_repeats_emit_no_telemetry_event() {
        fn feed(
            mpv: &Mpv,
            st: &mut WorkerTrackState,
            tx: &mpsc::UnboundedSender<MpvEvent>,
            reply_userdata: u64,
            change: PropertyData<'_>,
        ) {
            handle_mpv_event(
                mpv,
                Event::PropertyChange {
                    name: "telemetry",
                    change,
                    reply_userdata,
                },
                st,
                tx,
            );
        }

        fn feed_all(
            mpv: &Mpv,
            st: &mut WorkerTrackState,
            tx: &mpsc::UnboundedSender<MpvEvent>,
            bitrate_bps: i64,
        ) {
            feed(mpv, st, tx, PROP_AUDIO_CODEC, PropertyData::Str("opus"));
            feed(mpv, st, tx, PROP_SAMPLE_RATE, PropertyData::Int64(48_000));
            feed(mpv, st, tx, PROP_SAMPLE_FMT, PropertyData::Str("floatp"));
            feed(mpv, st, tx, PROP_BITRATE, PropertyData::Int64(bitrate_bps));
        }

        fn drain(rx: &mut mpsc::UnboundedReceiver<MpvEvent>) -> Vec<MpvEvent> {
            std::iter::from_fn(|| rx.try_recv().ok()).collect()
        }

        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".to_string()),
            replaygain: ReplayGainMode::Track,
            initial_volume: 1.0,
        })
        .expect("init headless mpv");
        let mut st = WorkerTrackState::new(ReplayGainMode::Track);
        let (event_tx, mut event_rx) = mpsc::unbounded_channel();

        feed_all(&mpv, &mut st, &event_tx, 160_000);
        assert_eq!(drain(&mut event_rx).len(), 4);

        // Identical codec, sample rate, format and bitrate values are no-ops.
        feed_all(&mpv, &mut st, &event_tx, 160_000);
        assert!(drain(&mut event_rx).is_empty());

        // Only the property that changed emits, carrying the updated snapshot.
        feed_all(&mpv, &mut st, &event_tx, 148_000);
        assert_eq!(st.telemetry.bitrate_bps, Some(148_000));
        assert_eq!(
            drain(&mut event_rx),
            vec![MpvEvent::Telemetry(st.telemetry.clone())]
        );
    }

    #[test]
    fn formats_lossless_and_lossy_codec_badges_cleanly() {
        let flac_hires = AudioTelemetry {
            codec_name: Some("flac".into()),
            sample_rate_hz: Some(96_000),
            sample_format: Some("s32p".into()),
            bitrate_bps: Some(2_840_000),
            replaygain_mode: ReplayGainMode::Track,
            is_local_cache: true,
        };
        assert_eq!(
            flac_hires.format_codec_badge().as_deref(),
            Some("FLAC · 24/96")
        );
        assert!(flac_hires.format_signal_chain().contains("2840 kbps"));
        assert!(flac_hires.format_signal_chain().contains("Cached offline"));

        let flac_cd = AudioTelemetry {
            codec_name: Some("flac".into()),
            sample_rate_hz: Some(44_100),
            sample_format: Some("s16p".into()),
            bitrate_bps: Some(910_000),
            replaygain_mode: ReplayGainMode::Album,
            is_local_cache: false,
        };
        assert_eq!(
            flac_cd.format_codec_badge().as_deref(),
            Some("FLAC · 16/44.1")
        );

        let opus = AudioTelemetry {
            codec_name: Some("opus".into()),
            sample_rate_hz: Some(48_000),
            sample_format: Some("floatp".into()),
            bitrate_bps: Some(160_000),
            replaygain_mode: ReplayGainMode::Track,
            is_local_cache: false,
        };
        assert_eq!(opus.format_codec_badge().as_deref(), Some("OPUS 160"));
    }

    #[test]
    fn pending_seek_suppresses_stale_time_pos_until_arrival_or_timeout() {
        let t0 = Instant::now();
        let mut pending = Some((120.0, t0));

        // Stale pre-seek tick far from target is suppressed while within timeout.
        assert!(!accept_time_pos_for_pending_seek(
            &mut pending,
            12.4,
            t0 + Duration::from_millis(200),
        ));
        assert!(pending.is_some());

        // Tick within 1.0s of target lands and clears pending_seek.
        assert!(accept_time_pos_for_pending_seek(
            &mut pending,
            120.6,
            t0 + Duration::from_millis(350),
        ));
        assert!(pending.is_none());

        // Subsequent normal ticks pass through directly.
        assert!(accept_time_pos_for_pending_seek(
            &mut pending,
            121.0,
            t0 + Duration::from_millis(750),
        ));

        // Timeout (2s) also clears pending_seek even if position never landed near target.
        let mut pending_timeout = Some((180.0, t0));
        assert!(!accept_time_pos_for_pending_seek(
            &mut pending_timeout,
            5.0,
            t0 + Duration::from_millis(1900),
        ));
        assert!(accept_time_pos_for_pending_seek(
            &mut pending_timeout,
            5.2,
            t0 + Duration::from_secs(2),
        ));
        assert!(pending_timeout.is_none());
    }

    #[test]
    fn replaygain_modes_map_to_expected_mpv_values() {
        assert_eq!(ReplayGainMode::Track.as_mpv_value(), "track");
        assert_eq!(ReplayGainMode::Album.as_mpv_value(), "album");
        assert_eq!(ReplayGainMode::Off.as_mpv_value(), "no");
        assert_eq!(ReplayGainMode::Track.cycle(), ReplayGainMode::Album);
        assert_eq!(ReplayGainMode::Album.cycle(), ReplayGainMode::Off);
        assert_eq!(ReplayGainMode::Off.cycle(), ReplayGainMode::Track);
    }

    #[tokio::test]
    async fn headless_libmpv_loads_wav_with_start_position_reports_telemetry_and_shuts_down() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let wav_path = tmp.path().join("silence.wav");
        write_silent_wav(&wav_path, 3);

        let mut engine =
            MpvEngine::new_headless(ReplayGainMode::Track).expect("init real libmpv 2.x");
        let mut events = engine.take_events().expect("event receiver");

        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 1,
                source: MpvPlaybackSource::LocalFile {
                    path: wav_path.display().to_string(),
                },
                start_paused: false,
                start_position_secs: Some(1.5),
            })
            .expect("send load");

        let mut saw_duration = false;
        let mut saw_start_seek = false;
        let mut saw_telemetry = false;
        let mut saw_playing = false;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline
            && !(saw_duration && saw_start_seek && saw_telemetry && saw_playing)
        {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), events.recv()).await
            {
                match ev {
                    MpvEvent::Progress {
                        load_gen,
                        position_secs,
                        duration_secs,
                    } => {
                        assert_eq!(load_gen, 1);
                        if duration_secs >= 2.5 {
                            saw_duration = true;
                        }
                        if position_secs >= 1.2 {
                            saw_start_seek = true;
                        }
                    }
                    MpvEvent::Telemetry(t) => {
                        if t.sample_rate_hz == Some(44_100) && t.codec_name.is_some() {
                            saw_telemetry = true;
                        }
                    }
                    MpvEvent::StateChanged(MpvPlaybackState::Playing, _) => {
                        saw_playing = true;
                    }
                    MpvEvent::Failed { failure, .. } => panic!("unexpected failure: {failure:?}"),
                    _ => {}
                }
            }
        }

        assert!(saw_duration, "expected libmpv to report ~3s WAV duration");
        assert!(
            saw_start_seek,
            "expected libmpv to honor start_position_secs >= 1.2s"
        );
        assert!(
            saw_telemetry,
            "expected libmpv to report 44.1kHz PCM telemetry"
        );
        assert!(saw_playing, "expected libmpv to enter Playing state");

        engine.send_command(MpvCommand::Pause).unwrap();
        let mut saw_paused = false;
        let pause_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while tokio::time::Instant::now() < pause_deadline && !saw_paused {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(250), events.recv()).await
            {
                if matches!(ev, MpvEvent::StateChanged(MpvPlaybackState::Paused, _)) {
                    saw_paused = true;
                }
            }
        }
        assert!(saw_paused, "expected libmpv to transition to Paused");

        // Saturate command queue to verify atomic shutdown_flag NEVER deadlocks!
        for _ in 0..80 {
            let _ = engine.send_command(MpvCommand::SetVolume(0.5));
        }
        engine.shutdown();
    }

    #[test]
    fn stale_file_loaded_cannot_consume_the_replacement_seek() {
        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".into()),
            ..Default::default()
        })
        .unwrap();
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut st = WorkerTrackState::new(ReplayGainMode::Off);
        st.has_active_track = true;
        st.awaiting_start = true;
        st.loading = true;
        st.pending_start_seek_secs = Some(42.0);
        st.position_secs = 42.0;
        for event in [
            Event::FileLoaded,
            Event::AudioReconfig,
            Event::PlaybackRestart,
        ] {
            handle_mpv_event(&mpv, event, &mut st, &tx);
        }
        assert!(st.loading);
        assert_eq!(st.position_secs, 42.0);
        assert_eq!(st.pending_start_seek_secs, Some(42.0));
        assert!(rx.try_recv().is_err());
        handle_mpv_event(&mpv, Event::StartFile, &mut st, &tx);
        handle_mpv_event(&mpv, Event::FileLoaded, &mut st, &tx);
        assert_eq!(st.pending_start_seek_secs, None);
    }

    #[test]
    fn gapless_queue_edit_removes_old_tail_before_new_source_is_ready() {
        let tmp = tempfile::tempdir().unwrap();
        let source = |name: &str| {
            let file = tmp.path().join(name);
            write_silent_wav(&file, 1);
            MpvPlaybackSource::LocalFile {
                path: file.display().to_string(),
            }
        };
        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".into()),
            ..Default::default()
        })
        .unwrap();
        let mut st = WorkerTrackState::new(ReplayGainMode::Off);
        let (tx, _rx) = mpsc::unbounded_channel();
        let count = || mpv.get_property::<i64>("playlist-count").unwrap();
        handle_command(
            &mpv,
            MpvCommand::LoadTrack {
                load_gen: 4,
                source: source("a.wav"),
                start_paused: true,
                start_position_secs: None,
            },
            &mut st,
            &tx,
        );
        handle_mpv_event(&mpv, Event::StartFile, &mut st, &tx);
        let append = |load_gen, id: &str| MpvCommand::PrefetchNext {
            load_gen,
            track_id: id.into(),
            source: source(&format!("{id}.wav")),
        };
        handle_command(&mpv, append(4, "b"), &mut st, &tx);
        assert_eq!(count(), 2);
        handle_command(
            &mpv,
            MpvCommand::RetainPrefetch(Some("b".into())),
            &mut st,
            &tx,
        );
        assert_eq!(count(), 2);
        handle_command(
            &mpv,
            MpvCommand::RetainPrefetch(Some("c".into())),
            &mut st,
            &tx,
        );
        assert_eq!(count(), 1);
        assert!(st.has_active_track);
        assert!(st.next.is_none());
        handle_command(&mpv, append(3, "old"), &mut st, &tx);
        assert_eq!(count(), 1);
        handle_command(&mpv, append(4, "c"), &mut st, &tx);
        handle_mpv_event(
            &mpv,
            Event::PropertyChange {
                name: "playlist-pos",
                change: PropertyData::Int64(1),
                reply_userdata: PROP_PLAYLIST_POS,
            },
            &mut st,
            &tx,
        );
        assert_eq!(count(), 2);
        assert_eq!(st.next.as_ref().unwrap().track_id, "c");
    }

    #[test]
    fn a_next_song_that_fails_at_once_does_not_count_as_the_song_before() {
        let tmp = tempfile::tempdir().unwrap();
        let source = |name: &str| MpvPlaybackSource::LocalFile {
            path: tmp.path().join(name).display().to_string(),
        };
        write_silent_wav(&tmp.path().join("a.wav"), 1);
        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".into()),
            ..Default::default()
        })
        .unwrap();
        let mut st = WorkerTrackState::new(ReplayGainMode::Off);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let load = MpvCommand::LoadTrack {
            load_gen: 4,
            source: source("a.wav"),
            start_paused: true,
            start_position_secs: None,
        };
        handle_command(&mpv, load, &mut st, &tx);
        handle_mpv_event(&mpv, Event::StartFile, &mut st, &tx);
        let next = MpvCommand::PrefetchNext {
            load_gen: 4,
            track_id: "b".into(),
            source: source("missing.wav"),
        };
        handle_command(&mpv, next, &mut st, &tx);
        while rx.try_recv().is_ok() {}

        handle_mpv_event(&mpv, Event::EndFile(mpv_end_file_reason::Eof), &mut st, &tx);
        assert!(rx.try_recv().is_err(), "mpv goes on with the next song");
        failed_load(&mpv, &mut st, &tx);
        let reports: Vec<_> = std::iter::from_fn(|| rx.try_recv().ok()).collect();
        assert!(
            reports.iter().any(|report| matches!(
                report,
                MpvEvent::TrackEnded { load_gen: 4, advanced_to: None, .. }
            )),
            "{reports:?}"
        );
        assert!(
            !reports.iter().any(|report| matches!(report, MpvEvent::Failed { .. })),
            "{reports:?}"
        );
    }

    #[test]
    fn a_next_song_that_failed_unheard_does_not_count_as_the_song_chosen_instead() {
        let tmp = tempfile::tempdir().unwrap();
        let source = |name: &str| MpvPlaybackSource::LocalFile {
            path: tmp.path().join(name).display().to_string(),
        };
        write_silent_wav(&tmp.path().join("a.wav"), 1);
        write_silent_wav(&tmp.path().join("c.wav"), 1);
        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".into()),
            ..Default::default()
        })
        .unwrap();
        let mut st = WorkerTrackState::new(ReplayGainMode::Off);
        let (tx, mut rx) = mpsc::unbounded_channel();
        let deadline = Instant::now() + Duration::from_secs(30);
        let read_one = |st: &mut WorkerTrackState| {
            assert!(Instant::now() < deadline, "mpv never got there");
            match mpv.wait_event(0.02) {
                Some(Ok(event)) => {
                    handle_mpv_event(&mpv, event, st, &tx);
                }
                Some(Err(libmpv2::Error::Raw(code)))
                    if code <= libmpv2::mpv_error::LoadingFailed =>
                {
                    failed_load(&mpv, st, &tx);
                }
                _ => {}
            }
        };
        let load = |load_gen, name| MpvCommand::LoadTrack {
            load_gen,
            source: source(name),
            start_paused: false,
            start_position_secs: None,
        };
        handle_command(&mpv, load(4, "a.wav"), &mut st, &tx);
        while st.awaiting_start {
            read_one(&mut st);
        }
        let next = MpvCommand::PrefetchNext {
            load_gen: 4,
            track_id: "b".into(),
            source: source("missing.wav"),
        };
        handle_command(&mpv, next, &mut st, &tx);
        // mpv ends the first song, starts the next one and gives up on it, all of it unread.
        while !mpv.get_property::<bool>("idle-active").unwrap() {
            assert!(Instant::now() < deadline, "mpv never gave up");
            std::thread::sleep(Duration::from_millis(5));
        }

        handle_command(&mpv, MpvCommand::RetainPrefetch(None), &mut st, &tx);
        handle_command(&mpv, load(5, "c.wav"), &mut st, &tx);
        loop {
            read_one(&mut st);
            while let Ok(report) = rx.try_recv() {
                match report {
                    MpvEvent::Ready(5) => return,
                    MpvEvent::Failed { load_gen, failure } => {
                        panic!("load {load_gen} failed: {failure:?}")
                    }
                    _ => {}
                }
            }
        }
    }

    #[tokio::test]
    async fn headless_libmpv_gapless_prefetches_and_advances_to_second_wav() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let wav1 = tmp.path().join("track1.wav");
        let wav2 = tmp.path().join("track2.wav");
        write_silent_wav(&wav1, 1);
        write_silent_wav(&wav2, 1);

        let mut engine =
            MpvEngine::new_headless(ReplayGainMode::Track).expect("init real libmpv 2.x");
        let mut events = engine.take_events().expect("event receiver");

        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 1,
                source: MpvPlaybackSource::LocalFile {
                    path: wav1.display().to_string(),
                },
                start_paused: false,
                start_position_secs: None,
            })
            .unwrap();
        engine
            .send_command(MpvCommand::PrefetchNext {
                load_gen: 1,
                track_id: "second".into(),
                source: MpvPlaybackSource::LocalFile {
                    path: wav2.display().to_string(),
                },
            })
            .unwrap();

        let mut saw_gapless_advance = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline && !saw_gapless_advance {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), events.recv()).await
            {
                if matches!(
                    ev,
                    MpvEvent::TrackEnded {
                        load_gen: 1, advanced_to: Some(ref id), ..
                    } if id == "second"
                ) {
                    saw_gapless_advance = true;
                }
            }
        }
        assert!(
            saw_gapless_advance,
            "expected libmpv to gaplessly transition from track1.wav to prefetched track2.wav"
        );
        engine.shutdown();
    }

    #[test]
    fn headless_libmpv_checks_certificates_and_has_no_global_auth() {
        let mpv = init_mpv_handle(&MpvInitOptions {
            audio_output: Some("null".into()),
            ..Default::default()
        })
        .unwrap();
        assert!(mpv.get_property::<bool>("tls-verify").unwrap());
        assert_eq!(
            mpv.get_property::<String>("http-header-fields").unwrap(),
            ""
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn headless_libmpv_interrupts_a_stalled_open_on_stop() {
        use tokio::io::AsyncReadExt;
        let dir = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let core = stream::tests::test_core(dir.path(), &base).await;
        let mut engine = MpvEngine::new_headless(ReplayGainMode::Off).unwrap();
        let mut events = engine.take_events().unwrap();
        let source = MpvPlaybackSource::remote(
            &core,
            format!("{base}/api/navidrome-proxy/rest/stream?u=test&id=1"),
            true,
        );
        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 1,
                source,
                start_paused: false,
                start_position_secs: None,
            })
            .unwrap();
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(3), listener.accept())
            .await
            .unwrap()
            .unwrap();
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        engine.send_command(MpvCommand::Stop).unwrap();
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut loading = false;
            while let Some(event) = events.recv().await {
                match event {
                    MpvEvent::StateChanged(MpvPlaybackState::Loading, _) => loading = true,
                    MpvEvent::StateChanged(MpvPlaybackState::Idle, _) if loading => break,
                    _ => {}
                }
            }
            assert_eq!(socket.read(&mut [0u8; 1]).await.unwrap(), 0);
        })
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn headless_libmpv_releases_a_failed_load() {
        let dir = tempfile::tempdir().unwrap();
        let mut engine = MpvEngine::new_headless(ReplayGainMode::Off).unwrap();
        let mut events = engine.take_events().unwrap();
        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 1,
                source: MpvPlaybackSource::LocalFile {
                    path: dir.path().join("missing.wav").display().to_string(),
                },
                start_paused: false,
                start_position_secs: None,
            })
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(event) = events.recv().await {
                match event {
                    MpvEvent::StateChanged(state, _) => assert_ne!(state, MpvPlaybackState::Idle),
                    MpvEvent::Failed { load_gen, failure } => {
                        assert_eq!((load_gen, failure), (1, PlaybackFailure::Load));
                        return;
                    }
                    _ => {}
                }
            }
            panic!("mpv did not report failure");
        })
        .await
        .unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn headless_libmpv_names_the_cause_of_a_refused_stream() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = tempfile::tempdir().unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let core = stream::tests::test_core(dir.path(), &base).await;
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&asked);
        let server = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                count.fetch_add(1, Ordering::SeqCst);
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                socket
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .await
                    .unwrap();
            }
        });
        let mut engine = MpvEngine::new_headless(ReplayGainMode::Off).unwrap();
        let mut events = engine.take_events().unwrap();
        let url = format!("{base}/api/navidrome-proxy/rest/stream?u=test&id=1");
        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 7,
                source: MpvPlaybackSource::remote(&core, url, true),
                start_paused: false,
                start_position_secs: Some(61.0),
            })
            .unwrap();
        let failed = tokio::time::timeout(Duration::from_secs(5), async {
            while let Some(event) = events.recv().await {
                if let MpvEvent::Failed { load_gen, failure } = event {
                    return Some((load_gen, failure));
                }
            }
            None
        });
        assert_eq!(failed.await.unwrap(), Some((7, PlaybackFailure::Server)));
        assert_eq!(asked.load(Ordering::SeqCst), 1, "one attempt asks once");
        server.abort();
    }

    #[tokio::test]
    async fn headless_libmpv_authenticated_stream_and_local_gapless_e2e() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let tmp = tempfile::tempdir().expect("tempdir");
        let wav_local = tmp.path().join("local.wav");
        let wav_http_file = tmp.path().join("http.wav");
        write_silent_wav(&wav_local, 1);
        write_silent_wav(&wav_http_file, 1);
        let wav_bytes = Arc::new(std::fs::read(&wav_http_file).expect("read wav"));
        let seen_auth_ok = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let srv_bytes = wav_bytes.clone();
        let srv_ok = seen_auth_ok.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let bytes = srv_bytes.clone();
                let ok_count = srv_ok.clone();
                tokio::spawn(async move {
                    let mut req_buf = Vec::new();
                    let mut tmp = [0u8; 1024];
                    while !req_buf.windows(4).any(|w| w == b"\r\n\r\n") {
                        match sock.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => {
                                req_buf.extend_from_slice(&tmp[..n]);
                                if req_buf.len() > 16_384 {
                                    return;
                                }
                            }
                        }
                    }
                    let req = String::from_utf8_lossy(&req_buf);
                    let has_cookie = req
                        .lines()
                        .any(|l| l.trim().eq_ignore_ascii_case("cookie: auth_token=mpv-e2e"));
                    if !has_cookie {
                        let _ = sock
                            .write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                        return;
                    }
                    ok_count.fetch_add(1, Ordering::SeqCst);

                    let total = bytes.len();
                    let range_hdr = req.lines().find_map(|l| {
                        let (k, v) = l.split_once(':')?;
                        k.trim()
                            .eq_ignore_ascii_case("range")
                            .then(|| v.trim().to_string())
                    });
                    if let Some(range) =
                        range_hdr.and_then(|r| r.strip_prefix("bytes=").map(str::to_string))
                    {
                        let (start_s, end_s) = range.split_once('-').unwrap_or(("0", ""));
                        let start: usize =
                            start_s.parse().unwrap_or(0).min(total.saturating_sub(1));
                        let end: usize = if end_s.is_empty() {
                            total.saturating_sub(1)
                        } else {
                            end_s
                                .parse()
                                .unwrap_or(total.saturating_sub(1))
                                .min(total.saturating_sub(1))
                        };
                        let slice = &bytes[start..=end];
                        let resp_head = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Type: audio/wav\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                            slice.len()
                        );
                        let _ = sock.write_all(resp_head.as_bytes()).await;
                        let _ = sock.write_all(slice).await;
                    } else {
                        let resp_head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {total}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n"
                        );
                        let _ = sock.write_all(resp_head.as_bytes()).await;
                        let _ = sock.write_all(&bytes).await;
                    }
                    let _ = sock.shutdown().await;
                });
            }
        });

        let base = format!("http://{addr}");
        let stream_url = format!("{base}/api/navidrome-proxy/rest/stream?u=test&id=1");
        let core = stream::tests::test_core(tmp.path(), &base).await;

        let mut engine =
            MpvEngine::new_headless(ReplayGainMode::Track).expect("init real libmpv 2.x");
        let mut events = engine.take_events().expect("event receiver");

        // LocalFile -> PrefetchNext(authenticated StreamUrl)
        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 1,
                source: MpvPlaybackSource::LocalFile {
                    path: wav_local.display().to_string(),
                },
                start_paused: false,
                start_position_secs: None,
            })
            .unwrap();
        engine
            .send_command(MpvCommand::PrefetchNext {
                load_gen: 1,
                track_id: "second".into(),
                source: MpvPlaybackSource::remote(&core, stream_url.clone(), true),
            })
            .unwrap();

        let mut saw_advance = false;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline && !saw_advance {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), events.recv()).await
            {
                match ev {
                    MpvEvent::TrackEnded {
                        load_gen: 1,
                        advanced_to: Some(ref id),
                        ..
                    } if id == "second" => saw_advance = true,
                    MpvEvent::Failed { failure, .. } => panic!("unexpected failure: {failure:?}"),
                    _ => {}
                }
            }
        }
        assert!(
            saw_advance,
            "expected gapless advance from LocalFile to authenticated StreamUrl"
        );
        assert!(
            seen_auth_ok.load(Ordering::SeqCst) >= 1,
            "expected authenticated HTTP stream request to carry cookie"
        );

        // Authenticated StreamUrl -> PrefetchNext(LocalFile)
        engine
            .send_command(MpvCommand::LoadTrack {
                load_gen: 2,
                source: MpvPlaybackSource::remote(&core, stream_url, true),
                start_paused: false,
                start_position_secs: None,
            })
            .unwrap();
        engine
            .send_command(MpvCommand::PrefetchNext {
                load_gen: 2,
                track_id: "third".into(),
                source: MpvPlaybackSource::LocalFile {
                    path: wav_local.display().to_string(),
                },
            })
            .unwrap();

        let mut saw_second_advance = false;
        let deadline2 = tokio::time::Instant::now() + Duration::from_secs(6);
        while tokio::time::Instant::now() < deadline2 && !saw_second_advance {
            if let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(500), events.recv()).await
            {
                match ev {
                    MpvEvent::TrackEnded {
                        load_gen: 2,
                        advanced_to: Some(ref id),
                        ..
                    } if id == "third" => saw_second_advance = true,
                    MpvEvent::Failed { failure, .. } => panic!("unexpected failure: {failure:?}"),
                    _ => {}
                }
            }
        }
        assert!(
            saw_second_advance,
            "expected gapless advance from authenticated StreamUrl to LocalFile"
        );
        engine.shutdown();
    }
}
