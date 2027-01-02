# Soulbeet for iPhone privacy policy

INSYNIA publishes Soulbeet for iPhone. The app connects to a server you choose. INSYNIA does not run a central listening service or include advertising or analytics SDKs in the app.

## Signing in

Your server receives your sign-in request. If you choose browser sign-in, your server's identity provider handles authentication. If you scan a pairing code, the app uses the camera to read it on your iPhone and sends the pairing token to the server. It does not upload the camera images.

The app stores your server address, account details and session token in the iOS Keychain. Use HTTPS when possible. With HTTP, people on the network may be able to read sign-in details, requests and music streams.

## Your library and playback

The app keeps library information, a playback queue, artwork, offline audio, selected lyrics and pending changes on the phone. It checks available storage to show free space and pause downloads when space runs low.

Your server receives searches, music requests, playback reports, ratings, favorites and playlist edits. The app can send pending changes when you reconnect. Soulbeet Connect shares a device identifier, the device name and playback state with your server so you can control playback from other devices on your account.

[Sharing controls with another member](../docs/clients.md#share-controls-with-another-member) is off by default. If you allow a member of your server to control a player, they can see your username, the device name, the current song’s title and artist, playback status, position, duration and volume where supported. This includes paused songs and Discovery previews even when you exclude previews from listening history. The remote gives them no access to the audio files, queue, favorites or ratings. Members cannot change your iPhone’s volume.

Your server records the permission with both account identifiers and the device identifier and name. Signing out or closing the app leaves the permission in place. The server deletes the record when you choose **Remove access** in **Devices > Share controls** or when either account is deleted.

The server operator controls storage, retention and any services connected to that server, including Navidrome and listening history services. Ask the operator to delete server data or your account.

## Alerts for shared music

Alerts are off until you turn on **Settings > General > Shared music alerts** and allow them in iOS. The app then asks your own server now and then in the background whether someone shared music with you, and shows the alert itself. It uses no push service. The alert names the sender and the music, also on the Lock Screen unless you hide previews in the iOS settings.

## Location for weather mixes

The app does not use your location until you turn on **Settings > Discovery > Taste & Weather > Live Approximate Location** and allow it in iOS. It asks iOS only for your approximate location, and only while the app is open. It rounds the location to about 11 km, keeps it in memory and sends it to your own server with the request for mixes. Your server uses it to ask [Open-Meteo](https://open-meteo.com/) for the weather. Turning the switch off or signing out stops this.

With the switch off, your server uses the weather city you saved, which it looks up at Open-Meteo. Without one, it estimates the location from your IP address, as the [Discovery guide](../docs/discovery.md#weather-reactive-moment-mixes) describes.

## Other connections

- **Music catalog.** Your server can send the covers of albums and songs that are not in your library. It gets them from the Cover Art Archive, which then sees your server and not your phone. With a server that does not do this, and for other pictures such as those of artists, the app loads artwork directly from the image host named in a search result. That host sees your IP address and the requested image. The app keeps all of these pictures in memory only and sends no cookies to the image host.
- **Song previews.** For songs in Search that are not in your library, your server can look for a preview at Apple. The app tells your server which of these songs are on the screen, your search words and the region your iPhone is set to. Nothing plays by itself. When you press Preview, the app streams up to 30 seconds straight from Apple, which then sees your IP address. The app saves neither the preview nor its address. An administrator can turn previews off on the server.
- **Lyrics.** Searching LRCLIB sends the song title and artist you search for directly to [LRCLIB](https://lrclib.net/), along with the app version. Like any internet service you contact directly, LRCLIB can see your IP address.
- **Speakers.** Local network access lets the app find Cast speakers. When you select a speaker, it receives playback commands, song details and links to stream music and load artwork. Only cast to devices you trust.

## Removing data

**Settings > Account > Disconnect from server** removes the saved session, local library, downloads and artwork. Changes that could not sync may be lost. Device preferences such as audio quality and appearance can remain. Signing out leaves your server account and its music in place.

For privacy questions about the iPhone app, contact [INSYNIA](mailto:contact@insynia.fr). Avoid sharing passwords, pairing codes or private server links in public issues.
