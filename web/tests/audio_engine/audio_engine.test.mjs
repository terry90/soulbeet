import test from "node:test";
import { webcrypto } from "node:crypto";
import assert from "node:assert/strict";
import { createAudioEngineHarness, createFakeFetch, FakeBody } from "./harness.mjs";

function historyHarness(context = {}, options = {}) {
  const h = createAudioEngineHarness(options);
  h.window.crypto = webcrypto;
  h.updateHistory = (next) => {
    Object.assign(context, next);
    h.engine.setHistoryContext({
      userId: "listener",
      generation: null,
      resolved: true,
      pending: {},
      ...context,
    });
  };
  h.updateHistory({});
  h.historyEvents = () => h.events.filter((e) =>
    ["scrobbleNowPlaying", "scrobbleSubmit", "discoveryPlay"].includes(e.type)
  );
  return h;
}

function makeTrack(id, overrides = {}) {
  return {
    trackId: id,
    url: `/api/stream/${id}`,
    fallbackUrl: `/api/stream/${id}?format=mp3`,
    suffix: "flac",
    contentType: "audio/flac",
    title: `Track ${id}`,
    artist: `Artist ${id}`,
    album: `Album ${id}`,
    duration: 180,
    isDiscovery: false,
    rgLinear: 1.0,
    autoplay: true,
    ...overrides,
  };
}

// =============================================================================
// 1. DUAL-DECK PRELOADING & SWAP-BEFORE-RETIRE ORDERING
// =============================================================================

test("1. Dual-deck preloading: 2 DOM decks, lead-window arming, swap without .load(), retire before trackAdvanced", async () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, createdAudioElements, events } = h;

  assert.equal(createdAudioElements.length, 2, "non-iOS creates exactly 2 <audio> decks");
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();
  assert.ok(deckA && deckB && deckA !== deckB);
  assert.equal(deckA.id, "soulbeet-audio-engine");
  assert.equal(deckB.id, "soulbeet-audio-engine-standby");
  assert.equal(deckA.isConnected, true);
  assert.equal(deckB.isConnected, true);
  assert.equal(deckB.loop, false);
  assert.equal(deckB.muted, true);

  const track1 = makeTrack("t1", { duration: 180 });
  const track2 = makeTrack("t2", { duration: 200 });
  const track3 = makeTrack("t3", { duration: 190 });

  const gen1 = engine.loadTrack({ ...track1, nextTrack: track2 });
  assert.equal(gen1, 1);
  deckA.simulateMetadata(180, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);

  // Far from lead window (t=0): standby must NOT be armed yet.
  deckA.simulateTimeUpdate(0);
  assert.equal(deckB.getAttribute("src"), null);

  deckA.simulateTimeUpdate(154);
  assert.equal(deckB.getAttribute("src"), null, "154s is 26s left (> 25s lead)");

  // Enter lead window (155s -> 25s left).
  deckA.simulateTimeUpdate(155);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");
  assert.equal(deckB.preload, "auto");
  assert.equal(deckB.muted, true);
  assert.equal(deckB.loop, false);

  // Standby finishes buffering.
  deckB.simulateMetadata(200, 1);
  deckB.simulateCanPlay(3);

  const deckBLoadsBeforeSwap = deckB.loadCalls;
  const deckBSrcCountBeforeSwap = deckB.srcHistory.length;
  let retiredBeforeCallback = false;
  let nextSetInsideCallback = false;

  h.setOnEventHook((evt) => {
    if (evt.type === "trackAdvanced") {
      // Outgoing (deckA, now standbyDeck) MUST already be retired before emit.
      assert.equal(engine._audioElement(), deckB);
      assert.equal(engine._standbyElement(), deckA);
      assert.equal(deckA.getAttribute("src"), null);
      assert.equal(deckA.muted, true);
      assert.equal(deckA.loop, false);
      retiredBeforeCallback = true;
      // Rust synchronously pushes N+2 inside trackAdvanced.
      engine.setNextTrack(track3);
      nextSetInsideCallback = true;
    }
  });

  deckA.simulateEnded();

  assert.equal(retiredBeforeCallback, true);
  assert.equal(nextSetInsideCallback, true);
  assert.equal(engine._audioElement(), deckB);
  assert.equal(engine._standbyElement(), deckA);
  assert.equal(deckB.loadCalls, deckBLoadsBeforeSwap, "promoted standby must NOT call .load()");
  assert.equal(deckB.srcHistory.length, deckBSrcCountBeforeSwap, "promoted standby must NOT reset .src");
  assert.equal(deckB.playCalls, 1);
  assert.equal(deckB.muted, false);
  assert.equal(engine.getSnapshot().trackId, "t2");
  assert.equal(engine.getSnapshot().nextTrackId, "t3");

  const advEvt = events.find((e) => e.type === "trackAdvanced");
  assert.ok(advEvt);
  assert.equal(advEvt.fromTrackId, "t1");
  assert.equal(advEvt.toTrackId, "t2");
  assert.equal(advEvt.duration, 200);

  // Verify deckB.play happened before deckA.removeSrc in action logs and deckA retired cleanly.
  assert.ok(deckA.actionLog.includes("removeSrc"));
  assert.ok(deckA.actionLog.includes("load"));

  // Destroy cleans up all listeners and detaches both decks.
  engine.destroy();
  assert.equal(deckA.listenerCount(), 0);
  assert.equal(deckB.listenerCount(), 0);
  assert.equal(deckA.isConnected, false);
  assert.equal(deckB.isConnected, false);
});

// =============================================================================
// 2. SILENT STANDBY CODEC FALLBACK & UNSUPPORTED MIMES
// =============================================================================

test("2. Silent standby codec fallback: proactive canPlayType, reactive 3/4, deferred cache, failed state, UNSUPPORTED_MIMES", () => {
  const h = createAudioEngineHarness({
    isIos: false,
    preloadLeadSecs: 25,
    canPlayType: (mime) => (mime.includes("mpeg") || mime.includes("mp4") ? "probably" : ""),
  });
  const { engine, events } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  // UNSUPPORTED_MIMES hardening.
  assert.equal(engine.isFormatNativelyPlayable("", "audio/x-monkeys-audio"), false);
  assert.equal(engine.isFormatNativelyPlayable("", "audio/tak"), false);
  assert.equal(engine.isFormatNativelyPlayable("", "audio/x-shn"), false);
  assert.equal(engine.isFormatNativelyPlayable("mp3", "audio/mpeg"), true);

  // Proactive fallback when canPlayType rejects FLAC.
  const t1 = makeTrack("t1", { suffix: "mp3", contentType: "audio/mpeg", duration: 100 });
  const t2Flac = makeTrack("t2-flac", { suffix: "flac", contentType: "audio/flac", duration: 120 });
  engine.loadTrack({ ...t1, nextTrack: t2Flac });
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2-flac?format=mp3");

  // Now test reactive error 3/4 on a fresh engine where FLAC passes canPlayType.
  const h2 = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const eng2 = h2.engine;
  const a2 = eng2._audioElement();
  const b2 = eng2._standbyElement();

  const aTrack = makeTrack("a", { duration: 100 });
  const bTrack = makeTrack("b", { duration: 100 });
  eng2.loadTrack({ ...aTrack, nextTrack: bTrack });
  a2.simulateMetadata(100, 1);
  a2.simulateCanPlay(3);
  a2.simulatePlaying(4);
  a2.simulateTimeUpdate(80);
  assert.equal(b2.getAttribute("src"), "/api/stream/b");

  // Media error 4 on standby -> silent fallback to MP3 without emitting error!
  h2.clearEvents();
  b2.simulateError(4);
  assert.equal(b2.getAttribute("src"), "/api/stream/b?format=mp3");
  assert.equal(h2.events.filter((e) => e.type === "error").length, 0);

  // Transient 502 (code 2) on fallback BEFORE loadedmetadata/canplay -> fails standby
  // WITHOUT poisoning fallbackTrackIds and WITHOUT spin-retrying on timeupdate.
  b2.simulateError(2);
  assert.equal(b2.getAttribute("src"), null);
  assert.equal(h2.events.filter((e) => e.type === "error").length, 0);

  const srcHistoryCountAfterFail = b2.srcHistory.length;
  a2.simulateTimeUpdate(85);
  a2.simulateTimeUpdate(90);
  assert.equal(
    b2.srcHistory.length,
    srcHistoryCountAfterFail,
    "failed standby must NOT spin-retry on every timeupdate"
  );

  // Because fallbackTrackIds was NOT poisoned by the transient 502, ending track A
  // cold-loads track B using its original primary URL first!
  a2.simulateEnded();
  assert.equal(eng2._audioElement(), a2, "failed standby must fall back to cold load");
  assert.equal(a2.getAttribute("src"), "/api/stream/b", "fallbackTrackIds must NOT be poisoned");

  // Now test deferred caching when reactive fallback SUCCEEDS on standby.
  const cTrack = makeTrack("c", { duration: 100 });
  a2.simulateMetadata(100, 1);
  a2.simulateCanPlay(3);
  a2.simulatePlaying(4);
  eng2.setNextTrack(cTrack);
  a2.simulateTimeUpdate(80);
  assert.equal(b2.getAttribute("src"), "/api/stream/c");
  b2.simulateError(3);
  assert.equal(b2.getAttribute("src"), "/api/stream/c?format=mp3");
  b2.simulateMetadata(100, 1);
  b2.simulateCanPlay(3);

  // Clear queue and later load track C directly -> cached fallbackTrackIds chooses MP3 immediately!
  eng2.loadTrack(makeTrack("c", { duration: 100, autoplay: false }));
  assert.equal(eng2._audioElement().getAttribute("src"), "/api/stream/c?format=mp3");
  assert.equal(eng2.getSnapshot().usingFallback, true);

  // Unsupported MIME with no suffix proactively picks fallbackUrl.
  eng2.loadTrack(
    makeTrack("ape-track", {
      suffix: "",
      contentType: "audio/x-monkeys-audio",
      autoplay: false,
    })
  );
  assert.equal(eng2._audioElement().getAttribute("src"), "/api/stream/ape-track?format=mp3");
});

