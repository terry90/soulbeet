(() => {
  "use strict";
  if (typeof window === "undefined" || window.__soulbeetAudio) return;

  const ARTWORK_EMPTY = [];
  const MAX_LINEAR_GAIN = 4.0;
  const POSITION_PUSH_THROTTLE_MS = 1500;
  const NEAR_END_PREEMPT_SECS = 0.35;
  const MIN_BOUNDARY_DURATION_SECS = 1.5;
  const MAX_FALLBACK_TRACK_IDS = 256;

  const UNSUPPORTED_SUFFIXES = new Set([
    "wma",
    "wv",
    "ape",
    "mpc",
    "dsf",
    "dff",
    "tak",
    "tta",
    "shn",
  ]);

  const UNSUPPORTED_MIMES = new Set([
    "audio/x-ms-wma",
    "audio/x-wavpack",
    "audio/x-ape",
    "audio/x-musepack",
    "audio/x-dsf",
    "audio/x-dff",
  ]);

  const PROBES_MP3 = ["audio/mpeg"];
  const PROBES_MP4 = ['audio/mp4; codecs="mp4a.40.2"', "audio/mp4", "audio/aac"];
  const PROBES_ALAC = ['audio/mp4; codecs="alac"'];
  const PROBES_FLAC = ["audio/flac", "audio/x-flac"];
  const PROBES_WAV = ["audio/wav", "audio/x-wav"];
  const PROBES_AIFF = ["audio/aiff", "audio/x-aiff"];
  const PROBES_OGG = ['audio/ogg; codecs="vorbis"'];
  const PROBES_OPUS = ['audio/ogg; codecs="opus"'];
  const PROBES_WEBM = ['audio/webm; codecs="opus"', 'audio/webm; codecs="vorbis"'];

  const SUFFIX_PROBES = {
    mp3: PROBES_MP3,
    m4a: PROBES_MP4,
    mp4: PROBES_MP4,
    m4b: PROBES_MP4,
    aac: PROBES_MP4,
    alac: PROBES_ALAC,
    flac: PROBES_FLAC,
    wav: PROBES_WAV,
    aiff: PROBES_AIFF,
    aif: PROBES_AIFF,
    ogg: PROBES_OGG,
    oga: PROBES_OGG,
    opus: PROBES_OPUS,
    webm: PROBES_WEBM,
  };

  const MIME_PROBES = {
    "audio/mpeg": PROBES_MP3,
    "audio/mp4": PROBES_MP4,
    "audio/x-m4a": PROBES_MP4,
    "audio/aac": PROBES_MP4,
    "audio/alac": PROBES_ALAC,
    "audio/x-alac": PROBES_ALAC,
    "audio/flac": PROBES_FLAC,
    "audio/x-flac": PROBES_FLAC,
    "audio/wav": PROBES_WAV,
    "audio/x-wav": PROBES_WAV,
    "audio/wave": PROBES_WAV,
    "audio/aiff": PROBES_AIFF,
    "audio/x-aiff": PROBES_AIFF,
    "audio/ogg": PROBES_OGG,
    "audio/opus": PROBES_OPUS,
    "audio/webm": PROBES_WEBM,
  };

  function isFormatNativelyPlayable(audioEl, suffix, contentType) {
    const normSuffix =
      typeof suffix === "string" ? suffix.trim().replace(/^\.+/, "").toLowerCase() : "";
    const rawContentType = typeof contentType === "string" ? contentType.trim() : "";
    const normMime = rawContentType
      ? rawContentType.split(";")[0].trim().toLowerCase()
      : "";

    if (normSuffix && UNSUPPORTED_SUFFIXES.has(normSuffix)) {
      return false;
    }

    // Prefer explicit suffix over generic contentType because Navidrome reports
    // audio/ogg for both .ogg and .opus and application/octet-stream for .wv/.ape.
    let probes = normSuffix ? SUFFIX_PROBES[normSuffix] : undefined;
    if (!probes) {
      if (normMime && UNSUPPORTED_MIMES.has(normMime)) {
        return false;
      }
      if (!normSuffix && rawContentType.includes(";")) {
        probes = [rawContentType];
      } else {
        probes = normMime ? MIME_PROBES[normMime] : undefined;
      }
    }

    if (!probes) {
      return true;
    }

    if (!audioEl || typeof audioEl.canPlayType !== "function") {
      return true;
    }

    for (let i = 0; i < probes.length; i += 1) {
      try {
        const res = audioEl.canPlayType(probes[i]);
        if (typeof res === "string" && res.length > 0) {
          return true;
        }
      } catch (_) {}
    }
    return false;
  }

  function clamp(val, min, max) {
    if (!Number.isFinite(val)) return min;
    return Math.min(max, Math.max(min, val));
  }

  function detectIosWebKit() {
    if (typeof navigator === "undefined") return false;
    const ua = navigator.userAgent || "";
    const platform = navigator.platform || "";
    const maxTouch = navigator.maxTouchPoints || 0;
    if (/iP(hone|ad|od)/i.test(ua)) return true;
    // iPadOS 13+ desktop mode reports MacIntel with touch points > 1.
    if (platform === "MacIntel" && maxTouch > 1) return true;
    return false;
  }

  function isSameOriginUrl(url) {
    if (!url || typeof url !== "string") return false;
    const trimmed = url.trim();
    if (!trimmed) return false;
    if (trimmed.startsWith("/") && !trimmed.startsWith("//")) return true;
    try {
      const origin = window.location && window.location.origin;
      if (!origin) return false;
      return new URL(trimmed, origin).origin === origin;
    } catch (_) {
      return false;
    }
  }

  function perfNow() {
    if (typeof performance !== "undefined" && typeof performance.now === "function") {
      return performance.now();
    }
    return Date.now();
  }

  function isNotAllowedError(err) {
    return Boolean(err && typeof err === "object" && err.name === "NotAllowedError");
  }

  function isAbortError(err) {
    return Boolean(err && typeof err === "object" && err.name === "AbortError");
  }

  function isNotSupportedError(err) {
    return Boolean(err && typeof err === "object" && err.name === "NotSupportedError");
  }

  function scheduleMicrotask(fn) {
    if (typeof queueMicrotask === "function") {
      queueMicrotask(fn);
    } else {
      Promise.resolve().then(fn);
    }
  }

  function createAudioEngine(onEvent, options) {
    const opts = options || {};
    const isIos = typeof opts.isIos === "boolean" ? opts.isIos : detectIosWebKit();

    let destroyed = false;
    let internalGen = 0;
    let mediaAttemptSeq = 0;

    // Active and pre-resolved next track state.
    let currentTrack = null;
    let nextTrack = null;
    let repeatOne = false;
    let remoteControlled = false;
    let pendingSeekSecs = null;
    let pendingAutoplayGen = null;
    const fallbackTrackIds = new Set();

    function rememberFallbackTrackId(trackId) {
      if (!trackId) return;
      if (!fallbackTrackIds.has(trackId)) {
        fallbackTrackIds.add(trackId);
        if (fallbackTrackIds.size > MAX_FALLBACK_TRACK_IDS) {
          const oldest = fallbackTrackIds.values().next().value;
          if (oldest !== undefined) {
            fallbackTrackIds.delete(oldest);
          }
        }
      }
    }

    function normalizeNextTrackSpec(spec) {
      if (!spec) return null;
      return {
        trackId: spec.trackId || "",
        url: spec.url || "",
        fallbackUrl: typeof spec.fallbackUrl === "string" ? spec.fallbackUrl.trim() : "",
        suffix: typeof spec.suffix === "string" ? spec.suffix : "",
        contentType: typeof spec.contentType === "string" ? spec.contentType : "",
        title: spec.title || "",
        artist: spec.artist || "",
        album: spec.album || "",
        artwork: Array.isArray(spec.artwork) ? spec.artwork : ARTWORK_EMPTY,
        duration: Number.isFinite(spec.duration) ? spec.duration : 0,
        isDiscovery: Boolean(spec.isDiscovery),
        rgLinear: Number.isFinite(spec.rgLinear) ? spec.rgLinear : 1.0,
      };
    }

    function resolvePlaybackUrl(spec) {
      const rawUrl = (spec && spec.url) || "";
      const fallbackUrl =
        spec && typeof spec.fallbackUrl === "string" ? spec.fallbackUrl.trim() : "";
      const trackId = (spec && spec.trackId) || "";
      if (
        fallbackUrl &&
        fallbackUrl !== rawUrl &&
        (fallbackTrackIds.has(trackId) ||
          !isFormatNativelyPlayable(audio, spec.suffix, spec.contentType))
      ) {
        return { activeUrl: fallbackUrl, usingFallback: true };
      }
      return { activeUrl: rawUrl, usingFallback: false };
    }

    // Boundary and seek tracking (for iOS loop=true wrap detection).
    let hasPlayedCurrent = false;
    let lastTimeSecs = 0;
    let lastTimeupdatePerfMs = 0;
    let ignoreWrapUntilSeeked = false;
    let bufferingActive = false;

    // Gain / Web Audio state (desktop-only lazy GainNode).
    let userVolume = 1.0;
    let userMuted = false;
    let currentRgLinear = 1.0;
    let replayGainActive = false;
    let gainStage = "uninit"; // "uninit" | "pending" | "active" | "unavailable"
    let audioCtx = null;
    let pendingAudioCtx = null;
    let mediaSourceNode = null;
    let gainNode = null;

    function computeEffectiveGain() {
      if (userMuted) return 0.0;
      return clamp(userVolume * currentRgLinear, 0.0, MAX_LINEAR_GAIN);
    }

    // Wall-clock monotonic scrobble tracker (immune to throttled background timeupdate).
    let scrobbleTrackId = "";
    let scrobbleIsDiscovery = false;
    let scrobbleNowPlayingSent = false;
    let scrobbleSubmitted = false;
    let scrobbleAccumSecs = 0;
    let scrobblePlayingSinceMs = null;

    // MediaSession state cache.
    let mediaActions = {
      play: false,
      pause: false,
      previoustrack: false,
      nexttrack: false,
      seekto: false,
      stop: false,
    };
    let lastMetaKey = "";
    let lastPlaybackState = "";
    let lastPosPushMs = 0;

    function emit(payload) {
      if (destroyed || typeof onEvent !== "function") return;
      try {
        onEvent(JSON.stringify(payload));
      } catch (err) {
        if (typeof console !== "undefined" && console.warn) {
          console.warn("[soulbeet-audio] event callback error:", err);
        }
      }
    }

    // Create ONE persistent DOM-mounted <audio playsinline> element.
    const audio = document.createElement("audio");
    audio.id = "soulbeet-audio-engine";
    audio.setAttribute("playsinline", "");
    audio.setAttribute("webkit-playsinline", "");
    audio.setAttribute("aria-hidden", "true");
    audio.preload = "auto";
    audio.style.cssText =
      "display:none;position:fixed;width:0;height:0;pointer-events:none;opacity:0;";

    function mountAudioElement() {
      if (destroyed || audio.isConnected) return;
      const parent = document.body || document.documentElement;
      if (parent) {
        parent.appendChild(audio);
      }
    }
    mountAudioElement();

    function ensureAudioSession() {
      try {
        if (typeof navigator !== "undefined" && navigator.audioSession) {
          if (navigator.audioSession.type !== "playback") {
            navigator.audioSession.type = "playback";
          }
        }
      } catch (_) {}
    }

    function effectiveDuration(fallback) {
      if (Number.isFinite(audio.duration) && audio.duration > 0) {
        return audio.duration;
      }
      if (Number.isFinite(fallback) && fallback > 0) {
        return fallback;
      }
      if (currentTrack && Number.isFinite(currentTrack.duration) && currentTrack.duration > 0) {
        return currentTrack.duration;
      }
      return 0;
    }

    function syncLoopFlag() {
      if (!currentTrack || remoteControlled) {
        audio.loop = false;
        return;
      }
      if (repeatOne) {
        audio.loop = true;
        return;
      }
      // On iOS WebKit, keep audio.loop = true whenever a next track is queued AND
      // track duration is known and >= MIN_BOUNDARY_DURATION_SECS so the element
      // never hits natural `ended` (which causes RunningBoard to drop
      // ProcessAssertionType::MediaPlayback in standalone Home Screen PWAs).
      // Short/unknown-duration tracks leave loop=false so `ended` fires cleanly.
      const dur = effectiveDuration(0);
      audio.loop = isIos && nextTrack !== null && dur >= MIN_BOUNDARY_DURATION_SECS;
    }

    // =========================================================================
    // WALL-CLOCK SCROBBLE TRACKER
    // =========================================================================

    function resetScrobble(trackId, isDiscovery) {
      scrobbleTrackId = trackId || "";
      scrobbleIsDiscovery = Boolean(isDiscovery);
      scrobbleNowPlayingSent = false;
      scrobbleSubmitted = false;
      scrobbleAccumSecs = 0;
      scrobblePlayingSinceMs = null;
    }

    function flushScrobbleClock(durationFallback, observedCt) {
      const dur = effectiveDuration(durationFallback);
      if (scrobblePlayingSinceMs !== null) {
        const now = perfNow();
        let dt = (now - scrobblePlayingSinceMs) / 1000;
        if (dt < 0 || !Number.isFinite(dt)) {
          dt = 0;
        } else {
          // Bound wall-clock delta against real audio timeline progress so an OS
          // sleep/freeze (where audio paused without firing `pause`) cannot accrue
          // phantom playtime, while locked iOS background playback (where audio
          // genuinely progressed across a throttled timeupdate gap) accrues in full.
          const ct = Number.isFinite(observedCt)
            ? observedCt
            : Number.isFinite(audio.currentTime)
            ? Math.max(0, audio.currentTime)
            : lastTimeSecs;
          let maxProgress = dt;
          if (ct >= lastTimeSecs) {
            maxProgress = ct - lastTimeSecs + 2.0;
          } else if (audio.loop && dur > 0) {
            maxProgress = Math.max(0, dur - lastTimeSecs) + ct + 2.0;
          } else {
            maxProgress = 2.0;
          }
          if (dur > 0) {
            maxProgress = Math.min(maxProgress, dur);
          }
          dt = Math.min(dt, maxProgress);
        }
        scrobbleAccumSecs += dt;
        scrobblePlayingSinceMs = now;
      }
      if (
        !scrobbleSubmitted &&
        !scrobbleIsDiscovery &&
        scrobbleTrackId &&
        dur >= 30.0
      ) {
        const threshold = Math.min(dur * 0.5, 240.0);
        if (scrobbleAccumSecs >= threshold) {
          scrobbleSubmitted = true;
          emit({ type: "scrobbleSubmit", trackId: scrobbleTrackId });
        }
      }
    }

    function pauseScrobbleClock(durationFallback) {
      flushScrobbleClock(durationFallback);
      scrobblePlayingSinceMs = null;
    }

    function startScrobbleClock() {
      if (!scrobbleTrackId) return;
      if (scrobblePlayingSinceMs === null) {
        scrobblePlayingSinceMs = perfNow();
      }
      if (!scrobbleNowPlayingSent && !scrobbleIsDiscovery) {
        scrobbleNowPlayingSent = true;
        emit({ type: "scrobbleNowPlaying", trackId: scrobbleTrackId });
      }
    }

    // =========================================================================
    // DESKTOP-ONLY LAZY WEB AUDIO GAIN GRAPH (BYPASSED ON iOS/iPadOS)
    // =========================================================================

    function applyGainToNodes(allowInitGraph) {
      audio.muted = Boolean(userMuted);

      // Never attach AudioContext / createMediaElementSource on iOS WebKit:
      // WebKit suspends AudioContext on screen lock, silencing background audio.
      if (isIos) {
        audio.volume = 1.0;
        return;
      }

      if (gainStage === "active" && audioCtx && gainNode) {
        if (audioCtx.state !== "running") {
          try {
            const r = audioCtx.resume();
            if (r && typeof r.catch === "function") r.catch(() => {});
          } catch (_) {}
        }
        audio.volume = 1.0;
        const targetGain = computeEffectiveGain();
        try {
          const now = audioCtx.currentTime;
          gainNode.gain.cancelScheduledValues(now);
          gainNode.gain.setTargetAtTime(targetGain, now, 0.02);
        } catch (_) {
          gainNode.gain.value = targetGain;
        }
        return;
      }

      // Fallback volume whenever GainNode is uninitialized or unavailable.
      audio.volume = clamp(userVolume * currentRgLinear, 0.0, 1.0);

      const url = currentTrack ? currentTrack.activeUrl : audio.src;

      // If an earlier non-gesture attempt left a pending suspended AudioContext,
      // re-trigger resume() on this genuine user gesture so it cannot wedge.
      if (allowInitGraph && gainStage === "pending" && pendingAudioCtx) {
        if (!replayGainActive || !isSameOriginUrl(url)) {
          const stale = pendingAudioCtx;
          pendingAudioCtx = null;
          gainStage = "uninit";
          try {
            stale.close();
          } catch (_) {}
          return;
        }
        try {
          const r = pendingAudioCtx.resume();
          if (r && typeof r.catch === "function") r.catch(() => {});
        } catch (_) {}
        return;
      }

      if (
        allowInitGraph &&
        gainStage === "uninit" &&
        replayGainActive &&
        isSameOriginUrl(url)
      ) {
        const AudioCtxCtor = window.AudioContext || window.webkitAudioContext;
        if (!AudioCtxCtor) {
          gainStage = "unavailable";
          return;
        }
        gainStage = "pending";
        let ctx;
        try {
          ctx = new AudioCtxCtor();
        } catch (_) {
          gainStage = "unavailable";
          return;
        }
        pendingAudioCtx = ctx;

        const finishAttach = () => {
          if (destroyed || gainStage !== "pending" || pendingAudioCtx !== ctx) {
            try {
              ctx.close();
            } catch (_) {}
            return;
          }
          const activeUrl = currentTrack ? currentTrack.activeUrl : audio.src;
          if (ctx.state !== "running" || !replayGainActive || !isSameOriginUrl(activeUrl)) {
            // Do not permanently bind <audio> to a suspended context or cross-origin URL.
            pendingAudioCtx = null;
            gainStage = "uninit";
            try {
              ctx.close();
            } catch (_) {}
            return;
          }
          try {
            const src = ctx.createMediaElementSource(audio);
            const g = ctx.createGain();
            g.gain.value = computeEffectiveGain();
            src.connect(g);
            g.connect(ctx.destination);
            pendingAudioCtx = null;
            audioCtx = ctx;
            mediaSourceNode = src;
            gainNode = g;
            gainStage = "active";
            audio.volume = 1.0;
            ctx.addEventListener("statechange", onAudioContextStateChange);
          } catch (_) {
            pendingAudioCtx = null;
            gainStage = "unavailable";
            try {
              ctx.close();
            } catch (_) {}
          }
        };

        if (ctx.state === "running") {
          finishAttach();
        } else {
          try {
            const resumePromise = ctx.resume();
            if (resumePromise && typeof resumePromise.then === "function") {
              resumePromise.then(finishAttach, () => {
                if (pendingAudioCtx === ctx) {
                  pendingAudioCtx = null;
                  if (gainStage === "pending") gainStage = "uninit";
                }
                try {
                  ctx.close();
                } catch (_) {}
              });
            } else {
              finishAttach();
            }
          } catch (_) {
            if (pendingAudioCtx === ctx) pendingAudioCtx = null;
            gainStage = "uninit";
            try {
              ctx.close();
            } catch (_) {}
          }
        }
      }
    }

    function onAudioContextStateChange() {
      if (destroyed || !audioCtx) return;
      if (
        audioCtx.state !== "running" &&
        !audio.paused &&
        typeof document !== "undefined" &&
        document.visibilityState === "visible"
      ) {
        try {
          const r = audioCtx.resume();
          if (r && typeof r.catch === "function") r.catch(() => {});
        } catch (_) {}
      }
    }

    function resumeDesktopAudioContext() {
      if (!isIos && gainStage === "active" && audioCtx && audioCtx.state !== "running") {
        try {
          const r = audioCtx.resume();
          if (r && typeof r.catch === "function") r.catch(() => {});
        } catch (_) {}
      }
    }

    // =========================================================================
    // MEDIA SESSION CONTROLLER (NATIVE JS, ZERO REFLECT GLUE)
    // =========================================================================

    function getMediaSession() {
      if (typeof navigator === "undefined" || !navigator.mediaSession) return null;
      return navigator.mediaSession;
    }

    function safeSetActionHandler(ms, action, handler) {
      try {
        ms.setActionHandler(action, handler);
      } catch (_) {}
    }

    function pushMediaMetadata(track, force) {
      const ms = getMediaSession();
      if (!ms) return;
      if (remoteControlled || !track) {
        if (lastMetaKey !== "" || force) {
          lastMetaKey = "";
          try {
            ms.metadata = null;
          } catch (_) {}
        }
        return;
      }
      const artwork = Array.isArray(track.artwork) ? track.artwork : ARTWORK_EMPTY;
      const metaKey = JSON.stringify([
        track.trackId || "",
        track.title || "",
        track.artist || "",
        track.album || "",
        artwork,
      ]);
      if (!force && metaKey === lastMetaKey) return;
      lastMetaKey = metaKey;
      try {
        if (typeof MediaMetadata === "function") {
          ms.metadata = new MediaMetadata({
            title: track.title || "",
            artist: track.artist || "",
            album: track.album || "",
            artwork: artwork.map((item) => {
              const entry = { src: item.src };
              if (item.sizes) entry.sizes = item.sizes;
              if (item.type) entry.type = item.type;
              return entry;
            }),
          });
        }
      } catch (_) {}
    }

    function pushMediaPlaybackState(stateStr, force) {
      const ms = getMediaSession();
      if (!ms) return;
      if (!force && stateStr === lastPlaybackState) return;
      lastPlaybackState = stateStr;
      try {
        ms.playbackState = stateStr;
      } catch (_) {}
    }

    function pushMediaPosition(force) {
      const ms = getMediaSession();
      if (!ms || typeof ms.setPositionState !== "function") return;
      if (remoteControlled || !currentTrack) {
        try {
          ms.setPositionState();
        } catch (_) {}
        return;
      }
      const now = perfNow();
      if (!force && now - lastPosPushMs < POSITION_PUSH_THROTTLE_MS) return;
      const dur = effectiveDuration(0);
      if (!Number.isFinite(dur) || dur <= 0) return;
      const rawPos =
        pendingSeekSecs !== null
          ? pendingSeekSecs
          : Number.isFinite(audio.currentTime)
          ? audio.currentTime
          : 0;
      const pos = clamp(rawPos, 0, dur);
      const rate =
        Number.isFinite(audio.playbackRate) && audio.playbackRate > 0
          ? audio.playbackRate
          : 1.0;
      lastPosPushMs = now;
      try {
        ms.setPositionState({
          duration: dur,
          position: pos,
          playbackRate: rate,
        });
      } catch (_) {}
    }

    function bindMediaActions() {
      const ms = getMediaSession();
      if (!ms) return;

      // Explicitly omit seekbackward/seekforward so iOS Lock Screen and CarPlay
      // render Previous/Next track controls instead of +/-10s skip buttons.
      safeSetActionHandler(ms, "seekbackward", null);
      safeSetActionHandler(ms, "seekforward", null);

      if (remoteControlled || (!currentTrack && !mediaActions.play)) {
        for (const a of ["play", "pause", "previoustrack", "nexttrack", "seekto", "stop"]) {
          safeSetActionHandler(ms, a, null);
        }
        return;
      }

      safeSetActionHandler(
        ms,
        "play",
        mediaActions.play
          ? () => {
              // Start/resume audio directly inside the MediaSession gesture (applying
              // pending seek and gain) so iOS never hands Now Playing back to Apple Music.
              if (!remoteControlled && currentTrack && audio.paused && audio.src) {
                api.play(true);
              }
              emit({ type: "mediaAction", action: "play" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "pause",
        mediaActions.pause
          ? () => {
              if (!remoteControlled && !audio.paused) {
                audio.pause();
              }
              emit({ type: "mediaAction", action: "pause" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "stop",
        mediaActions.stop
          ? () => {
              if (!remoteControlled && !audio.paused) {
                audio.pause();
              }
              emit({ type: "mediaAction", action: "stop" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "previoustrack",
        mediaActions.previoustrack
          ? () => {
              emit({ type: "mediaAction", action: "previoustrack" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "nexttrack",
        mediaActions.nexttrack
          ? () => {
              emit({ type: "mediaAction", action: "nexttrack" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "seekto",
        mediaActions.seekto
          ? (details) => {
              if (!details || !Number.isFinite(details.seekTime)) return;
              const target = Math.max(0, details.seekTime);
              if (
                details.fastSeek &&
                typeof audio.fastSeek === "function" &&
                audio.readyState >= 1
              ) {
                ignoreWrapUntilSeeked = true;
                lastTimeSecs = target;
                audio.fastSeek(target);
              } else {
                seekInternal(target);
              }
              emit({ type: "mediaAction", action: "seekto", seekTime: target });
            }
          : null
      );
    }

    function clearMediaSession() {
      const ms = getMediaSession();
      if (!ms) return;
      lastMetaKey = "";
      lastPlaybackState = "";
      for (const a of [
        "play",
        "pause",
        "previoustrack",
        "nexttrack",
        "seekto",
        "stop",
        "seekbackward",
        "seekforward",
      ]) {
        safeSetActionHandler(ms, a, null);
      }
      try {
        ms.setPositionState();
      } catch (_) {}
      try {
        ms.metadata = null;
      } catch (_) {}
      try {
        ms.playbackState = "none";
      } catch (_) {}
    }

    // =========================================================================
    // PLAYBACK TRANSPORT & SYNCHRONOUS TRACK TRANSITIONS
    // =========================================================================

    function tryFallbackTranscode(triggerGen, reason) {
      if (
        destroyed ||
        remoteControlled ||
        triggerGen !== internalGen ||
        !currentTrack ||
        !currentTrack.fallbackUrl ||
        currentTrack.usingFallback ||
        currentTrack.fallbackUrl === currentTrack.activeUrl
      ) {
        return false;
      }

      const shouldResumePlayback =
        currentTrack.autoplay || hasPlayedCurrent || !audio.paused;

      pauseScrobbleClock(0);
      mediaAttemptSeq += 1;
      currentTrack.usingFallback = true;
      currentTrack.activeUrl = currentTrack.fallbackUrl;
      rememberFallbackTrackId(currentTrack.trackId);

      if (
        pendingSeekSecs === null &&
        Number.isFinite(audio.currentTime) &&
        audio.currentTime > 0.5
      ) {
        pendingSeekSecs = audio.currentTime;
      }

      hasPlayedCurrent = false;
      lastTimeSecs = pendingSeekSecs !== null ? pendingSeekSecs : 0;
      lastTimeupdatePerfMs = perfNow();
      bufferingActive = false;
      ignoreWrapUntilSeeked = false;
      syncLoopFlag();

      if (typeof console !== "undefined" && console.warn) {
        console.warn(
          "[soulbeet-audio] falling back to MP3 transcode for track",
          currentTrack.trackId,
          "reason:",
          reason
        );
      }

      if (pendingAutoplayGen === internalGen) {
        audio.preload = "auto";
        audio.src = currentTrack.activeUrl;
        audio.load();
        applyGainToNodes(false);
      } else if (shouldResumePlayback) {
        audio.preload = "auto";
        audio.src = currentTrack.activeUrl;
        audio.load();
        applyGainToNodes(false);
        playWithRejectionTracking(internalGen);
      } else {
        audio.preload = "metadata";
        audio.src = currentTrack.activeUrl;
        audio.load();
        applyGainToNodes(false);
      }

      return true;
    }

    function playWithRejectionTracking(expectedGen) {
      const attempt = mediaAttemptSeq;
      ensureAudioSession();
      resumeDesktopAudioContext();
      let promise;
      try {
        promise = audio.play();
      } catch (err) {
        if (
          expectedGen === internalGen &&
          attempt === mediaAttemptSeq &&
          !isAbortError(err)
        ) {
          if (
            isNotSupportedError(err) &&
            tryFallbackTranscode(expectedGen, "play_not_supported_sync")
          ) {
            return;
          }
          const trackId = currentTrack ? currentTrack.trackId : "";
          // Defer synchronous rejection by a microtask so Rust finishes storing
          // `load_gen = load_track(...)` before evaluating the event generation.
          scheduleMicrotask(() => {
            if (destroyed || expectedGen !== internalGen || attempt !== mediaAttemptSeq) return;
            emit({
              type: "playRejected",
              gen: expectedGen,
              trackId,
              notAllowed: isNotAllowedError(err),
              name: (err && err.name) || "Error",
              message: (err && err.message) || String(err),
            });
          });
        }
        return;
      }
      if (promise && typeof promise.then === "function") {
        promise.then(
          () => {},
          (err) => {
            if (
              destroyed ||
              expectedGen !== internalGen ||
              attempt !== mediaAttemptSeq ||
              isAbortError(err)
            ) {
              return;
            }
            if (
              isNotSupportedError(err) &&
              tryFallbackTranscode(expectedGen, "play_not_supported")
            ) {
              return;
            }
            emit({
              type: "playRejected",
              gen: expectedGen,
              trackId: currentTrack ? currentTrack.trackId : "",
              notAllowed: isNotAllowedError(err),
              name: (err && err.name) || "Error",
              message: (err && err.message) || String(err),
            });
          }
        );
      }
    }

    function seekInternal(secs) {
      if (!Number.isFinite(secs) || secs < 0) return;
      const dur = effectiveDuration(0);
      const clamped = dur > 0 ? clamp(secs, 0, dur) : secs;
      ignoreWrapUntilSeeked = true;
      lastTimeSecs = clamped;
      lastTimeupdatePerfMs = perfNow();
      if (audio.readyState >= 1) {
        pendingSeekSecs = null;
        try {
          audio.currentTime = clamped;
        } catch (_) {
          pendingSeekSecs = clamped;
        }
      } else {
        pendingSeekSecs = clamped;
      }
      pushMediaPosition(true);
    }

    function advanceToNextSynchronously(trigger) {
      if (destroyed || remoteControlled || !nextTrack) return false;

      const fromTrackId = currentTrack ? currentTrack.trackId : "";
      const incoming = nextTrack;

      // Flush final scrobble playtime for the outgoing track before resetting.
      pauseScrobbleClock(currentTrack ? currentTrack.duration : 0);

      internalGen += 1;
      mediaAttemptSeq += 1;
      const myGen = internalGen;

      const resolved = resolvePlaybackUrl(incoming);
      currentTrack = {
        trackId: incoming.trackId || "",
        url: incoming.url || "",
        fallbackUrl: incoming.fallbackUrl || "",
        suffix: incoming.suffix || "",
        contentType: incoming.contentType || "",
        activeUrl: resolved.activeUrl,
        usingFallback: resolved.usingFallback,
        autoplay: true,
        title: incoming.title || "",
        artist: incoming.artist || "",
        album: incoming.album || "",
        artwork: Array.isArray(incoming.artwork) ? incoming.artwork : ARTWORK_EMPTY,
        duration: Number.isFinite(incoming.duration) ? incoming.duration : 0,
        isDiscovery: Boolean(incoming.isDiscovery),
      };
      nextTrack = null;
      pendingSeekSecs = null;
      pendingAutoplayGen = null;
      hasPlayedCurrent = false;
      lastTimeSecs = 0;
      lastTimeupdatePerfMs = perfNow();
      ignoreWrapUntilSeeked = false;
      bufferingActive = false;

      // Update ReplayGain multiplier for incoming track (preserving live user volume/mute).
      currentRgLinear = Number.isFinite(incoming.rgLinear) ? incoming.rgLinear : 1.0;

      // Immediately update loop flag (Rust will re-arm setNextTrack synchronously
      // inside the trackAdvanced callback below if another track follows).
      syncLoopFlag();

      // CRITICAL: Start the next track synchronously BEFORE calling back into WASM
      // so iOS CoreMedia receives src + load() + play() in the exact media turn.
      audio.preload = "auto";
      audio.src = currentTrack.activeUrl;
      audio.load();
      applyGainToNodes(false);
      playWithRejectionTracking(myGen);

      resetScrobble(incoming.trackId, incoming.isDiscovery);
      pushMediaMetadata(incoming, true);
      pushMediaPosition(true);

      // Notify Rust synchronously so PlayerState advances and pushes the NEXT upcoming
      // track (N+2) back into JS via setNextTrack before this tick returns.
      emit({
        type: "trackAdvanced",
        gen: myGen,
        fromTrackId,
        toTrackId: incoming.trackId,
        duration: Number.isFinite(incoming.duration) ? incoming.duration : 0,
        trigger: trigger || "ended",
      });

      return true;
    }

    function handleRepeatOneCycle(fromEndedEvent) {
      if (!currentTrack) return;
      pauseScrobbleClock(currentTrack.duration);
      resetScrobble(currentTrack.trackId, currentTrack.isDiscovery);
      lastTimeSecs = 0;
      lastTimeupdatePerfMs = perfNow();
      ignoreWrapUntilSeeked = false;
      if (fromEndedEvent) {
        try {
          audio.currentTime = 0;
        } catch (_) {}
        playWithRejectionTracking(internalGen);
      } else if (!audio.paused) {
        startScrobbleClock();
      }
      pushMediaPosition(true);
      emit({
        type: "trackRepeated",
        gen: internalGen,
        trackId: currentTrack.trackId,
      });
    }

    function checkBoundaryTransition(ct, dur, source) {
      if (
        destroyed ||
        remoteControlled ||
        !currentTrack ||
        !hasPlayedCurrent ||
        audio.paused ||
        audio.seeking ||
        ignoreWrapUntilSeeked
      ) {
        return false;
      }
      if (!Number.isFinite(dur) || dur < MIN_BOUNDARY_DURATION_SECS) {
        return false;
      }
      const now = perfNow();
      const elapsedWall =
        lastTimeupdatePerfMs > 0 ? Math.max(0, (now - lastTimeupdatePerfMs) / 1000) : 0;

      // Wall-clock-verified loop wrap detection: catches wraps even when iOS
      // throttles `timeupdate` past half the track or across a full cycle.
      const backwardsWrap =
        audio.loop &&
        ct < lastTimeSecs - 1.0 &&
        lastTimeSecs + elapsedWall >= dur - 1.5;
      const fullCycleWrap =
        audio.loop &&
        elapsedWall >= dur - 1.5 &&
        lastTimeSecs + elapsedWall >= dur + 1.5 &&
        ct <= lastTimeSecs + elapsedWall - dur + 3.0;
      const wrappedAround = backwardsWrap || fullCycleWrap;

      if (repeatOne) {
        if (wrappedAround) {
          handleRepeatOneCycle(false);
          return true;
        }
        return false;
      }

      if (isIos && nextTrack !== null) {
        const nearEnd = ct >= dur - NEAR_END_PREEMPT_SECS;
        if (nearEnd || wrappedAround) {
          return advanceToNextSynchronously(wrappedAround ? "ios_wrap" : source || "ios_preempt");
        }
      }

      return false;
    }

    // =========================================================================
    // DOM <audio>, DOCUMENT, AND WINDOW EVENT LISTENERS
    // =========================================================================

    function onTimeUpdate() {
      if (destroyed || !currentTrack || remoteControlled) return;
      if (pendingSeekSecs !== null) return;
      const ct = Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0;
      const dur = effectiveDuration(0);

      // Recover from stuck Buffering if playback resumed without a second `playing` event.
      if (bufferingActive && !audio.paused && audio.readyState >= 3) {
        bufferingActive = false;
        hasPlayedCurrent = true;
        startScrobbleClock();
        pushMediaPlaybackState("playing", false);
        emit({
          type: "playing",
          gen: internalGen,
          trackId: currentTrack.trackId,
          currentTime: ct,
          duration: dur,
        });
      }

      if (checkBoundaryTransition(ct, dur, "timeupdate")) {
        return;
      }

      if (!audio.paused) {
        if (!bufferingActive && !audio.seeking && scrobblePlayingSinceMs === null) {
          startScrobbleClock();
        }
        flushScrobbleClock(dur, ct);
      }

      lastTimeSecs = ct;
      lastTimeupdatePerfMs = perfNow();
      pushMediaPosition(false);

      emit({
        type: "timeupdate",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: ct,
        duration: dur,
      });
    }

    function onLoadedMetadata() {
      if (destroyed || !currentTrack || remoteControlled) return;
      const dur = effectiveDuration(0);
      let appliedSeek = null;
      if (pendingSeekSecs !== null) {
        const target = pendingSeekSecs;
        pendingSeekSecs = null;
        const clamped = dur > 0 ? clamp(target, 0, dur) : Math.max(0, target);
        ignoreWrapUntilSeeked = true;
        lastTimeSecs = clamped;
        try {
          audio.currentTime = clamped;
        } catch (_) {}
        appliedSeek = clamped;
      }
      const shouldAutoResume = pendingAutoplayGen === internalGen;
      if (shouldAutoResume) {
        pendingAutoplayGen = null;
      }
      // Re-evaluate iOS loop flag now that real audio duration is known.
      syncLoopFlag();
      pushMediaPosition(true);
      emit({
        type: "loadedmetadata",
        gen: internalGen,
        trackId: currentTrack.trackId,
        duration: dur,
        appliedSeek,
        shouldAutoResume,
      });
    }

    function onCanPlay() {
      if (destroyed || !currentTrack || remoteControlled) return;
      if (bufferingActive && hasPlayedCurrent && !audio.paused) {
        bufferingActive = false;
        startScrobbleClock();
        pushMediaPlaybackState("playing", false);
        emit({
          type: "playing",
          gen: internalGen,
          trackId: currentTrack.trackId,
          currentTime: Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0,
          duration: effectiveDuration(0),
        });
      }
    }

    function onPlaying() {
      if (destroyed || !currentTrack) return;
      if (remoteControlled) {
        audio.pause();
        return;
      }
      hasPlayedCurrent = true;
      bufferingActive = false;
      ignoreWrapUntilSeeked = false;
      lastTimeupdatePerfMs = perfNow();
      resumeDesktopAudioContext();
      startScrobbleClock();
      syncLoopFlag();
      pushMediaMetadata(currentTrack, false);
      pushMediaPlaybackState("playing", false);
      // Re-bind MediaSession handlers on `playing` so iOS Lock Screen never drops them.
      bindMediaActions();
      pushMediaPosition(true);
      emit({
        type: "playing",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0,
        duration: effectiveDuration(0),
      });
    }

    function onWaitingOrStalled() {
      if (destroyed || !currentTrack || remoteControlled || audio.paused) return;
      bufferingActive = true;
      pauseScrobbleClock(0);
      // Do not report "playing" while stalled/buffering so Lock Screen scrubber pauses.
      pushMediaPlaybackState("paused", false);
      pushMediaPosition(true);
      emit({
        type: "buffering",
        gen: internalGen,
        trackId: currentTrack.trackId,
      });
    }

    function onPause() {
      if (destroyed || !currentTrack || remoteControlled) return;
      if (audio.ended) return;
      bufferingActive = false;
      pauseScrobbleClock(0);
      pushMediaPlaybackState("paused", false);
      pushMediaPosition(true);
      emit({
        type: "pause",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0,
        duration: effectiveDuration(0),
      });
    }

    function onSeeking() {
      if (destroyed || !currentTrack) return;
      ignoreWrapUntilSeeked = true;
      pauseScrobbleClock(0);
    }

    function onSeeked() {
      if (destroyed || !currentTrack) return;
      lastTimeSecs = Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0;
      lastTimeupdatePerfMs = perfNow();
      ignoreWrapUntilSeeked = false;
      if (!audio.paused && audio.readyState >= 2) {
        startScrobbleClock();
      }
      pushMediaPosition(true);
    }

    function onEnded() {
      if (destroyed || !currentTrack || remoteControlled) return;
      bufferingActive = false;
      if (repeatOne) {
        handleRepeatOneCycle(true);
        return;
      }
      if (nextTrack !== null) {
        advanceToNextSynchronously("ended");
        return;
      }
      pauseScrobbleClock(0);
      pushMediaPlaybackState("paused", false);
      emit({
        type: "ended",
        gen: internalGen,
        trackId: currentTrack.trackId,
      });
    }

    function onError() {
      if (destroyed || !currentTrack || remoteControlled) return;
      if (!audio.getAttribute("src")) return;
      if (!audio.error) return;
      const code = audio.error.code || 0;
      if (
        (code === 3 || code === 4) &&
        tryFallbackTranscode(internalGen, "media_error_" + code)
      ) {
        return;
      }
      bufferingActive = false;
      pendingSeekSecs = null;
      pendingAutoplayGen = null;
      pauseScrobbleClock(0);
      pushMediaPlaybackState("none", false);
      emit({
        type: "error",
        gen: internalGen,
        trackId: currentTrack.trackId,
        code,
      });
    }

    function onVisibilityChange() {
      if (destroyed || typeof document === "undefined") return;
      if (document.visibilityState !== "visible") return;
      if (!currentTrack || remoteControlled) return;

      resumeDesktopAudioContext();

      const ct = Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0;
      const dur = effectiveDuration(0);

      // Catch any iOS loop wrap that occurred while backgrounded before timeupdate fired.
      if (checkBoundaryTransition(ct, dur, "visibilitychange")) {
        return;
      }

      if (!audio.paused && audio.readyState >= 2) {
        flushScrobbleClock(dur, ct);
        pushMediaMetadata(currentTrack, false);
        pushMediaPlaybackState("playing", false);
        bindMediaActions();
        pushMediaPosition(true);
      } else if (audio.paused && !audio.ended) {
        pushMediaPlaybackState("paused", false);
        pushMediaPosition(true);
      }

      emit({
        type: "visibilitySync",
        gen: internalGen,
        trackId: currentTrack.trackId,
        paused: audio.paused,
        ended: audio.ended,
        readyState: audio.readyState,
        currentTime: ct,
        duration: dur,
      });
    }

    function onPageHide() {
      if (destroyed) return;
      // Flush accrued playtime without nulling the scrobble clock so cancelled
      // navigations or iOS backgrounded playback continue scrobbling normally.
      flushScrobbleClock(0);
      emit({
        type: "pageHide",
        gen: internalGen,
        trackId: currentTrack ? currentTrack.trackId : "",
        currentTime: Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0,
        duration: effectiveDuration(0),
      });
    }

    function onAudioSessionStateChange() {
      if (destroyed || !navigator.audioSession) return;
      if (navigator.audioSession.state === "interrupted") {
        pauseScrobbleClock(0);
      } else if (navigator.audioSession.state === "active" && !audio.paused && currentTrack) {
        startScrobbleClock();
      }
    }

    audio.addEventListener("timeupdate", onTimeUpdate);
    audio.addEventListener("loadedmetadata", onLoadedMetadata);
    audio.addEventListener("canplay", onCanPlay);
    audio.addEventListener("playing", onPlaying);
    audio.addEventListener("waiting", onWaitingOrStalled);
    audio.addEventListener("stalled", onWaitingOrStalled);
    audio.addEventListener("pause", onPause);
    audio.addEventListener("seeking", onSeeking);
    audio.addEventListener("seeked", onSeeked);
    audio.addEventListener("ended", onEnded);
    audio.addEventListener("error", onError);
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisibilityChange);
      if (!audio.isConnected) {
        document.addEventListener("DOMContentLoaded", mountAudioElement, { once: true });
      }
    }
    window.addEventListener("pagehide", onPageHide);
    window.addEventListener("beforeunload", onPageHide);
    if (
      typeof navigator !== "undefined" &&
      navigator.audioSession &&
      typeof navigator.audioSession.addEventListener === "function"
    ) {
      navigator.audioSession.addEventListener("statechange", onAudioSessionStateChange);
    }

    // =========================================================================
    // PUBLIC IMPERATIVE API (CALLED BY RUST BRIDGE)
    // =========================================================================

    const api = {
      isIos() {
        return isIos;
      },

      isFormatNativelyPlayable(suffix, contentType) {
        return isFormatNativelyPlayable(audio, suffix, contentType);
      },

      loadTrack(spec) {
        if (destroyed || !spec) return 0;
        mountAudioElement();
        pauseScrobbleClock(currentTrack ? currentTrack.duration : 0);

        internalGen += 1;
        mediaAttemptSeq += 1;
        const myGen = internalGen;

        const resolved = resolvePlaybackUrl(spec);
        currentTrack = {
          trackId: spec.trackId || "",
          url: spec.url || "",
          fallbackUrl: typeof spec.fallbackUrl === "string" ? spec.fallbackUrl.trim() : "",
          suffix: typeof spec.suffix === "string" ? spec.suffix : "",
          contentType: typeof spec.contentType === "string" ? spec.contentType : "",
          activeUrl: resolved.activeUrl,
          usingFallback: resolved.usingFallback,
          autoplay: Boolean(spec.autoplay),
          title: spec.title || "",
          artist: spec.artist || "",
          album: spec.album || "",
          artwork: Array.isArray(spec.artwork) ? spec.artwork : ARTWORK_EMPTY,
          duration: Number.isFinite(spec.duration) ? spec.duration : 0,
          isDiscovery: Boolean(spec.isDiscovery),
        };
        nextTrack = normalizeNextTrackSpec(spec.nextTrack);
        if (typeof spec.repeatOne === "boolean") repeatOne = spec.repeatOne;
        if (typeof spec.remoteControlled === "boolean") remoteControlled = spec.remoteControlled;
        if (Number.isFinite(spec.volume)) userVolume = clamp(spec.volume, 0, 1);
        if (typeof spec.muted === "boolean") userMuted = spec.muted;
        if (Number.isFinite(spec.rgLinear)) currentRgLinear = spec.rgLinear;
        if (typeof spec.replayGainActive === "boolean") replayGainActive = spec.replayGainActive;
        if (spec.mediaActions) mediaActions = Object.assign({}, mediaActions, spec.mediaActions);

        pendingSeekSecs =
          Number.isFinite(spec.seekSecs) && spec.seekSecs > 0 ? spec.seekSecs : null;
        pendingAutoplayGen = spec.deferAutoplayUntilMetadata ? myGen : null;
        hasPlayedCurrent = false;
        bufferingActive = false;
        lastTimeSecs = pendingSeekSecs || 0;
        lastTimeupdatePerfMs = perfNow();
        ignoreWrapUntilSeeked = false;

        resetScrobble(currentTrack.trackId, currentTrack.isDiscovery);
        syncLoopFlag();

        // Avoid eagerly streaming full FLAC/MP3 files on paused restored tabs.
        audio.preload =
          spec.autoplay || spec.deferAutoplayUntilMetadata ? "auto" : "metadata";
        audio.src = currentTrack.activeUrl;
        audio.load();
        applyGainToNodes(Boolean(spec.allowGainGraph));

        pushMediaMetadata(currentTrack, false);
        bindMediaActions();
        pushMediaPlaybackState("paused", false);
        pushMediaPosition(true);

        if (spec.autoplay && !spec.deferAutoplayUntilMetadata) {
          playWithRejectionTracking(myGen);
        } else if (!spec.autoplay && !spec.deferAutoplayUntilMetadata) {
          audio.pause();
        }
        return myGen;
      },

      setNextTrack(spec) {
        if (destroyed) return;
        nextTrack = normalizeNextTrackSpec(spec);
        syncLoopFlag();
      },

      setRepeatOne(enabled) {
        if (destroyed) return;
        repeatOne = Boolean(enabled);
        syncLoopFlag();
      },

      setGain(spec) {
        if (destroyed || !spec) return;
        if (Number.isFinite(spec.volume)) userVolume = clamp(spec.volume, 0, 1);
        if (typeof spec.muted === "boolean") userMuted = spec.muted;
        if (Number.isFinite(spec.rgLinear)) currentRgLinear = spec.rgLinear;
        if (typeof spec.replayGainActive === "boolean") replayGainActive = spec.replayGainActive;
        applyGainToNodes(Boolean(spec.allowGainGraph));
      },

      syncMediaSession(spec) {
        if (destroyed || !spec) return;
        const wasRemote = remoteControlled;
        remoteControlled = Boolean(spec.remoteControlled);
        if (spec.actions) {
          mediaActions = Object.assign({}, mediaActions, spec.actions);
        }
        if (remoteControlled) {
          syncLoopFlag();
          clearMediaSession();
          return;
        }
        if (spec.track) {
          if (currentTrack && currentTrack.trackId === spec.track.trackId) {
            currentTrack.title = spec.track.title || currentTrack.title;
            currentTrack.artist = spec.track.artist || currentTrack.artist;
            currentTrack.album = spec.track.album || currentTrack.album;
            if (Array.isArray(spec.track.artwork)) {
              currentTrack.artwork = spec.track.artwork;
            }
          }
          pushMediaMetadata(spec.track, wasRemote);
        } else if (!currentTrack) {
          clearMediaSession();
          return;
        }
        syncLoopFlag();
        bindMediaActions();
        if (wasRemote) {
          const stateStr = currentTrack && !audio.paused && audio.readyState >= 2 ? "playing" : "paused";
          pushMediaPlaybackState(stateStr, true);
          pushMediaPosition(true);
        } else if (spec.forcePosition) {
          pushMediaPosition(true);
        }
      },

      play(allowGainGraph) {
        if (destroyed || remoteControlled || !currentTrack) return internalGen;
        const allowGraph = allowGainGraph !== false;
        currentTrack.autoplay = true;
        audio.preload = "auto";
        if (audio.readyState >= 1 && pendingSeekSecs !== null) {
          const target = pendingSeekSecs;
          pendingSeekSecs = null;
          seekInternal(target);
        } else {
          const dur = effectiveDuration(0);
          if (audio.ended || (dur > 0 && Number.isFinite(audio.currentTime) && audio.currentTime >= dur - 0.5)) {
            seekInternal(0);
          }
        }
        applyGainToNodes(allowGraph);
        playWithRejectionTracking(internalGen);
        return internalGen;
      },

      pause() {
        if (destroyed) return;
        pendingAutoplayGen = null;
        if (currentTrack) {
          currentTrack.autoplay = false;
        }
        pauseScrobbleClock(0);
        audio.pause();
        if (currentTrack && !remoteControlled) {
          pushMediaPlaybackState("paused", false);
          pushMediaPosition(true);
        }
      },

      seek(secs) {
        if (destroyed) return;
        seekInternal(secs);
      },

      clear() {
        if (destroyed) return internalGen;
        pauseScrobbleClock(0);
        internalGen += 1;
        mediaAttemptSeq += 1;
        currentTrack = null;
        nextTrack = null;
        pendingSeekSecs = null;
        pendingAutoplayGen = null;
        hasPlayedCurrent = false;
        bufferingActive = false;
        lastTimeSecs = 0;
        ignoreWrapUntilSeeked = false;
        resetScrobble("", false);
        audio.loop = false;
        audio.pause();
        audio.removeAttribute("src");
        audio.load();
        clearMediaSession();
        return internalGen;
      },

      setDiscovery(trackId, isDiscovery) {
        if (destroyed || !trackId) return;
        const flag = Boolean(isDiscovery);
        if (scrobbleTrackId === trackId) {
          scrobbleIsDiscovery = flag;
        }
        if (currentTrack && currentTrack.trackId === trackId) {
          currentTrack.isDiscovery = flag;
        }
        if (nextTrack && nextTrack.trackId === trackId) {
          nextTrack.isDiscovery = flag;
        }
      },

      markDiscovery(trackId) {
        api.setDiscovery(trackId, true);
      },

      getSnapshot() {
        return {
          gen: internalGen,
          trackId: currentTrack ? currentTrack.trackId : null,
          nextTrackId: nextTrack ? nextTrack.trackId : null,
          paused: audio.paused,
          ended: audio.ended,
          loop: audio.loop,
          readyState: audio.readyState,
          currentTime: Number.isFinite(audio.currentTime) ? Math.max(0, audio.currentTime) : 0,
          duration: effectiveDuration(0),
          isIos,
          gainStage,
          scrobbleAccumSecs,
          usingFallback: Boolean(currentTrack && currentTrack.usingFallback),
        };
      },

      // Exposed for automated browser tests only.
      _audioElement() {
        return audio;
      },

      destroy() {
        if (destroyed) return;
        destroyed = true;
        pauseScrobbleClock(0);
        audio.removeEventListener("timeupdate", onTimeUpdate);
        audio.removeEventListener("loadedmetadata", onLoadedMetadata);
        audio.removeEventListener("canplay", onCanPlay);
        audio.removeEventListener("playing", onPlaying);
        audio.removeEventListener("waiting", onWaitingOrStalled);
        audio.removeEventListener("stalled", onWaitingOrStalled);
        audio.removeEventListener("pause", onPause);
        audio.removeEventListener("seeking", onSeeking);
        audio.removeEventListener("seeked", onSeeked);
        audio.removeEventListener("ended", onEnded);
        audio.removeEventListener("error", onError);
        if (typeof document !== "undefined") {
          document.removeEventListener("visibilitychange", onVisibilityChange);
        }
        window.removeEventListener("pagehide", onPageHide);
        window.removeEventListener("beforeunload", onPageHide);
        if (
          typeof navigator !== "undefined" &&
          navigator.audioSession &&
          typeof navigator.audioSession.removeEventListener === "function"
        ) {
          navigator.audioSession.removeEventListener("statechange", onAudioSessionStateChange);
        }
        audio.loop = false;
        audio.pause();
        audio.removeAttribute("src");
        try {
          audio.load();
        } catch (_) {}
        if (audio.parentNode) {
          audio.parentNode.removeChild(audio);
        }
        if (pendingAudioCtx) {
          try {
            pendingAudioCtx.close();
          } catch (_) {}
          pendingAudioCtx = null;
        }
        if (audioCtx) {
          try {
            audioCtx.removeEventListener("statechange", onAudioContextStateChange);
            audioCtx.close();
          } catch (_) {}
          audioCtx = null;
          mediaSourceNode = null;
          gainNode = null;
        }
        clearMediaSession();
      },
    };

    return api;
  }

  window.__soulbeetAudio = {
    create: createAudioEngine,
    detectIosWebKit,
    isFormatNativelyPlayable(suffix, contentType, audioEl) {
      const el =
        audioEl || (typeof document !== "undefined" ? document.createElement("audio") : null);
      return isFormatNativelyPlayable(el, suffix, contentType);
    },
  };
})();
