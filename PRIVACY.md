# Privacy Policy for Soulbeet

**Effective date:** December 30, 2026<br>
**Application:** Soulbeet (`soulbeet.insynia.fr`)  
**Developer contact:** contact@insynia.fr  
**Source code:** https://github.com/terry90/soulbeet

## Overview

For the iPhone app, see [Soulbeet for iPhone privacy policy](ios/PRIVACY.md).

Soulbeet is an open-source, self-hosted music client for Android and Android Auto. It connects to the Soulbeet and Navidrome servers that you host and configure yourself. You can also choose to play music on a Google Cast receiver.

The developer does **not** operate any central backend for the app, does **not** run analytics or advertising SDKs, and does **not** collect, store, sell, or share any personal data.

## Data Handled by the App

The app exchanges the following information with the servers you configure.

- **Server connection and authentication:** Your self-hosted server URL, username, and session tokens (obtained via password sign-in, QR device pairing, or native Browser SSO). On Android, session credentials are encrypted on-device using Android Keystore (AES-256-GCM) and stored locally. Android also keeps an encrypted renewal credential so it can reconnect after extended time offline. Only your Soulbeet server receives it. The server stores its digest and invalidates it when you sign out online or your password changes.
- **Music library metadata and offline cache:** Track, album, artist, and playlist metadata mirrored into a local on-device SQLite database, along with cached audio files, cover art, and compact top-15 similarity neighbor graphs (when connected to a `:full` server) for offline playback, offline Endless continuations, offline Track Sound Profile similarity, and Android Auto browsing.
- **Playback and library changes** include ratings, favorites, play history, queue preferences, mixes and connected devices. Your configured servers receive these changes. Navidrome can forward plays to listening services you link.
- **Voice search (Android Auto):** Voice queries handled by Android Auto are resolved locally against the on-device library index or sent to your configured self-hosted server.
- **Shared links (OS Share Sheet):** Links you explicitly share to Soulbeet from other apps (Spotify, YouTube Music, Deezer, or ListenBrainz) are sent only to your own Soulbeet server to match against your library or queue a download.

None of this data is transmitted to the developer or to third-party trackers.

## Sharing playback controls