// =============================================================================
// 3. LEAD-WINDOW GATING & BACKWARD SEEK DISCIPLINE
// =============================================================================

test("3. Lead-window gating: paused/buffering/readyState/offline/saveData/short track/backward seek", () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, navigator } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100 });
  const t2 = makeTrack("t2", { duration: 100 });
  engine.loadTrack({ ...t1, nextTrack: t2 });
  deckA.simulateMetadata(100, 1);

  // readyState < 3 -> must NOT arm even inside lead window.
  deckA.paused = false;
  deckA.readyState = 2;
  deckA.simulatePlaying(2);
  deckA.simulateTimeUpdate(85);
  assert.equal(deckB.getAttribute("src"), null, "readyState < 3 must block preload");

  // bufferingActive -> must NOT arm even if readyState === 3 (e.g. via setNextTrack) or readyState === 2 (via timeupdate).
  deckA.readyState = 3;
  deckA.simulateWaiting();
  engine.setNextTrack(t2);
  assert.equal(deckB.getAttribute("src"), null, "bufferingActive must block preload via setNextTrack");
  deckA.readyState = 2;
  deckA.simulateTimeUpdate(86);
  assert.equal(deckB.getAttribute("src"), null, "bufferingActive must block preload via timeupdate");
  deckA.simulateCanPlay(3);
  // canplay cleared buffering AND armed standby!
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");
  engine.setNextTrack(null);
  assert.equal(deckB.getAttribute("src"), null);

  // Offline blocks preload.
  navigator.onLine = false;
  engine.setNextTrack(t2);
  deckA.simulateTimeUpdate(87);
  assert.equal(deckB.getAttribute("src"), null, "offline must block preload");
  navigator.onLine = true;

  // Data Saver blocks preload.
  navigator.connection.saveData = true;
  deckA.simulateTimeUpdate(88);
  assert.equal(deckB.getAttribute("src"), null, "saveData must block preload");
  navigator.connection.saveData = false;

  // Paused blocks new preload.
  engine.pause();
  deckA.simulatePause();
  deckA.simulateTimeUpdate(89);
  assert.equal(deckB.getAttribute("src"), null, "paused must block new preload");

  // Resume inside lead window -> arms preload.
  engine.play();
  deckA.simulatePlaying(4);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");

  // Brief pause does NOT discard an already-armed standby.
  engine.pause();
  deckA.simulatePause();
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2", "pause must keep already-armed standby");

  // Backward seek when standby is STILL loading (readyState < 3) beyond lead + 10s disarms standby.
  engine.play();
  deckA.simulatePlaying(4);
  deckB.readyState = 1; // still loading
  engine.seek(50); // 100 - 50 = 50 > 25 + 10 (35)
  deckA.simulateSeeked(50);
  assert.equal(deckB.getAttribute("src"), null, "backward seek must disarm loading standby");

  // Re-arm and mark standby ready (readyState >= 3); backward seek must KEEP ready standby.
  deckA.simulateTimeUpdate(80);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);
  engine.seek(10);
  deckA.simulateSeeked(10);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2", "backward seek must keep ready standby");

  // Short track (< preloadLeadSecs): does not arm before playing/readyState>=3, arms immediately once readyState>=3.
  const short1 = makeTrack("short1", { duration: 15 });
  const short2 = makeTrack("short2", { duration: 120 });
  engine.loadTrack({ ...short1, nextTrack: short2 });
  assert.equal(deckB.getAttribute("src"), null);
  deckA.simulateMetadata(15, 1);
  deckA.simulatePlaying(2);
  assert.equal(deckB.getAttribute("src"), null, "short track still waits for readyState >= 3");
  deckA.simulateCanPlay(3);
  assert.equal(deckB.getAttribute("src"), "/api/stream/short2", "short track arms on canplay (readyState>=3)");
});

// =============================================================================
// 4. iOS SINGLE-ELEMENT PRESERVATION & WARM-UP FETCH
// =============================================================================

test("4. iOS single-element preservation: 1 <audio>, no AudioContext, loop=true boundary, same-origin GET Range vs cross-origin HEAD, abort hooks", async () => {
  const h = createAudioEngineHarness({
    isIos: true,
    preloadLeadSecs: 25,
    origin: "https://music.example.test",
  });
  const { engine, createdAudioElements, createdAudioContexts, fetch, events } = h;

  assert.equal(createdAudioElements.length, 1, "iOS must create strictly 1 <audio> element");
  assert.equal(engine._standbyElement(), null);
  const deck = engine._audioElement();
  assert.equal(deck.getAttribute("webkit-playsinline"), "");

  const t1 = makeTrack("t1", { duration: 100 });
  const t2SameOrigin = makeTrack("t2", { url: "/api/stream/t2", duration: 100 });
  engine.loadTrack({
    ...t1,
    nextTrack: t2SameOrigin,
    replayGainActive: true,
    allowGainGraph: true,
  });
  assert.equal(createdAudioContexts.length, 0, "iOS must never create AudioContext");

  deck.simulateMetadata(100, 1);
  assert.equal(deck.loop, true, "iOS keeps loop=true when nextTrack queued and duration >= 1.5s");
  deck.simulateCanPlay(3);
  deck.simulatePlaying(4);

  // Outside lead window: no warm-up fetch.
  deck.simulateTimeUpdate(50);
  assert.equal(fetch.calls.length, 0);

  // Enter lead window: same-origin GET with Range: bytes=0-1 and body cancel.
  deck.simulateTimeUpdate(76);
  assert.equal(fetch.calls.length, 1);
  assert.equal(fetch.calls[0].url, "/api/stream/t2");
  assert.equal(fetch.calls[0].options.method, "GET");
  assert.equal(fetch.calls[0].options.headers.Range, "bytes=0-1");
  assert.equal(fetch.calls[0].options.credentials, "same-origin");
  await h.flushMicrotasks();
  assert.equal(fetch.calls[0].bodyCancelled, true);

  // Repeated timeupdates do NOT duplicate warm-up for same (trackId, activeUrl).
  deck.simulateTimeUpdate(80);
  deck.simulateTimeUpdate(85);
  assert.equal(fetch.calls.length, 1);

  // Switching nextTrack to a cross-origin URL aborts previous warm-up and issues HEAD with credentials: omit.
  const t3CrossOrigin = makeTrack("t3", {
    url: "https://cdn.other.test/stream/t3.mp3",
    fallbackUrl: "",
    suffix: "mp3",
    contentType: "audio/mpeg",
    duration: 120,
  });
  engine.setNextTrack(t3CrossOrigin);
  assert.equal(fetch.calls[0].aborted, true, "changing nextTrack aborts previous iOS warm-up");
  assert.equal(fetch.calls.length, 2);
  assert.equal(fetch.calls[1].url, "https://cdn.other.test/stream/t3.mp3");
  assert.equal(fetch.calls[1].options.method, "HEAD");
  assert.equal(fetch.calls[1].options.mode, "cors");
  assert.equal(fetch.calls[1].options.credentials, "omit");

  // Setting nextTrack to same URL as currentTrack skips warm-up fetch.
  engine.setNextTrack(makeTrack("t1-dup", { url: "/api/stream/t1", duration: 100 }));
  assert.equal(fetch.calls[1].aborted, true);
  assert.equal(fetch.calls.length, 2, "identical URL must skip warm-up fetch");

  // Re-arm t2 and verify near-end boundary transition on iOS aborts warm-up and calls .load() on single element.
  engine.setNextTrack(t2SameOrigin);
  assert.equal(fetch.calls.length, 3);
  const loadsBeforeBoundary = deck.loadCalls;
  h.advanceTime(19800);
  deck.simulateTimeUpdate(99.8); // within NEAR_END_PREEMPT_SECS (0.35s)
  assert.equal(fetch.calls[2].aborted, true, "advanceToNextSynchronously aborts iOS warm-up");
  assert.equal(deck.getAttribute("src"), "/api/stream/t2");
  assert.equal(deck.loadCalls, loadsBeforeBoundary + 1, "iOS boundary transition still calls .load()");
  assert.ok(events.some((e) => e.type === "trackAdvanced" && e.toTrackId === "t2"));
  assert.equal(createdAudioContexts.length, 0);

  // Verify setRepeatOne(true) and clear() abort active warm-up.
  deck.simulateMetadata(100, 1);
  deck.simulateCanPlay(3);
  deck.simulatePlaying(4);
  engine.setNextTrack(makeTrack("t4", { duration: 100 }));
  deck.simulateTimeUpdate(80);
  assert.equal(fetch.calls.length, 4);
  engine.setRepeatOne(true);
  assert.equal(fetch.calls[3].aborted, true);
  engine.setRepeatOne(false);
  assert.equal(fetch.calls.length, 5);
  engine.clear();
  assert.equal(fetch.calls[4].aborted, true);
});

// =============================================================================
// 5. QUEUE MUTATION & IDEMPOTENT setNextTrack
// =============================================================================

