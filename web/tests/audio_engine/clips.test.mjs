import test from "node:test";
import assert from "node:assert/strict";
import { createAudioEngineHarness, FakeAudioElement } from "./harness.mjs";

const ADDRESS = "https://clips.example.test/tone.m4a";
const SONG = {
  trackId: "own", url: "/api/stream/own", suffix: "mp3", title: "Own", artist: "A", album: "B",
  duration: 180, autoplay: true, rgLinear: 1.0, volume: 1, muted: false,
  mediaActions: { play: true, pause: true, nexttrack: true, previoustrack: true, seekto: true, stop: true },
};

/** Music plays unless `music` is false. */
function harness({ music = true, ...options } = {}) {
  const h = createAudioEngineHarness(options);
  h.deck = h.engine._audioElement();
  if (music) {
    h.engine.loadTrack(SONG);
    h.deck.simulateMetadata(180);
    h.deck.simulatePlaying();
  }
  h.start = (attempt, deadline = 1500, stall = 1500) => {
    h.engine.startClip(attempt, ADDRESS, deadline, stall);
    return h.createdAudioElements.at(-1);
  };
  /** What was said of clips since the last call. */
  h.said = async () => {
    await h.flushMicrotasks();
    const said = h.events.filter((e) => e.type === "clip").map((e) => `${e.state} ${e.attempt}`);
    h.clearEvents();
    return said;
  };
  /** A clip that is heard. */
  h.hear = async (attempt) => {
    const el = h.start(attempt);
    el.simulatePlaying();
    h.engine.soundClip(attempt);
    assert.deepEqual(await h.said(), [`ready ${attempt}`, `sounding ${attempt}`]);
    return el;
  };
  h.isGone = (el) => el.paused && !el.src && el.loadCalls === 1;
  return h;
}

test("a clip is silent until it may sound, and has an element of its own", async () => {
  const h = harness();
  const decks = h.createdAudioElements.length;
  const session = JSON.stringify(h.mediaSession);
  h.clearEvents();
  const el = h.start(1);
  assert.equal(h.createdAudioElements.length, decks + 1);
  assert.equal(el.isConnected, false, "nothing in the page changes");
  assert.deepEqual([el.playCalls, el.muted, el.src], [1, true, ADDRESS], "play() runs inside the tap");
  assert.equal(h.deck.paused, false);
  el.simulatePlaying();
  el.simulatePlaying();
  assert.deepEqual(await h.said(), ["ready 1"]);
  assert.equal(el.muted, true);
  h.engine.soundClip(1);
  assert.equal(el.muted, false);
  assert.deepEqual(await h.said(), ["sounding 1"]);
  h.engine.stopClip(1);
  assert.ok(h.isGone(el));
  assert.deepEqual(await h.said(), [], "whoever stops it knows");
  assert.equal(JSON.stringify(h.mediaSession), session);
  assert.equal(h.deck.paused, false, "the engine never pauses the music by itself");
});

test("nothing the engine says holds the address of a clip", async () => {
  const h = harness();
  const el = h.start(1);
  el.simulatePlaying();
  h.engine.soundClip(1);
  await h.flushMicrotasks();
  el.simulateError(2);
  await h.flushMicrotasks();
  assert.ok(h.events.some((e) => e.type === "clip"));
  assert.ok(!JSON.stringify(h.events).includes("clips.example"));
});

test("a clip that comes after its time stays silent", async () => {
  const h = harness();
  const el = h.start(1, 1500);
  el.simulatePlaying();
  h.advanceTime(1501);
  h.engine.soundClip(1);
  assert.equal(el.muted, true);
  assert.deepEqual(await h.said(), ["ready 1"]);
});

test("a call for an older clip does not touch the newer one", async () => {
  const h = harness();
  const first = h.start(1);
  const second = h.start(2);
  assert.ok(h.isGone(first));
  first.simulatePlaying();
  first.simulateError(2);
  h.engine.stopClip(1);
  h.engine.soundClip(1);
  assert.deepEqual([second.src, second.muted], [ADDRESS, true]);
  assert.deepEqual(await h.said(), []);
});

test("a clip says how it ended", async () => {
  const h = harness();
  let el = await h.hear(1);
  // A browser pauses at the end too, just before it says that this is the end.
  el.ended = true;
  el.simulatePause();
  el.simulateEnded();
  assert.deepEqual(await h.said(), ["ended 1"]);
  assert.ok(h.isGone(el));

  el = h.start(2);
  el.simulateError(4);
  assert.deepEqual(await h.said(), ["failed 2"]);

  el = await h.hear(3);
  el.simulatePause();
  assert.deepEqual(await h.said(), ["interrupted 3"], "the browser or a headset paused it");
  assert.ok(h.isGone(el));
});

