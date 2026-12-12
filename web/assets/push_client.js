// Soulbeet Web Push client bridge (`window.SoulbeetPush`).
// Exposes capability detection, VAPID PushManager subscription management,
// and Service Worker `OPEN_SHARED_BATCH` message coordination.

(function () {
  "use strict";

  function isIosDevice() {
    var ua = (navigator.userAgent || "").toLowerCase();
    var isClassicIos = /iphone|ipad|ipod/.test(ua);
    var isIpadOsDesktop =
      navigator.platform === "MacIntel" &&
      typeof navigator.maxTouchPoints === "number" &&
      navigator.maxTouchPoints > 1;
    return isClassicIos || isIpadOsDesktop;
  }

  function isStandalonePwa() {
    if (window.navigator && window.navigator.standalone === true) {
      return true;
    }
    if (typeof window.matchMedia === "function") {
      try {
        return window.matchMedia("(display-mode: standalone)").matches;
      } catch (_err) {
        return false;
      }
    }
    return false;
  }

  function hasPushApis() {
    return (
      typeof navigator !== "undefined" &&
      "serviceWorker" in navigator &&
      "PushManager" in window &&
      "Notification" in window
    );
  }

  function urlBase64ToUint8Array(base64String) {
    var clean = String(base64String || "").trim();
    var padding = "=".repeat((4 - (clean.length % 4)) % 4);
    var base64 = (clean + padding).replace(/-/g, "+").replace(/_/g, "/");
    var rawData = window.atob(base64);
    var outputArray = new Uint8Array(rawData.length);
    for (var i = 0; i < rawData.length; i++) {
      outputArray[i] = rawData.charCodeAt(i);
    }
    return outputArray;
  }

  function arrayBufferToBase64Url(buffer) {
    if (!buffer) {
      return "";
    }
    var bytes = new Uint8Array(buffer);
    var binary = "";
    for (var i = 0; i < bytes.byteLength; i++) {
      binary += String.fromCharCode(bytes[i]);
    }
    return window
      .btoa(binary)
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
  }

  function uint8ArraysEqual(a, b) {
    if (!a || !b || a.length !== b.length) {
      return false;
    }
    for (var i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) {
        return false;
      }
    }
    return true;
  }

  async function findExistingRegistration() {
    if (!("serviceWorker" in navigator)) {
      return null;
    }
    try {
      var reg = await navigator.serviceWorker.getRegistration("/");
      if (reg) {
        return reg;
      }
      return (await navigator.serviceWorker.getRegistration()) || null;
    } catch (_err) {
      return null;
    }
  }

  async function getStatus(expectedVapidKey) {
    var secureContext = Boolean(window.isSecureContext);
    if (!secureContext) {
      return {
        supported: false,
        secureContext: false,
        iosNeedsHomeScreen: false,
        permission: "default",
        subscribed: false,
        keyMismatch: false,
        endpoint: null,
      };
    }

    var iosNeedsHomeScreen = isIosDevice() && !isStandalonePwa();
    if (iosNeedsHomeScreen) {
      return {
        supported: false,
        secureContext: true,
        iosNeedsHomeScreen: true,
        permission: "default",
        subscribed: false,
        keyMismatch: false,
        endpoint: null,
      };
    }

    if (!hasPushApis()) {
      return {
        supported: false,
        secureContext: true,
        iosNeedsHomeScreen: false,
        permission: "unsupported",
        subscribed: false,
        keyMismatch: false,
        endpoint: null,
      };
    }

    var permission = Notification.permission || "default";
    var subscribed = false;
    var keyMismatch = false;
    var endpoint = null;

    var expected =
      typeof expectedVapidKey === "string"
        ? expectedVapidKey.trim().replace(/=+$/, "")
        : "";

    try {
      var reg = await findExistingRegistration();
      if (reg && reg.pushManager) {
        var sub = await reg.pushManager.getSubscription();
        if (sub && sub.endpoint) {
          var actual = arrayBufferToBase64Url(
            sub.options && sub.options.applicationServerKey
          );
          if (expected && actual && actual !== expected) {
            subscribed = false;
            keyMismatch = true;
            endpoint = null;
          } else {
            subscribed = true;
            endpoint = sub.endpoint;
          }
        }
      }
    } catch (_err) {
      subscribed = false;
      keyMismatch = false;
      endpoint = null;
    }

    return {
      supported: true,
      secureContext: true,
      iosNeedsHomeScreen: false,
      permission: permission,
      subscribed: subscribed,
      keyMismatch: keyMismatch,
      endpoint: endpoint,
    };
  }

  async function registerServiceWorker() {
    if (!window.isSecureContext || !("serviceWorker" in navigator)) {
      return false;
    }
    try {
      await navigator.serviceWorker.register("/sw.js", { scope: "/" });
      return true;
    } catch (_err) {
      return false;
    }
  }

  async function subscribe(vapidPublicKeyBase64Url) {
    if (!window.isSecureContext) {
      return { ok: false, error: "insecure_context" };
    }
    if (isIosDevice() && !isStandalonePwa()) {
      return { ok: false, error: "ios_install_required" };
    }
    if (!hasPushApis()) {
      return { ok: false, error: "unsupported" };
    }
    if (
      typeof vapidPublicKeyBase64Url !== "string" ||
      !vapidPublicKeyBase64Url.trim()
    ) {
      return { ok: false, error: "unsupported" };
    }

    var appServerKey;
    try {
      appServerKey = urlBase64ToUint8Array(vapidPublicKeyBase64Url);
    } catch (_decodeErr) {
      return { ok: false, error: "unsupported" };
    }

    if (Notification.permission === "denied") {
      return { ok: false, error: "denied" };
    }

    if (Notification.permission !== "granted") {
      var perm;
      try {
        perm = await Notification.requestPermission();
      } catch (_permErr) {
        return { ok: false, error: "aborted" };
      }
      if (perm === "denied") {
        return { ok: false, error: "denied" };
      }
      if (perm !== "granted") {
        return { ok: false, error: "aborted" };
      }
    }

    try {
      await navigator.serviceWorker.register("/sw.js", { scope: "/" });
      var reg = await navigator.serviceWorker.ready;
      if (!reg || !reg.pushManager) {
        return { ok: false, error: "unsupported" };
      }

      var existing = await reg.pushManager.getSubscription();
      if (existing) {
        var existingKey =
          existing.options && existing.options.applicationServerKey
            ? new Uint8Array(existing.options.applicationServerKey)
            : null;
        if (!uint8ArraysEqual(existingKey, appServerKey)) {
          await existing.unsubscribe().catch(function () {});
          existing = null;
        }
      }

      var sub =
        existing ||
        (await reg.pushManager.subscribe({
          userVisibleOnly: true,
          applicationServerKey: appServerKey,
        }));

      var p256dh = arrayBufferToBase64Url(sub.getKey("p256dh"));
      var auth = arrayBufferToBase64Url(sub.getKey("auth"));
      if (!sub.endpoint || !p256dh || !auth) {
        return { ok: false, error: "aborted" };
      }

      return {
        ok: true,
        endpoint: sub.endpoint,
        p256dh: p256dh,
        auth: auth,
        userAgent: navigator.userAgent || null,
      };
    } catch (err) {
      var name = err && err.name ? String(err.name) : "";
      if (name === "NotAllowedError") {
        return { ok: false, error: "denied" };
      }
      if (name === "NotSupportedError") {
        return { ok: false, error: "unsupported" };
      }
      return { ok: false, error: "aborted" };
    }
  }

  async function getCurrentEndpoint() {
    if (!("serviceWorker" in navigator)) {
      return null;
    }
    try {
      var reg = await findExistingRegistration();
      if (!reg || !reg.pushManager) {
        return null;
      }
      var sub = await reg.pushManager.getSubscription();
      return sub && sub.endpoint ? String(sub.endpoint) : null;
    } catch (_err) {
      return null;
    }
  }

  async function unsubscribe() {
    if (!("serviceWorker" in navigator)) {
      return { unsubscribed: false, endpoint: null };
    }
    try {
      var reg = await findExistingRegistration();
      if (!reg || !reg.pushManager) {
        return { unsubscribed: false, endpoint: null };
      }
      var sub = await reg.pushManager.getSubscription();
      if (!sub) {
        return { unsubscribed: false, endpoint: null };
      }
      var endpoint = sub.endpoint || null;
      var unsubscribed = await sub.unsubscribe().catch(function () {
        return false;
      });
      return { unsubscribed: Boolean(unsubscribed), endpoint: endpoint };
    } catch (_err) {
      return { unsubscribed: false, endpoint: null };
    }
  }

  function takePendingSharedBatch() {
    var pending = window.__soulbeetPendingSharedBatch || null;
    window.__soulbeetPendingSharedBatch = null;
    return pending;
  }

  function onSharedBatchMessage(callback) {
    if (!("serviceWorker" in navigator) || typeof callback !== "function") {
      return function () {};
    }

    var handler = function (event) {
      var data = event && event.data;
      if (!data || data.type !== "OPEN_SHARED_BATCH" || !data.batch_id) {
        return;
      }
      var msg = {
        batch_id: String(data.batch_id),
        notification_id: data.notification_id
          ? String(data.notification_id)
          : null,
        recipient_user_id: data.recipient_user_id
          ? String(data.recipient_user_id)
          : null,
      };
      // Clear pre-WASM buffer when live listener handles this message so it is not replayed twice.
      if (
        window.__soulbeetPendingSharedBatch &&
        window.__soulbeetPendingSharedBatch.batch_id === msg.batch_id
      ) {
        window.__soulbeetPendingSharedBatch = null;
      }
      callback(msg);
    };

    navigator.serviceWorker.addEventListener("message", handler);
    return function () {
      navigator.serviceWorker.removeEventListener("message", handler);
    };
  }

  window.SoulbeetPush = {
    getStatus: getStatus,
    getCurrentEndpoint: getCurrentEndpoint,
    registerServiceWorker: registerServiceWorker,
    subscribe: subscribe,
    unsubscribe: unsubscribe,
    takePendingSharedBatch: takePendingSharedBatch,
    onSharedBatchMessage: onSharedBatchMessage,
  };
})();