test("5. Queue mutation & idempotent setNextTrack: metadata-only updates keep standby armed and apply live metadata at promotion", () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, mediaSession } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100 });
  const t2 = makeTrack("t2", { title: "Original Title", rgLinear: 1.0, duration: 100 });

  engine.loadTrack({ ...t1, nextTrack: t2 });
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);

  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");
  const srcCountBefore = deckB.srcHistory.length;
  const loadCountBefore = deckB.loadCalls;

  // Idempotent setNextTrack with same trackId & URL but updated title / isDiscovery / rgLinear.
  engine.setNextTrack({
    ...t2,
    title: "Updated Live Title",
    isDiscovery: true,
    rgLinear: 0.75,
  });

  assert.equal(deckB.srcHistory.length, srcCountBefore, "must NOT restart standby load");
  assert.equal(deckB.loadCalls, loadCountBefore, "must NOT disarm standby");

  // Also test idempotency when standby silently fell back to fallbackUrl before cache.
  deckB.simulateError(4);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2?format=mp3");
  const fallbackSrcCount = deckB.srcHistory.length;
  engine.setNextTrack({
    ...t2,
    title: "Updated Again After Fallback",
    isDiscovery: true,
    rgLinear: 0.6,
  });
  assert.equal(
    deckB.srcHistory.length,
    fallbackSrcCount,
    "must match in-flight standby fallbackUrl without aborting"
  );
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);

  // Promote on ended -> live metadata and rgLinear must be applied.
  deckA.simulateEnded();
  assert.equal(engine._audioElement(), deckB);
  assert.equal(mediaSession.metadata.title, "Updated Again After Fallback");
  assert.equal(deckB.volume, 0.6);

  // Switching nextTrack to a different track, null, repeatOne(true), or clear() disarms standby.
  deckB.simulatePlaying(4);
  engine.setNextTrack(makeTrack("t3", { duration: 100 }));
  deckB.simulateTimeUpdate(80);
  assert.equal(deckA.getAttribute("src"), "/api/stream/t3");

  engine.setNextTrack(makeTrack("t4", { duration: 100 }));
  assert.equal(deckA.getAttribute("src"), "/api/stream/t4");

  engine.setRepeatOne(true);
  assert.equal(deckA.getAttribute("src"), null);
  engine.setRepeatOne(false);
  assert.equal(deckA.getAttribute("src"), "/api/stream/t4", "setRepeatOne(false) re-arms inside lead window");

  engine.clear();
  assert.equal(deckA.getAttribute("src"), null);
  assert.equal(deckB.getAttribute("src"), null);
});

// =============================================================================
// 6. REMOTE-CONTROL ABORT & MEDIASESSION HANDLER DEDUP
// =============================================================================

test("6. Remote-control abort & MediaSession handler dedup", () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, mediaSession, events } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100 });
  const t2 = makeTrack("t2", { duration: 100 });
  engine.loadTrack({
    ...t1,
    nextTrack: t2,
    mediaActions: {
      play: true,
      pause: true,
      previoustrack: true,
      nexttrack: true,
      seekto: true,
      stop: true,
    },
  });
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");

  // MediaSession dedup: repeated syncMediaSession with unchanged actions does NOT re-bind handlers.
  const callsBeforeSync = mediaSession.actionHandlerCalls.length;
  engine.syncMediaSession({
    remoteControlled: false,
    actions: {
      play: true,
      pause: true,
      previoustrack: true,
      nexttrack: true,
      seekto: true,
      stop: true,
    },
    track: t1,
  });
  assert.equal(
    mediaSession.actionHandlerCalls.length,
    callsBeforeSync,
    "unchanged actions in syncMediaSession must not re-bind all 8 handlers"
  );

  // Toggling an action DOES re-bind handlers.
  engine.syncMediaSession({
    remoteControlled: false,
    actions: { nexttrack: false },
  });
  assert.ok(mediaSession.actionHandlerCalls.length > callsBeforeSync);

  // onPlaying and visibilitychange still re-bind handlers unconditionally.
  const callsBeforeVis = mediaSession.actionHandlerCalls.length;
  h.document.visibilityState = "visible";
  h.document.dispatchEvent("visibilitychange");
  assert.ok(mediaSession.actionHandlerCalls.length > callsBeforeVis);

  // Enable repeatOne so deckA.loop is true, then enter remoteControlled mode.
  engine.setRepeatOne(true);
  assert.equal(deckA.loop, true);
  engine.setRepeatOne(false);
  deckA.simulateTimeUpdate(82);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");

  h.clearEvents();
  engine.syncMediaSession({ remoteControlled: true });
  assert.equal(deckB.getAttribute("src"), null, "remoteControlled disarms standby");
  assert.equal(deckA.loop, false, "remoteControlled disables loop");
  assert.equal(mediaSession.metadata, null);
  assert.equal(mediaSession.playbackState, "none");

  // Late events while remoteControlled must be ignored (and playing must pause deck).
  deckA.simulateTimeUpdate(90);
  deckA.simulateSeeking();
  deckA.simulateSeeked(91);
  deckA.simulateEnded();
  deckA.simulateError(4);
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);
  deckB.simulateError(4);
  assert.equal(events.length, 0, "late events during remoteControlled must emit nothing");

  deckA.paused = false;
  deckA.simulatePlaying(4);
  assert.equal(deckA.paused, true, "playing during remoteControlled pauses active deck");
  assert.equal(events.length, 0);

  // Also check iOS warm-up abort on remoteControlled.
  const hIos = createAudioEngineHarness({ isIos: true, preloadLeadSecs: 25 });
  const iosDeck = hIos.engine._audioElement();
  hIos.engine.loadTrack({ ...t1, nextTrack: t2 });
  iosDeck.simulateMetadata(100, 1);
  iosDeck.simulateCanPlay(3);
  iosDeck.simulatePlaying(4);
  iosDeck.simulateTimeUpdate(80);
  assert.equal(hIos.fetch.calls.length, 1);
  hIos.engine.syncMediaSession({ remoteControlled: true });
  assert.equal(hIos.fetch.calls[0].aborted, true);
  assert.equal(iosDeck.loop, false);
});

test("6c. A song that waits or failed before it was loaded stays in the system panel", () => {
  const { engine, mediaSession } = createAudioEngineHarness({ isIos: false });
  const song = { ...makeTrack("t1"), artist: "Server not answering" };
  engine.syncMediaSession({ track: song, active: true });
  assert.equal(mediaSession.playbackState, "playing");
  engine.syncMediaSession({ track: song, active: false });
  assert.equal(mediaSession.playbackState, "paused");
  assert.equal(mediaSession.metadata.artist, "Server not answering");
  assert.equal(mediaSession.metadata.title, song.title);

  // Once a song is loaded, its own events decide.
  engine.loadTrack(makeTrack("t1"));
  engine._audioElement().simulatePlaying(4);
  engine.syncMediaSession({ track: makeTrack("t1"), active: false });
  assert.equal(mediaSession.playbackState, "playing");

  // A stream that fails has nothing loaded either.
  engine._audioElement().simulateError(4);
  engine._audioElement().simulateError(4);
  assert.equal(mediaSession.playbackState, "paused");
  engine.syncMediaSession({ track: song, active: true });
  assert.equal(mediaSession.playbackState, "playing", "while it is tried again");
  engine.syncMediaSession({ track: song, active: false });
  assert.equal(mediaSession.playbackState, "paused");
  engine.loadTrack(makeTrack("t1"));
  engine._audioElement().simulatePlaying(4);
  assert.equal(mediaSession.playbackState, "playing");
});

// =============================================================================
// 7. SCROBBLE ISOLATION
// =============================================================================

test("7. Scrobble isolation: standby events never scrobble, outgoing flushes before swap, discovery tracks never scrobble", () => {
  const h = historyHarness({}, { isIos: false, preloadLeadSecs: 25 });
  const { engine, events } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100, isDiscovery: false });
  const t2Disc = makeTrack("t2-disc", { duration: 100, isDiscovery: true });
  engine.loadTrack({ ...t1, nextTrack: t2Disc });
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);

  // Play to 45s (below 50s threshold).
  h.advanceTime(45000);
  deckA.simulateTimeUpdate(45);
  assert.equal(events.filter((e) => e.type === "scrobbleNowPlaying").length, 1);
  assert.equal(events.filter((e) => e.type === "scrobbleSubmit").length, 0);

  // Enter lead window at 49s? Need 75s+ for 100s track, so simulate jump from 45s -> 76s with 3s wall clock
  // (total accrued = 48s, still below 50s threshold!).
  h.advanceTime(3000);
  deckA.simulateTimeUpdate(76);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2-disc");
  assert.equal(events.filter((e) => e.type === "scrobbleSubmit").length, 0);

  // Fire EVERY possible event on standbyDeck: must NEVER emit anything or mutate scrobbleAccumSecs!
  const accumBeforeStandbyEvents = engine.getSnapshot().scrobbleAccumSecs;
  h.clearEvents();
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);
  deckB.paused = false;
  deckB.simulatePlaying(4);
  assert.equal(deckB.paused, true, "standby playing must be defensively paused");
  deckB.simulateTimeUpdate(60);
  deckB.simulateEnded();
  assert.equal(events.length, 0, "standby events must never emit Rust events");
  assert.equal(engine.getSnapshot().scrobbleAccumSecs, accumBeforeStandbyEvents);

  // Advance 4s wall clock and 4s media time so total accrued = 52s (>= 50s threshold) right on ended!
  h.advanceTime(4000);
  deckA.currentTime = 80;
  deckA.simulateEnded();

  const submitEvents = events.filter((e) => e.type === "scrobbleSubmit");
  assert.equal(submitEvents.length, 1);
  assert.equal(submitEvents[0].trackId, "t1", "outgoing track flushes scrobble BEFORE swap");

  // Incoming discovery track plays past threshold: must NEVER emit scrobbleNowPlaying or scrobbleSubmit.
  h.clearEvents();
  deckB.simulatePlaying(4);
  h.advanceTime(60000);
  deckB.simulateTimeUpdate(60);
  assert.equal(events.filter((e) => e.type === "scrobbleNowPlaying").length, 0);
  assert.equal(events.filter((e) => e.type === "scrobbleSubmit").length, 0);
});

