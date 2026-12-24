import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const SW_PATH = path.resolve(__dirname, "../../assets/sw.js");
const PUSH_CLIENT_PATH = path.resolve(__dirname, "../../assets/push_client.js");
const SW_SOURCE = fs.readFileSync(SW_PATH, "utf8");
const PUSH_CLIENT_SOURCE = fs.readFileSync(PUSH_CLIENT_PATH, "utf8");

function encodeBase64Url(bytes) {
  return Buffer.from(bytes)
    .toString("base64")
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

function loadServiceWorker({
  origin = "https://music.example.test",
  controlledClients = [],
  allClients = [],
} = {}) {
  const listeners = new Map();
  const openedWindows = [];
  const shownNotifications = [];

  const selfObj = {
    location: { origin },
    skipWaiting() {},
    addEventListener(type, fn) {
      listeners.set(type, fn);
    },
    registration: {
      async showNotification(title, options) {
        shownNotifications.push({ title, options });
      },
    },
    clients: {
      claim() {
        return Promise.resolve();
      },
      async matchAll(opts = {}) {
        return opts.includeUncontrolled ? allClients : controlledClients;
      },
      async openWindow(url) {
        openedWindows.push(url);
        return { url };
      },
    },
  };

  const sandbox = {
    self: selfObj,
    URL,
    Set,
    Promise,
    encodeURIComponent,
  };
  vm.createContext(sandbox);
  vm.runInContext(SW_SOURCE, sandbox, { filename: "sw.js" });

  async function dispatch(type, event) {
    const handler = listeners.get(type);
    assert.ok(handler, `missing ${type} listener`);
    let pending = Promise.resolve();
    event.waitUntil = (p) => {
      pending = Promise.resolve(p);
    };
    handler(event);
    await pending;
  }

  return {
    sandbox,
    dispatch,
    openedWindows,
    shownNotifications,
  };
}

function makeClient({
  id,
  url,
  focused = false,
  visibilityState = "visible",
  navigateReject = false,
} = {}) {
  const posted = [];
  const navigated = [];
  let focusCount = 0;

  return {
    id,
    url,
    focused,
    visibilityState,
    posted,
    navigated,
    get focusCount() {
      return focusCount;
    },
    async focus() {
      focusCount += 1;
      return this;
    },
    postMessage(msg) {
      posted.push(msg);
    },
    async navigate(targetUrl) {
      navigated.push(targetUrl);
      if (navigateReject) {
        throw new Error("navigate failed");
      }
      return this;
    },
  };
}

function loadPushClient({
  isSecureContext = true,
  userAgent = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 Chrome/131.0.0.0",
  platform = "Linux x86_64",
  maxTouchPoints = 0,
  standalone = false,
  matchMediaStandalone = false,
  hasPushManager = true,
  permission = "default",
  requestPermissionImpl = null,
  registration = null,
  registerImpl = null,
} = {}) {
  const swListeners = new Map();
  let notificationPermission = permission;

  const NotificationCtor = {
    get permission() {
      return notificationPermission;
    },
    requestPermission() {
      if (requestPermissionImpl) {
        return requestPermissionImpl((next) => {
          notificationPermission = next;
        });
      }
      notificationPermission = "granted";
      return Promise.resolve("granted");
    },
  };

  const serviceWorker = {
    async getRegistration() {
      return registration;
    },
    async register(url, opts) {
      if (registerImpl) {
        return registerImpl(url, opts);
      }
      return registration;
    },
    get ready() {
      return Promise.resolve(registration);
    },
    addEventListener(type, fn) {
      if (!swListeners.has(type)) swListeners.set(type, new Set());
      swListeners.get(type).add(fn);
    },
    removeEventListener(type, fn) {
      swListeners.get(type)?.delete(fn);
    },
  };

  const navigatorObj = {
    userAgent,
    platform,
    maxTouchPoints,
    standalone,
    serviceWorker,
  };

  const windowObj = {
    isSecureContext,
    navigator: navigatorObj,
    Notification: NotificationCtor,
    matchMedia(query) {
      return {
        matches:
          query === "(display-mode: standalone)" ? matchMediaStandalone : false,
      };
    },
    atob(str) {
      return Buffer.from(str, "base64").toString("binary");
    },
    btoa(bin) {
      return Buffer.from(bin, "binary").toString("base64");
    },
  };

  if (hasPushManager) {
    windowObj.PushManager = function PushManager() {};
  }

  const sandbox = {
    window: windowObj,
    navigator: navigatorObj,
    Notification: NotificationCtor,
    Uint8Array,
    Promise,
  };

  vm.createContext(sandbox);
  vm.runInContext(PUSH_CLIENT_SOURCE, sandbox, { filename: "push_client.js" });

  return {
    api: windowObj.SoulbeetPush,
    windowObj,
    setPermission(p) {
      notificationPermission = p;
    },
  };
}

// ============================================================================
// Service Worker (`sw.js`) tests
// ============================================================================

test("sw.js buildSafeTargetUrl keeps safe relative paths and rejects unsafe URLs", () => {
  const { sandbox } = loadServiceWorker();
  const build = sandbox.buildSafeTargetUrl;

  assert.equal(
    build({ url: "/shared/batch-1?notif=n-1" }),
    "/shared/batch-1?notif=n-1"
  );
  assert.equal(
    build({
      url: "https://evil.example/phish",
      batch_id: "b/1",
      notification_id: "n 2",
    }),
    "/shared/b%2F1?notif=n%202"
  );
  assert.equal(
    build({
      url: "//evil.example/phish",
      batch_id: "batch-9",
    }),
    "/shared/batch-9"
  );
  assert.equal(build({ url: "javascript:alert(1)" }), "/");
  assert.equal(build({}), "/");
});

test("sw.js notificationclick skips /oauth and /api paths and opens a new window", async () => {
  const oauthClient = makeClient({
    id: "c-oauth",
    url: "https://music.example.test/oauth/authorize?client_id=foo",
    focused: true,
  });
  const apiClient = makeClient({
    id: "c-api",
    url: "https://music.example.test/api/downloads/updates",
    focused: false,
  });
  const foreignClient = makeClient({
    id: "c-foreign",
    url: "https://other.example.test/library",
    focused: true,
  });

  const { dispatch, openedWindows } = loadServiceWorker({
    controlledClients: [oauthClient, apiClient],
    allClients: [oauthClient, apiClient, foreignClient],
  });

  let closed = false;
  await dispatch("notificationclick", {
    notification: {
      close() {
        closed = true;
      },
      data: {
        batch_id: "batch-42",
        notification_id: "notif-7",
        recipient_user_id: "u-2",
        url: "/shared/batch-42?notif=notif-7",
      },
    },
  });

  assert.equal(closed, true);
  assert.equal(oauthClient.posted.length, 0);
  assert.equal(apiClient.posted.length, 0);
  assert.deepEqual(openedWindows, [
    "https://music.example.test/shared/batch-42?notif=notif-7",
  ]);
});

test("sw.js notificationclick prefers controlled SPA client over focused uncontrolled client", async () => {
  const uncontrolledFocused = makeClient({
    id: "c-unctrl",
    url: "https://music.example.test/library",
    focused: true,
    visibilityState: "visible",
  });
  const controlledHidden = makeClient({
    id: "c-ctrl",
    url: "https://music.example.test/home",
    focused: false,
    visibilityState: "hidden",
  });
  const loginTab = makeClient({
    id: "c-login",
    url: "https://music.example.test/login",
    focused: true,
  });

  const { dispatch, openedWindows } = loadServiceWorker({
    controlledClients: [controlledHidden],
    allClients: [uncontrolledFocused, controlledHidden, loginTab],
  });

  await dispatch("notificationclick", {
    notification: {
      close() {},
      data: {
        batch_id: "batch-55",
        notification_id: "notif-9",
        recipient_user_id: "u-5",
      },
    },
  });

  assert.equal(controlledHidden.focusCount, 1);
  assert.deepEqual(structuredClone(controlledHidden.posted), [
    {
      type: "OPEN_SHARED_BATCH",
      batch_id: "batch-55",
      notification_id: "notif-9",
      recipient_user_id: "u-5",
    },
  ]);
  assert.equal(uncontrolledFocused.posted.length, 0);
  assert.equal(loginTab.navigated.length, 0);
  assert.equal(openedWindows.length, 0);
});

test("sw.js notificationclick navigates login client and falls back to openWindow on navigate error", async () => {
  const loginClient = makeClient({
    id: "c-login",
    url: "https://music.example.test/login?next=%2F",
    focused: true,
    navigateReject: true,
  });

  const { dispatch, openedWindows } = loadServiceWorker({
    controlledClients: [],
    allClients: [loginClient],
  });

  await dispatch("notificationclick", {
    notification: {
      close() {},
      data: {
        batch_id: "batch-77",
        notification_id: "notif-12",
      },
    },
  });

  assert.deepEqual(loginClient.navigated, [
    "https://music.example.test/shared/batch-77?notif=notif-12",
  ]);
  assert.deepEqual(openedWindows, [
    "https://music.example.test/shared/batch-77?notif=notif-12",
  ]);
});

test("sw.js push sanitizes unsafe URL in notification payload", async () => {
  const { dispatch, shownNotifications } = loadServiceWorker();
  await dispatch("push", {
    data: {
      json() {
        return {
          notification_id: "n-1",
          batch_id: "b-1",
          title: "Alice shared a track",
          body: "Boards of Canada",
          url: "https://evil.example/hijack",
        };
      },
    },
  });

  assert.equal(shownNotifications.length, 1);
  assert.equal(
    shownNotifications[0].options.data.url,
    "/shared/b-1?notif=n-1"
  );
  assert.equal(shownNotifications[0].options.tag, "share-b-1");
});

// ============================================================================
// Push client (`push_client.js`) tests
// ============================================================================

test("push_client.js detects VAPID key mismatch and matching subscriptions", async () => {
  const keyA = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
  const keyB = new Uint8Array([9, 10, 11, 12, 13, 14, 15, 16]);
  const keyAB64 = encodeBase64Url(keyA);
  const keyBB64 = encodeBase64Url(keyB);

  const registration = {
    pushManager: {
      async getSubscription() {
        return {
          endpoint: "https://push.example/sub-1",
          options: { applicationServerKey: keyA.buffer },
        };
      },
    },
  };

  const { api } = loadPushClient({
    permission: "granted",
    registration,
  });

  const mismatch = await api.getStatus(keyBB64);
  assert.equal(mismatch.supported, true);
  assert.equal(mismatch.subscribed, false);
  assert.equal(mismatch.keyMismatch, true);
  assert.equal(mismatch.endpoint, null);

  const matched = await api.getStatus(keyAB64);
  assert.equal(matched.supported, true);
  assert.equal(matched.subscribed, true);
  assert.equal(matched.keyMismatch, false);
  assert.equal(matched.endpoint, "https://push.example/sub-1");

  assert.equal(await api.getCurrentEndpoint(), "https://push.example/sub-1");
});

test("push_client.js detects iOS non-standalone vs standalone PWA and iPadOS desktop UA", async () => {
  const iosBrowser = loadPushClient({
    userAgent:
      "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1",
    platform: "iPhone",
    standalone: false,
    matchMediaStandalone: false,
  });
  const stBrowser = await iosBrowser.api.getStatus();
  assert.equal(stBrowser.iosNeedsHomeScreen, true);
  assert.equal(stBrowser.supported, false);

  const iosPwa = loadPushClient({
    userAgent:
      "Mozilla/5.0 (iPhone; CPU iPhone OS 17_4 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148 Safari/604.1",
    platform: "iPhone",
    standalone: true,
  });
  const stPwa = await iosPwa.api.getStatus();
  assert.equal(stPwa.iosNeedsHomeScreen, false);
  assert.equal(stPwa.supported, true);

  const ipadDesktopUa = loadPushClient({
    userAgent:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 Safari/605.1.15",
    platform: "MacIntel",
    maxTouchPoints: 5,
    standalone: false,
    matchMediaStandalone: false,
  });
  const stIpad = await ipadDesktopUa.api.getStatus();
  assert.equal(stIpad.iosNeedsHomeScreen, true);
  assert.equal(stIpad.supported, false);
});

test("push_client.js subscribe invokes Notification.requestPermission synchronously and handles errors safely", async () => {
  const insecure = loadPushClient({ isSecureContext: false });
  assert.deepEqual(structuredClone(await insecure.api.subscribe("AQID")), {
    ok: false,
    error: "insecure_context",
  });

  const noPush = loadPushClient({ hasPushManager: false });
  assert.deepEqual(structuredClone(await noPush.api.subscribe("AQID")), {
    ok: false,
    error: "unsupported",
  });

  const denied = loadPushClient({ permission: "denied" });
  assert.deepEqual(structuredClone(await denied.api.subscribe("AQID")), {
    ok: false,
    error: "denied",
  });

  // Verify requestPermission runs synchronously in the same turn as subscribe(key)
  let requestedSync = false;
  let unsubscribedOld = false;
  const oldKey = new Uint8Array([1, 1, 1, 1]);
  const newKey = new Uint8Array([2, 2, 2, 2]);
  const p256dh = new Uint8Array([10, 20, 30, 40]);
  const auth = new Uint8Array([50, 60, 70, 80]);

  const registration = {
    pushManager: {
      async getSubscription() {
        return {
          endpoint: "https://push.example/old",
          options: { applicationServerKey: oldKey.buffer },
          async unsubscribe() {
            unsubscribedOld = true;
            return true;
          },
        };
      },
      async subscribe({ applicationServerKey }) {
        assert.deepEqual(Array.from(applicationServerKey), [2, 2, 2, 2]);
        return {
          endpoint: "https://push.example/new",
          getKey(name) {
            if (name === "p256dh") return p256dh.buffer;
            if (name === "auth") return auth.buffer;
            return null;
          },
        };
      },
    },
  };

  const { api } = loadPushClient({
    permission: "default",
    registration,
    requestPermissionImpl(setPerm) {
      requestedSync = true;
      setPerm("granted");
      return Promise.resolve("granted");
    },
  });

  const promise = api.subscribe(encodeBase64Url(newKey));
  assert.equal(
    requestedSync,
    true,
    "Notification.requestPermission must be invoked synchronously before yielding"
  );

  const res = await promise;
  assert.equal(unsubscribedOld, true);
  assert.equal(res.ok, true);
  assert.equal(res.endpoint, "https://push.example/new");
  assert.equal(res.p256dh, encodeBase64Url(p256dh));
  assert.equal(res.auth, encodeBase64Url(auth));
});

test("checking alerts never prompts, subscribes or treats a failed lookup as off", async () => {
  let prompts = 0;
  let subscriptions = 0;
  const { api } = loadPushClient({
    requestPermissionImpl() {
      prompts++;
    },
    registration: {
      pushManager: {
        async getSubscription() {
          throw new Error("unavailable");
        },
        async subscribe() {
          subscriptions++;
        },
      },
    },
  });
  const result = await api.getStatus("AQID");
  assert.equal(result.lookupFailed, true);
  assert.equal(prompts, 0);
  assert.equal(subscriptions, 0);
});

test("reusing a subscription does not register a duplicate or revoke a newer one", async () => {
  let subscriptions = 0;
  let removals = 0;
  const key = new Uint8Array([1, 2, 3]);
  const { api } = loadPushClient({
    permission: "granted",
    registration: {
      pushManager: {
        async getSubscription() {
          return {
            endpoint: "https://push.example/current",
            options: { applicationServerKey: key.buffer },
            getKey() {
              return key.buffer;
            },
            async unsubscribe() {
              removals++;
              return true;
            },
          };
        },
        async subscribe() {
          subscriptions++;
        },
      },
    },
  });
  assert.equal((await api.subscribe("AQID")).ok, true);
  assert.equal(subscriptions, 0);
  assert.equal((await api.unsubscribe("https://push.example/stale")).unsubscribed, false);
  assert.equal(removals, 0);
  assert.equal((await api.unsubscribe("https://push.example/current")).unsubscribed, true);
  assert.equal(removals, 1);
});

// A browser that keeps its subscription, signed up with `key` unless that is null.
function browserWithAlerts({ key = "AQID", permission = "granted" } = {}) {
  const calls = { prompts: 0, subscribed: 0, removed: 0 };
  let current = null;
  const signUp = (applicationServerKey) => {
    current = {
      endpoint: `https://push.example/${calls.subscribed}`,
      options: { applicationServerKey },
      getKey: () => new Uint8Array([7, 8, 9]).buffer,
      async unsubscribe() {
        calls.removed++;
        current = null;
        return true;
      },
    };
    return current;
  };
  if (key) signUp(new Uint8Array(Buffer.from(key, "base64")).buffer);
  const client = loadPushClient({
    permission,
    requestPermissionImpl(set) {
      calls.prompts++;
      set("granted");
      return Promise.resolve("granted");
    },
    registration: {
      pushManager: {
        getSubscription: async () => current,
        async subscribe({ applicationServerKey }) {
          calls.subscribed++;
          return signUp(applicationServerKey);
        },
      },
    },
  });
  return { ...client, calls, endBySettings: () => (current = null) };
}

test("alerts that were turned off stay off, and turning them on again needs no prompt", async () => {
  const { api, calls } = browserWithAlerts();
  const { endpoint, subscribed } = await api.getStatus("AQID");
  assert.equal(subscribed, true);
  assert.equal((await api.unsubscribe(endpoint)).unsubscribed, true);

  for (let look = 0; look < 2; look++) {
    const status = await api.getStatus("AQID");
    assert.equal(status.subscribed, false);
    assert.equal(status.keyMismatch, false);
    assert.equal(status.permission, "granted");
  }
  assert.equal(calls.subscribed, 0);
  assert.equal((await api.subscribe("AQID")).ok, true);
  assert.equal(calls.prompts, 0);
});

test("a changed key is replaced only when the listener turns alerts on again", async () => {
  const { api, calls } = browserWithAlerts();
  const changed = await api.getStatus("BAUG");
  assert.equal(changed.keyMismatch, true);
  assert.equal(changed.subscribed, false);
  assert.deepEqual(calls, { prompts: 0, subscribed: 0, removed: 0 });

  assert.equal((await api.subscribe("BAUG")).ok, true);
  assert.deepEqual(calls, { prompts: 0, subscribed: 1, removed: 1 });
  const now = await api.getStatus("BAUG");
  assert.equal(now.keyMismatch, false);
  assert.equal(now.subscribed, true);
});

test("a blocked browser is never asked, and alerts work again once the listener allows them", async () => {
  const { api, calls, setPermission, endBySettings } = browserWithAlerts({ permission: "denied" });
  endBySettings();
  assert.equal((await api.getStatus("AQID")).permission, "denied");
  const refused = await api.subscribe("AQID");
  assert.equal(refused.ok, false);
  assert.equal(refused.error, "denied");
  assert.deepEqual(calls, { prompts: 0, subscribed: 0, removed: 0 });

  setPermission("granted");
  const back = await api.getStatus("AQID");
  assert.equal(back.permission, "granted");
  assert.equal(back.subscribed, false);
  assert.equal(calls.subscribed, 0);
  assert.equal((await api.subscribe("AQID")).ok, true);
  assert.equal((await api.getStatus("AQID")).subscribed, true);
});
