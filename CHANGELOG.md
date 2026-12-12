# Changelog

## 1.0.0 - 2026-12-12

### Play a Mood, Living Mixes, Library Care Studio, QR pairing, and native apps

Soulbeet now plays your Navidrome library across Web, Linux, Windows, Android, and Android Auto with Play a Mood, Living Mixes, Daily Mixes, Endless continuous playback, clickable household share notifications and opt-in Web Push alerts with non-hijacking shared-batch previews, Library Care Studio, QR device pairing, zero-reconfig native Browser SSO, five download sources, and admin MCP tools.

- **Play a Mood, Living Mixes, Track Sound Profile, and Your Sound**: Launch 1-tap Quick Moods or dial in energy, pace, feel, style, era, and rotation, save custom weather and schedule Living Mixes alongside Daily Mixes and weather-reactive Moment Mixes, explore Track Sound Profiles with Sounds Like This and Drift From Here (including offline fallback on Desktop and Android), and view your Your Sound listening portrait.
- **Library Care Studio and System Readiness**: Audit missing cover art and lyrics with dry-run previews and cancellable background backfill, clean up duplicate tracks guarded by household deletion safety, upgrade low-bitrate files to lossless FLAC, retag or rematch tracks in place without breaking playlists, and review plain-English System Readiness in Settings.
- **Zero-friction household setup, share notifications, and mobile experience**: Link Android and Desktop apps in 3 seconds via QR Link a Device or zero-reconfig native Browser SSO, get clickable household share notifications (opt-in Web Push on Web/PWA and direct WebSocket plus periodic polling on Android without FCM) that open non-hijacking shared-batch previews without interrupting playback, share links via the Android Share Sheet or Web PWA, and enjoy Smart Auto quality, Sleep Timer, lockscreen controls, a 4x2 Glance Home Screen widget, offline Android Auto parity, and self-contained Linux AppImage, Linux Flatpak, and Windows desktop builds.
- **Web Studio Player, Endless playback, and local audio analysis**: Stream with URL-synced tabs, persistent desktop right drawer (Queue, synced lyrics, Track Inspector), unified Transfers drawer, inline star rating, `?` shortcuts, ReplayGain normalization, Connect 2.0 handoff, and ON-by-default Endless playback with live skip steering and optional 100% local audio analysis in `:full`.
- **Discovery, five download backends, and MCP**: Curate Seasonal Packs and rolling profiles with fast 5-second undo Triage, acquire missing music in one tap across Soulseek, Internet Archive, YouTube Music, NetEase, and Direct Connect with on-keep archival FLAC upgrades, and connect AI assistants over OAuth MCP.

[Clients and setup guide](https://github.com/terry90/soulbeet/blob/master/docs/clients.md)

## 0.10.0 - 2026-11-22

### Discovery without Last.fm, and single sign-on

Discovery and search no longer use Last.fm, and you can sign in through an OpenID Connect provider such as Pocket ID, Authelia, Authentik or Keycloak.

- **Discovery needs no key**: Recommendations now come from what you play and star in Navidrome, matched against ListenBrainz and MusicBrainz data; no account or API key is needed, a ListenBrainz username adds your listens there, and a switch in Settings > Library adds tracks from Deezer artist radios, off by default because it sends your artist names to Deezer.
- **Import your Last.fm history now**: Last.fm keys stop working on December 1 unless their owner pays for Pro, so bring your scrobbles into ListenBrainz before then with its importer at https://listenbrainz.org/settings/import/, which needs only your Last.fm username.
- **Last.fm is gone**: Search uses MusicBrainz only and the Last.fm settings are removed; a download left from before the upgrade whose album came from a Last.fm search fails, and the log and `get_jobs` say to search for it again; for AI assistants `search_music` no longer takes `provider`, see Upgrading in docs/mcp.md.
- **Sign in with your login provider**: Once an admin sets it up, the login page has a button to sign in through your provider, and an account made that way connects to Navidrome when you enter your Navidrome password in Connect Navidrome in Settings > Users.
- **Same name, same account**: A first sign-in joins the plain user account with the same name, never an admin account (an admin links single sign-on in Settings > Users), so set OIDC_LINK_BY_USERNAME=false if the names at your provider are not under your control, and linking from Settings > Users still asks for your current password and shows the name you linked.

[How to set up single sign-on](https://github.com/terry90/soulbeet/blob/master/docs/sso.md)

## 0.9.0 - 2026-11-19

### Ask your AI assistant for music

Connect Claude, ChatGPT or another AI assistant to Soulbeet, then ask for music in a chat.

- **Ask in plain words**: Ask for an album or a whole playlist, and it downloads what you are missing and builds the playlist in Navidrome.
- **It keeps going**: Downloads carry on after you close the chat.
- **Deleting is off**: An assistant cannot delete music until you allow it in Settings > Users > Connected apps.
- **You were signed out**: This update signs everyone out once, so sign in again.
- **For admins**: Only the `admin` account keeps admin rights; see Upgrading in the README.

[How to set it up](https://github.com/terry90/soulbeet/blob/master/docs/mcp.md)
