(() => {
  "use strict";
  if (typeof window === "undefined" || window.__soulbeetAudio) return;

  const ARTWORK_EMPTY = [];
  const MAX_LINEAR_GAIN = 4.0;
  const POSITION_PUSH_THROTTLE_MS = 1500;
  const NEAR_END_PREEMPT_SECS = 0.35;
  const MIN_BOUNDARY_DURATION_SECS = 1.5;
  const MAX_FALLBACK_TRACK_IDS = 256;
  const DEFAULT_PRELOAD_LEAD_SECS = 25;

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
    "audio/x-monkeys-audio",
    "audio/x-musepack",
    "audio/x-dsf",
    "audio/x-dff",
    "audio/tak",
    "audio/x-shn",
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
    const preloadLeadSecs =
      Number.isFinite(opts.preloadLeadSecs) && opts.preloadLeadSecs > 0
        ? opts.preloadLeadSecs
        : DEFAULT_PRELOAD_LEAD_SECS;
    const fetchFn =
      typeof opts.fetch === "function"
        ? opts.fetch
        : typeof window !== "undefined" && typeof window.fetch === "function"
        ? window.fetch.bind(window)
        : typeof fetch === "function"
        ? fetch
        : null;

    let destroyed = false;
    let internalGen = 0;
    let mediaAttemptSeq = 0;
    let failedAttemptSeq = -1;
    let playRequestSeq = 0;

    // Active and pre-resolved next track state.
    let currentTrack = null;
    let nextTrack = null;
    let repeatOne = false;
    let remoteControlled = false;
    let pendingSeekSecs = null;
    let pendingAutoplayGen = null;
    const fallbackTrackIds = new Set();

    // Standby preloading state (non-iOS dual-deck) and iOS warm-up state.
    let standby = null; // null | { trackId, url, fallbackUrl, activeUrl, usingFallback, state }
    let iosWarmup = null; // null | { key, trackId, url, activeUrl, controller }
    const unlockedDecks = new WeakSet();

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
        discoveryTrackId: spec.discoveryTrackId || null,
        rgLinear: Number.isFinite(spec.rgLinear) ? spec.rgLinear : 1.0,
      };
    }

    // Boundary and seek tracking (for iOS loop=true wrap detection).
    let hasPlayedCurrent = false;
    let lastTimeSecs = 0;
    let lastTimeupdatePerfMs = 0;
    let ignoreWrapUntilSeeked = false;
    let bufferingActive = false;

    // Gain / Web Audio state (desktop-only lazy per-deck GainNode).
    let userVolume = 1.0;
    let userMuted = false;
    let currentRgLinear = 1.0;
    let replayGainActive = false;
    let gainStage = "uninit"; // "uninit" | "pending" | "active" | "unavailable"
    let audioCtx = null;
    let pendingAudioCtx = null;
    const deckSourceNodes = new WeakMap();
    const deckGainNodes = new WeakMap();
    const deckAttachFailed = new WeakSet();

    // Maps normalized perceptual slider position (0..1) to linear amplitude gain
    // using a cubic curve (vol^3) for parity with libmpv on Desktop.
    function perceptualVolumeToGain(vol) {
      const v = clamp(vol, 0.0, 1.0);
      return v * v * v;
    }

    function computeEffectiveGain() {
      if (userMuted) return 0.0;
      return clamp(
        perceptualVolumeToGain(userVolume) * currentRgLinear,
        0.0,
        MAX_LINEAR_GAIN
      );
    }

    // Wall-clock monotonic scrobble tracker (immune to throttled background timeupdate).
    let history = { userId: "", generation: null, resolved: false, pending: {} };
    let promoted = new Set();
    let activePlay = null;
    let activePlayDuration = 0;
    let playEnded = false;
    let restoredWithoutPlay = false;
    let scrobbleNowPlayingSent = false;
    let unclassifiedPlays = [];
    const pendingLookups = new Set();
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
    let mediaActionsBound = false;
    let lastMetaKey = "";
    let lastPlaybackState = "";
    let lastPosPushMs = 0;

    let deliveringEvent = false;
    function emit(payload) {
      if (destroyed || typeof onEvent !== "function") return;
      if (payload.type === "mediaAction") endClip("interrupted");
      // A MediaSession action can synchronously switch songs inside the WASM callback.
      if (deliveringEvent) {
        const saved = JSON.stringify(payload);
        queueMicrotask(() => emit(JSON.parse(saved)));
        return;
      }
      deliveringEvent = true;
      try {
        onEvent(JSON.stringify(payload));
      } catch (err) {
        if (typeof console !== "undefined" && console.warn) {
          console.warn("[soulbeet-audio] event callback error:", err);
        }
      } finally {
        deliveringEvent = false;
      }
    }

    // Platform-split persistent DOM <audio> elements:
    // - iOS: strictly 1 element (preserves CoreMedia background session & loop=true boundary)
    // - non-iOS: 2 elements (activeDeck + standbyDeck for seamless dual-deck preloading)
    function createAudioElement(id) {
      const el = document.createElement("audio");
      el.id = id;
      el.setAttribute("playsinline", "");
      if (isIos) {
        el.setAttribute("webkit-playsinline", "");
      }
      el.setAttribute("aria-hidden", "true");
      el.preload = "auto";
      el.style.cssText =
        "display:none;position:fixed;width:0;height:0;pointer-events:none;opacity:0;";
      return el;
    }

    // A clip of a song that is not in the library sounds on an element of its own, beside the decks.
    // The queue, scrobbles and MediaSession never learn of it.
    let clip = null; // null | { attempt, el, untilMs, stallMs, stall, isReady, sounds }

    function reportClip(attempt, state) {
      // The caller can be Rust, which must not be called back in the middle of that.
      scheduleMicrotask(() => emit({ type: "clip", attempt, state }));
    }

    // Without a state whoever ends it knows already.
    function endClip(state) {
      if (!clip) return;
      const { attempt, el, stall } = clip;
      clip = null;
      clearTimeout(stall);
      el.pause();
      el.removeAttribute("src");
      el.load();
      if (state) reportClip(attempt, state);
    }

    // Starts over with every bit that is heard.
    function watchClip() {
      clearTimeout(clip.stall);
      clip.stall = setTimeout(() => endClip("failed"), clip.stallMs);
    }

    function applyClipVolume() {
      if (!clip) return;
      clip.el.volume = perceptualVolumeToGain(userVolume);
      clip.el.muted = userMuted || !clip.sounds;
    }

    function onDeviceChange() {
      endClip("interrupted");
    }

    const deckA = createAudioElement("soulbeet-audio-engine");
    const deckB = isIos ? null : createAudioElement("soulbeet-audio-engine-standby");
    if (deckB) {
      deckB.loop = false;
      deckB.muted = true;
    }
    let activeDeck = deckA;
    let standbyDeck = deckB;
    const allDecks = deckB ? [deckA, deckB] : [deckA];

    function mountAudioElements() {
      if (destroyed) return;
      const parent = document.body || document.documentElement;
      if (!parent) return;
      for (let i = 0; i < allDecks.length; i += 1) {
        const deck = allDecks[i];
        if (!deck.isConnected) {
          parent.appendChild(deck);
        }
      }
    }
    mountAudioElements();

    function resolvePlaybackUrl(spec) {
      const rawUrl = (spec && spec.url) || "";
      const fallbackUrl =
        spec && typeof spec.fallbackUrl === "string" ? spec.fallbackUrl.trim() : "";
      const trackId = (spec && spec.trackId) || "";
      if (
        fallbackUrl &&
        fallbackUrl !== rawUrl &&
        (fallbackTrackIds.has(trackId) ||
          !isFormatNativelyPlayable(activeDeck, spec.suffix, spec.contentType))
      ) {
        return { activeUrl: fallbackUrl, usingFallback: true };
      }
      return { activeUrl: rawUrl, usingFallback: false };
    }

    function ensureAudioSession() {
      try {
        if (typeof navigator !== "undefined" && navigator.audioSession) {
          if (navigator.audioSession.type !== "playback") {
            navigator.audioSession.type = "playback";
          }
        }
      } catch (_) {}
    }

    function currentActivePosition() {
      return Number.isFinite(activeDeck.currentTime)
        ? Math.max(0, activeDeck.currentTime)
        : 0;
    }

    function effectiveDuration(fallback) {
      if (Number.isFinite(activeDeck.duration) && activeDeck.duration > 0) {
        return activeDeck.duration;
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
      if (standbyDeck) {
        standbyDeck.loop = false;
      }
      if (!currentTrack || remoteControlled) {
        activeDeck.loop = false;
        return;
      }
      if (repeatOne) {
        activeDeck.loop = true;
        return;
      }
      // On iOS WebKit, keep activeDeck.loop = true whenever a next track is queued AND
      // track duration is known and >= MIN_BOUNDARY_DURATION_SECS so the element
      // never hits natural `ended` (which causes RunningBoard to drop
      // ProcessAssertionType::MediaPlayback in standalone Home Screen PWAs).
      // Short/unknown-duration tracks leave loop=false so `ended` fires cleanly.
      const dur = effectiveDuration(0);
      activeDeck.loop = isIos && nextTrack !== null && dur >= MIN_BOUNDARY_DURATION_SECS;
    }

    // =========================================================================
    // STANDBY PRELOADING (NON-iOS) & LEAD-WINDOW WARM-UP (iOS)
    // =========================================================================

    function retireDeck(deck) {
      if (!deck) return;
      deck.loop = false;
      deck.muted = true;
      try {
        deck.pause();
      } catch (_) {}
      try {
        deck.removeAttribute("src");
      } catch (_) {}
      try {
        deck.load();
      } catch (_) {}
    }

    function disarmStandby() {
      standby = null;
      if (!standbyDeck) return;
      standbyDeck.loop = false;
      standbyDeck.muted = true;
      if (standbyDeck.getAttribute("src")) {
        retireDeck(standbyDeck);
      } else {
        try {
          standbyDeck.pause();
        } catch (_) {}
      }
    }

    function abortIosWarmup() {
      if (!iosWarmup) return;
      const controller = iosWarmup.controller;
      iosWarmup = null;
      if (controller && typeof controller.abort === "function") {
        try {
          controller.abort();
        } catch (_) {}
      }
    }

    function isStandbyMatchingTrack(trackSpec, resolved) {
      if (!standby || !trackSpec || !trackSpec.trackId) return false;
      if (standby.trackId !== trackSpec.trackId) return false;
      if (standby.activeUrl === resolved.activeUrl) return true;
      if (
        standby.usingFallback &&
        trackSpec.fallbackUrl &&
        standby.activeUrl === trackSpec.fallbackUrl
      ) {
        return true;
      }
      return false;
    }

    function isIosWarmupMatchingTrack(trackSpec, resolved) {
      if (!iosWarmup || !trackSpec || !trackSpec.trackId) return false;
      return (
        iosWarmup.trackId === trackSpec.trackId &&
        iosWarmup.activeUrl === resolved.activeUrl
      );
    }

    function armStandbyDeck(trackSpec, resolved) {
      if (isIos || !standbyDeck || !trackSpec || !resolved.activeUrl) return;
      if (standby && isStandbyMatchingTrack(trackSpec, resolved)) {
        return;
      }
      disarmStandby();
      standby = {
        trackId: trackSpec.trackId,
        url: trackSpec.url,
        fallbackUrl: trackSpec.fallbackUrl,
        activeUrl: resolved.activeUrl,
        usingFallback: resolved.usingFallback,
        state: "loading",
      };
      standbyDeck.loop = false;
      standbyDeck.muted = true;
      standbyDeck.preload = "auto";
      standbyDeck.src = standby.activeUrl;
    }

    function warmIosNextTrack(trackSpec, resolved) {
      if (!isIos || !trackSpec || !resolved.activeUrl) return;
      if (currentTrack && resolved.activeUrl === currentTrack.activeUrl) return;
      if (typeof fetchFn !== "function") return;

      const key = (trackSpec.trackId || "") + "\0" + resolved.activeUrl;
      if (iosWarmup && iosWarmup.key === key) return;
      abortIosWarmup();

      const controller = typeof AbortController === "function" ? new AbortController() : null;
      const url = resolved.activeUrl;
      const fetchOpts = isSameOriginUrl(url)
        ? {
            method: "GET",
            headers: { Range: "bytes=0-1" },
            credentials: "same-origin",
          }
        : {
            method: "HEAD",
            mode: "cors",
            credentials: "omit",
          };
      if (controller) {
        fetchOpts.signal = controller.signal;
      }

      iosWarmup = {
        key,
        trackId: trackSpec.trackId,
        url: trackSpec.url,
        activeUrl: url,
        controller,
      };

      try {
        const promise = fetchFn(url, fetchOpts);
        if (promise && typeof promise.then === "function") {
          promise.then(
            (resp) => {
              if (resp && resp.body && typeof resp.body.cancel === "function") {
                try {
                  const cancelRes = resp.body.cancel();
                  if (cancelRes && typeof cancelRes.catch === "function") {
                    cancelRes.catch(() => {});
                  }
                } catch (_) {}
              }
            },
            () => {}
          );
        }
      } catch (_) {}
    }

    function maybePreloadNext(ctArg, durArg) {
      if (destroyed || remoteControlled || repeatOne) return;
      if (
        !currentTrack ||
        !nextTrack ||
        !hasPlayedCurrent ||
        activeDeck.paused ||
        bufferingActive ||
        activeDeck.readyState < 3
      ) {
        return;
      }
      if (typeof navigator !== "undefined") {
        if (navigator.onLine === false) return;
        if (navigator.connection && navigator.connection.saveData === true) return;
      }
      const ct = Number.isFinite(ctArg) ? Math.max(0, ctArg) : currentActivePosition();
      const dur = Number.isFinite(durArg) && durArg > 0 ? durArg : effectiveDuration(0);
      if (!Number.isFinite(dur) || dur <= 0 || dur - ct > preloadLeadSecs) {
        return;
      }
      const resolved = resolvePlaybackUrl(nextTrack);
      if (!resolved.activeUrl) return;
      if (isIos) {
        warmIosNextTrack(nextTrack, resolved);
      } else {
        armStandbyDeck(nextTrack, resolved);
      }
    }

    function maybeDisarmStandbyOnSeek(targetSecs, dur) {
      if (isIos || !standbyDeck || !standby) return;
      if (standby.state === "loading" && standbyDeck.readyState < 3) {
        if (Number.isFinite(dur) && dur > 0 && dur - targetSecs > preloadLeadSecs + 10) {
          disarmStandby();
        }
      }
    }

    function onStandbyLoadedMetadata(deck) {
      if (destroyed || remoteControlled || deck !== standbyDeck || !standby) return;
      if (!deck.getAttribute("src") || deck.readyState < 1) return;
      if (standby.usingFallback) {
        rememberFallbackTrackId(standby.trackId);
      }
      if (deck.readyState >= 3 && standby.state === "loading") {
        standby.state = "ready";
      }
    }

    function onStandbyCanPlay(deck) {
      if (destroyed || remoteControlled || deck !== standbyDeck || !standby) return;
      if (!deck.getAttribute("src") || deck.readyState < 3) return;
      if (standby.usingFallback) {
        rememberFallbackTrackId(standby.trackId);
      }
      if (standby.state === "loading") {
        standby.state = "ready";
      }
    }

    function onStandbyError(deck) {
      if (
        destroyed ||
        remoteControlled ||
        deck !== standbyDeck ||
        !standby ||
        !deck.getAttribute("src") ||
        !deck.error
      ) {
        return;
      }
      const code = deck.error.code || 0;
      if (
        (code === 3 || code === 4) &&
        !standby.usingFallback &&
        standby.fallbackUrl &&
        standby.fallbackUrl !== standby.activeUrl
      ) {
        standby.usingFallback = true;
        standby.activeUrl = standby.fallbackUrl;
        standby.state = "loading";
        standbyDeck.loop = false;
        standbyDeck.muted = true;
        standbyDeck.preload = "auto";
        standbyDeck.src = standby.activeUrl;
        return;
      }
      standby.state = "failed";
      retireDeck(standbyDeck);
    }

    // =========================================================================
    // WALL-CLOCK SCROBBLE TRACKER
    // =========================================================================

    function newPlayId() {
      const crypto = window.crypto;
      if (!crypto) return null;
      if (crypto.randomUUID) return crypto.randomUUID();
      // HTTP on the local network still supports getRandomValues.
      const bytes = crypto.getRandomValues(new Uint8Array(16));
      bytes[6] = (bytes[6] & 15) | 64;
      bytes[8] = (bytes[8] & 63) | 128;
      const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
      return [hex.slice(0, 8), hex.slice(8, 12), hex.slice(12, 16), hex.slice(16, 20), hex.slice(20)].join("-");
    }

    function belongsToListener(play) {
      return play && history.userId && history.userId === play.expected_user_id &&
        window.location.origin === play.expected_server;
    }

    function resolvePlay(play, track) {
      if (!belongsToListener(play)) return;
      const id = play.song_id;
      const row = Object.hasOwn(history.pending, id) ? history.pending[id] : null;
      if (row || track?.isDiscovery) {
        play.is_preview = true;
        play.discovery_track_id ||= row || track?.discoveryTrackId || null;
      } else if (play.is_preview === null && history.resolved) {
        play.is_preview = false;
      }
    }

    function classifyMissingId(play) {
      if (!history.incomplete || !belongsToListener(play) || play.is_preview !== null ||
          pendingLookups.has(play.play_id)) return;
      pendingLookups.add(play.play_id);
      emit({
        type: "classifyPlay",
        playId: play.play_id,
        trackId: play.song_id,
        userId: play.expected_user_id,
      });
    }

    function submitPlay(play) {
      if (!belongsToListener(play) || play.submitted || play.is_preview === null) return;
      if (play.is_preview) {
        if (play.generation == null || play.generation !== history.generation) return;
        play.submitted = true;
        emit({ type: "discoveryPlay", play });
      } else {
        if (!history.resolved && !history.incomplete) return;
        play.submitted = true;
        emit({ type: "scrobbleSubmit", trackId: play.song_id, userId: play.expected_user_id });
      }
    }

    function announcePlaying() {
      if ((history.resolved || history.incomplete) && !scrobbleNowPlayingSent && scrobblePlayingSinceMs !== null &&
          belongsToListener(activePlay) && activePlay.is_preview === false) {
        scrobbleNowPlayingSent = true;
        emit({ type: "scrobbleNowPlaying", trackId: activePlay.song_id, userId: activePlay.expected_user_id });
      }
    }

    function qualifies(play, duration) {
      return play && !play.submitted && duration >= 30 &&
        play.listened_ms >= Math.min(duration * 500, 240000);
    }

    function resetScrobble(spec) {
      if (activePlay?.is_preview === null && qualifies(activePlay, activePlayDuration) &&
          spec?.activePlay?.play_id !== activePlay.play_id) {
        // Keep only completed listens awaiting this account's initial pending list.
        if (unclassifiedPlays.length >= 32) unclassifiedPlays.shift();
        unclassifiedPlays.push(activePlay);
      }
      const saved = spec?.activePlay;
      activePlay = saved && saved.song_id === currentTrack?.trackId ? { ...saved } : null;
      restoredWithoutPlay = Boolean(spec?.restoring && !activePlay);
      scrobbleNowPlayingSent = false;
      scrobbleAccumSecs = (activePlay?.listened_ms || 0) / 1000;
      scrobblePlayingSinceMs = null;
      activePlayDuration = 0;
      playEnded = false;
      resolvePlay(activePlay, currentTrack);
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
            : Number.isFinite(activeDeck.currentTime)
            ? Math.max(0, activeDeck.currentTime)
            : lastTimeSecs;
          let maxProgress = dt;
          if (ct >= lastTimeSecs) {
            maxProgress = ct - lastTimeSecs + 2.0;
          } else if (activeDeck.loop && dur > 0) {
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
      if (activePlay) {
        if (hasPlayedCurrent && dur > 0) activePlayDuration = dur;
        activePlay.listened_ms = Math.floor(scrobbleAccumSecs * 1000);
        if (qualifies(activePlay, activePlayDuration)) submitPlay(activePlay);
      }
    }

    function pauseScrobbleClock(durationFallback) {
      flushScrobbleClock(durationFallback);
      scrobblePlayingSinceMs = null;
    }

    function startScrobbleClock() {
      if (!hasPlayedCurrent || !currentTrack?.trackId || remoteControlled || activeDeck.seeking || bufferingActive) return;
      if (playEnded) resetScrobble();
      if (!activePlay) {
        const playId = newPlayId();
        if (!playId || !history.userId) return;
        activePlay = {
          play_id: playId,
          song_id: currentTrack.trackId,
          discovery_track_id: currentTrack.discoveryTrackId,
          is_preview: null,
          expected_server: window.location.origin,
          expected_user_id: history.userId,
          generation: restoredWithoutPlay ? null : history.generation,
          started_at_ms: Date.now(),
          listened_ms: 0,
          submitted: false,
        };
        resolvePlay(activePlay, currentTrack);
      }
      if (scrobblePlayingSinceMs === null) {
        scrobblePlayingSinceMs = perfNow();
      }
      classifyMissingId(activePlay);
      announcePlaying();
    }

    // =========================================================================
    // DESKTOP-ONLY LAZY PER-DECK WEB AUDIO GAIN GRAPH (BYPASSED ON iOS/iPadOS)
    // =========================================================================

    function attachDeckToAudioContext(deck, ctx) {
      if (!deck || !ctx || deckAttachFailed.has(deck)) {
        return null;
      }
      if (deckSourceNodes.has(deck)) {
        return deckGainNodes.get(deck) || null;
      }
      try {
        const src = ctx.createMediaElementSource(deck);
        const g = ctx.createGain();
        g.gain.value = computeEffectiveGain();
        src.connect(g);
        g.connect(ctx.destination);
        deckSourceNodes.set(deck, src);
        deckGainNodes.set(deck, g);
        return g;
      } catch (_) {
        deckAttachFailed.add(deck);
        return null;
      }
    }

    function applyGainToNodes(allowInitGraph, immediate) {
      activeDeck.muted = Boolean(userMuted);

      // Never attach AudioContext / createMediaElementSource on iOS WebKit:
      // WebKit suspends AudioContext on screen lock, silencing background audio.
      if (isIos) {
        activeDeck.volume = 1.0;
        return;
      }

      const url = currentTrack ? currentTrack.activeUrl : activeDeck.src;
      let deckGain = deckGainNodes.get(activeDeck);

      if (
        !deckGain &&
        gainStage === "active" &&
        audioCtx &&
        replayGainActive &&
        isSameOriginUrl(url) &&
        !deckAttachFailed.has(activeDeck)
      ) {
        deckGain = attachDeckToAudioContext(activeDeck, audioCtx);
      }

      if (gainStage === "active" && audioCtx && deckGain) {
        if (audioCtx.state !== "running") {
          try {
            const r = audioCtx.resume();
            if (r && typeof r.catch === "function") r.catch(() => {});
          } catch (_) {}
        }
        activeDeck.volume = 1.0;
        const targetGain = computeEffectiveGain();
        try {
          const now = audioCtx.currentTime;
          deckGain.gain.cancelScheduledValues(now);
          if (immediate === true) {
            deckGain.gain.setValueAtTime(targetGain, now);
          } else {
            deckGain.gain.setTargetAtTime(targetGain, now, 0.02);
          }
        } catch (_) {
          deckGain.gain.value = targetGain;
        }
        return;
      }

      // Fallback volume whenever GainNode is uninitialized or unavailable for this deck.
      activeDeck.volume = clamp(
        perceptualVolumeToGain(userVolume) * currentRgLinear,
        0.0,
        1.0
      );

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
        isSameOriginUrl(url) &&
        !deckAttachFailed.has(activeDeck)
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
          const targetDeck = activeDeck;
          const activeUrl = currentTrack ? currentTrack.activeUrl : targetDeck.src;
          if (
            ctx.state !== "running" ||
            !replayGainActive ||
            !isSameOriginUrl(activeUrl) ||
            deckAttachFailed.has(targetDeck)
          ) {
            // Do not permanently bind <audio> to a suspended context or cross-origin URL.
            pendingAudioCtx = null;
            gainStage = "uninit";
            try {
              ctx.close();
            } catch (_) {}
            return;
          }
          const g = attachDeckToAudioContext(targetDeck, ctx);
          if (!g) {
            // Keep global gainStage recoverable so the other deck can still bind later.
            pendingAudioCtx = null;
            gainStage = "uninit";
            try {
              ctx.close();
            } catch (_) {}
            return;
          }
          pendingAudioCtx = null;
          audioCtx = ctx;
          gainStage = "active";
          targetDeck.volume = 1.0;
          ctx.addEventListener("statechange", onAudioContextStateChange);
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
        !activeDeck.paused &&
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
          : Number.isFinite(activeDeck.currentTime)
          ? activeDeck.currentTime
          : 0;
      const pos = clamp(rawPos, 0, dur);
      const rate =
        Number.isFinite(activeDeck.playbackRate) && activeDeck.playbackRate > 0
          ? activeDeck.playbackRate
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
      mediaActionsBound = true;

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
              if (
                !remoteControlled &&
                currentTrack &&
                activeDeck.paused &&
                activeDeck.src &&
                !activeDeck.error
              ) {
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
              if (!remoteControlled) api.pause();
              emit({ type: "mediaAction", action: "pause" });
            }
          : null
      );

      safeSetActionHandler(
        ms,
        "stop",
        mediaActions.stop
          ? () => {
              if (!remoteControlled) api.pause();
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
                typeof activeDeck.fastSeek === "function" &&
                activeDeck.readyState >= 1
              ) {
                ignoreWrapUntilSeeked = true;
                lastTimeSecs = target;
                maybeDisarmStandbyOnSeek(target, effectiveDuration(0));
                activeDeck.fastSeek(target);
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
      mediaActionsBound = false;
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

    // One second try per song, with the format every browser plays.
    function tryFallbackTranscode(triggerGen, reason, playRequested) {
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

      // A paused song stays paused, even when its source has to be replaced.
      const shouldResumePlayback =
        playRequested || !activeDeck.paused || (currentTrack.autoplay && !hasPlayedCurrent);

      pauseScrobbleClock(0);
      mediaAttemptSeq += 1;
      currentTrack.usingFallback = true;
      currentTrack.activeUrl = currentTrack.fallbackUrl;

      if (
        pendingSeekSecs === null &&
        Number.isFinite(activeDeck.currentTime) &&
        activeDeck.currentTime > 0.5
      ) {
        pendingSeekSecs = activeDeck.currentTime;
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

      if (shouldResumePlayback || pendingAutoplayGen === internalGen) {
        emit({ type: "recovering", gen: internalGen, trackId: currentTrack.trackId });
      }

      const prevSrc = activeDeck.getAttribute("src") || "";
      if (pendingAutoplayGen === internalGen) {
        activeDeck.preload = "auto";
        activeDeck.src = currentTrack.activeUrl;
        if (isIos || prevSrc === currentTrack.activeUrl) {
          activeDeck.load();
        }
        applyGainToNodes(false, false);
      } else if (shouldResumePlayback) {
        activeDeck.preload = "auto";
        activeDeck.src = currentTrack.activeUrl;
        if (isIos || prevSrc === currentTrack.activeUrl) {
          activeDeck.load();
        }
        applyGainToNodes(false, false);
        playWithRejectionTracking(internalGen, {
          promotedFromStandby: !unlockedDecks.has(activeDeck),
        });
      } else {
        activeDeck.preload = "metadata";
        activeDeck.src = currentTrack.activeUrl;
        if (isIos || prevSrc === currentTrack.activeUrl) {
          activeDeck.load();
        }
        applyGainToNodes(false, false);
      }

      return true;
    }

    function fallbackToUnlockedDeck(expectedGen) {
      if (
        destroyed ||
        remoteControlled ||
        isIos ||
        !standbyDeck ||
        !currentTrack ||
        expectedGen !== internalGen ||
        !unlockedDecks.has(standbyDeck)
      ) {
        return false;
      }

      const rejectedDeck = activeDeck;
      activeDeck = standbyDeck;
      standbyDeck = rejectedDeck;
      disarmStandby();
      mediaAttemptSeq += 1;

      const prevSrc = activeDeck.getAttribute("src") || "";
      activeDeck.preload = "auto";
      activeDeck.src = currentTrack.activeUrl;
      if (prevSrc === currentTrack.activeUrl) {
        activeDeck.load();
      }
      syncLoopFlag();
      applyGainToNodes(false, true);
      playWithRejectionTracking(expectedGen, { promotedFromStandby: false });
      return true;
    }

    // The rejection of play() and the error event tell the same failure, in an order that
    // depends on the browser.
    function reportFailedStream() {
      bufferingActive = false;
      pendingSeekSecs = null;
      pendingAutoplayGen = null;
      pauseScrobbleClock(0);
      pushMediaPlaybackState("paused", false);
      if (failedAttemptSeq === mediaAttemptSeq) return;
      failedAttemptSeq = mediaAttemptSeq;
      emit({
        type: "error",
        gen: internalGen,
        trackId: currentTrack.trackId,
      });
    }

    function reportRejectedPlay(err) {
      if (currentTrack && isNotSupportedError(err)) {
        reportFailedStream();
        return;
      }
      emit({
        type: "playRejected",
        gen: internalGen,
        trackId: currentTrack ? currentTrack.trackId : "",
        notAllowed: isNotAllowedError(err),
        name: (err && err.name) || "Error",
        message: (err && err.message) || String(err),
      });
    }

    function cancelPlayRequest() {
      playRequestSeq += 1;
      pendingAutoplayGen = null;
      if (currentTrack) currentTrack.autoplay = false;
    }

    function playWithRejectionTracking(expectedGen, playOpts) {
      const deck = activeDeck;
      const attempt = mediaAttemptSeq;
      // Pause or another play() can supersede a request without changing the source.
      const request = ++playRequestSeq;
      const isCurrent = () =>
        !destroyed && !remoteControlled && deck === activeDeck &&
        expectedGen === internalGen && attempt === mediaAttemptSeq && request === playRequestSeq;
      const promotedFromStandby = Boolean(playOpts && playOpts.promotedFromStandby);
      if (clip && clip.sounds) endClip("interrupted");
      ensureAudioSession();
      resumeDesktopAudioContext();
      let promise;
      try {
        promise = deck.play();
      } catch (err) {
        if (isCurrent() && !isAbortError(err)) {
          if (
            promotedFromStandby &&
            isNotAllowedError(err) &&
            !unlockedDecks.has(deck) &&
            !isIos &&
            standbyDeck &&
            unlockedDecks.has(standbyDeck) &&
            fallbackToUnlockedDeck(expectedGen)
          ) {
            return;
          }
          if (
            isNotSupportedError(err) &&
            tryFallbackTranscode(expectedGen, "play_not_supported_sync", true)
          ) {
            return;
          }
          // Defer synchronous rejection by a microtask so Rust finishes storing
          // `load_gen = load_track(...)` before evaluating the event generation.
          scheduleMicrotask(() => {
            if (isCurrent()) reportRejectedPlay(err);
          });
        }
        return;
      }
      if (promise && typeof promise.then === "function") {
        promise.then(
          () => {
            if (destroyed) return;
            unlockedDecks.add(deck);
          },
          (err) => {
            if (!isCurrent() || isAbortError(err)) return;
            if (
              promotedFromStandby &&
              isNotAllowedError(err) &&
              !unlockedDecks.has(deck) &&
              !isIos &&
              standbyDeck &&
              unlockedDecks.has(standbyDeck) &&
              fallbackToUnlockedDeck(expectedGen)
            ) {
              return;
            }
            if (
              isNotSupportedError(err) &&
              tryFallbackTranscode(expectedGen, "play_not_supported", true)
            ) {
              return;
            }
            reportRejectedPlay(err);
          }
        );
      } else if (!destroyed) {
        unlockedDecks.add(deck);
      }
    }

    function seekInternal(secs) {
      if (!Number.isFinite(secs) || secs < 0) return;
      const dur = effectiveDuration(0);
      const clamped = dur > 0 ? clamp(secs, 0, dur) : secs;
      pauseScrobbleClock(dur);
      ignoreWrapUntilSeeked = true;
      lastTimeSecs = clamped;
      lastTimeupdatePerfMs = perfNow();
      maybeDisarmStandbyOnSeek(clamped, dur);
      if (activeDeck.readyState >= 1) {
        pendingSeekSecs = null;
        try {
          activeDeck.currentTime = clamped;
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
      const resolved = resolvePlaybackUrl(incoming);

      const canPromoteStandby =
        !isIos &&
        Boolean(standbyDeck) &&
        Boolean(standby) &&
        standby.state !== "failed" &&
        Boolean(incoming.trackId) &&
        standby.trackId === incoming.trackId &&
        (standby.activeUrl === resolved.activeUrl ||
          (standby.usingFallback &&
            Boolean(incoming.fallbackUrl) &&
            standby.activeUrl === incoming.fallbackUrl)) &&
        Boolean(standbyDeck.getAttribute("src"));

      // Flush final scrobble playtime for the outgoing track while activeDeck is still outgoing.
      pauseScrobbleClock(currentTrack ? currentTrack.duration : 0);
      abortIosWarmup();

      internalGen += 1;
      mediaAttemptSeq += 1;
      const myGen = internalGen;

      if (canPromoteStandby) {
        const outgoing = activeDeck;
        const promotedStandby = standby;
        activeDeck = standbyDeck;
        standbyDeck = outgoing;
        standby = null;

        currentTrack = {
          trackId: incoming.trackId || "",
          url: incoming.url || "",
          fallbackUrl: incoming.fallbackUrl || "",
          suffix: incoming.suffix || "",
          contentType: incoming.contentType || "",
          activeUrl: promotedStandby.activeUrl,
          usingFallback: promotedStandby.usingFallback,
          autoplay: true,
          title: incoming.title || "",
          artist: incoming.artist || "",
          album: incoming.album || "",
          artwork: Array.isArray(incoming.artwork) ? incoming.artwork : ARTWORK_EMPTY,
          duration: Number.isFinite(incoming.duration) ? incoming.duration : 0,
          isDiscovery: Boolean(incoming.isDiscovery),
          discoveryTrackId: incoming.discoveryTrackId,
        };
        nextTrack = null;

        if (activeDeck.readyState >= 1 && activeDeck.currentTime !== 0) {
          try {
            activeDeck.currentTime = 0;
          } catch (_) {}
        }
        if (promotedStandby.usingFallback && activeDeck.readyState >= 1) {
          rememberFallbackTrackId(currentTrack.trackId);
        }

        pendingSeekSecs = null;
        pendingAutoplayGen = null;
        hasPlayedCurrent = false;
        lastTimeSecs = 0;
        lastTimeupdatePerfMs = perfNow();
        ignoreWrapUntilSeeked = false;
        bufferingActive = false;
        currentRgLinear = Number.isFinite(incoming.rgLinear) ? incoming.rgLinear : 1.0;

        syncLoopFlag();
        applyGainToNodes(false, true);

        // Start promoted deck FIRST, then retire outgoing BEFORE emit so synchronous
        // setNextTrack(N+2) inside trackAdvanced is never clobbered. Guard against
        // synchronous NotAllowedError fallback having swapped activeDeck back to outgoing.
        playWithRejectionTracking(myGen, { promotedFromStandby: true });
        if (outgoing !== activeDeck) {
          retireDeck(outgoing);
        }
      } else {
        disarmStandby();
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
          discoveryTrackId: incoming.discoveryTrackId,
        };
        nextTrack = null;
        pendingSeekSecs = null;
        pendingAutoplayGen = null;
        hasPlayedCurrent = false;
        lastTimeSecs = 0;
        lastTimeupdatePerfMs = perfNow();
        ignoreWrapUntilSeeked = false;
        bufferingActive = false;
        currentRgLinear = Number.isFinite(incoming.rgLinear) ? incoming.rgLinear : 1.0;

        syncLoopFlag();

        // CRITICAL: Start the next track synchronously BEFORE calling back into WASM
        // so iOS CoreMedia receives src + load() + play() in the exact media turn.
        const prevSrc = activeDeck.getAttribute("src") || "";
        activeDeck.preload = "auto";
        activeDeck.src = currentTrack.activeUrl;
        if (isIos || prevSrc === currentTrack.activeUrl) {
          activeDeck.load();
        }
        applyGainToNodes(false, true);
        playWithRejectionTracking(myGen, { promotedFromStandby: false });
      }

      resetScrobble();
      pushMediaMetadata(incoming, true);
      pushMediaPosition(true);

      // Notify Rust synchronously so PlayerState advances and pushes the NEXT upcoming
      // track (N+2) back into JS via setNextTrack before this tick returns.
      emit({
        type: "trackAdvanced",
        gen: myGen,
        fromTrackId,
        toTrackId: incoming.trackId,
        duration: effectiveDuration(incoming.duration),
        trigger: trigger || "ended",
      });

      return true;
    }

    function handleRepeatOneCycle(fromEndedEvent) {
      if (!currentTrack) return;
      pauseScrobbleClock(currentTrack.duration);
      resetScrobble();
      lastTimeSecs = 0;
      lastTimeupdatePerfMs = perfNow();
      ignoreWrapUntilSeeked = false;
      if (fromEndedEvent) {
        try {
          activeDeck.currentTime = 0;
        } catch (_) {}
        playWithRejectionTracking(internalGen, { promotedFromStandby: false });
      } else if (!activeDeck.paused) {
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
        activeDeck.paused ||
        activeDeck.seeking ||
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
        activeDeck.loop &&
        ct < lastTimeSecs - 1.0 &&
        lastTimeSecs + elapsedWall >= dur - 1.5;
      const fullCycleWrap =
        activeDeck.loop &&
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
    // DOM <audio>, DOCUMENT, AND WINDOW EVENT LISTENERS (DECK-SCOPED)
    // =========================================================================

    function onTimeUpdate(deck) {
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (pendingSeekSecs !== null || activeDeck.seeking) return;
      const ct = Number.isFinite(activeDeck.currentTime)
        ? Math.max(0, activeDeck.currentTime)
        : 0;
      const dur = effectiveDuration(0);

      // Recover from stuck Buffering if playback resumed without a second `playing` event.
      if (bufferingActive && !activeDeck.paused && activeDeck.readyState >= 3) {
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

      if (!activeDeck.paused) {
        if (hasPlayedCurrent && !bufferingActive && !activeDeck.seeking && scrobblePlayingSinceMs === null) {
          startScrobbleClock();
        }
        flushScrobbleClock(dur, ct);
      }

      lastTimeSecs = ct;
      lastTimeupdatePerfMs = perfNow();
      maybePreloadNext(ct, dur);
      pushMediaPosition(false);

      emit({
        type: "timeupdate",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: ct,
        duration: dur,
      });
    }

    function onLoadedMetadata(deck) {
      if (deck === standbyDeck) {
        onStandbyLoadedMetadata(deck);
        return;
      }
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (currentTrack.usingFallback) {
        rememberFallbackTrackId(currentTrack.trackId);
      }
      const dur = effectiveDuration(0);
      let appliedSeek = null;
      if (pendingSeekSecs !== null) {
        const target = pendingSeekSecs;
        pendingSeekSecs = null;
        const clamped = dur > 0 ? clamp(target, 0, dur) : Math.max(0, target);
        ignoreWrapUntilSeeked = true;
        lastTimeSecs = clamped;
        try {
          activeDeck.currentTime = clamped;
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

    function onCanPlay(deck) {
      if (deck === standbyDeck) {
        onStandbyCanPlay(deck);
        return;
      }
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (bufferingActive && hasPlayedCurrent && !activeDeck.paused) {
        bufferingActive = false;
        startScrobbleClock();
        pushMediaPlaybackState("playing", false);
        emit({
          type: "playing",
          gen: internalGen,
          trackId: currentTrack.trackId,
          currentTime: Number.isFinite(activeDeck.currentTime)
            ? Math.max(0, activeDeck.currentTime)
            : 0,
          duration: effectiveDuration(0),
        });
      }
      maybePreloadNext();
    }

    function onPlaying(deck) {
      if (deck !== activeDeck) {
        if (deck === standbyDeck) {
          try {
            deck.pause();
          } catch (_) {}
        }
        return;
      }
      if (destroyed || !currentTrack) return;
      if (remoteControlled) {
        activeDeck.pause();
        return;
      }
      unlockedDecks.add(deck);
      hasPlayedCurrent = true;
      bufferingActive = false;
      ignoreWrapUntilSeeked = false;
      lastTimeupdatePerfMs = perfNow();
      resumeDesktopAudioContext();
      startScrobbleClock();
      syncLoopFlag();
      const ct = Number.isFinite(activeDeck.currentTime)
        ? Math.max(0, activeDeck.currentTime)
        : 0;
      const dur = effectiveDuration(0);
      maybePreloadNext(ct, dur);
      pushMediaMetadata(currentTrack, false);
      pushMediaPlaybackState("playing", false);
      // Re-bind MediaSession handlers on `playing` so iOS Lock Screen never drops them.
      bindMediaActions();
      pushMediaPosition(true);
      emit({
        type: "playing",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: ct,
        duration: dur,
      });
    }

    function onWaitingOrStalled(deck) {
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled || activeDeck.paused) return;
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

    function onPause(deck) {
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (activeDeck.ended || !activeDeck.paused) return;
      cancelPlayRequest();
      bufferingActive = false;
      pauseScrobbleClock(0);
      pushMediaPlaybackState("paused", false);
      pushMediaPosition(true);
      emit({
        type: "pause",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: Number.isFinite(activeDeck.currentTime)
          ? Math.max(0, activeDeck.currentTime)
          : 0,
        duration: effectiveDuration(0),
      });
    }

    function onSeeking(deck) {
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      ignoreWrapUntilSeeked = true;
      pauseScrobbleClock(0);
    }

    function onSeeked(deck) {
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (pendingSeekSecs !== null) return;
      const ct = Number.isFinite(activeDeck.currentTime)
        ? Math.max(0, activeDeck.currentTime)
        : 0;
      const dur = effectiveDuration(0);
      lastTimeSecs = ct;
      lastTimeupdatePerfMs = perfNow();
      ignoreWrapUntilSeeked = false;
      maybeDisarmStandbyOnSeek(ct, dur);
      if (hasPlayedCurrent && !activeDeck.paused && activeDeck.readyState >= 2) {
        startScrobbleClock();
      }
      maybePreloadNext(ct, dur);
      pushMediaPosition(true);
      emit({
        type: "timeupdate",
        gen: internalGen,
        trackId: currentTrack.trackId,
        currentTime: ct,
        duration: dur,
      });
    }

    function onEnded(deck) {
      if (deck !== activeDeck) return;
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
      playEnded = true;
      pushMediaPlaybackState("paused", false);
      emit({
        type: "ended",
        gen: internalGen,
        trackId: currentTrack.trackId,
      });
    }

    function onError(deck) {
      if (deck === standbyDeck) {
        onStandbyError(deck);
        return;
      }
      if (deck !== activeDeck) return;
      if (destroyed || !currentTrack || remoteControlled) return;
      if (!activeDeck.getAttribute("src")) return;
      if (!activeDeck.error) return;
      const code = activeDeck.error.code || 0;
      if (
        (code === 3 || code === 4) &&
        tryFallbackTranscode(internalGen, "media_error_" + code, false)
      ) {
        return;
      }
      reportFailedStream();
    }

    function onVisibilityChange() {
      if (destroyed || typeof document === "undefined") return;
      if (document.visibilityState !== "visible") {
        endClip("left");
        return;
      }
      if (!currentTrack || remoteControlled) return;

      resumeDesktopAudioContext();

      const ct = Number.isFinite(activeDeck.currentTime)
        ? Math.max(0, activeDeck.currentTime)
        : 0;
      const dur = effectiveDuration(0);

      // Catch any iOS loop wrap that occurred while backgrounded before timeupdate fired.
      if (checkBoundaryTransition(ct, dur, "visibilitychange")) {
        return;
      }

      maybePreloadNext(ct, dur);

      if (!activeDeck.paused && activeDeck.readyState >= 2) {
        flushScrobbleClock(dur, ct);
        pushMediaMetadata(currentTrack, false);
        pushMediaPlaybackState("playing", false);
        bindMediaActions();
        pushMediaPosition(true);
      } else if (activeDeck.paused && !activeDeck.ended) {
        pushMediaPlaybackState("paused", false);
        pushMediaPosition(true);
      }

      emit({
        type: "visibilitySync",
        gen: internalGen,
        trackId: currentTrack.trackId,
        paused: activeDeck.paused,
        ended: activeDeck.ended,
        readyState: activeDeck.readyState,
        currentTime: ct,
        duration: dur,
      });
    }

    function onPageHide() {
      if (destroyed) return;
      endClip("left");
      // Flush accrued playtime without nulling the scrobble clock so cancelled
      // navigations or iOS backgrounded playback continue scrobbling normally.
      flushScrobbleClock(0);
      emit({
        type: "pageHide",
        gen: internalGen,
        trackId: currentTrack ? currentTrack.trackId : "",
        currentTime: Number.isFinite(activeDeck.currentTime)
          ? Math.max(0, activeDeck.currentTime)
          : 0,
        duration: effectiveDuration(0),
      });
    }

    function onAudioSessionStateChange() {
      if (destroyed || !navigator.audioSession) return;
      if (navigator.audioSession.state === "interrupted") endClip("interrupted");
      if (remoteControlled) return;
      if (navigator.audioSession.state === "interrupted") {
        pauseScrobbleClock(0);
      } else if (
        navigator.audioSession.state === "active" &&
        !activeDeck.paused &&
        currentTrack
      ) {
        startScrobbleClock();
      }
    }

    const deckCleanups = [];
    function attachDeckListeners(deck) {
      const bindings = [
        ["timeupdate", () => onTimeUpdate(deck)],
        ["loadedmetadata", () => onLoadedMetadata(deck)],
        ["canplay", () => onCanPlay(deck)],
        ["playing", () => onPlaying(deck)],
        ["waiting", () => onWaitingOrStalled(deck)],
        ["stalled", () => onWaitingOrStalled(deck)],
        ["pause", () => onPause(deck)],
        ["seeking", () => onSeeking(deck)],
        ["seeked", () => onSeeked(deck)],
        ["ended", () => onEnded(deck)],
        ["error", () => onError(deck)],
      ];
      for (let i = 0; i < bindings.length; i += 1) {
        const [evt, fn] = bindings[i];
        deck.addEventListener(evt, fn);
        deckCleanups.push(() => deck.removeEventListener(evt, fn));
      }
    }
    for (let i = 0; i < allDecks.length; i += 1) {
      attachDeckListeners(allDecks[i]);
    }

    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisibilityChange);
      if (allDecks.some((d) => !d.isConnected)) {
        document.addEventListener("DOMContentLoaded", mountAudioElements, { once: true });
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
    // Only a page with a certificate has mediaDevices.
    const mediaDevices = typeof navigator !== "undefined" ? navigator.mediaDevices : null;
    if (mediaDevices && typeof mediaDevices.addEventListener === "function") {
      mediaDevices.addEventListener("devicechange", onDeviceChange);
    }

    // =========================================================================
    // PUBLIC IMPERATIVE API (CALLED BY RUST BRIDGE)
    // =========================================================================

    const api = {
      isIos() {
        return isIos;
      },

      isFormatNativelyPlayable(suffix, contentType) {
        return isFormatNativelyPlayable(activeDeck, suffix, contentType);
      },

      loadTrack(spec) {
        if (destroyed || !spec) return 0;
        mountAudioElements();
        pauseScrobbleClock(currentTrack ? currentTrack.duration : 0);
        abortIosWarmup();

        const resolved = resolvePlaybackUrl(spec);
        const specFallbackUrl =
          typeof spec.fallbackUrl === "string" ? spec.fallbackUrl.trim() : "";
        const nextRemoteControlled =
          typeof spec.remoteControlled === "boolean"
            ? spec.remoteControlled
            : remoteControlled;

        const canPromoteStandby =
          !isIos &&
          Boolean(standbyDeck) &&
          Boolean(standby) &&
          standby.state !== "failed" &&
          !nextRemoteControlled &&
          Boolean(spec.autoplay) &&
          !spec.deferAutoplayUntilMetadata &&
          !(Number.isFinite(spec.seekSecs) && spec.seekSecs > 0) &&
          Boolean(spec.trackId) &&
          standby.trackId === spec.trackId &&
          (standby.activeUrl === resolved.activeUrl ||
            (standby.usingFallback &&
              Boolean(specFallbackUrl) &&
              standby.activeUrl === specFallbackUrl)) &&
          Boolean(standbyDeck.getAttribute("src"));

        internalGen += 1;
        mediaAttemptSeq += 1;
        const myGen = internalGen;

        if (canPromoteStandby) {
          const outgoing = activeDeck;
          const promotedStandby = standby;
          activeDeck = standbyDeck;
          standbyDeck = outgoing;
          standby = null;

          // Mute and pause outgoing first so there is never audible overlap.
          outgoing.loop = false;
          outgoing.muted = true;
          try {
            outgoing.pause();
          } catch (_) {}

          currentTrack = {
            trackId: spec.trackId || "",
            url: spec.url || "",
            fallbackUrl: specFallbackUrl,
            suffix: typeof spec.suffix === "string" ? spec.suffix : "",
            contentType: typeof spec.contentType === "string" ? spec.contentType : "",
            activeUrl: promotedStandby.activeUrl,
            usingFallback: promotedStandby.usingFallback,
            autoplay: true,
            title: spec.title || "",
            artist: spec.artist || "",
            album: spec.album || "",
            artwork: Array.isArray(spec.artwork) ? spec.artwork : ARTWORK_EMPTY,
            duration: Number.isFinite(spec.duration) ? spec.duration : 0,
            isDiscovery: Boolean(spec.isDiscovery),
            discoveryTrackId: spec.discoveryTrackId || null,
          };
          nextTrack = normalizeNextTrackSpec(spec.nextTrack);
          if (typeof spec.repeatOne === "boolean") repeatOne = spec.repeatOne;
          remoteControlled = nextRemoteControlled;
          if (Number.isFinite(spec.volume)) userVolume = clamp(spec.volume, 0, 1);
          if (typeof spec.muted === "boolean") userMuted = spec.muted;
          if (Number.isFinite(spec.rgLinear)) currentRgLinear = spec.rgLinear;
          if (typeof spec.replayGainActive === "boolean") {
            replayGainActive = spec.replayGainActive;
          }
          if (spec.mediaActions) {
            mediaActions = Object.assign({}, mediaActions, spec.mediaActions);
          }

          if (activeDeck.readyState >= 1 && activeDeck.currentTime !== 0) {
            try {
              activeDeck.currentTime = 0;
            } catch (_) {}
          }
          if (promotedStandby.usingFallback && activeDeck.readyState >= 1) {
            rememberFallbackTrackId(currentTrack.trackId);
          }

          pendingSeekSecs = null;
          pendingAutoplayGen = null;
          hasPlayedCurrent = false;
          bufferingActive = false;
          lastTimeSecs = 0;
          lastTimeupdatePerfMs = perfNow();
          ignoreWrapUntilSeeked = false;

          resetScrobble(spec);
          syncLoopFlag();
          applyGainToNodes(Boolean(spec.allowGainGraph), true);

          pushMediaMetadata(currentTrack, false);
          bindMediaActions();
          pushMediaPlaybackState("paused", false);
          pushMediaPosition(true);

          playWithRejectionTracking(myGen, { promotedFromStandby: true });
          if (outgoing !== activeDeck) {
            retireDeck(outgoing);
          }

          const promotedTrackId = currentTrack.trackId;
          const promotedDeck = activeDeck;
          if (promotedDeck.readyState >= 1) {
            // Defer loadedmetadata to a microtask so Rust stores load_gen first.
            Promise.resolve().then(() => {
              if (
                destroyed ||
                remoteControlled ||
                myGen !== internalGen ||
                activeDeck !== promotedDeck ||
                !currentTrack ||
                currentTrack.trackId !== promotedTrackId ||
                activeDeck.readyState < 1
              ) {
                return;
              }
              emit({
                type: "loadedmetadata",
                gen: myGen,
                trackId: promotedTrackId,
                duration: effectiveDuration(0),
                appliedSeek: null,
                shouldAutoResume: false,
              });
            });
          }

          return myGen;
        }

        disarmStandby();

        currentTrack = {
          trackId: spec.trackId || "",
          url: spec.url || "",
          fallbackUrl: specFallbackUrl,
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
          discoveryTrackId: spec.discoveryTrackId || null,
        };
        nextTrack = normalizeNextTrackSpec(spec.nextTrack);
        if (typeof spec.repeatOne === "boolean") repeatOne = spec.repeatOne;
        remoteControlled = nextRemoteControlled;
        if (Number.isFinite(spec.volume)) userVolume = clamp(spec.volume, 0, 1);
        if (typeof spec.muted === "boolean") userMuted = spec.muted;
        if (Number.isFinite(spec.rgLinear)) currentRgLinear = spec.rgLinear;
        if (typeof spec.replayGainActive === "boolean") {
          replayGainActive = spec.replayGainActive;
        }
        if (spec.mediaActions) {
          mediaActions = Object.assign({}, mediaActions, spec.mediaActions);
        }

        pendingSeekSecs =
          Number.isFinite(spec.seekSecs) && spec.seekSecs > 0 ? spec.seekSecs : null;
        pendingAutoplayGen = spec.deferAutoplayUntilMetadata ? myGen : null;
        hasPlayedCurrent = false;
        bufferingActive = false;
        lastTimeSecs = pendingSeekSecs || 0;
        lastTimeupdatePerfMs = perfNow();
        ignoreWrapUntilSeeked = false;

        resetScrobble(spec);
        syncLoopFlag();

        // Avoid eagerly streaming full FLAC/MP3 files on paused restored tabs.
        const prevSrc = activeDeck.getAttribute("src") || "";
        activeDeck.preload =
          spec.autoplay || spec.deferAutoplayUntilMetadata ? "auto" : "metadata";
        activeDeck.src = currentTrack.activeUrl;
        if (isIos || prevSrc === currentTrack.activeUrl) {
          activeDeck.load();
        }
        applyGainToNodes(Boolean(spec.allowGainGraph), true);

        pushMediaMetadata(currentTrack, false);
        bindMediaActions();
        pushMediaPlaybackState("paused", false);
        pushMediaPosition(true);

        if (spec.autoplay && !spec.deferAutoplayUntilMetadata) {
          playWithRejectionTracking(myGen, { promotedFromStandby: false });
        } else if (!spec.autoplay && !spec.deferAutoplayUntilMetadata) {
          activeDeck.pause();
        }
        return myGen;
      },

      setNextTrack(spec) {
        if (destroyed) return;
        const normalized = normalizeNextTrackSpec(spec);
        nextTrack = normalized;
        if (!normalized) {
          disarmStandby();
          abortIosWarmup();
          syncLoopFlag();
          return;
        }
        const resolved = resolvePlaybackUrl(normalized);
        if (!isIos) {
          if (standby && !isStandbyMatchingTrack(normalized, resolved)) {
            disarmStandby();
          }
        } else {
          if (iosWarmup && !isIosWarmupMatchingTrack(normalized, resolved)) {
            abortIosWarmup();
          }
        }
        syncLoopFlag();
        maybePreloadNext();
      },

      setRepeatOne(enabled) {
        if (destroyed) return;
        repeatOne = Boolean(enabled);
        if (repeatOne) {
          disarmStandby();
          abortIosWarmup();
        }
        syncLoopFlag();
        if (!repeatOne) {
          maybePreloadNext();
        }
      },

      setGain(spec) {
        if (destroyed || !spec) return;
        if (Number.isFinite(spec.volume)) userVolume = clamp(spec.volume, 0, 1);
        if (typeof spec.muted === "boolean") userMuted = spec.muted;
        if (Number.isFinite(spec.rgLinear)) currentRgLinear = spec.rgLinear;
        if (typeof spec.replayGainActive === "boolean") {
          replayGainActive = spec.replayGainActive;
        }
        applyGainToNodes(Boolean(spec.allowGainGraph), false);
        applyClipVolume();
      },

      // Runs inside the tap, or the browser refuses to play. It stays muted until `soundClip`, so
      // that one that comes too late is never heard.
      startClip(attempt, url, deadlineMs, stallMs) {
        if (destroyed) return;
        endClip();
        const el = document.createElement("audio");
        const mine = {
          attempt, el, untilMs: perfNow() + deadlineMs, stallMs, stall: null, isReady: false, sounds: false,
        };
        let heardSecs = 0;
        const isMine = () => clip === mine;
        const fail = () => {
          if (isMine()) endClip("failed");
        };
        clip = mine;
        el.setAttribute("playsinline", "");
        el.preload = "auto";
        applyClipVolume();
        el.addEventListener("playing", () => {
          if (!isMine() || mine.isReady) return;
          mine.isReady = true;
          reportClip(attempt, "ready");
        });
        el.addEventListener("timeupdate", () => {
          if (!isMine() || !mine.sounds || el.currentTime <= heardSecs) return;
          heardSecs = el.currentTime;
          watchClip();
        });
        el.addEventListener("pause", () => {
          if (isMine() && !el.ended) endClip("interrupted");
        });
        el.addEventListener("ended", () => {
          if (isMine()) endClip("ended");
        });
        el.addEventListener("error", fail);
        el.src = url;
        try {
          const started = el.play();
          if (started && typeof started.catch === "function") started.catch(fail);
        } catch (_) {
          fail();
        }
      },

      soundClip(attempt) {
        if (!clip || clip.attempt !== attempt || clip.sounds || perfNow() > clip.untilMs) return;
        clip.sounds = true;
        applyClipVolume();
        watchClip();
        reportClip(attempt, "sounding");
      },

      stopClip(attempt) {
        if (clip && clip.attempt === attempt) endClip();
      },

      syncMediaSession(spec) {
        if (destroyed || !spec) return;
        const wasRemote = remoteControlled;
        remoteControlled = Boolean(spec.remoteControlled);
        let actionsUnchanged = true;
        if (spec.actions) {
          const keys = Object.keys(spec.actions);
          for (let i = 0; i < keys.length; i += 1) {
            const k = keys[i];
            const nextVal = Boolean(spec.actions[k]);
            if (Boolean(mediaActions[k]) !== nextVal) {
              actionsUnchanged = false;
            }
            mediaActions[k] = nextVal;
          }
        }
        if (remoteControlled) {
          disarmStandby();
          abortIosWarmup();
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
          // A song that waits or failed has nothing loaded, and "none" would hide it.
          if (!currentTrack || failedAttemptSeq === mediaAttemptSeq) {
            pushMediaPlaybackState(spec.active ? "playing" : "paused");
          }
        } else if (!currentTrack) {
          clearMediaSession();
          return;
        }
        syncLoopFlag();
        if (wasRemote || !actionsUnchanged || !mediaActionsBound) {
          bindMediaActions();
        }
        if (wasRemote) {
          const stateStr =
            currentTrack && !activeDeck.paused && activeDeck.readyState >= 2
              ? "playing"
              : "paused";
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
        activeDeck.preload = "auto";
        if (activeDeck.readyState >= 1 && pendingSeekSecs !== null) {
          const target = pendingSeekSecs;
          pendingSeekSecs = null;
          seekInternal(target);
        } else {
          const dur = effectiveDuration(0);
          if (
            activeDeck.ended ||
            (dur > 0 &&
              Number.isFinite(activeDeck.currentTime) &&
              activeDeck.currentTime >= dur - 0.5)
          ) {
            seekInternal(0);
          }
        }
        applyGainToNodes(allowGraph, false);
        playWithRejectionTracking(internalGen, { promotedFromStandby: false });
        return internalGen;
      },

      pause() {
        if (destroyed) return;
        cancelPlayRequest();
        pauseScrobbleClock(0);
        activeDeck.pause();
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
        endClip("interrupted");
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
        resetScrobble();
        disarmStandby();
        abortIosWarmup();
        activeDeck.loop = false;
        activeDeck.pause();
        activeDeck.removeAttribute("src");
        activeDeck.load();
        clearMediaSession();
        return internalGen;
      },

      setPlayClassification({ playId, preview }) {
        pendingLookups.delete(playId);
        if (destroyed || typeof preview !== "boolean") return;
        const isCurrent = activePlay?.play_id === playId;
        const play = isCurrent ? activePlay : unclassifiedPlays.find((p) => p.play_id === playId);
        if (!belongsToListener(play) || play.is_preview !== null) return;
        play.is_preview = preview;
        if (isCurrent) {
          announcePlaying();
          if (qualifies(play, activePlayDuration)) submitPlay(play);
        } else {
          unclassifiedPlays = unclassifiedPlays.filter((p) => p !== play);
          submitPlay(play);
        }
      },

      setHistoryContext(context) {
        if (destroyed || !context) return;
        if (history.userId !== context.userId) {
          unclassifiedPlays = [];
          pendingLookups.clear();
        }
        const nextPromoted = new Set(context.promoted || []);
        // Keep or Drop may arrive before the first pending list.
        for (const play of [activePlay, ...unclassifiedPlays]) {
          if (play?.is_preview === null && play.expected_user_id === context.userId &&
              nextPromoted.has(play.song_id) && !promoted.has(play.song_id)) {
            play.is_preview = true;
          }
        }
        promoted = nextPromoted;
        history = context;
        resolvePlay(activePlay, currentTrack);
        if (hasPlayedCurrent) classifyMissingId(activePlay);
        announcePlaying();
        if (qualifies(activePlay, activePlayDuration)) submitPlay(activePlay);
        const pending = unclassifiedPlays;
        unclassifiedPlays = [];
        for (const play of pending) {
          resolvePlay(play, null);
          if (play.is_preview === null) {
            unclassifiedPlays.push(play);
            classifyMissingId(play);
          } else {
            submitPlay(play);
          }
        }
      },

      setDiscovery(trackId, isDiscovery) {
        if (destroyed || !trackId) return;
        const flag = Boolean(isDiscovery);
        if (currentTrack && currentTrack.trackId === trackId) {
          currentTrack.isDiscovery = flag;
          if (!flag) currentTrack.discoveryTrackId = null;
          resolvePlay(activePlay, currentTrack);
          if (qualifies(activePlay, activePlayDuration)) submitPlay(activePlay);
        }
        if (nextTrack && nextTrack.trackId === trackId) {
          nextTrack.isDiscovery = flag;
          if (!flag) nextTrack.discoveryTrackId = null;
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
          paused: activeDeck.paused,
          ended: activeDeck.ended,
          loop: activeDeck.loop,
          readyState: activeDeck.readyState,
          currentTime: Number.isFinite(activeDeck.currentTime)
            ? Math.max(0, activeDeck.currentTime)
            : 0,
          duration: effectiveDuration(0),
          isIos,
          gainStage,
          scrobbleAccumSecs,
          activePlay: activePlay && { ...activePlay },
          usingFallback: Boolean(currentTrack && currentTrack.usingFallback),
        };
      },

      // Exposed for automated browser tests only.
      _audioElement() {
        return activeDeck;
      },

      _standbyElement() {
        return standbyDeck;
      },

      destroy() {
        if (destroyed) return;
        endClip();
        destroyed = true;
        pauseScrobbleClock(0);
        abortIosWarmup();
        standby = null;
        for (let i = 0; i < deckCleanups.length; i += 1) {
          deckCleanups[i]();
        }
        deckCleanups.length = 0;
        if (typeof document !== "undefined") {
          document.removeEventListener("visibilitychange", onVisibilityChange);
          document.removeEventListener("DOMContentLoaded", mountAudioElements);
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
        if (mediaDevices && typeof mediaDevices.removeEventListener === "function") {
          mediaDevices.removeEventListener("devicechange", onDeviceChange);
        }
        for (let i = 0; i < allDecks.length; i += 1) {
          const deck = allDecks[i];
          retireDeck(deck);
          if (deck.parentNode) {
            deck.parentNode.removeChild(deck);
          }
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
