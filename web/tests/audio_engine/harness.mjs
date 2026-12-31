import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const ENGINE_PATH = path.resolve(__dirname, "../../assets/audio_engine.js");
const ENGINE_SOURCE = fs.readFileSync(ENGINE_PATH, "utf8");

export class FakeEventTarget {
  constructor() {
    this._listeners = new Map();
  }

  addEventListener(type, fn, opts) {
    if (typeof fn !== "function") return;
    if (!this._listeners.has(type)) {
      this._listeners.set(type, []);
    }
    const list = this._listeners.get(type);
    if (!list.some((item) => item.fn === fn)) {
      list.push({ fn, once: Boolean(opts && opts.once) });
    }
  }

  removeEventListener(type, fn) {
    const list = this._listeners.get(type);
    if (!list) return;
    const idx = list.findIndex((item) => item.fn === fn);
    if (idx !== -1) list.splice(idx, 1);
  }

  dispatchEvent(eventOrType) {
    const type = typeof eventOrType === "string" ? eventOrType : eventOrType.type;
    const event =
      typeof eventOrType === "string" ? { type, target: this } : eventOrType;
    const list = this._listeners.get(type);
    if (!list || list.length === 0) return true;
    const snapshot = list.slice();
    for (const item of snapshot) {
      if (item.once) {
        this.removeEventListener(type, item.fn);
      }
      item.fn.call(this, event);
    }
    return true;
  }

  listenerCount(type) {
    if (type !== undefined) {
      const list = this._listeners.get(type);
      return list ? list.length : 0;
    }
    let total = 0;
    for (const list of this._listeners.values()) {
      total += list.length;
    }
    return total;
  }
}

export class FakeAudioElement extends FakeEventTarget {
  constructor(options = {}) {
    super();
    this.tagName = "AUDIO";
    this.id = "";
    this.style = { cssText: "" };
    this._attributes = new Map();
    this.preload = "";
    this.loop = false;
    this.muted = false;
    this.volume = 1.0;
    this.playbackRate = 1.0;
    this.currentTime = 0;
    this.duration = NaN;
    this.readyState = 0;
    this.paused = true;
    this.ended = false;
    this.seeking = false;
    this.error = null;
    this.parentNode = null;

    this.loadCalls = 0;
    this.pauseCalls = 0;
    this.playCalls = 0;
    this.fastSeekCalls = 0;
    this.srcHistory = [];
    this.actionLog = [];

    this._canPlayTypeFn =
      options.canPlayType ||
      ((mime) => {
        if (!mime || typeof mime !== "string") return "";
        const m = mime.toLowerCase();
        if (
          m.startsWith("audio/mpeg") ||
          m.startsWith("audio/mp4") ||
          m.startsWith("audio/aac") ||
          m.startsWith("audio/flac") ||
          m.startsWith("audio/x-flac") ||
          m.startsWith("audio/wav") ||
          m.startsWith("audio/x-wav") ||
          m.startsWith("audio/ogg") ||
          m.startsWith("audio/webm")
        ) {
          return "probably";
        }
        return "";
      });

    this.playBehavior = options.playBehavior || null;
  }

  get isConnected() {
    return this.parentNode !== null;
  }

  setAttribute(name, value) {
    this._attributes.set(name, String(value));
  }

  getAttribute(name) {
    return this._attributes.has(name) ? this._attributes.get(name) : null;
  }

  removeAttribute(name) {
    this._attributes.delete(name);
    if (name === "src") {
      this.actionLog.push("removeSrc");
    }
  }

  hasAttribute(name) {
    return this._attributes.has(name);
  }

  get src() {
    return this._attributes.get("src") || "";
  }

  set src(value) {
    const str = String(value);
    this._attributes.set("src", str);
    this.srcHistory.push(str);
    this.actionLog.push("src:" + str);
    this.readyState = 0;
    this.currentTime = 0;
    this.duration = NaN;
    this.ended = false;
    this.error = null;
    this.paused = true;
  }

  load() {
    this.loadCalls += 1;
    this.actionLog.push("load");
    if (!this.getAttribute("src")) {
      this.readyState = 0;
      this.currentTime = 0;
      this.duration = NaN;
      this.paused = true;
      this.ended = false;
      this.error = null;
    }
  }

  pause() {
    this.pauseCalls += 1;
    this.actionLog.push("pause");
    this.paused = true;
  }

  play() {
    this.playCalls += 1;
    this.actionLog.push("play");
    if (typeof this.playBehavior === "function") {
      return this.playBehavior(this);
    }
    this.paused = false;
    this.ended = false;
    return Promise.resolve();
  }

  fastSeek(secs) {
    this.fastSeekCalls += 1;
    this.currentTime = secs;
  }

  canPlayType(mime) {
    return this._canPlayTypeFn(mime);
  }

  simulateMetadata(duration, readyState = 1) {
    this.duration = duration;
    this.readyState = Math.max(this.readyState, readyState);
    this.dispatchEvent("loadedmetadata");
  }