test("a clip that stands still is over, and one that goes on is not", async () => {
  const h = harness();
  const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const el = h.start(1, 1500, 400);
  el.simulatePlaying();
  h.engine.soundClip(1);
  for (const at of [1, 2, 3, 4]) {
    await wait(150);
    el.simulateTimeUpdate(at);
  }
  assert.deepEqual(await h.said(), ["ready 1", "sounding 1"]);
  await wait(250);
  el.simulateTimeUpdate(4);
  await wait(250);
  assert.deepEqual(await h.said(), ["failed 1"]);
  assert.ok(h.isGone(el));
});

test("a refused play() is a clip that failed", async () => {
  const refuse = (el) =>
    el.src === ADDRESS ? Promise.reject(Object.assign(new Error("no"), { name: "NotAllowedError" })) : undefined;
  const h = harness({ music: false, playBehavior: refuse });
  h.start(1);
  assert.deepEqual(await h.said(), ["failed 1"]);

  const throwing = harness({ music: false, playBehavior: () => { throw new Error("no"); } });
  throwing.start(2);
  assert.deepEqual(await throwing.said(), ["failed 2"]);

  // Stopped before the browser gave an answer.
  let reject;
  const slow = harness({ music: false, playBehavior: () => new Promise((_, no) => { reject = no; }) });
  slow.start(3);
  slow.engine.stopClip(3);
  reject(Object.assign(new Error("stopped"), { name: "AbortError" }));
  assert.deepEqual(await slow.said(), []);
});

test("another output, another app and the media keys end a clip", async () => {
  const ways = {
    "an output comes or goes": (h) => h.navigator.mediaDevices.dispatchEvent("devicechange"),
    "a call comes in": (h) => {
      h.audioSession.state = "interrupted";
      h.audioSession.dispatchEvent("statechange");
    },
    "Pause on a headset": (h) => h.mediaSession.handlers.get("pause")(),
    "Next on the keyboard": (h) => h.mediaSession.handlers.get("nexttrack")(),
    "the music plays again": (h) => h.engine.play(true),
    "another account": (h) => h.engine.clear(),
  };
  for (const [name, act] of Object.entries(ways)) {
    const h = harness();
    const el = await h.hear(1);
    act(h);
    assert.deepEqual(await h.said(), ["interrupted 1"], name);
    assert.ok(h.isGone(el), name);
  }
});

test("the next song of the queue may begin while a clip loads", async () => {
  const h = harness();
  const el = h.start(1);
  h.engine.loadTrack({ ...SONG, trackId: "next" });
  assert.equal(el.src, ADDRESS);
  assert.deepEqual(await h.said(), []);
});

test("a page that is put away ends its clip and may go on with the music", async () => {
  for (const isIos of [false, true]) {
    let h = harness({ isIos });
    let el = await h.hear(1);
    h.document.visibilityState = "hidden";
    h.document.dispatchEvent("visibilitychange");
    assert.deepEqual(await h.said(), ["left 1"]);
    assert.ok(h.isGone(el));

    h = harness({ isIos, music: false });
    el = await h.hear(1);
    h.window.dispatchEvent("pagehide");
    assert.deepEqual(await h.said(), ["left 1"]);
    assert.ok(h.isGone(el));
  }
});

test("volume and mute of the player hold for a clip too", async () => {
  const h = harness({ music: false });
  h.engine.setGain({ volume: 0.5, muted: false, rgLinear: 0.2 });
  const el = await h.hear(1);
  assert.equal(el.volume, 0.125, "without the gain that belongs to a song");
  h.engine.setGain({ volume: 1, muted: true });
  assert.deepEqual([el.volume, el.muted], [1, true]);
  h.engine.setGain({ muted: false });
  assert.equal(el.muted, false);

  const quiet = h.start(2);
  h.engine.setGain({ volume: 1, muted: false });
  assert.equal(quiet.muted, true, "it may not sound yet");
});

test("an engine that ends lets go of its clip", async () => {
  const h = harness();
  const el = await h.hear(1);
  h.engine.destroy();
  assert.ok(h.isGone(el));
  assert.equal(h.navigator.mediaDevices.listenerCount("devicechange"), 0);
  h.engine.startClip(2, ADDRESS, 1500, 1500);
  assert.equal(h.createdAudioElements.at(-1), el);
  assert.ok(el instanceof FakeAudioElement);
});
