# Privacy Policy for Soulbeet

**Effective date:** December 12, 2026  
**Application:** Soulbeet (`soulbeet.insynia.fr`)  
**Developer contact:** contact@insynia.fr  
**Source code:** https://github.com/terry90/soulbeet

## Overview

Soulbeet is an open-source, self-hosted music client for Android and Android Auto. It connects exclusively to the Soulbeet and Navidrome servers that you host and configure yourself.

The developer does **not** operate any central backend for the app, does **not** run analytics or advertising SDKs, and does **not** collect, store, sell, or share any personal data.

## Data Handled by the App

To function as a client for your own server, the app handles the following information strictly between your device and the server URL you enter:

- **Server connection and authentication:** Your self-hosted server URL, username, and session tokens (obtained via password sign-in, QR device pairing, or native Browser SSO). On Android, session credentials are encrypted on-device using Android Keystore (AES-256-GCM) and stored locally.
- **Music library metadata and offline cache:** Track, album, artist, and playlist metadata mirrored into a local on-device SQLite database, along with cached audio files, cover art, and compact top-15 similarity neighbor graphs (when connected to a `:full` server) for offline playback, offline Endless continuations, offline Track Sound Profile similarity, and Android Auto browsing.
- **Playback state and curation actions:** Ratings, favorites, play history, Endless preferences, Living Mixes, and Soulbeet Connect device presence are synced only with your configured self-hosted Soulbeet and Navidrome servers.
- **Voice search (Android Auto):** Voice queries handled by Android Auto are resolved locally against the on-device library index or sent to your configured self-hosted server.
- **Shared links (OS Share Sheet):** Links you explicitly share to Soulbeet from other apps (Spotify, YouTube Music, Deezer, or ListenBrainz) are sent only to your own Soulbeet server to match against your library or queue a download.

None of this data is transmitted to the developer or to third-party trackers.

## Optional Android Permissions

Soulbeet requests optional permissions only when you choose to use the corresponding feature:

- **Camera (`CAMERA`, optional):** Used strictly on-device when you open the QR scanner during onboarding (**Link a Device**) to scan a pairing QR code from your own Soulbeet server. QR decoding runs locally with FOSS CameraX and ZXing (no Google Play Services); camera frames are never recorded, stored, or uploaded.
- **Approximate Location (`ACCESS_COARSE_LOCATION`, optional):** Off by default. Used only if you explicitly opt in to live weather for weather-reactive Moment Mixes. Coordinates are rounded to `0.1` degrees (roughly neighborhood/city precision) before your server requests weather conditions.
- **Notifications (`POST_NOTIFICATIONS`, optional):** Used locally on-device for playback controls (lockscreen and Quick Settings media notifications), offline sync/transfer status, and household share notifications. Share notifications on Android are fetched directly from your own self-hosted Soulbeet server via a live WebSocket connection and periodic 15-minute Android WorkManager polling. Android does **not** use Google Firebase Cloud Messaging (FCM) or any third-party push relay.

## Local Audio Analysis (`:full` Server Image)

When you run the optional `:full` Soulbeet server image, local audio decoding (`ffmpeg`) and feature extraction (`discogs-effnet-bsdynamic-1` and its 11 MTG-UPF Essentia classification/regression heads via `onnxruntime`) execute 100% locally on your own server:

- **Zero external audio or feature uploads:** No audio files, decoded waveforms, or extracted audio features ever leave your server.
- **Authenticated client sync only:** Compact top-15 nearest-neighbor edges (`GET /api/client/sonic-neighbors`) are served exclusively to your own authenticated Soulbeet clients so Desktop, Android, and Android Auto can continue Endless playback and Track Sound Profile similarity offline.

## Third-Party Services

The Android app itself does not embed third-party analytics, crash-reporting services, or ad networks. Any external metadata, lyrics, weather, or download lookups are configured and performed by your own self-hosted server according to your server settings:

- **MusicBrainz, ListenBrainz, and LRCLIB:** Used by your server for metadata enrichment, discovery, and lyrics. For Endless and Start Radio, your server may query ListenBrainz Labs `similar-recordings` (keyless metadata query using MusicBrainz recording IDs, cached locally for 30 days) and similar-artist/tag endpoints.
- **Weather-reactive Moment Mixes (Open-Meteo and GeoJS):** To surface weather-matched mixes without storing fine location history, your server queries Open-Meteo (`api.open-meteo.com`, plus `geocoding-api.open-meteo.com` if you set a saved city) with coordinates rounded to `0.1` degrees (cached for 30 minutes). Only when neither opt-in coarse coordinates nor a saved city is provided does your server fall back to GeoJS (`get.geojs.io`) IP geolocation.
- **Optional Deezer recommendations:** Only when you explicitly opt in (`deezer_recommendations` in **Settings > Discovery & Taste**), your server queries Deezer's `/artist/{id}/related` endpoint with artist names (cached locally for 30 days). This option is off by default.

### Web / PWA Browser Push Notifications (opt-in)

When you explicitly enable **Browser Notifications** in the Web UI or installed PWA (**Settings > General & Playback**), your browser registers a push subscription with its vendor push service (Google FCM, Mozilla Autopush, Apple Push / APNs, or Microsoft WNS, depending on your browser and platform):

- **What Soulbeet stores:** Your server stores the push subscription endpoint URL, browser-generated encryption keys (`p256dh`, `auth`), and browser user-agent in `soulbeet.db`.
- **End-to-end payload encryption and VAPID signing:** Soulbeet encrypts every notification payload end-to-end (`aes128gcm`, RFC 8291) before sending it and signs delivery requests with a locally generated server VAPID keypair (using `VAPID_SUBJECT`, `PUBLIC_URL`, or `https://soulbeet.app` as the VAPID `sub` claim).
- **What the browser push vendor sees:** The vendor push service sees delivery metadata (the subscription endpoint, delivery timing, and VAPID subject) in order to wake your browser, but it cannot read notification titles, track names, or sender information.
- **Revocation:** Disabling Browser Notifications, signing out, or resetting your password deletes the stored push subscription from `soulbeet.db`.

## Data Retention and Deletion

Because all data lives either locally on your device or on your own self-hosted server:

- Signing out of the app or clearing app storage removes locally cached credentials, library data, and offline audio from your device.
- Uninstalling the app deletes all local app data from your device.
- Server-side data is controlled entirely by the operator of the self-hosted Soulbeet and Navidrome server you connect to.

## Children's Privacy

Soulbeet does not knowingly collect personal information from anyone, including children.

## Changes to This Policy

If this privacy policy is updated, the latest version will always be published at this URL with an updated effective date.

## Contact

If you have questions about this privacy policy, email **contact@insynia.fr** or open an issue at https://github.com/terry90/soulbeet/issues.