  simulateCanPlay(readyState = 3) {
    this.readyState = Math.max(this.readyState, readyState);
    this.dispatchEvent("canplay");
  }

  simulatePlaying(readyState = 4) {
    this.paused = false;
    this.ended = false;
    this.readyState = Math.max(this.readyState, readyState);
    this.dispatchEvent("playing");
  }

  simulateTimeUpdate(currentTime) {
    this.currentTime = currentTime;
    this.dispatchEvent("timeupdate");
  }

  simulateWaiting() {
    this.dispatchEvent("waiting");
  }

  simulateStalled() {
    this.dispatchEvent("stalled");
  }

  simulatePause() {
    this.paused = true;
    this.dispatchEvent("pause");
  }

  simulateSeeking() {
    this.seeking = true;
    this.dispatchEvent("seeking");
  }

  simulateSeeked(currentTime) {
    if (Number.isFinite(currentTime)) {
      this.currentTime = currentTime;
    }
    this.seeking = false;
    this.dispatchEvent("seeked");
  }

  simulateEnded() {
    this.ended = true;
    this.paused = true;
    this.dispatchEvent("ended");
  }

  simulateError(code) {
    this.error = { code };
    this.dispatchEvent("error");
  }
}

export class FakeAudioParam {
  constructor(initial = 1.0) {
    this.value = initial;
    this.calls = [];
  }

  cancelScheduledValues(time) {
    this.calls.push({ method: "cancelScheduledValues", time });
  }

  setValueAtTime(value, time) {
    this.value = value;
    this.calls.push({ method: "setValueAtTime", value, time });
  }

  setTargetAtTime(value, time, timeConstant) {
    this.value = value;
    this.calls.push({ method: "setTargetAtTime", value, time, timeConstant });
  }
}

export class FakeGainNode {
  constructor() {
    this.gain = new FakeAudioParam(1.0);
    this.connectedTo = [];
  }

  connect(dest) {
    this.connectedTo.push(dest);
    return dest;
  }
}

export class FakeMediaElementSourceNode {
  constructor(mediaElement) {
    this.mediaElement = mediaElement;
    this.connectedTo = [];
  }

  connect(dest) {
    this.connectedTo.push(dest);
    return dest;
  }
}

export class FakeAudioContext extends FakeEventTarget {
  constructor(options = {}) {
    super();
    this.state = options.initialState || "running";
    this.currentTime = options.currentTime || 10.0;
    this.destination = { kind: "destination" };
    this.boundElements = new Set();
    this.createdSources = [];
    this.createdGains = [];
    this.sourceByElement = new Map();
    this.gainByElement = new Map();
    this.closed = false;
    this.resumeCalls = 0;
    this._failForElement = options.failForElement || null;
  }

  createMediaElementSource(el) {
    if (typeof this._failForElement === "function" && this._failForElement(el)) {
      const err = new Error("Simulated createMediaElementSource failure");
      err.name = "InvalidStateError";
      throw err;
    }
    if (this.boundElements.has(el)) {
      const err = new Error(
        "HTMLMediaElement already connected previously to a different MediaElementSourceNode."
      );
      err.name = "InvalidStateError";
      throw err;
    }
    this.boundElements.add(el);
    const src = new FakeMediaElementSourceNode(el);
    this.createdSources.push(src);
    this.sourceByElement.set(el, src);
    return src;
  }

  createGain() {
    const g = new FakeGainNode();
    this.createdGains.push(g);
    // Associate with the most recently created source if not yet mapped.
    const lastSrc = this.createdSources[this.createdSources.length - 1];
    if (lastSrc && !this.gainByElement.has(lastSrc.mediaElement)) {
      this.gainByElement.set(lastSrc.mediaElement, g);
    }
    return g;
  }

  resume() {
    this.resumeCalls += 1;
    this.state = "running";
    return Promise.resolve();
  }

  close() {
    this.closed = true;
    this.state = "closed";
    return Promise.resolve();
  }
}

export class FakeMediaSession {
  constructor() {
    this.metadata = null;
    this.playbackState = "none";
    this.handlers = new Map();
    this.actionHandlerCalls = [];
    this.positionStates = [];
  }

  setActionHandler(action, fn) {
    this.handlers.set(action, fn);
    this.actionHandlerCalls.push({ action, hasHandler: Boolean(fn) });
  }

  setPositionState(state) {
    this.positionStates.push(state === undefined ? null : { ...state });
  }
}

export class FakeBody {
  constructor() {
    this.children = [];
  }

  appendChild(el) {
    if (!this.children.includes(el)) {
      this.children.push(el);
    }
    el.parentNode = this;
    return el;
  }

  removeChild(el) {
    const idx = this.children.indexOf(el);
    if (idx !== -1) this.children.splice(idx, 1);
    el.parentNode = null;
    return el;
  }
}

