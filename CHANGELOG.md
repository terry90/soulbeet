# Changelog

## Unreleased

### Endless playback, local Sonic audio analysis, and unified Start Radio

Music now keeps playing seamlessly after your queue finishes, backed by an optional local Sonic audio engine in the `:full` image and offline sonic neighbor sync on native clients.

- **Endless continuous playback**: Endless mode is on by default and keeps your session flowing from the Queue drawer or sheet with an ON/OFF toggle, `Tight`, `Balanced`, and `Adventurous` feel modes, one-tap Refresh, reason chips, drag or move-to-promote into `Up Next`, early-skip steering, and Connect 2.0 `SetEndless` sync.
- **Local Sonic audio analysis in `:full`**: An isolated `/opt/sonic` Python worker runs `onnxruntime` with `discogs-effnet-bsdynamic-1` alongside BPM, Camelot key, and energy extraction using one low-priority `nice` worker by default that yields during downloads or imports, shuts down on idle with zero idle RAM, indexes newly imported tracks right away, and exposes Pause, Resume, Rescan, and concurrency controls in Settings > Config.
- **Offline Sonic Endless on native clients**: Desktop, Android, and Android Auto delta-sync compact top-15 sonic neighbor edges from `/api/client/sonic-neighbors` for offline Endless playback and headless car sessions, falling back cleanly to local metadata matching on non-sonic servers.
- **Unified Start Radio and Discover cleanup**: Every Start Radio action across Web, Desktop, Android, and Android Auto now uses the unified Sonic and Graph engine, and the orphaned free-text Seed Radio artist input box has been removed from Web Discover.
- **ReplayGain, Web Media Session, and real-time sync**: End-to-end ReplayGain volume normalization (`Track`, `Album`, `Auto`, or `Off` plus preamp dB) now works across Web, Desktop, and Android alongside Web Media Session OS/lockscreen controls and reactive WebSocket domain sync across open clients.

[Endless playback guide](https://github.com/terry90/soulbeet/blob/master/docs/endless.md)

## 1.0.0 - 2026-11-26

### Built-in player, Desktop and Android Auto apps, Discovery 2.0, and five download backends

Soulbeet now plays your Navidrome library directly on Web, Linux, Windows, Android, and Android Auto, alongside Discovery 2.0, five download sources, and admin MCP library tools.

- **Studio Web player and native clients**: Stream straight from Navidrome with a precision scrubber, synced LRCLIB lyrics, heart favorites separate from 5-star ratings, queue and stats views, Soulbeet Connect device handoff, plus native Linux, Windows, Android, and Android Auto apps with offline caching.
- **Discovery 2.0 and playlists**: Mix your library with fresh picks using Moment Mixes, Seasonal Packs with cultural steering, Instant Seed Radio, and a fast Triage Deck with undo, plus separated Soulbeet Mixes and accurate smart playlist track counts.
- **Five download backends and 1-tap Acquire**: Search your library and MusicBrainz together across Soulseek, Internet Archive, YouTube Music, NetEase, and Direct Connect, play unowned tracks with 1-tap Acquire and Play, and auto-upgrade kept lossy tracks to FLAC in the background.
- **Smarter AI assistant (MCP)**: Browse, inspect, retag, audit, and move tracks across libraries, including multi-account admin access (`allow_admin` in Settings > Users > Connected apps) so your assistant can move tracks between personal and shared folders.
- **Smoother mobile and faster loading**: Compressed self-hosted fonts (`Space Grotesk` and `Commit Mono`), lighter UI without Safari blur stalls, full artist discographies, and prebuilt client binaries attached to GitHub Releases.

[Clients setup guide](https://github.com/terry90/soulbeet/blob/master/docs/clients.md)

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