// =============================================================================
// 8. PER-DECK REPLAYGAIN GAINNODE ROUTING
// =============================================================================

test("8. Per-deck ReplayGain GainNode: lazy per-deck attach, no double-bind, immediate swap vs smooth setGain, cross-origin & attach failure", () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, createdAudioContexts } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100, rgLinear: 0.8 });
  const t2 = makeTrack("t2", { duration: 100, rgLinear: 1.5 });
  const t3 = makeTrack("t3", { duration: 100, rgLinear: 0.5 });

  engine.loadTrack({
    ...t1,
    nextTrack: t2,
    replayGainActive: true,
    allowGainGraph: true,
    volume: 1.0,
  });

  assert.equal(createdAudioContexts.length, 1);
  const ctx = createdAudioContexts[0];
  assert.equal(ctx.boundElements.has(deckA), true, "active deckA is bound");
  assert.equal(ctx.boundElements.has(deckB), false, "standby deckB must NOT be eagerly bound");
  assert.equal(deckA.volume, 1.0);

  // Smooth ramp on setGain (cubic curve: 0.5^3 * 0.8 = 0.1).
  const gainA = ctx.gainByElement.get(deckA);
  gainA.gain.calls.length = 0;
  engine.setGain({ volume: 0.5, rgLinear: 0.8, replayGainActive: true });
  assert.ok(
    gainA.gain.calls.some((c) => c.method === "setTargetAtTime" && Math.abs(c.value - 0.1) < 1e-6),
    "setGain uses cubic curve with smooth setTargetAtTime (0.5^3 * 0.8 = 0.1)"
  );
  assert.equal(gainA.gain.calls.some((c) => c.method === "setValueAtTime"), false);

  // Arm standby for t2 (still must NOT bind deckB while standby!).
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);
  assert.equal(ctx.boundElements.has(deckB), false, "standby deckB remains unbound until promotion");

  // Swap to deckB on ended -> deckB binds lazily and applies immediate setValueAtTime!
  deckA.simulateEnded();
  assert.equal(engine._audioElement(), deckB);
  assert.equal(ctx.boundElements.has(deckB), true, "promoted deckB binds lazily");
  assert.equal(ctx.createdSources.length, 2);
  const gainB = ctx.gainByElement.get(deckB);
  assert.ok(
    gainB.gain.calls.some((c) => c.method === "setValueAtTime" && Math.abs(c.value - 0.1875) < 1e-6),
    "track swap uses immediate setValueAtTime (0.5^3 volume * 1.5 rgLinear = 0.1875)"
  );

  // Swap back to deckA for t3 -> must reuse existing source/gain node, NEVER double-bind!
  deckB.simulatePlaying(4);
  engine.setNextTrack(t3);
  deckB.simulateTimeUpdate(80);
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  gainA.gain.calls.length = 0;
  deckB.simulateEnded();
  assert.equal(engine._audioElement(), deckA);
  assert.equal(ctx.createdSources.length, 2, "must NEVER call createMediaElementSource twice on same deck");
  assert.ok(
    gainA.gain.calls.some((c) => c.method === "setValueAtTime" && Math.abs(c.value - 0.0625) < 1e-6),
    "track swap back to deckA applies cubic curve (0.5^3 * 0.5 = 0.0625)"
  );

  // Cross-origin track falls back to native volume without creating AudioContext.
  const hCross = createAudioEngineHarness({
    isIos: false,
    origin: "https://music.example.test",
  });
  hCross.engine.loadTrack(
    makeTrack("ext", {
      url: "https://cdn.other.test/audio.mp3",
      fallbackUrl: "",
      suffix: "mp3",
      contentType: "audio/mpeg",
      replayGainActive: true,
      allowGainGraph: true,
      volume: 0.8,
      rgLinear: 0.5,
    })
  );
  assert.equal(hCross.createdAudioContexts.length, 0);
  assert.ok(
    Math.abs(hCross.engine._audioElement().volume - 0.256) < 1e-6,
    "cross-origin native fallback applies cubic curve (0.8^3 * 0.5 = 0.256)"
  );

  // Non-ReplayGain native <audio> path applies cubic curve across slider range without creating AudioContext.
  const hNative = createAudioEngineHarness({ isIos: false });
  hNative.engine.loadTrack(
    makeTrack("native-cubic", {
      replayGainActive: false,
      allowGainGraph: true,
      volume: 1.0,
      rgLinear: 1.0,
    })
  );
  assert.equal(hNative.createdAudioContexts.length, 0);
  for (const [slider, expected] of [
    [0.0, 0.0],
    [0.2, 0.008],
    [0.5, 0.125],
    [0.8, 0.512],
    [1.0, 1.0],
  ]) {
    hNative.engine.setGain({ volume: slider, rgLinear: 1.0, replayGainActive: false });
    assert.ok(
      Math.abs(hNative.engine._audioElement().volume - expected) < 1e-6,
      `native cubic volume for ${slider} should be ${expected}`
    );
  }
  // Muting native path sets element.muted while keeping cubic element.volume intact.
  hNative.engine.setGain({ volume: 0.5, muted: true, rgLinear: 1.0, replayGainActive: false });
  assert.equal(hNative.engine._audioElement().muted, true);
  assert.ok(Math.abs(hNative.engine._audioElement().volume - 0.125) < 1e-6);
  // Non-finite volumes preserve prior userVolume; out-of-range volumes clamp to [0, 1].
  hNative.engine.setGain({ volume: Number.NaN, muted: false, rgLinear: 1.0, replayGainActive: false });
  assert.ok(Math.abs(hNative.engine._audioElement().volume - 0.125) < 1e-6);
  hNative.engine.setGain({ volume: Number.POSITIVE_INFINITY, rgLinear: 1.0, replayGainActive: false });
  assert.ok(Math.abs(hNative.engine._audioElement().volume - 0.125) < 1e-6);
  hNative.engine.setGain({ volume: -0.5, rgLinear: 1.0, replayGainActive: false });
  assert.equal(hNative.engine._audioElement().volume, 0.0);
  hNative.engine.setGain({ volume: 1.5, rgLinear: 2.0, replayGainActive: false });
  assert.equal(hNative.engine._audioElement().volume, 1.0, "native fallback clamps to 1.0");
  assert.equal(hNative.createdAudioContexts.length, 0, "ReplayGain off must keep AudioContext uninitialized");

  // GainNode mute and positive ReplayGain headroom clamping (MAX_LINEAR_GAIN = 4.0).
  gainA.gain.calls.length = 0;
  engine.setGain({ volume: 1.0, muted: true, rgLinear: 2.0, replayGainActive: true });
  assert.equal(deckA.muted, true);
  assert.ok(
    gainA.gain.calls.some((c) => c.method === "setTargetAtTime" && c.value === 0.0),
    "muted GainNode ramps to 0.0"
  );
  gainA.gain.calls.length = 0;
  engine.setGain({ volume: 1.0, muted: false, rgLinear: 2.0, replayGainActive: true });
  assert.equal(deckA.muted, false);
  assert.ok(
    gainA.gain.calls.some((c) => c.method === "setTargetAtTime" && Math.abs(c.value - 2.0) < 1e-6),
    "GainNode preserves ReplayGain headroom > 1.0"
  );
  gainA.gain.calls.length = 0;
  engine.setGain({ volume: 1.0, muted: false, rgLinear: 5.0, replayGainActive: true });
  assert.ok(
    gainA.gain.calls.some((c) => c.method === "setTargetAtTime" && Math.abs(c.value - 4.0) < 1e-6),
    "GainNode clamps to MAX_LINEAR_GAIN (4.0)"
  );

  // iOS WebKit bypasses AudioContext and keeps native element.volume = 1.0.
  const hIosVol = createAudioEngineHarness({ isIos: true });
  hIosVol.engine.loadTrack(
    makeTrack("ios-vol", {
      replayGainActive: true,
      allowGainGraph: true,
      volume: 0.5,
      rgLinear: 0.8,
    })
  );
  assert.equal(hIosVol.createdAudioContexts.length, 0);
  assert.equal(hIosVol.engine._audioElement().volume, 1.0);

  // createMediaElementSource failure on deckB falls back to native volume without poisoning global gainStage.
  let failDeckB = null;
  const hFail = createAudioEngineHarness({
    isIos: false,
    preloadLeadSecs: 25,
    failCreateSourceForElement: (el) => el === failDeckB,
  });
  const fa = hFail.engine._audioElement();
  const fb = hFail.engine._standbyElement();
  failDeckB = fb;

  hFail.engine.loadTrack({
    ...makeTrack("f1", { duration: 100, rgLinear: 0.8 }),
    nextTrack: makeTrack("f2", { duration: 100, rgLinear: 0.6 }),
    replayGainActive: true,
    allowGainGraph: true,
    volume: 1.0,
  });
  assert.equal(hFail.engine.getSnapshot().gainStage, "active");
  fa.simulateMetadata(100, 1);
  fa.simulateCanPlay(3);
  fa.simulatePlaying(4);
  fa.simulateTimeUpdate(80);
  fb.simulateMetadata(100, 1);
  fb.simulateCanPlay(3);
  fa.simulateEnded();
  assert.equal(hFail.engine._audioElement(), fb);
  assert.equal(hFail.engine.getSnapshot().gainStage, "active", "global gainStage stays active");
  assert.ok(Math.abs(fb.volume - 0.6) < 1e-6, "failed deck falls back to native volume");
});

