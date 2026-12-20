# Changelog

## 1.0.0 - 2026-12-20

### Build your library and discover new music

Start with a playlist or a folder of music, then listen on the web, desktop, Android or Android Auto in English, French, German, Spanish or Russian.

- **Your first import**: From Home, preview a public playlist, connect an assistant or scan a folder with the option to leave your files and tags untouched.
- **Discovery**: Play a mood or save a Living Mix, and hear a different mix of artists each week as Discovery learns from the songs you keep and drop.
- **Desktop listening**: Open a synced mix from the sidebar, browse albums while the music plays and control playback from the macOS menu bar. If your mixes can’t refresh, your pins and downloads stay safe on desktop and Android.
- **Listening across devices**: Your phone keeps your queue and place when you reconnect. On Android, the mini-player shows which device is playing and lights up as you swipe to change songs. Drag the progress bar to jump to a time. Playback controls stay in view on square phones and in landscape.
- **Library care**: Find duplicates, fill in missing covers and lyrics, or upgrade a recording to lossless audio while protecting music other listeners use. On Android, a fix restores libraries that appeared empty after an update and lets you pull down to retry.

[Explore the players and setup options](https://github.com/terry90/soulbeet/blob/master/docs/clients.md)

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
