# Changelog

## Unreleased

### Search from your own server, share the living room remote and cast from Android

Your server can now keep its own copy of the music listings to search in. You can let someone else control a player you choose, or send music from your Android phone to a speaker or TV. You can pause and resume a song or mix from the same button that started it. Quick moods and some mix covers now move unless you prefer reduced motion. Soulbeet also resumes queuing songs after a brief Soulseek disconnect. On Linux, media keys keep working when the player is on another workspace.

- **Music catalog**: Admins can install it in Settings > System once the first one is published. New music is then found faster, also while online services are down. An album shows all of its editions.
- **Music and Sources**: In Search, look for artists, albums and songs under Music, or for files in your download services under Sources. Music no longer asks Deezer, so artists show their initials in place of a photo. Without the catalog, they have no Top Tracks. With it, you can also hear 30 seconds of a song before you add it. Admins can turn that off in Settings > System.
- **Imports**: When MusicBrainz is too busy to look a song up, Soulbeet tries again by itself for a day, and Transfers shows when. With the catalog installed, most songs get their tags even then.
- **Share controls**: In Devices, pick a player and enter the member’s username. They see the current song, even when paused, and can control it and the volume where supported, without changing their own queue. Sharing starts off for every device, and you can remove access even when the player is offline.
- **Google Cast**: Update your server and Android app, then open Google Cast in Devices. Your phone keeps the queue and controls the speaker’s volume. Open it again to disconnect: your phone waits at the speaker’s last position until you press Play.

## 1.0.1 - 2026-12-29

### Word-by-word lyrics, Android remote control and Navidrome 0.66 library checks

Soulbeet can read your songs again when Navidrome hides the library folder from your account.

- **Lyrics**: Follow each word as it’s sung on web, desktop and Android. In Settings > My Library, turn on Look up word timing to ask LRCLIB for times when your lyrics only have line times.
- **Imports**: Use Check library again to find a song Navidrome has already indexed.
- **Discovery**: Soulbeet can check which songs you own and read your listening history for seasonal mixes.
- **File safety**: If Soulbeet can’t verify a song’s location, it leaves the file in place. Android and desktop keep saved songs when a library search misses them.
- **Android**: Your sign-in renews automatically, even during background sync. Signing in again keeps your queue and downloads. Reopening the app restores your queue and control of the device shown in the widget. Turn on Follow other devices in Settings > Advanced to follow playback even with a paused queue.

## 1.0.0 - 2026-12-20

### Build your library and discover new music

Start with a playlist or a folder of music, then listen on the web, desktop, Android or Android Auto in English, French, German, Spanish or Russian. Jump Back In on Home now remembers the song and position you left in each recent album, playlist or mix across your players. Android and desktop can now connect to servers that require hybrid post-quantum key exchange (`X25519MLKEM768`).

- **Simpler settings**: Find everyday controls in General and fine-tune volume and the queue in Advanced. In Discovery, choose how many songs go into each mix and how long to keep them for review. Playback settings say what counts for this device and what follows your account. Admins add and manage people in one place. Your existing choices carry over.
- **Discovery**: New listeners get three weekly mixes once there’s enough listening history. Drop, Keep or Favorite & keep a new song right where it plays, with Undo for a dropped one. Previews stay out of your history unless you choose to count them, even if you drop the song later.
- **Your library**: Start with a public playlist or scan a folder. In Activity > Imports, compare recordings for a playlist track, enter a MusicBrainz link or edit the tags yourself. Folder imports leave existing files and tags untouched by default. Transfers puts what needs you first, then failed downloads and what is still on its way. Library Care can find duplicates, fill in missing covers and improve audio quality.
- **Desktop listening**: Open a synced mix from the sidebar, browse albums while the music plays and control playback from the macOS menu bar. Turn on Offline only to play the music saved on your computer.
- **Android listening**: Take favorites and your Drive Mix offline within your download limit. Your phone keeps your queue and place when you reconnect. Add a shared song to a playlist from its preview. Scroll to the last song or listener even with large text in landscape. On Android TV, start a playlist or mix with the remote or pick a song on your phone with Soulbeet Connect.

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