// =============================================================================
// 9. DUPLICATE CONSECUTIVE TRACKS [A, B, B]
// =============================================================================

test("9. Duplicate consecutive tracks [A, B, B]: clean preload, swap, gen increment, independent scrobbles", () => {
  const h = historyHarness({}, { isIos: false, preloadLeadSecs: 25 });
  const { engine, events } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const trackA = makeTrack("A", { duration: 100 });
  const trackB = makeTrack("B", { duration: 100 });

  let advancedCount = 0;
  h.setOnEventHook((evt) => {
    if (evt.type === "trackAdvanced") {
      advancedCount += 1;
      if (advancedCount === 1) {
        // Queue second consecutive B synchronously inside trackAdvanced!
        engine.setNextTrack(trackB);
      }
    }
  });

  const g1 = engine.loadTrack({ ...trackA, nextTrack: trackB });
  assert.equal(g1, 1);
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  h.advanceTime(80000);
  deckA.simulateTimeUpdate(80);
  assert.equal(deckB.getAttribute("src"), "/api/stream/B");
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);

  // A -> first B (swaps to deckB).
  deckA.simulateEnded();
  assert.equal(engine._audioElement(), deckB);
  assert.equal(engine.getSnapshot().gen, 2);
  assert.equal(engine.getSnapshot().trackId, "B");
  assert.equal(engine.getSnapshot().nextTrackId, "B");

  // Play first B, preload second B onto deckA, cross scrobble threshold.
  deckB.simulatePlaying(4);
  h.advanceTime(80000);
  deckB.simulateTimeUpdate(80);
  assert.equal(deckA.getAttribute("src"), "/api/stream/B");
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);

  // First B -> second B (swaps to deckA).
  deckB.simulateEnded();
  assert.equal(engine._audioElement(), deckA);
  assert.equal(engine.getSnapshot().gen, 3);
  assert.equal(engine.getSnapshot().trackId, "B");

  // Play second B past scrobble threshold.
  deckA.simulatePlaying(4);
  h.advanceTime(60000);
  deckA.simulateTimeUpdate(60);

  const npB = events.filter((e) => e.type === "scrobbleNowPlaying" && e.trackId === "B");
  const subB = events.filter((e) => e.type === "scrobbleSubmit" && e.trackId === "B");
  assert.equal(npB.length, 2, "each consecutive B emits its own scrobbleNowPlaying");
  assert.equal(subB.length, 2, "each consecutive B emits its own scrobbleSubmit");
});

// =============================================================================
// 10. MANUAL NEXT PROMOTION VIA loadTrack & macOS SAFARI NotAllowedError FALLBACK
// =============================================================================

test("10. Manual Next promotion via loadTrack: promotes standby with microtask loadedmetadata, enforces exclusions, and handles macOS Safari NotAllowedError fallback", async () => {
  const h = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const { engine, events } = h;
  const deckA = engine._audioElement();
  const deckB = engine._standbyElement();

  const t1 = makeTrack("t1", { duration: 100 });
  const t2 = makeTrack("t2", { duration: 140 });
  const t3 = makeTrack("t3", { duration: 160 });

  engine.loadTrack({ ...t1, nextTrack: t2 });
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  assert.equal(deckB.getAttribute("src"), "/api/stream/t2");
  deckB.simulateMetadata(140, 1);
  deckB.simulateCanPlay(3);

  const bLoadsBefore = deckB.loadCalls;
  h.clearEvents();

  // Manual Next calls loadTrack(t2) while t2 is armed in standby.
  const gen2 = engine.loadTrack({ ...t2, nextTrack: t3, autoplay: true });
  assert.equal(gen2, 2);
  assert.equal(engine._audioElement(), deckB, "manual loadTrack promotes ready standby");
  assert.equal(engine._standbyElement(), deckA);
  assert.equal(deckB.loadCalls, bLoadsBefore, "promoted deck must NOT call .load()");
  assert.equal(deckA.getAttribute("src"), null, "outgoing deck is retired");
  assert.equal(deckA.muted, true);

  // loadedmetadata MUST NOT be emitted synchronously (Rust stores load_gen after return).
  assert.equal(events.filter((e) => e.type === "loadedmetadata").length, 0);
  await h.flushMicrotasks();
  const metaEvts = events.filter((e) => e.type === "loadedmetadata");
  assert.equal(metaEvts.length, 1);
  assert.equal(metaEvts[0].gen, gen2);
  assert.equal(metaEvts[0].trackId, "t2");
  assert.equal(metaEvts[0].duration, 140);
  assert.equal(metaEvts[0].appliedSeek, null);
  assert.equal(metaEvts[0].shouldAutoResume, false);

  // Exclusions: autoplay:false, seekSecs>0, deferAutoplayUntilMetadata:true must NOT promote.
  for (const exclusion of [
    { label: "autoplay=false", overrides: { autoplay: false } },
    { label: "seekSecs>0", overrides: { autoplay: true, seekSecs: 15 } },
    { label: "deferAutoplayUntilMetadata", overrides: { autoplay: true, deferAutoplayUntilMetadata: true } },
  ]) {
    const curActive = engine._audioElement();
    const curStandby = engine._standbyElement();
    const nextSpec = makeTrack(`ex-${exclusion.label}`, { duration: 100 });
    engine.loadTrack({ ...makeTrack(`base-${exclusion.label}`, { duration: 100 }), nextTrack: nextSpec });
    curActive.simulateMetadata(100, 1);
    curActive.simulateCanPlay(3);
    curActive.simulatePlaying(4);
    curActive.simulateTimeUpdate(80);
    assert.equal(curStandby.getAttribute("src"), nextSpec.url);
    curStandby.simulateMetadata(100, 1);
    curStandby.simulateCanPlay(3);

    engine.loadTrack({ ...nextSpec, ...exclusion.overrides });
    assert.equal(
      engine._audioElement(),
      curActive,
      `loadTrack with ${exclusion.label} must NOT promote standby`
    );
    assert.equal(curStandby.getAttribute("src"), null, "cold loadTrack disarms standby");
  }

  // macOS Safari per-element NotAllowedError fallback on promoted standby.
  const hSafari = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const sEngine = hSafari.engine;
  const sDeckA = sEngine._audioElement();
  const sDeckB = sEngine._standbyElement();

  // Deck A is gesture-unlocked; Deck B rejects play() with NotAllowedError.
  sDeckB.playBehavior = () => {
    const err = new Error("The request is not allowed by the user agent.");
    err.name = "NotAllowedError";
    return Promise.reject(err);
  };

  sEngine.loadTrack({ ...t1, nextTrack: t2 });
  await hSafari.flushMicrotasks(); // deckA.play() resolved -> deckA added to unlockedDecks
  sDeckA.simulateMetadata(100, 1);
  sDeckA.simulateCanPlay(3);
  sDeckA.simulatePlaying(4);
  sDeckA.simulateTimeUpdate(80);
  sDeckB.simulateMetadata(140, 1);
  sDeckB.simulateCanPlay(3);

  hSafari.clearEvents();
  sDeckA.simulateEnded();
  // Immediately after swap, sDeckB is active and its play() was invoked.
  assert.equal(sEngine._audioElement(), sDeckB);

  // Flush microtasks: sDeckB.play() rejects with NotAllowedError -> swaps back to unlocked sDeckA!
  await hSafari.flushMicrotasks();
  assert.equal(sEngine._audioElement(), sDeckA, "falls back to already-unlocked deckA");
  assert.equal(sEngine._standbyElement(), sDeckB);
  assert.equal(sDeckB.getAttribute("src"), null, "rejected deckB is retired");
  assert.equal(sDeckA.getAttribute("src"), "/api/stream/t2", "unlocked deckA loads t2");
  assert.equal(sDeckA.muted, false);
  assert.equal(
    hSafari.events.filter((e) => e.type === "playRejected").length,
    0,
    "must NOT emit playRejected when fallback onto unlocked deck succeeds"
  );

  // Loading-state (readyState===0) standby promotion does NOT emit synthetic loadedmetadata;
  // it emits real loadedmetadata when the promoted deck actually receives metadata.
  const hLoad = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const lEng = hLoad.engine;
  const la = lEng._audioElement();
  const lb = lEng._standbyElement();
  lEng.loadTrack({ ...t1, nextTrack: t2 });
  la.simulateMetadata(100, 1);
  la.simulateCanPlay(3);
  la.simulatePlaying(4);
  la.simulateTimeUpdate(80);
  assert.equal(lb.getAttribute("src"), "/api/stream/t2");
  assert.equal(lb.readyState, 0);

  hLoad.clearEvents();
  const lg2 = lEng.loadTrack({ ...t2, autoplay: true });
  assert.equal(lEng._audioElement(), lb, "promotes loading standby too");
  await hLoad.flushMicrotasks();
  assert.equal(
    hLoad.events.filter((e) => e.type === "loadedmetadata").length,
    0,
    "readyState===0 promoted deck waits for real loadedmetadata"
  );
  lb.simulateMetadata(140, 1);
  assert.equal(hLoad.events.filter((e) => e.type === "loadedmetadata").length, 1);
  assert.equal(hLoad.events.find((e) => e.type === "loadedmetadata").gen, lg2);

  // Guarded microtask: if clear() runs before microtask drains, stale loadedmetadata is dropped.
  lb.simulateCanPlay(3);
  lb.simulatePlaying(4);
  lEng.setNextTrack(t3);
  lb.simulateTimeUpdate(120);
  la.simulateMetadata(160, 1);
  la.simulateCanPlay(3);
  hLoad.clearEvents();
  lEng.loadTrack({ ...t3, autoplay: true });
  lEng.clear();
  await hLoad.flushMicrotasks();
  assert.equal(
    hLoad.events.filter((e) => e.type === "loadedmetadata").length,
    0,
    "clear() before microtask cancels stale loadedmetadata"
  );
});

