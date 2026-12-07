# Changelog

## 1.0.0 - 2026-12-07

### Endless playback, local Sonic audio analysis, Studio player, and native apps

Soulbeet now plays your Navidrome library on Web, Linux, Windows, Android, and Android Auto with Endless continuous playback, optional local Sonic analysis in `:full`, ReplayGain normalization, Connect 2.0 handoff, Discovery 2.0, five download sources, and admin MCP tools.

- **Endless playback and unified Start Radio**: Endless mode is on by default in the Queue drawer and Android queue sheet with `Tight`, `Balanced`, and `Adventurous` feel modes, one-tap Refresh, reason chips, move-to-promote into `Up Next`, early-skip steering, Connect 2.0 `SetEndless` sync, and unified Start Radio across Web, Desktop, Android, and Android Auto.
- **Local Sonic audio analysis in `:full` and offline sync**: An isolated `/opt/sonic` worker runs `onnxruntime` with `discogs-effnet-bsdynamic-1`, BPM, Camelot key, and energy extraction using a gentle yielding worker with zero idle RAM and Settings > Config admin controls, while Desktop, Android, and Android Auto delta-sync compact top-15 sonic neighbors for 100% offline Endless playback.
- **Studio Web player, native apps, and ReplayGain**: Stream straight from Navidrome with synced LRCLIB lyrics, ReplayGain volume normalization (`Track`, `Album`, `Auto`, `Off` plus preamp dB) across Web, Desktop, and Android, Web Media Session OS controls, reactive cross-client sync, heart favorites, Soulbeet Connect 2.0 device handoff, and offline caching.
- **Discovery 2.0 and playlists**: Mix your library with fresh picks using Moment Mixes, Seasonal Packs with cultural steering, and a fast Triage Deck with undo, plus separated Soulbeet Mixes and accurate smart playlist track counts.
- **Five download backends and admin MCP tools**: Search your library and MusicBrainz together across Soulseek, Internet Archive, YouTube Music, NetEase, and Direct Connect with 1-tap Acquire and Play, background FLAC upgrades, Enrich In-Place library imports, and multi-account admin MCP access.

[Endless playback guide](https://github.com/terry90/soulbeet/blob/master/docs/endless.md)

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