[Sharing controls](docs/clients.md#share-controls-with-another-member) is off by default. If you allow a member of your server to control one of your players, they can see your username, the device name, the current song’s title and artist, playback status, position, duration and volume where supported. This includes paused songs and Discovery previews even when you exclude previews from listening history. The remote gives them no access to the audio files, queue, favorites or ratings. On Android, remote volume changes affect the device’s media volume and can unmute it.

Your server records the permission with both account identifiers and the device identifier and name. Signing out or closing the app leaves the permission in place. The server deletes the record when you choose **Remove access** in **Devices > Share controls** or when either account is deleted.

## Jump Back In

Your Soulbeet server keeps the latest position for up to 12 collections per account so your other players can resume them. Each record contains the collection and song identifiers, song and album names, artwork identifier, queue index, elapsed time, duration and time of the listen. Android and desktop cache positions locally and sync offline changes when connected. These bookmarks stay within your Soulbeet installation. Deleting the account removes its server bookmarks.

## Discovery preview history

**Include Discovery previews in listening history** starts off for every account. Turn it on in **Settings > Advanced > Listening history** to report [qualifying plays](docs/clients.md#discovery-previews-in-listening-history) to Navidrome. Soulbeet sends these plays through its server even when you stream directly. The server player may share them with linked services even if sharing is off on your device. Previews do not trigger live Now Playing reports to Navidrome. Your connected devices can still see playback through Soulbeet Connect.

The report includes the account, play and song identifiers, the Discovery identifier when available, the start time and a number that changes each time you switch preview history on or off. Desktop and Android can queue reports offline. The server rejects plays older than 30 days. To prevent repeat submissions, it stores the account and play identifiers, a digest of the request, the setting version, time and result. Periodic cleanup removes receipts older than 31 days.

Turning the setting off on the server invalidates queued reports. A report already being sent may finish. Turning it off or dropping the song cannot erase plays already sent. Navidrome and linked services control their own copies.

## Optional Android Permissions

- **Camera (`CAMERA`, optional):** Used strictly on-device when you open the QR scanner during onboarding (**Link a Device**) to scan a pairing QR code from your own Soulbeet server. QR decoding runs locally with FOSS CameraX and ZXing (no Google Play Services); camera frames are never recorded, stored, or uploaded.
- **Approximate Location (`ACCESS_COARSE_LOCATION`, optional):** Off by default. Used only if you explicitly opt in to live weather for weather-reactive Moment Mixes. Coordinates are rounded to `0.1` degrees (roughly neighborhood/city precision) before your server requests weather conditions.
- **Notifications** (`POST_NOTIFICATIONS`) cover playback, offline transfers and shared music. Shared music alerts start on for new installs. Android may ask for permission after sign-in. You can decline and still receive music. The app checks your own server directly for shares without using a third-party push relay.

## Local Audio Analysis (`:full` Server Image)

When you run the optional `:full` Soulbeet server image, local audio decoding (`ffmpeg`) and feature extraction (`discogs-effnet-bsdynamic-1` and its 11 MTG-UPF Essentia classification/regression heads via `onnxruntime`) execute 100% locally on your own server:

- **Zero external audio or feature uploads:** No audio files, decoded waveforms, or extracted audio features ever leave your server.
- **Authenticated client sync only:** Compact top-15 nearest-neighbor edges (`GET /api/client/sonic-neighbors`) are served exclusively to your own authenticated Soulbeet clients so Desktop, Android, and Android Auto can continue Endless playback and Track Sound Profile similarity offline.

## Third-Party Services

The Android app itself does not embed third-party analytics, crash-reporting services, or ad networks. Any external metadata, lyrics, weather, or download lookups are configured and performed by your own self-hosted server according to your server settings:

- **Search and album pages (MusicBrainz):** When you search for new music or open an album or an artist from Search, your server first looks in its own [music catalog](docs/configuration.md#music-catalog), if an administrator installed one. Only for what is missing there does it send your search words, or the identifier of the album or artist, to MusicBrainz. When you open an artist, your server also asks MusicBrainz for albums that are newer than the catalog, with the identifier of the artist. MusicBrainz sees your server's address, not your account. Your server keeps the answers for up to a day.
- **Music catalog downloads:** Once an administrator installs the catalog, your server looks for a new one each day at the address it is published at. Unless the administrator set another one, that is GitHub, which sees your server's address. Nothing about you or your music is sent.
- **MusicBrainz, ListenBrainz, and LRCLIB:** Used by your server for metadata enrichment, discovery, and lyrics. For Endless and Start Radio, your server may query ListenBrainz Labs `similar-recordings` (keyless metadata query using MusicBrainz recording IDs, cached locally for 30 days) and similar-artist/tag endpoints. When a song has no lyrics, your server can send LRCLIB its artist, title, album and length to find them. For lyrics you already have, **Look up word timing** in **Settings > My Library > Lyrics** is off by default. If you turn it on, the server can send LRCLIB the artist, title and length of each song timed by line while the lyrics panel is open. Your lyrics text stays on your server and players. The choice applies to all players on your account.
- **Album covers (Cover Art Archive):** For albums and songs in Search that are not in your library, the website, the desktop app and the Android app ask your server for the cover. Your server fetches a small copy from the Cover Art Archive, whose images the Internet Archive serves, and keeps up to 1 GB of them. The Archive receives the MusicBrainz release identifier and your server's address, not your account or what you typed. When your server is too old to do that, the Android app loads them from the Cover Art Archive itself. It asks for none with **Offline only** on, or on a metered network while the Data Saver of the phone is on.
- **Song previews (Apple):** On by default once an administrator has installed the music catalog. Without it, nothing is sent to Apple. An administrator can turn them off under **Settings > System**. For the songs outside your library that are on screen, your server then asks Apple which of them it sells in one country: the one the administrator chose, or the region your device is set to. It sends the barcode of the release, the artist and the title of the song or release, or the words you typed in Search. Apple sees your server's address, not your account. When you press Preview, your device plays the 30 seconds straight from Apple, so Apple sees your device's address. Your server keeps Apple's answers in memory for up to 10 minutes. It never writes them to disk or to its log.
- **Weather-reactive Moment Mixes (Open-Meteo and GeoJS):** To surface weather-matched mixes without storing fine location history, your server queries Open-Meteo (`api.open-meteo.com`, plus `geocoding-api.open-meteo.com` if you set a saved city) with coordinates rounded to `0.1` degrees (cached for 30 minutes). Only when neither opt-in coarse coordinates nor a saved city is provided does your server fall back to GeoJS (`get.geojs.io`) IP geolocation.
- **Public ListenBrainz feedback** is separate from preview history and starts off. If enabled under **Settings > Discovery**, favorites, ratings and drops can publish public likes or dislikes for matched recordings.
- **Playlist links:** When you import a playlist or open a shared link from Spotify, YouTube Music, Deezer or ListenBrainz, your server reads that link from the service it belongs to.
- **Recommendations from Deezer** are off by default. If enabled under **Settings > Discovery**, your server sends artist names to Deezer to find related artists and caches results locally for 30 days. Search and album pages never ask Deezer.

### Google Cast on Android (optional)

When you open Devices on a compatible phone, Soulbeet uses the Google Cast SDK and Google Play services to find receivers. When you select a receiver, it gets the song title, artist, album, duration, playback instructions and a link to your server for the current song. Other people with access to the receiver may see what’s playing. Google’s [privacy policy](https://policies.google.com/privacy) applies to its services.

The link lets anyone who has it request that song for up to 30 minutes while your session remains valid. The receiver streams directly from your server. It does not get your sign-in token or Navidrome password. The server keeps the link’s permission in memory. Signing out online revokes the session and prevents further requests with that link.

### Web / PWA Browser Push Notifications (opt-in)

Choose **Allow alerts** under **Settings > General** to authorize browser notifications. Your browser registers a push subscription with its vendor’s service, such as Google FCM, Mozilla Autopush, Apple Push or Microsoft WNS.

- **What Soulbeet stores:** Your server stores the push subscription endpoint URL, browser-generated encryption keys (`p256dh`, `auth`), and browser user-agent in `soulbeet.db`.
- **End-to-end payload encryption and VAPID signing:** Soulbeet encrypts every notification payload end-to-end (`aes128gcm`, RFC 8291) before sending it and signs delivery requests with a locally generated server VAPID keypair (using `VAPID_SUBJECT`, `PUBLIC_URL`, or `https://soulbeet.app` as the VAPID `sub` claim).
- **What the browser push vendor sees:** The vendor push service sees delivery metadata (the subscription endpoint, delivery timing, and VAPID subject) in order to wake your browser, but it cannot read notification titles, track names, or sender information.
- Turning off shared music alerts in that browser, signing out or resetting your password removes the stored push subscription from `soulbeet.db`.

## Data Retention and Deletion

- Signing out of Android removes credentials, private downloads and unsent changes. Music saved in shared folders remains on the device even if you uninstall the app. Other apps with access to that folder can play it.
- Server-side data is controlled entirely by the operator of the self-hosted Soulbeet and Navidrome server you connect to.

## Children's Privacy

Soulbeet does not knowingly collect personal information from anyone, including children.

## Changes to This Policy

If this privacy policy is updated, the latest version will always be published at this URL with an updated effective date.

## Contact

If you have questions about this privacy policy, email **contact@insynia.fr** or open an issue at https://github.com/terry90/soulbeet/issues.