test("11. Extra invariants: pending AudioContext binds current activeDeck, options.fetch injection, DOMContentLoaded dual-deck mount", async () => {
  // Pending suspended AudioContext finishes attaching AFTER a deck swap -> binds current activeDeck.
  const h = createAudioEngineHarness({
    isIos: false,
    preloadLeadSecs: 25,
    audioContextInitialState: "suspended",
  });
  const deckA = h.engine._audioElement();
  const deckB = h.engine._standbyElement();

  // Pause resume resolution until we explicitly swap decks.
  let resolveResume;
  const origAudioContext = h.window.AudioContext;
  h.window.AudioContext = class extends origAudioContext {
    resume() {
      this.resumeCalls += 1;
      return new Promise((res) => {
        resolveResume = () => {
          this.state = "running";
          res();
        };
      });
    }
  };

  h.engine.loadTrack({
    ...makeTrack("p1", { duration: 100 }),
    nextTrack: makeTrack("p2", { duration: 100 }),
    replayGainActive: true,
    allowGainGraph: true,
  });
  assert.equal(h.engine.getSnapshot().gainStage, "pending");
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  deckB.simulateMetadata(100, 1);
  deckB.simulateCanPlay(3);
  deckA.simulateEnded();
  assert.equal(h.engine._audioElement(), deckB);

  // Now AudioContext resume resolves -> must bind current activeDeck (deckB), NOT stale deckA!
  resolveResume();
  await h.flushMicrotasks();
  const ctx = h.createdAudioContexts[0];
  assert.equal(h.engine.getSnapshot().gainStage, "active");
  assert.equal(ctx.boundElements.has(deckB), true, "finishAttach binds current activeDeck (deckB)");
  assert.equal(ctx.boundElements.has(deckA), false, "finishAttach does NOT bind stale outgoing deckA");

  // options.fetch injection works for iOS warm-up even if global fetch is different.
  const customFetch = createFakeFetch();
  const hFetch = createAudioEngineHarness({
    isIos: true,
    preloadLeadSecs: 25,
    fetch: customFetch,
    injectFetchOption: true,
  });
  const iosDeck = hFetch.engine._audioElement();
  hFetch.engine.loadTrack({
    ...makeTrack("i1", { duration: 100 }),
    nextTrack: makeTrack("i2", { duration: 100 }),
  });
  iosDeck.simulateMetadata(100, 1);
  iosDeck.simulateCanPlay(3);
  iosDeck.simulatePlaying(4);
  iosDeck.simulateTimeUpdate(80);
  assert.equal(customFetch.calls.length, 1);
  assert.equal(customFetch.calls[0].url, "/api/stream/i2");

  // DOMContentLoaded fallback mounts both decks when document.body is initially null.
  const hDefer = createAudioEngineHarness({ isIos: false, deferBody: true });
  const da = hDefer.engine._audioElement();
  const db = hDefer.engine._standbyElement();
  assert.equal(da.isConnected, false);
  assert.equal(db.isConnected, false);
  hDefer.document.body = new FakeBody();
  hDefer.document.dispatchEvent("DOMContentLoaded");
  assert.equal(da.isConnected, true);
  assert.equal(db.isConnected, true);
});

test("12. Adversarial regressions: sync NotAllowedError fallback preserves activeDeck, stale standby events gated by readyState, deferred fallback cache on readyState===0 promotion", async () => {
  // 12a. Synchronous throw NotAllowedError on natural ended promotion must NOT retire fallback activeDeck.
  const hEnd = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const deckA = hEnd.engine._audioElement();
  const deckB = hEnd.engine._standbyElement();
  const t1 = makeTrack("sync1", { duration: 100 });
  const t2 = makeTrack("sync2", { duration: 120 });

  hEnd.engine.loadTrack({ ...t1, nextTrack: t2 });
  await hEnd.flushMicrotasks(); // deckA unlocked
  deckA.simulateMetadata(100, 1);
  deckA.simulateCanPlay(3);
  deckA.simulatePlaying(4);
  deckA.simulateTimeUpdate(80);
  deckB.simulateMetadata(120, 1);
  deckB.simulateCanPlay(3);

  deckB.playBehavior = () => {
    const err = new Error("Not allowed synchronously");
    err.name = "NotAllowedError";
    throw err;
  };
  hEnd.clearEvents();
  deckA.simulateEnded();
  await hEnd.flushMicrotasks();

  assert.equal(hEnd.engine._audioElement(), deckA, "swapped back to unlocked deckA");
  assert.equal(deckA.getAttribute("src"), "/api/stream/sync2", "deckA still holds fallback src (not retired)");
  assert.equal(deckA.paused, false, "deckA is actively playing after sync fallback");
  assert.equal(deckA.muted, false, "deckA is not muted after sync fallback");
  assert.equal(deckB.getAttribute("src"), null, "rejected deckB is retired");
  assert.equal(hEnd.events.filter((e) => e.type === "playRejected").length, 0);

  // 12b. Synchronous throw NotAllowedError on manual loadTrack promotion must NOT retire fallback activeDeck.
  const hMan = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const mA = hMan.engine._audioElement();
  const mB = hMan.engine._standbyElement();

  hMan.engine.loadTrack({ ...t1, nextTrack: t2 });
  await hMan.flushMicrotasks(); // mA unlocked
  mA.simulateMetadata(100, 1);
  mA.simulateCanPlay(3);
  mA.simulatePlaying(4);
  mA.simulateTimeUpdate(80);
  mB.simulateMetadata(120, 1);
  mB.simulateCanPlay(3);

  mB.playBehavior = () => {
    const err = new Error("Not allowed synchronously");
    err.name = "NotAllowedError";
    throw err;
  };
  hMan.clearEvents();
  hMan.engine.loadTrack({ ...t2, autoplay: true });
  await hMan.flushMicrotasks();

  assert.equal(hMan.engine._audioElement(), mA, "manual Next swapped back to unlocked mA");
  assert.equal(mA.getAttribute("src"), "/api/stream/sync2", "mA still holds fallback src");
  assert.equal(mA.paused, false, "mA is actively playing after manual sync fallback");
  assert.equal(mA.muted, false, "mA is unmuted after manual sync fallback");
  assert.equal(mB.getAttribute("src"), null, "rejected mB is retired");
  assert.equal(hMan.events.filter((e) => e.type === "playRejected").length, 0);

  // 12c. Stale queued canplay / loadedmetadata with readyState===0 must NOT mark standby ready
  // or poison fallbackTrackIds.
  const hStale = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const sA = hStale.engine._audioElement();
  const sB = hStale.engine._standbyElement();
  const s1 = makeTrack("st1", { duration: 100 });
  const s2 = makeTrack("st2", { duration: 120 });

  hStale.engine.loadTrack({ ...s1, nextTrack: s2 });
  sA.simulateMetadata(100, 1);
  sA.simulateCanPlay(3);
  sA.simulatePlaying(4);
  sA.simulateTimeUpdate(80);
  assert.equal(sB.getAttribute("src"), "/api/stream/st2");
  assert.equal(sB.readyState, 0);

  // Fire stale queued events while readyState is still 0.
  sB.dispatchEvent("loadedmetadata");
  sB.dispatchEvent("canplay");

  // Because standby must still be in "loading" (not "ready"), seeking far backward disarms it.
  hStale.engine.seek(10);
  assert.equal(sB.getAttribute("src"), null, "stale readyState===0 canplay did not mark standby ready");

  // 12d. Early promotion of a readyState===0 fallback standby defers fallbackTrackIds caching
  // until loadedmetadata succeeds.
  const hEarly = createAudioEngineHarness({ isIos: false, preloadLeadSecs: 25 });
  const eA = hEarly.engine._audioElement();
  const eB = hEarly.engine._standbyElement();
  const e1 = makeTrack("ef1", { duration: 100 });
  const e2 = makeTrack("ef2", { duration: 120 });

  hEarly.engine.loadTrack({ ...e1, nextTrack: e2 });
  eA.simulateMetadata(100, 1);
  eA.simulateCanPlay(3);
  eA.simulatePlaying(4);
  eA.simulateTimeUpdate(80);
  assert.equal(eB.getAttribute("src"), "/api/stream/ef2");

  // Trigger silent standby fallback, keep readyState === 0, then promote early.
  eB.simulateError(4);
  assert.equal(eB.getAttribute("src"), "/api/stream/ef2?format=mp3");
  assert.equal(eB.readyState, 0);
  eA.simulateEnded();
  assert.equal(hEarly.engine._audioElement(), eB);

  // If fallback fails before loadedmetadata (e.g. transient 502), ef2 must NOT be permanently cached as fallback.
  eB.simulateError(4);
  hEarly.engine.loadTrack({ ...e2, autoplay: true });
  assert.equal(
    hEarly.engine._audioElement().getAttribute("src"),
    "/api/stream/ef2",
    "transient failure at readyState===0 did not poison fallbackTrackIds"
  );
});