export function createFakeFetch(customImpl) {
  const calls = [];
  const fetchFn = (url, options = {}) => {
    const record = {
      url,
      options: { ...options },
      signal: options.signal || null,
      aborted: Boolean(options.signal && options.signal.aborted),
      bodyCancelled: false,
    };
    if (options.signal && typeof options.signal.addEventListener === "function") {
      options.signal.addEventListener("abort", () => {
        record.aborted = true;
      });
    }
    calls.push(record);
    if (typeof customImpl === "function") {
      return customImpl(url, options, record);
    }
    return Promise.resolve({
      ok: true,
      status: 206,
      body: {
        cancel() {
          record.bodyCancelled = true;
          return Promise.resolve();
        },
      },
    });
  };
  fetchFn.calls = calls;
  return fetchFn;
}

export function createAudioEngineHarness(opts = {}) {
  let nowMs = typeof opts.initialNowMs === "number" ? opts.initialNowMs : 10000;
  const createdAudioElements = [];
  const createdAudioContexts = [];
  const mediaSession = new FakeMediaSession();
  const audioSession = Object.assign(new FakeEventTarget(), {
    type: "auto",
    state: "active",
  });

  const body = opts.deferBody ? null : new FakeBody();
  const document = Object.assign(new FakeEventTarget(), {
    body,
    documentElement: opts.deferBody ? null : body,
    visibilityState: opts.visibilityState || "visible",
    createElement(tag) {
      if (String(tag).toLowerCase() === "audio") {
        const el = new FakeAudioElement({
          canPlayType: opts.canPlayType,
          playBehavior: opts.playBehavior,
        });
        createdAudioElements.push(el);
        return el;
      }
      throw new Error(`Unexpected createElement(${tag})`);
    },
  });

  const navigator = {
    userAgent:
      opts.userAgent ||
      (opts.isIos
        ? "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15"
        : "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/125.0.0.0"),
    platform: opts.platform || (opts.isIos ? "iPhone" : "Linux x86_64"),
    maxTouchPoints: opts.maxTouchPoints ?? (opts.isIos ? 5 : 0),
    onLine: opts.onLine ?? true,
    connection: opts.connection || { saveData: false },
    mediaSession,
    audioSession,
    mediaDevices: new FakeEventTarget(),
  };

  class FakeMediaMetadata {
    constructor(init) {
      Object.assign(this, init);
    }
  }

  class TrackingAudioContext extends FakeAudioContext {
    constructor() {
      super({
        initialState: opts.audioContextInitialState || "running",
        failForElement: opts.failCreateSourceForElement || null,
      });
      createdAudioContexts.push(this);
    }
  }

  const fakeFetch = opts.fetch || createFakeFetch();

  const windowObj = Object.assign(new FakeEventTarget(), {
    location: { origin: opts.origin || "https://music.example.test" },
    AudioContext: opts.disableAudioContext ? undefined : TrackingAudioContext,
    webkitAudioContext: undefined,
    fetch: fakeFetch,
  });

  const FakeDate = class extends Date {
    static now() {
      return nowMs;
    }
  };

  const sandbox = {
    window: windowObj,
    self: windowObj,
    globalThis: null,
    document,
    navigator,
    MediaMetadata: FakeMediaMetadata,
    performance: {
      now: () => nowMs,
    },
    Date: FakeDate,
    URL,
    AbortController,
    fetch: fakeFetch,
    queueMicrotask,
    console,
    setTimeout,
    clearTimeout,
  };
  sandbox.globalThis = sandbox;

  const context = vm.createContext(sandbox);
  vm.runInContext(ENGINE_SOURCE, context, { filename: "audio_engine.js" });

  const events = [];
  let onEventHook = opts.onEvent || null;
  const engineOpts = {
    ...(opts.engineOptions || {}),
  };
  if (typeof opts.isIos === "boolean") {
    engineOpts.isIos = opts.isIos;
  }
  if (typeof opts.preloadLeadSecs === "number") {
    engineOpts.preloadLeadSecs = opts.preloadLeadSecs;
  }
  if (opts.injectFetchOption) {
    engineOpts.fetch = fakeFetch;
  }

  const engine = windowObj.__soulbeetAudio.create((rawJson) => {
    const parsed = JSON.parse(rawJson);
    events.push(parsed);
    if (typeof onEventHook === "function") {
      onEventHook(parsed, engine);
    }
  }, engineOpts);

  return {
    engine,
    window: windowObj,
    document,
    navigator,
    mediaSession,
    audioSession,
    createdAudioElements,
    createdAudioContexts,
    fetch: fakeFetch,
    events,
    setOnEventHook(fn) {
      onEventHook = fn;
    },
    clearEvents() {
      events.length = 0;
    },
    advanceTime(ms) {
      nowMs += ms;
      for (const ctx of createdAudioContexts) {
        ctx.currentTime += ms / 1000;
      }
    },
    getNowMs() {
      return nowMs;
    },
    async flushMicrotasks() {
      for (let i = 0; i < 6; i += 1) {
        await Promise.resolve();
      }
    },
  };
}
