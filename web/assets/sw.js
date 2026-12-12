// Soulbeet Web Push Service Worker.
// Intentionally has NO `fetch` handler so audio streams, WASM assets, and
// reload checks are never intercepted or cached by the service worker.

self.addEventListener("install", function () {
  self.skipWaiting();
});

self.addEventListener("activate", function (event) {
  event.waitUntil(self.clients.claim());
});

function buildSafeTargetUrl(data) {
  var rawUrl = data && typeof data.url === "string" ? data.url.trim() : "";
  if (rawUrl.startsWith("/") && !rawUrl.startsWith("//")) {
    return rawUrl;
  }
  var batchId = data && data.batch_id ? String(data.batch_id).trim() : "";
  var notificationId =
    data && data.notification_id ? String(data.notification_id).trim() : "";
  if (batchId) {
    var base = "/shared/" + encodeURIComponent(batchId);
    if (notificationId) {
      return base + "?notif=" + encodeURIComponent(notificationId);
    }
    return base;
  }
  return "/";
}

self.addEventListener("push", function (event) {
  var payload = {};
  if (event.data) {
    try {
      payload = event.data.json() || {};
    } catch (_err) {
      try {
        var text = event.data.text();
        if (text) {
          payload = { body: text };
        }
      } catch (_textErr) {
        payload = {};
      }
    }
  }

  var notificationId = payload.notification_id
    ? String(payload.notification_id)
    : null;
  var kind = payload.kind ? String(payload.kind) : "share_received";
  var batchId = payload.batch_id ? String(payload.batch_id) : null;
  var recipientUserId = payload.recipient_user_id
    ? String(payload.recipient_user_id)
    : null;
  var title =
    typeof payload.title === "string" && payload.title.trim()
      ? payload.title.trim()
      : "Soulbeet";
  var body =
    typeof payload.body === "string" && payload.body.trim()
      ? payload.body.trim()
      : "";
  var url = buildSafeTargetUrl({
    url: payload.url,
    batch_id: batchId,
    notification_id: notificationId,
  });

  var tag = batchId
    ? "share-" + batchId
    : notificationId
      ? "notif-" + notificationId
      : "soulbeet-notification";

  var options = {
    body: body,
    tag: tag,
    renotify: false,
    icon: "/icon-192.png",
    badge: "/icon-192.png",
    data: {
      notification_id: notificationId,
      kind: kind,
      url: url,
      batch_id: batchId,
      recipient_user_id: recipientUserId,
    },
  };

  event.waitUntil(self.registration.showNotification(title, options));
});

self.addEventListener("notificationclick", function (event) {
  event.notification.close();

  var data = (event.notification && event.notification.data) || {};
  var targetPath = buildSafeTargetUrl(data);
  var targetFullUrl = new URL(targetPath, self.location.origin).href;
  var batchId = data.batch_id ? String(data.batch_id) : null;
  var notificationId = data.notification_id ? String(data.notification_id) : null;
  var recipientUserId = data.recipient_user_id
    ? String(data.recipient_user_id)
    : null;

  event.waitUntil(
    self.clients
      .matchAll({ type: "window", includeUncontrolled: true })
      .then(function (clientList) {
        var nonLoginClients = [];
        var loginClients = [];

        for (var i = 0; i < clientList.length; i++) {
          var client = clientList[i];
          try {
            var parsed = new URL(client.url);
            if (parsed.origin !== self.location.origin) {
              continue;
            }
            if (parsed.pathname.startsWith("/login")) {
              loginClients.push(client);
            } else {
              nonLoginClients.push(client);
            }
          } catch (_urlErr) {
            // Ignore clients with unparseable URLs.
          }
        }

        nonLoginClients.sort(function (a, b) {
          var aScore =
            (a.focused ? 2 : 0) + (a.visibilityState === "visible" ? 1 : 0);
          var bScore =
            (b.focused ? 2 : 0) + (b.visibilityState === "visible" ? 1 : 0);
          return bScore - aScore;
        });

        if (nonLoginClients.length > 0) {
          var chosen = nonLoginClients[0];
          var focusPromise =
            typeof chosen.focus === "function"
              ? chosen.focus().catch(function () {})
              : Promise.resolve();

          return focusPromise.then(function () {
            if (batchId) {
              // Post message without navigating so active audio playback is never interrupted.
              chosen.postMessage({
                type: "OPEN_SHARED_BATCH",
                batch_id: batchId,
                notification_id: notificationId,
                recipient_user_id: recipientUserId,
              });
              return;
            }
            if (targetPath !== "/" && typeof chosen.navigate === "function") {
              return chosen.navigate(targetFullUrl).catch(function () {});
            }
          });
        }

        if (loginClients.length > 0) {
          var loginClient = loginClients[0];
          var loginFocus =
            typeof loginClient.focus === "function"
              ? loginClient.focus().catch(function () {})
              : Promise.resolve();

          return loginFocus.then(function () {
            if (typeof loginClient.navigate === "function") {
              return loginClient
                .navigate(targetFullUrl)
                .catch(function () {
                  return self.clients.openWindow(targetFullUrl);
                });
            }
            return self.clients.openWindow(targetFullUrl);
          });
        }

        return self.clients.openWindow(targetFullUrl);
      })
  );
});