test("Preview eligibility is frozen on first playback through Keep, opt-in and repeat", () => {
  const h = historyHarness();
  const deck = h.engine._audioElement();
  h.engine.loadTrack(makeTrack("preview", { duration: 45, isDiscovery: true, repeatOne: true }));
  deck.simulateMetadata(45);
  assert.equal(h.engine.getSnapshot().activePlay, null);
  deck.simulatePlaying();
  const first = h.engine.getSnapshot().activePlay;
  h.updateHistory({ generation: 3 });
  h.advanceTime(30000);
  deck.simulateTimeUpdate(30);
  assert.deepEqual(h.historyEvents(), []);
  deck.simulateEnded();
  deck.simulatePlaying();
  const second = h.engine.getSnapshot().activePlay;
  assert.notEqual(first.play_id, second.play_id);
  h.engine.setDiscovery("preview", false);
  h.advanceTime(22499);
  deck.simulateTimeUpdate(22.499);
  assert.deepEqual(h.historyEvents(), []);
  h.advanceTime(1);
  deck.simulateTimeUpdate(22.5);
  assert.equal(h.historyEvents().length, 1);
  assert.equal(h.historyEvents()[0].type, "discoveryPlay");
  assert.equal(h.historyEvents()[0].play.play_id, second.play_id);
  assert.equal(h.historyEvents()[0].play.generation, 3);

  deck.simulateEnded();
  deck.simulatePlaying();
  h.advanceTime(23000);
  deck.simulateTimeUpdate(23);
  assert.deepEqual(h.historyEvents().map((e) => e.type),
    ["discoveryPlay", "scrobbleNowPlaying", "scrobbleSubmit"]);
});

test("An unresolved track waits for pending song IDs on direct and proxied streams", () => {
  for (const url of ["https://nav.test/rest/stream", "/api/navidrome-proxy/rest/stream"]) {
    const h = historyHarness({ resolved: false, generation: 9 });
    const deck = h.engine._audioElement();
    h.engine.loadTrack(makeTrack("seasonal", { url, duration: 200 }));
    deck.simulateMetadata(200);
    deck.simulatePlaying();
    h.advanceTime(100000);
    deck.simulateTimeUpdate(100);
    assert.deepEqual(h.historyEvents(), []);
    h.updateHistory({ resolved: true, pending: { seasonal: "pack-row" } });
    h.updateHistory({ pending: {} });
    h.engine.setDiscovery("seasonal", false);
    h.engine.pause();
    const [submission] = h.historyEvents();
    assert.equal(h.historyEvents().length, 1);
    assert.equal(submission.type, "discoveryPlay");
    assert.equal(submission.play.discovery_track_id, "pack-row");
    assert.equal(submission.play.started_at_ms, 10000);
    assert.equal(submission.play.expected_user_id, "listener");
    assert.equal(submission.play.listened_ms, 100000);
  }
});

test("Late classification releases ordinary history and qualifies the outgoing preview once", () => {
  const h = historyHarness({ resolved: false, generation: 4 });
  const deck = h.engine._audioElement();
  h.engine.loadTrack(makeTrack("outgoing", { duration: 100 }));
  deck.simulateMetadata(100);
  deck.simulatePlaying();
  h.advanceTime(50000);
  deck.currentTime = 50;
  h.engine.loadTrack(makeTrack("owned", { duration: 100 }));
  deck.simulateMetadata(100);
  deck.simulatePlaying();
  assert.deepEqual(h.historyEvents(), []);
  h.updateHistory({ resolved: true, pending: { outgoing: "row" } });
  h.advanceTime(51000);
  deck.simulateTimeUpdate(51);
  assert.deepEqual(h.historyEvents().map((e) => [e.type, e.trackId || e.play.song_id]), [
    ["scrobbleNowPlaying", "owned"],
    ["discoveryPlay", "outgoing"],
    ["scrobbleSubmit", "owned"],
  ]);
});

test("An active play survives pause, seek, waiting, handoff and a second reload", () => {
  const track = makeTrack("preview", { duration: 200, isDiscovery: true });
  const src = historyHarness({ generation: 2 });
  const deck = src.engine._audioElement();
  src.engine.loadTrack(track);
  deck.simulateMetadata(200);
  deck.simulatePlaying();
  src.advanceTime(60000);
  deck.simulateTimeUpdate(60);
  src.engine.pause();
  src.advanceTime(150000);
  const saved = src.engine.getSnapshot().activePlay;
  assert.equal(saved.listened_ms, 60000);
  assert.deepEqual(src.historyEvents(), []);

  const dst = historyHarness({ generation: 2 });
  const target = dst.engine._audioElement();
  dst.engine.loadTrack({ ...track, activePlay: saved, restoring: true, autoplay: false });
  target.simulateMetadata(200);
  dst.advanceTime(200000);
  target.simulateSeeking();
  dst.advanceTime(80000);
  target.simulateSeeked(120);
  assert.deepEqual(dst.historyEvents(), []);
  target.simulatePlaying();
  target.simulateWaiting();
  dst.advanceTime(50000);
  target.simulatePlaying();
  dst.advanceTime(39000);
  target.simulateTimeUpdate(159);
  assert.deepEqual(dst.historyEvents(), []);
  dst.advanceTime(1000);
  target.simulateTimeUpdate(160);
  assert.equal(dst.historyEvents().length, 1);
  assert.equal(dst.historyEvents()[0].play.play_id, saved.play_id);
  assert.equal(dst.historyEvents()[0].play.listened_ms, 100000);
  const submitted = dst.engine.getSnapshot().activePlay;
  assert.equal(submitted.submitted, true);
  const reload = historyHarness({ generation: 2 });
  reload.engine.loadTrack({ ...track, restoring: true, activePlay: submitted });
  const third = reload.engine._audioElement();
  third.simulateMetadata(200);
  third.simulatePlaying();
  reload.advanceTime(105000);
  third.simulateTimeUpdate(105);
  assert.deepEqual(reload.historyEvents(), []);
});

test("No preview credit for short songs, legacy restores, revoked plays or another account", () => {
  for (const variant of ["short", "legacy", "revoked", "other", "late"]) {
    const h = historyHarness({ generation: variant === "late" ? null : 1, resolved: false });
    const deck = h.engine._audioElement();
    const duration = variant === "short" ? 29 : 60;
    h.engine.loadTrack(makeTrack("p", {
      duration, isDiscovery: variant !== "late", restoring: variant === "legacy",
    }));
    deck.simulateMetadata(duration);
    deck.simulatePlaying();
    if (variant === "revoked") {
      h.updateHistory({ generation: null });
      h.updateHistory({ generation: 3 });
    }
    if (variant === "other") h.updateHistory({ userId: "different" });
    if (variant === "late") h.updateHistory({ generation: 1, resolved: true, pending: { p: "row" } });
    h.advanceTime(duration * 1000);
    deck.simulateTimeUpdate(duration);
    h.engine.pause();
    assert.deepEqual(h.historyEvents(), [], variant);
  }
});

test("A pending row without an ID needs explicit classification, even for direct playback", () => {
  for (const preview of [true, false, null]) {
    const h = historyHarness({ resolved: false, incomplete: true, generation: 1 });
    const deck = h.engine._audioElement();
    h.engine.loadTrack(makeTrack("scan", { duration: 100, url: "https://nav.test/rest/stream" }));
    deck.simulateMetadata(100);
    deck.simulateCanPlay();
    assert.equal(h.events.filter((e) => e.type === "classifyPlay").length, 0);
    deck.simulatePlaying();
    h.advanceTime(51000);
    deck.simulateTimeUpdate(51);
    h.updateHistory({});
    const requests = h.events.filter((e) => e.type === "classifyPlay");
    assert.equal(requests.length, 1);
    assert.deepEqual(h.historyEvents(), []);
    const { playId } = requests[0];
    h.engine.setPlayClassification({ playId, preview });
    h.engine.setPlayClassification({ playId, preview });
    const emitted = h.historyEvents().map((e) => e.type);
    if (preview === null) assert.deepEqual(emitted, []);
    if (preview === true) assert.deepEqual(emitted, ["discoveryPlay"]);
    if (preview === false) assert.deepEqual(emitted, ["scrobbleNowPlaying", "scrobbleSubmit"]);
  }
});

test("An error retry keeps the original play while a new selection counts separately", () => {
  const h = historyHarness({ generation: 2 });
  const track = makeTrack("retry", { duration: 200, isDiscovery: true });
  const deck = h.engine._audioElement();
  h.engine.loadTrack(track);
  deck.simulateMetadata(200);
  deck.simulatePlaying();
  h.advanceTime(101000);
  deck.simulateTimeUpdate(101);
  deck.simulateError(2);
  h.engine.setDiscovery("retry", false);
  const saved = h.engine.getSnapshot().activePlay;
  h.engine.loadTrack({ ...track, isDiscovery: false, restoring: true, activePlay: saved });
  deck.simulateMetadata(200);
  deck.simulatePlaying();
  h.advanceTime(101000);
  deck.simulateTimeUpdate(101);
  assert.deepEqual(h.historyEvents().map((e) => e.type), ["discoveryPlay"]);
  h.engine.loadTrack(track);
  deck.simulateMetadata(200);
  deck.simulatePlaying();
  assert.notEqual(h.engine.getSnapshot().activePlay.play_id, saved.play_id);
});

test("A source retry while metadata is delayed releases only one qualifying listen", () => {
  const h = historyHarness({ resolved: false, generation: 5 });
  const track = makeTrack("retry", { duration: 100 });
  const deck = h.engine._audioElement();
  h.engine.loadTrack(track);
  deck.simulateMetadata(100);
  deck.simulatePlaying();
  h.advanceTime(50000);
  deck.simulateTimeUpdate(50);
  deck.simulateError(2);
  const saved = h.engine.getSnapshot().activePlay;
  h.engine.loadTrack({ ...track, restoring: true, activePlay: saved });
  deck.simulateMetadata(100);
  deck.simulatePlaying();
  h.updateHistory({ resolved: true });
  deck.simulateTimeUpdate(51);
  assert.deepEqual(h.historyEvents().map((e) => e.type), ["scrobbleNowPlaying", "scrobbleSubmit"]);
});

// =============================================================================
// RECOVERY: one automatic second try per song, then one failure
// =============================================================================

const kinds = (h) => h.events.map((e) => e.type);

test("A failing stream reports the second try, then one failure, and Retry starts from the original file", () => {
  const h = createAudioEngineHarness({ isIos: true });
  const deck = h.engine._audioElement();
  const gen = h.engine.loadTrack({ ...makeTrack("w"), seekSecs: 40 });
  h.clearEvents();

  deck.simulateError(4);
  assert.deepEqual(h.events, [{ type: "recovering", gen, trackId: "w" }]);
  assert.equal(deck.getAttribute("src"), "/api/stream/w?format=mp3");

  deck.simulateError(4);
  assert.deepEqual(kinds(h), ["recovering", "error"]);
  assert.deepEqual(
    deck.srcHistory,
    ["/api/stream/w", "/api/stream/w?format=mp3"],
    "never a third request without the listener"
  );

  h.clearEvents();
  const retry = h.engine.loadTrack({ ...makeTrack("w"), seekSecs: 40 });
  assert.equal(retry, gen + 1);
  assert.equal(deck.getAttribute("src"), "/api/stream/w", "a failed second try is not remembered");
  deck.simulateMetadata(180);
  deck.simulatePlaying();
  assert.equal(deck.currentTime, 40);
  assert.deepEqual(kinds(h), ["loadedmetadata", "playing"]);
});

const rejectPlay = (name) => () => {
  const err = new Error(name);
  err.name = name;
  return Promise.reject(err);
};

// Firefox rejects play() before it sends the error event, Chromium after it.
test("A song that cannot load is one failure in every browser, never a refused play", async () => {
  for (const order of ["rejection first", "error first", "rejection only"]) {
    const h = createAudioEngineHarness({ isIos: true });
    const deck = h.engine._audioElement();
    deck.playBehavior = rejectPlay("NotSupportedError");
    const gen = h.engine.loadTrack(makeTrack("f"));
    h.clearEvents();
    if (order === "error first") {
      deck.simulateError(4);
      deck.simulateError(4);
      await h.flushMicrotasks();
    } else {
      await h.flushMicrotasks();
      await h.flushMicrotasks();
      if (order === "rejection first") deck.simulateError(4);
    }
    assert.deepEqual(
      h.events.filter((e) => e.type !== "buffering"),
      [{ type: "recovering", gen, trackId: "f" }, { type: "error", gen, trackId: "f" }],
      order
    );
    assert.deepEqual(deck.srcHistory, ["/api/stream/f", "/api/stream/f?format=mp3"], order);
  }
});

test("A browser that wants a tap first is told apart from a song that fails", async () => {
  const h = createAudioEngineHarness({ isIos: true });
  const deck = h.engine._audioElement();
  deck.playBehavior = rejectPlay("NotAllowedError");
  h.engine.loadTrack(makeTrack("t"));
  h.clearEvents();
  await h.flushMicrotasks();
  assert.deepEqual(h.events.map((e) => [e.type, e.notAllowed]), [["playRejected", true]]);
});

test("The next song failing while the listener is away reports its own second try", () => {
  const h = createAudioEngineHarness({ isIos: true });
  const deck = h.engine._audioElement();
  h.engine.loadTrack({ ...makeTrack("a", { duration: 100 }), nextTrack: makeTrack("b") });
  deck.simulateMetadata(100);
  deck.simulatePlaying();
  deck.simulateEnded();
  const gen = h.engine.getSnapshot().gen;
  h.clearEvents();
  deck.simulateError(4);
  deck.simulateError(4);
  assert.deepEqual(h.events.slice(0, 2).map((e) => [e.type, e.gen, e.trackId]), [
    ["recovering", gen, "b"],
    ["error", gen, "b"],
  ]);
});

function delayNextPlay(deck) {
  const { promise, reject } = Promise.withResolvers();
  deck.playBehavior = () => {
    deck.playBehavior = null;
    deck.paused = false;
    return promise;
  };
  return (name) => reject(Object.assign(new Error(name), { name }));
}

test("A late codec rejection cannot restart a paused song", async () => {
  for (const [source, pause] of Object.entries({
    app: (h) => h.engine.pause(),
    browser: (h) => h.engine._audioElement().simulatePause(),
    pause: (h) => h.mediaSession.handlers.get("pause")(),
    stop: (h) => h.mediaSession.handlers.get("stop")(),
  })) {
    const h = createAudioEngineHarness({ isIos: true });
    const deck = h.engine._audioElement();
    const reject = delayNextPlay(deck);
    h.engine.loadTrack(makeTrack("p", { mediaActions: { pause: true, stop: true } }));
    pause(h);
    h.clearEvents();
    reject("NotSupportedError");
    await h.flushMicrotasks();
    assert.equal(deck.paused, true, source);
    assert.equal(deck.playCalls, 1, source);
    assert.deepEqual(deck.srcHistory, ["/api/stream/p"], source);
    assert.deepEqual(kinds(h), [], source);
  }
});

test("A late rejection on the next deck cannot restart a paused song on the previous deck", async () => {
  const h = createAudioEngineHarness({ isIos: false });
  const previous = h.engine._audioElement();
  const next = h.engine._standbyElement();
  h.engine.loadTrack(makeTrack("a", { nextTrack: makeTrack("b") }));
  previous.simulateMetadata(180);
  previous.simulatePlaying();
  previous.simulateTimeUpdate(170);
  next.simulateMetadata(180);
  next.simulateCanPlay();
  const reject = delayNextPlay(next);
  previous.simulateEnded();
  assert.equal(h.engine._audioElement(), next);
  h.engine.pause();
  h.clearEvents();
  reject("NotAllowedError");
  await h.flushMicrotasks();
  assert.equal(previous.playCalls, 1);
  assert.equal(h.engine._audioElement(), next);
  assert.equal(next.paused, true);
  assert.deepEqual(kinds(h), []);
});

test("Only the latest play request for the same song can trigger a retry", async () => {
  const h = createAudioEngineHarness();
  const deck = h.engine._audioElement();
  const reject = delayNextPlay(deck);
  h.engine.loadTrack(makeTrack("p"));
  h.engine.play();
  deck.simulatePlaying();
  h.clearEvents();
  reject("NotSupportedError");
  await h.flushMicrotasks();
  assert.equal(deck.playCalls, 2);
  assert.equal(deck.paused, false);
  assert.deepEqual(deck.srcHistory, ["/api/stream/p"]);
  assert.deepEqual(kinds(h), []);
});

test("A queued pause event cannot cancel a newer play request", async () => {
  const h = createAudioEngineHarness();
  const deck = h.engine._audioElement();
  h.engine.loadTrack(makeTrack("p"));
  deck.simulatePlaying();
  h.engine.pause();
  const reject = delayNextPlay(deck);
  h.engine.play();
  h.clearEvents();
  deck.dispatchEvent("pause");
  reject("NotSupportedError");
  await h.flushMicrotasks();
  assert.deepEqual(kinds(h), ["recovering"]);
  assert.equal(deck.playCalls, 3);
  assert.equal(deck.paused, false);
});

test("A pause wins over the second try", () => {
  const h = createAudioEngineHarness({ isIos: true });
  const deck = h.engine._audioElement();
  h.engine.loadTrack(makeTrack("p"));
  deck.simulateMetadata(180);
  deck.simulatePlaying();
  deck.simulateTimeUpdate(30);
  h.engine.pause();
  h.clearEvents();
  const plays = deck.playCalls;
  deck.simulateError(3);
  assert.equal(deck.playCalls, plays, "a paused song never starts by itself");
  assert.deepEqual(kinds(h), []);
});

test("A pause, another song or an emptied player ends the second try", () => {
  const ends = {
    pause: (h) => h.engine.pause(),
    song: (h) => h.engine.loadTrack(makeTrack("next")),
    // Sign-out and a switch to another device empty the player.
    clear: (h) => h.engine.clear(),
  };
  for (const [name, end] of Object.entries(ends)) {
    const h = createAudioEngineHarness({ isIos: true });
    const deck = h.engine._audioElement();
    h.engine.loadTrack(makeTrack("s"));
    h.clearEvents();
    deck.simulateError(4);
    assert.deepEqual(kinds(h), ["recovering"], name);
    end(h);
    h.clearEvents();
    const plays = deck.playCalls;
    deck.simulateMetadata(180);
    assert.equal(h.events.filter((e) => e.trackId === "s" && e.type !== "loadedmetadata").length, 0, name);
    if (name === "song") {
      assert.equal(deck.getAttribute("src"), "/api/stream/next");
    } else {
      assert.equal(deck.playCalls, plays, `${name} never starts the song`);
    }
  }
});

test("The lock screen starts a failed song once, through the app", () => {
  const h = createAudioEngineHarness({ isIos: true });
  const deck = h.engine._audioElement();
  h.engine.loadTrack({ ...makeTrack("l"), fallbackUrl: "", mediaActions: { play: true } });
  deck.simulateError(2);
  deck.paused = true;
  const plays = deck.playCalls;
  h.clearEvents();
  h.mediaSession.handlers.get("play")();
  assert.equal(deck.playCalls, plays);
  assert.deepEqual(kinds(h), ["mediaAction"]);
});
