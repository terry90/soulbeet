# Clients

Soulbeet connects your server and Navidrome library to the Web Studio Player, the desktop app (Linux, macOS and Windows), the [iPhone app](../ios/README.md) and one Android app for phones, [TVs](#android-tv) and Android Auto.

Desktop, Android and iPhone use `lib/client-core` to mirror your library in SQLite, cache audio and artwork and connect to other players. The apps queue offline ratings and ordinary plays together. They keep preview reports separate so a pending report cannot delay a change to the song.

If the server cannot refresh the mix list, Desktop and Android keep the last synced mixes, their pins and songs downloaded just for those mixes. A successful refresh removes mixes that are no longer active.

## iPhone

[Build the app](../ios/README.md#build-from-source) for an iPhone running iOS 18 or later. Sign in with your server address or scan a [pairing code](sso.md#qr-device-pairing-link-a-device). **Library > Downloaded** shows music stored on your phone. To play only those songs, turn on **Settings > Playback > Offline Only**.

See [iPhone screenshots and features](../ios/README.md#screenshots) and [iPhone privacy](../ios/PRIVACY.md). The detailed instructions below cover web, desktop and Android unless they mention iPhone.

## HTTPS connections

Android and desktop can connect to reverse proxies that require TLS 1.3 with the hybrid post-quantum key exchange `X25519MLKEM768`. The app chooses a group supported by both sides automatically. Servers using ordinary TLS 1.3 or TLS 1.2 still work. Certificate and hostname checks still apply.

If the connection fails before sign-in, check the proxy's TLS log for a shared key exchange group and use the full hostname on the certificate. A browser can offer different groups from the app. Browser sign-in also requires a browser compatible with the proxy.

## When a sign-in fails

The web page, the desktop app and Android say why right above the button you pressed, and that button becomes **Try again**. If the server turned the sign-in down, the password is emptied. If no server answered, the address is wrong or the server has a problem of its own, it stays. Everything else always stays as you typed it, except a pairing code that was refused. An unknown username and a wrong password give the same message. After too many attempts, the message says how long to wait.

If the other ways to sign in could not load, choose **Retry options**. It only asks for them again. You can sign in with your password meanwhile.

### Staying signed in on Android

Android renews your sign-in when you use the app or it syncs in the background. Once your phone has renewed with an updated server, it can reconnect even after more than 30 days offline. Older servers can renew a sign-in while it is still valid.

Pull down on Home or Tracks to refresh. In Discover, tap the refresh button. If your sign-in had already expired before the update or the server has revoked it, choose **Sign in** on your current screen and use the same account. The app resumes the interrupted refresh. Your downloads, queue and pending changes stay on the phone. You can go back and keep listening offline. Signing out in Settings removes local account data, so you do not need to sign out first.

## Library

Open **Library** to find your music.

| Section | Website | Desktop app | Android app | iPhone app |
| --- | --- | --- | --- | --- |
| Playlists, Albums, Artists, Favorites | Yes | Yes | Yes | Yes |
| Tracks | Yes | Yes | Yes | Songs |
| Discovery | Yes | Yes | Yes | Separate Discover tab |
| Care | Yes | | | Yes |
| Stats | Yes | Yes | Yes | Yes |
| Songs saved on this device | | | Cached | Downloaded |

Where every name fits, the sections are tabs. Use the arrow keys, `Home` and `End` to move between them. In a narrow window and on phones, one button shows the open section. Press it to see all of them and choose another.

The website keeps the open section in the address, so you can bookmark `/library?tab=stats`. Old bookmarks of Starred (`/library?tab=starred`) open Favorites.

**Stats** in the desktop and Android apps counts the songs that are synced to the device, so it also works offline.

## Your first songs

While your library has no songs, Home on the website, desktop and Android shows a guide in place of the shelves. Paste the link of a public playlist and press **Preview tracks**. This only reads the playlist and opens the [review](#reviewing-a-playlist-before-importing-it), so nothing is added before you choose. If something is missing, such as a linked Navidrome account or a music folder, the line under the field says so first.

**Find a song** opens Search. **New import** brings in a folder from disk on the website and in the desktop app. The website also sets up an AI assistant right there, and the desktop app opens the website for that. **Skip for now** folds the guide away on the website until you choose **Show getting started**.

The guide stays away while the library is still loading, cannot be read, or is hidden by Offline only. Home gives the reason instead. Once you use the guide, it stays: a link or a folder path in its field, or the keyboard focus, keeps it on the page while the library is read and when the first songs arrive. It makes way once you are done with it. If you link your Navidrome account on the website, the desktop and Android apps notice it when you come back to them.

## Tracks

**Library > Tracks** lists every song. The filter searches while you type, and the line above the songs says how many it found. Until the answer is there, the songs of the search before stay visible but dimmed. **Play All**, **Shuffle** and the songs themselves wait for it, so they never play something you did not ask for. If a search or a refresh fails, the songs stay and the same line offers **Retry**. **Play All** and **Shuffle** take up to 500 songs on the website and 5,000 in the desktop and Android apps. If you start something else while they are still collecting songs, your newer choice keeps playing.

## Favorites

Tap the heart of a song to add it to your favorites, tap it again to remove it. The heart changes at once. If your server refuses the change, the heart goes back and a notice says why. Without a connection the change waits on the device and is sent once when you are back online.

Navidrome and other Subsonic apps call the same list **Starred**: a song you starred there is a favorite here, and the other way round. A rating is something else and never changes the heart.

Open **Library > Favorites** to see your newest favorites first. **Play All** starts at the top and turns off shuffle. **Shuffle** picks a random starting song. Both use the full list of playable songs, even when only the first page is visible. Rating a song keeps it in place.

If the list cannot be refreshed, your songs stay and the line above them offers **Retry**. While Offline only is on, you see and play the favorites that are saved on the device.

Desktop Home shows your ten latest favorites. Choose a song or a playback action there to load the full queue, or open Favorites to browse the rest.

## When a song does not play

The message takes the place of the artist name, and one button takes the place of Play or, in a wide window, of the song tools. Each cause has its own way out. Hover the message, or open the Track Inspector on web and desktop, for the whole sentence.

| Message | What it means | Button |
|---|---|---|
| **Trying again…** | The player asks for the song again by itself. The browser asks for an MP3 version once. Desktop and Android try twice, after one and two seconds, when the connection or the music server failed. If the connection comes back sooner, Android tries at once. Where the words have no room, the artist stays and the line at the edge of the player moves. | Pause |
| **Couldn't load this song** | The server answered, but the song did not arrive or cannot be played. | **Retry** |
| **You're offline** | This device has no connection. | **Retry** |
| **Server not answering** | Navidrome, or the proxy in front of it, does not answer. | **Retry** |
| **Not saved here** | **Offline only** is on and the song has no saved copy. | **Go online** turns **Offline only** off and plays the song. |
| **No server connected** | No account is linked, or its sign-in ran out. Android and Android TV cannot connect one. Do it on the Soulbeet website, then try again. | **Open Settings**, on Android **Retry** |
| **Removed from library** | Navidrome no longer has the song. | None |
| **Not in your library yet** | The song is still on its way. | None |

**Retry** starts the same song once, at the position where it stopped. Pause works while the song is on its way. Another song, a pause, signing out or a switch to another player ends an attempt that is waiting. Once a music server is connected, Soulbeet is back after a restart or **Offline only** is off, the song waits for Play again. A song that was paused stays paused, whatever fails. The queue does not move on by itself, except on Android: when a song cannot be reached, the app continues with the next saved song and names the one it left out. While you control another player, this device keeps its own failures to itself.

The lock screen, the media keys panel and, on Android, the notification and Android Auto show the message in the artist line, and their Play button tries again. The Android Home Screen widget shows **Retry** beside Next.

## Jump Back In

On Home, choose Play beside an album, playlist or mix you listened to recently. On Android, tap the row. The song title, elapsed time and progress bar show where you stopped. If that song is already playing from the same collection, the control pauses it and keeps your queue intact.

Home shows up to six collections. Soulbeet saves a position after the first few seconds, about every 15 seconds during playback, and when you pause or change songs. A song in its final seconds advances to the next one, or back to the beginning if the collection has ended. After a playlist changes, Soulbeet looks up the song by its ID before seeking. Older album plays from your library may appear without a saved time.

Open Home on another player signed in to the same Soulbeet account to pick up a saved position. This needs a server and players that support Jump Back In. Desktop and Android keep positions locally while offline and send changes when you reconnect. With **Offline only** on, the shelf shows items with a downloaded song. Discovery previews and songs added automatically by Endless do not create bookmarks.

## Settings across devices

Some choices follow you when you change players. Others stay where you made them. No single switch changes how all your settings sync.

- **Account settings** include [Discovery mixes](discovery.md#soulbeet-configuration), music variety, queue timing, preview history, lyric timing lookups and whether you accept shared music. Edit a mix directly under **Settings > Discovery** on web, desktop, Android or iPhone while connected to a compatible Soulbeet server.
- **Each player** keeps its own theme, volume adjustments, notification permissions and offline downloads. Receiving a shared song and showing an alert for it are separate choices.
- **Language** in **General** follows your account. Choose **Auto (System)** to use each device’s language. On Android and desktop, both selecting a language and returning to Auto work offline. If your server lacks language support, the change stays local until you reconnect to a compatible server. Disconnecting the account clears the local choice. On iPhone, the choice applies to that iPhone only and matches the language iOS has for Soulbeet in its own settings.

**Advanced** contains **Listening history**, **Volume** and **Queue and radio**. Android phones and iPhones also have [Follow other devices](#soulbeet-connect). The [web app](configuration.md#settings-in-the-web-ui) adds **Ratings from other apps**. Desktop adds **Device details** for playback and file locations.

## Discovery previews in listening history

To count songs you try even if you drop them later, go online and turn on **Settings > Advanced > Listening history > Include Discovery previews in listening history**. On iPhone, it is also under **Settings > Discovery > Listening history**. This account setting starts off. It applies to new plays of rolling and seasonal previews, including ones you queue yourself. It does not keep a song, change its rating or send a live Now Playing announcement to Navidrome.

**Check sharing first.** Even if you stream directly, Soulbeet sends qualifying previews through its server. The server’s player in Navidrome may share plays with linked services even if sharing is off for your browser or phone. [Public feedback](discovery.md#soulbeet-configuration) and including previews in **Queue and radio** are separate choices.

- **What counts.** Listen to half the song or four minutes, whichever comes first. Songs shorter than 30 seconds never qualify. Desktop requires at least 30 seconds of listening. Pausing and skipping ahead add no listening time.
- **Keeping or dropping.** Keeping a preview mid-song leaves that play under the preview rule. Play the kept song again and it counts like any library track. Dropping a song cannot retract an earlier report. Soulbeet excludes unkept songs when picking tracks to base regular mixes on. Plays can still influence statistics and artist suggestions.
- **Offline.** After a confirmed opt-in, desktop and Android can queue reports. The server rejects plays older than 30 days. The browser sends reports online only. A play may be lost if the song expires or disappears before sync, the server cannot verify it or delivery is uncertain.
- **Turning it off.** Confirm the change online. This invalidates unsent reports, even if you turn it back on later. A report already being sent may finish. Older players may skip previews entirely. Apps connected directly to Navidrome follow their own reporting rules.

## Offline storage limits

Desktop and Android count temporary music, automatic downloads and manual downloads toward the audio limit. To make room for a manual download, Soulbeet can remove temporary music first, then automatic downloads. Manual downloads stay playable even if they already exceed the limit after an upgrade. To save more, free space or raise the limit.

Replacing a download can require room for both versions. On Android, saving to a shared folder also needs space for a temporary private copy. If the folder becomes inaccessible or removal fails, the old copy still counts until Soulbeet can confirm it is gone. Restore folder access so the app can check. Active downloads also reserve space.

## Transfers without a connection

When the connection to the server is gone for more than a second, Transfers says **Reconnecting…** beside its title on the web, on desktop and on Android. The last list stays. A download then shows the last share the server reported, such as **Last update · 41%**, without a speed.

You can still open albums, read **Details** and close open matches. Buttons that change something on the server wait until a new list has arrived. A press on one of them is never sent later. The server goes on downloading in the meantime.

The apps try again by themselves, with longer pauses after each failure, and without a pause after the device slept or found another network. **Retry now** ends such a pause. While an attempt is running, it waits for that one, and another follows at once if it fails. In **Offline only** and after signing out, no attempts are made.

## Web Studio Player

The web player uses the connection details returned by `/api/client/bootstrap` to browse your Navidrome library, play music, load covers and record plays. The server chooses a connection for each account.

### Studio workspace highlights

- **URL-synced tabs and navigation:** Library (`/library?tab=...`), Discover (`/discover?panel=...`), Activity (`/activity?tab=...`), and Settings (`/settings?tab=...`) stay synchronized with browser history so Back/Forward and bookmarks always land on the exact view.
- **Persistent desktop right drawer:** Keep the **Queue** (`Q`), **synced karaoke Lyrics** (`L`), or the **Track Inspector** (`I`) docked alongside browsing on desktop viewports.
- **Unified Transfers drawer & Activity hub:** Track live downloads, 1-tap Acquire & Play stages, archival FLAC upgrades, and history in one place. Library imports show the same progress on the website, in the desktop app and on Android, and the songs that need you can be dealt with on any of them. See [Reviewing an import](beets.md#reviewing-an-import).
- **Inline star rating & fast curation:** Rate tracks inline or with `1` to `5`, favorite with `S`, triage pending Discovery tracks with `P` (Keep) and `X` (Drop with 5-second undo), and inspect or retag tracks in place from **Library > Library Care**.
- **Discover Studio:** Switch between **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound**, or open any track's **Sound Profile & Similar** (`Sounds Like This` / `Drift From Here`). See [Discovery](discovery.md).
- **Web PWA Share Target:** When installed as a PWA (`manifest.webmanifest`), Soulbeet registers `/share-capture` as an OS share target so links shared from Spotify, YouTube Music, Deezer, or ListenBrainz open straight into Soulbeet for instant playback or library acquisition. A playlist or album opens in the [review](#reviewing-a-playlist-before-importing-it). If you are signed out, the link is still there after you sign in.
- **Shared music** appears under the bell, on the website, in the desktop app and on Android. A dot marks what you have not opened yet. It goes, and the number on the bell with it, once the server has it. If that fails, the list says so and offers **Retry**. **Mark all read** covers everything that was there when you pressed it. On the website, turn on **Shared music alerts** under **Settings > General** for [browser notifications](configuration.md#browser-notifications-web-push). Opening a notification or `/shared/:batch_id` lets you preview, play or queue the music. Opening the notification leaves playback alone. On iPhone, **Shared music alerts** start off. iOS decides when the app may look for shared music in the background, so an alert can come hours later, and none comes after you close the app in the app switcher.

### Reviewing a playlist before importing it

**Import Playlist** stands beside **New Playlist** in Library on the web, desktop and Android. Paste a link and press **Preview**.

- Every song starts selected. Each row says what importing does: **In library**, **Download**, or **Check match** when your library only has a similar recording. A song Soulbeet could not look up says **Not checked** and is looked up again during the import.
- If something is in the way, such as a missing name, a name you already use or a server you cannot reach, the line above the button says so. Your selection stays.
- Pressing the button twice makes one playlist. If the connection drops and no answer arrives, press **Check again**: within an hour you get the answer of the first import. Later, or after the server restarted, Soulbeet says that the playlist is there and offers to open it. If you already had a playlist with that name, it asks for another name instead.
- You can close the window while an import runs. It goes on, and a notice tells you how it ended. On Android, swiping the sheet down or tapping beside it keeps your review with its name and selection, or the link you pasted, until you open another link.
- When some songs could not start, press **Review songs** to see why and try them again. They go to their original place in the playlist. If you close the result first, **Import Playlist** shows a line about the last such import above the link. It stays until every song started, you press **Dismiss** or you sign out. **Undo** brings it back while the window is open. Closing the app or reloading the page also clears it.

### Navidrome URL, built-in proxy, and CORS

When Soulbeet and Navidrome run on the same Docker network, `NAVIDROME_URL` is usually a container-internal address such as `http://navidrome:4533` that external browsers and phones cannot resolve directly.

- **Zero-config built-in proxy (default):** Leave `NAVIDROME_PUBLIC_URL` unset. `/api/client/bootstrap` advertises `/api/navidrome-proxy`, and Soulbeet streams allowlisted OpenSubsonic `/rest/*` calls (browsing, cover art, scrobbles, and HTTP Range audio streams) to `NAVIDROME_URL` on the same origin. This requires no CORS headers, no mixed-content workarounds, and no extra exposed Navidrome port for Web, Desktop, or Android clients.
- **Optional direct connections**. Set `NAVIDROME_PUBLIC_URL` to the final Navidrome address reachable from the devices you use. Accounts with Navidrome credentials can connect there directly. Accounts that rely on a trusted user header still use `/api/navidrome-proxy`, even on the same server. See [Navidrome authentication](sso.md#reverse-proxy-header-authentication-and-navidrome-externalized-auth).
- **CORS note for direct mode:** If you set `NAVIDROME_PUBLIC_URL` on a different origin (different hostname, scheme, or port) from Soulbeet, ensure Navidrome or your reverse proxy allows cross-origin requests from your Soulbeet origin and avoids HTTPS-to-HTTP mixed content.

For streams that use your Soulbeet session, the desktop and Android players check the session again when reopening the stream after a seek. They send the session only to the built-in proxy for these requests. If sign-in works but playback fails, check the configured server address, including any path prefix. Use the final HTTPS address so the client can reach it without a redirect.

### Keyboard shortcuts

Global shortcuts are active across both Web and Desktop whenever focus is outside text inputs, editable elements, and open modals. Press `?` at any time to open the **Keyboard Shortcuts** reference modal:

| Shortcut | Action |
| --- | --- |
| `Ctrl+K` / `Cmd+K` | Open or close the Command Palette |
| `/` | Focus the search or filter input (or navigate to Search) |
| `?` | Open or close the Keyboard Shortcuts reference modal |
| `Space` | Play / Pause |
| `ArrowUp` / `ArrowDown` | Volume up / down (5% steps) |
| `ArrowLeft` / `ArrowRight` | Seek backward / forward 5 seconds |
| `Shift+ArrowLeft` / `Shift+ArrowRight` | Previous / Next track |
| `M` | Mute / Unmute |
| `S` | Add the current track to favorites, or remove it |
| `1` to `5` | Rate current track (1 to 5 stars) |
| `P` | Keep (promote) active Discovery track |
| `X` | Drop current track (5-second undo, and library tracks show a deletion preview first) |
| `R` | Start unified Radio from current track |
| `L` | Toggle Lyrics drawer (synced karaoke lyrics) |
| `Q` | Toggle Queue drawer |
| `I` | Toggle Track Inspector drawer |
| `Escape` | Close modal, Command Palette, Transfers drawer, or active right-hand drawer |

The search field at the top names the keys of your computer: `Ctrl K` on Windows and Linux, `⌘K` on macOS.

### Lyrics

Synced lyrics follow the song line by line on the web, desktop and Android. Click or tap a line to go there. The line being sung lights up. Where its words are timed, it fills with colour word by word, unless reduced motion is turned on.

Navidrome can supply word times from enhanced LRC, TTML or Lyricsfile lyrics in your library. If your song has no lyrics, Soulbeet asks [LRCLIB](https://lrclib.net) for them and uses any word times in the response. A new `.lrc` file next to your music keeps line times for other Subsonic players. Existing files stay untouched.

**Look up word timing** starts off. Turn it on in **Settings > My Library > Lyrics** to find word times for lyrics you already have. This choice applies to your account on every player. When the lyrics panel shows a song timed only by line, the server can send LRCLIB the artist, title and song length. This includes songs that start while the panel stays open.

Soulbeet keeps your text and line order. It only adds word times where the words and timing match. If an optional lookup takes longer than four seconds, the lyrics appear without it. The server remembers timing results for 12 hours and waits five minutes before retrying a failed request.

### Album pages and the player bar

- The top of an album says what all its songs share: artist, year, number of songs, length and format. A song only says what is different, such as a guest artist or another format. A format is shown for the album when it is known for every song. Songs have the number of their file if the album has one disc and every song a number of its own, otherwise the number of their place on the page.
- A Discovery song on an album has **Drop**, **Favorite & keep** and **Keep** where other songs have the heart. In a narrow row it has **Drop** and **Keep**. In its last three days it also says how long it stays.
- A song that Soulbeet downloaded for a seasonal mix is not a Discovery song, so nobody asks you to keep or drop it. It stays until the season is over. **Add to library** puts it in your library and leaves it in the mix. **Remove from mix** takes it out of the mix, and Soulbeet looks for another song. The heart adds it to your favorites and your library.
- On screens from 768 px the player bar holds every control in one line. With less room **Queue** and **Lyrics** become icons, **Favorite & keep** and the Inspector move behind **More**, and the volume slider behind the speaker button. Hold the pointer over an icon to read its name. On a touch screen the first tap on the speaker opens the slider with a mute button beside it. The format of the song stands beside the playback buttons from about 1270 px. In a narrower window the Inspector shows it.
- On a phone the player bar has **Next** beside the heart. A Discovery song has **Drop** in that place.

### Audio Normalization (ReplayGain) & Web Media Session

- **Keep volume consistent** in **Settings > General** levels each song using ReplayGain. Choose a method and adjust the gain in **Advanced > Volume**. Auto uses album gain when you play an album and song gain otherwise. On same-origin streams the player applies boosts through a Web Audio `GainNode` with 20 ms ramps. Cross-origin streams and suspended audio contexts use `audio.volume`.
- **Web Media Session API (`navigator.mediaSession`):** Publishes live track metadata, cover artwork, playback state, and seek position to OS lock screens, notification trays, Bluetooth headsets, and browser hardware media keys (Play, Pause, Previous, Next, Seek Backward/Forward, and Seek To).

### Reactive Real-Time Sync

All clients stay synchronized without manual page refreshes via monotonic server `DomainChanged` invalidation events broadcast over WebSocket (alongside instant optimistic curation patches for favorites and ratings). Changes to library tracks, playlists, discovery triage, settings, and contextual mixes (including automatic moment-mix and seasonal boundary rollovers) propagate immediately across open Web, Desktop, and Android sessions.

### Endless Queue & Unified Start Radio

Endless continuous playback is enabled by default in the Web Studio Player, Desktop app, and Android app. Below the current song, the queue (`Q`) shows:

- **Up next**, the songs you queued. **Edit** shows handles to move them and a minus to remove them.
- **Endless**, automatic suggestions and why each song was picked. You can turn it off, adjust music variety or refresh the suggestions.
- **Earlier**, what already played.

Removing a song and **Clear up next** can be undone for five seconds. See [the queue](endless.md#the-queue).

Moving an Endless song up among your own keeps it in the queue when you refresh Endless or turn it off. Skipping a track early steers upcoming picks away from its sound neighborhood and artist. All **Start Radio** buttons (track menus, album/artist headers, `R`, and Command Palette) use the unified engine (`POST /api/radio/start`). See [Endless](endless.md) for full details.

### Soulbeet Connect

Open **Devices** to move music between players on your account or control it where it plays. You can also [share controls with another member](#share-controls-with-another-member).

#### Your own devices

Soulbeet Connect uses a live connection (`WS /api/ws/connect`) to show your players. When you move music between them, the current song, your place in it, the queue and the Endless setting move together.

On Android, reopening the app brings back the phone's queue and your place in the song. If Android stopped the player, the queue comes back paused. If the widget or notification showed another device while the app was closed, the app keeps controlling it.

By default, an Android phone automatically controls the device playing music only when its own queue is empty, and an iPhone only when you choose the device. To use your phone as a remote even with a paused queue, turn on **Settings > Advanced > Follow other devices**. This setting applies only to this phone. An iPhone follows while Soulbeet is open, and not while a Cast speaker is connected or another app plays sound. To return to your saved position without moving the music, open **Devices**, tap **This phone** and choose your paused song. On iPhone, choose **Stop Controlling** in the menu of the device.

**Devices** shows where the music is and every other place to listen:

- Tap a device to move the music there, with its queue and your place in the song. Tap the browser, computer or phone you are using to bring it back. A paused song stays paused.
- If the device has music of its own, Soulbeet asks which of the two should play. Nothing is replaced by a single tap. A queue that you moved away is no longer its own: that device says **Nothing playing**, and one tap brings the music back. At most 500 songs of a queue travel, so with 500 or more Soulbeet still asks.
- To use another device as it is, choose the music that plays there when Soulbeet asks. If the device has no music of its own, open its three dots and choose **Control without moving music**. Without music on the device you are using, a tap on another one only takes the controls. The three dots of the device you are using have **Stop controlling**, and its own queue is still there.
- While the music moves, it is paused where it was, and the player says **Moving to** with the name of the device. It says **Playing on** only once that device really plays the song. If no answer comes within ten seconds, the song stays paused where it was, and you choose **Play here** or **Try again**. Nothing starts by itself. An answer that comes later still counts, unless you chose something else meanwhile.
- Two devices with the same name get a number, which stays with the device. The pencil renames the device you are using.
- If a device leaves while **Devices** is open, its row stays and says **No longer online**. If your own connection breaks, the rows keep what they said last and the line above them says why nothing can be chosen.
- In a browser narrower than 360 px, open Now Playing to reach **Devices**.

Older apps and servers can take part. They do not confirm a move, so the player waits until the song shows up on the other device.

When you control another device on your account, these choices apply to the song playing there.

- **Drop**, **Favorite & keep**, **Keep**, the favorite and the stars are about the song that plays there. Undo brings a dropped song back to its place in the queue of that device, also after you switched to another one. If its queue was replaced meanwhile, the song plays next. If the device cannot be reached, the song is only back in Discover, and the message says so.
- If the connection breaks, the player shows **Reconnecting to** with the name of the device, and the buttons for that song wait. Control ends when the device stays away for a minute, and a message says so. From then on **Play** starts the music on the device you are using, even if another one is active.
- You do not have to wait. **Stop controlling**, in the menu of this device in **Devices**, returns to your own queue at once, and this device does not go back by itself. A tap on this device goes on here with the music the other device played last. If that device returns and still plays the same music, it is paused once. While the device you are using has no connection of its own, a song you choose plays here at once.
- If a **Drop** cannot reach the device, nothing is dropped and a message says so.
- What you decided there counts for the queue that waits here too: a dropped or deleted song has left it, a song you only hid stays, and a kept one takes no second decision.

#### Share controls with another member

You can let someone else on your Soulbeet server control the living room TV while keeping your phone private. Sharing is off by default for every device. The two of you can have different libraries.

1. Open Soulbeet on the player you want to share. On a phone or computer signed in to your account, open **Devices > Share controls**. On Android phones and iPhone, you can open **Devices** from the top of Home even with no song playing.
2. Choose the connected player, enter the member’s exact Soulbeet username and select **Allow control**. Sharing a browser player applies to that tab only.
3. Start music on the shared player. The member opens **Devices** and picks the player under **Shared with you**. Their own music keeps playing. If you move yours to another device, the remote won’t follow it.
4. To stop sharing, open **Devices > Share controls** and choose **Remove access** for that member and player. You can do this even when the player is offline.

The member sees your username, device name and current song, including Discovery previews and paused songs. They can pause, resume and seek within the song. While it plays they can also skip forward or back and adjust volume where supported. On Android this changes the device’s media volume and can unmute it. An iPhone playing the music keeps its own volume controls.

The remote gives no access to your library, queue, favorites or ratings. Members can’t transfer the music. Plays count toward your listening history according to your settings, and early skips can influence [Endless suggestions](endless.md#live-skip-steering-and-hard-guardrails).

If a shared player is missing, check that it’s online and start a song there. Reconnecting with a saved queue alone doesn’t make the player available. A TV or iPhone can disconnect when you leave the app while paused.

### When the catalog does not answer

Search looks in the [music catalog](configuration.md#music-catalog) on your server when there is one, and shows what it finds at once. For what that lacks, or without one, it asks MusicBrainz, and those rows come in below the others. The rows you already see stay where they are, so under **All** a kind can have a second heading further down. One card says how that ended, on the web, in the desktop app and on Android: the catalog could not be reached, it took longer than 12 seconds, the server does not know this device any more, no server is connected, it has no matches, or you already own them all. Songs from your library stay above it and play as usual. When only one kind of result is missing, one line below the others says which one.

- **Try again** sends the same words to the same catalog once. An answer that came late is kept, so this can be quick.
- **Search MusicBrainz** appears only when the last search did not reach MusicBrainz.
- Albums and artists that an earlier version saved from Deezer still open when it can tell for sure which one was meant. Otherwise the page says that the album can no longer be opened. Search for it by name to find it again.
- **Try sources** switches the search page to **Sources** with your words.
- **Show all** appears when only another tab has something. On the web and in the desktop app, **All** shows the first artists, and **Show all** beside them opens the **Artists** tab with the rest.

### Music and Sources

Beside the search field you choose where Search looks. **Music** is your library and the catalog, and a new session starts there. **Sources** looks for files or folders by artist, album, track or filename without the catalog, in the services you tick.

- Your words come along when you change to **Sources**, and so does what you were looking for: files for songs, folders for albums. Nothing is sent to a service until you press **Search sources** or Enter.
- When some services do not answer, the results of the others stay, and **Try again** asks only the missing ones.
- **Music** stays as you left it: words, tab, results, open page and scroll position. Words you change in **Sources** do not change it.
- With **Offline only** on, or without a service that can be searched, **Sources** says so and asks nobody.

### Play and pause while browsing

The small white triangle on a song or mix plays it. Its button turns bright green and shows Pause while it plays. Press it to pause, then press again to continue from the same spot. The main Play button on a page and the player controls stay bright green.

After you reload the website or restart the desktop app, a Quick Mood that plays shows Play again. On Android, albums, mixes and moods show Play while the phone controls another device. Pressing Play there starts them from the beginning.

In Search, the outlined circle plays a preview. The cloud downloads the song and plays it.

### Previews of songs you do not have

With [song previews](configuration.md#song-previews) on, every song under **Music** that is not in your library has an outlined preview button in every app. It plays up to 30 seconds straight from Apple. The button is dimmed while Soulbeet looks for a preview, when there is none and while there is no connection. Press it again to stop.

Sometimes only another edition of the album has a preview of the song. From the press until it ends, the line below the title then says so and names that edition, in place of the artist. It stays on its line, so a narrow screen cuts off the end. Screen readers read all of it with the button, before you press too.

Music that plays on this device pauses when the preview starts and goes on after it, unless you or another device touched the player in between. Queue, saved position, history and scrobbles stay as they are. While the music waits, your other devices show it as paused. A preview that does not start within a second and a half is dropped, and the music never stops for it. One that gets stuck ends within the same time, and the music goes on. Leaving the page, **Sources**, turning **Offline only** on, putting the app or the window away, a call and a change of the sound output end a preview. So does opening **Now Playing** or **Devices**, and on a phone anything else on top of the page. While you control another player there are none.

While Android plays on a [Google Cast](#google-cast-on-android) speaker, the preview is heard on the phone and the speaker waits for it. Play or Pause on the speaker itself also ends the preview. A speaker that joins or leaves ends the preview: the one you chose goes on with the music, and without one the phone waits until you press Play.

A member who may [control your music](#share-controls-with-another-member) never sees the preview. On the website and the desktop app they see the music as paused. If they press Play or Pause, the preview ends and the music does what they chose. On Android and iPhone their presses do nothing while the preview is heard. If the music waits for it, the phone is missing from their list until the preview is over.

### 1-Tap Acquire & Play and quality upgrades

**Search** shows your own music under **In your library** and everything you can download under **Catalog**. The button at the end of a row says what a press does:

| Button | What it does |
|---|---|
| Play triangle | Plays a song from your library. |
| Cloud with a triangle | Downloads the song and plays it once it is there. |
| Arrow | Downloads the album without playing it. |

Albums and songs under **Catalog** show their front cover. The website and the desktop app take it from your server, which keeps a small copy of each one it has shown.

The page of an album lists its songs by disc, with the numbers they have there, and says which edition it is. **Choose album edition** behind the three dots lists the others. Editions that look the same there show their release date or barcode.

Nothing else in Search downloads. A cover, a title or an artist only opens a page with more about it. The three dots offer **Download & play**, **Download only**, which never starts music, and **Choose a source**. While a song is on its way, the same button shows how far it is, and pressing it again does not download the song twice. If you play something else in the meantime, your music keeps playing and the new song just waits in your library.

Downloads need a music folder. If you have none yet, **Open Settings** stands above the songs, and Search looks again when you come back. With **Offline only** on, Search shows only your library.

The cloud runs the 1-tap Acquire & Play flow:

1. Soulbeet checks your Navidrome library first. If the track is already owned, playback starts immediately with zero downloads.
2. Otherwise Soulbeet searches enabled backends, prioritizing fast `Delivery::LossyOnly` sources when enabled and falling back to archival backends (such as Soulseek or Internet Archive).
3. Live stage events (`Acquiring -> Importing -> Indexing -> Ready`) stream over the user WebSocket, and playback starts automatically once Navidrome indexes the file.
4. New accounts automatically look for better copies of eligible downloads. In **Settings > My Library > Download quality**, you can limit replacements to favorites and kept songs or turn them off. Music imported with **Leave files untouched** is excluded. See [automatic quality upgrades](discovery.md#automatic-quality-upgrades).

### Songs that need a source

Sometimes Soulbeet finds a song or an album but is not sure that any of the files is the right one. It then downloads nothing and lists the song under **Needs a source**, above everything else in Activity on desktop and in Transfers on Android. It does not matter whether you asked in Search, with **Download & play**, by sharing a link to the app or by importing a playlist. On desktop, songs of a playlist wait under **Activity > Imports** instead.

- **Pick source** opens **Download options** with the files that were found. Search offers the same choice for the song.
- The song leaves the list as soon as a source is on its way, on all your devices. If two of them pick at the same time, only the first pick is downloaded. If the download fails before it brought a file, the song waits for a source again.
- The menu offers **Try again**, which searches once more, **Details**, and **Remove from list**, which downloads nothing.
- The list survives a restart of the app. The server keeps it for 24 hours, as long as it keeps the files it found.

The website lists the songs you asked for in the open tab and forgets them when you reload the page.

### Albums, playlists and mixes

Every album, playlist and mix has **Play**, **Shuffle** and three dots for everything else. Desktop and Android add a round button that keeps the music on that device:

| Button | What it means | What it does |
|---|---|---|
| Arrow | Nothing is kept here. | Keeps every song offline. |
| Clock | Another download comes first. | Stops the download, see below. |
| Ring | Songs are downloading. The ring shows how many are done. | Stops the download, see below. |
| Warning sign | Some songs could not be downloaded, or you stopped the download. | Downloads the rest. |
| Green cloud with a check | Every song is kept. | Removes the offline copy, see below. Your library keeps the music. |

Songs that come into kept music later, for example when you refresh a mix, are downloaded too. The green cloud returns when they are on the device.

If you stop the first download, nothing is kept. While it only waits, you can still undo that. If you stop a later one, the songs that are already on the device stay, and the rest waits until you ask for it. A song that fails is tried again after 15 minutes, then after an hour, then once a day, and at once when you press the warning sign or make room. If the server cannot be reached, that does not count as a failed song. The download goes on with the next sync that works. While the warning sign shows, the three dots also offer **Remove offline copy**.

In the desktop app you can keep a mix from its page and from Discover. Removing its copy in one place removes it in both. **Comfort Zone**, **Fresh Picks** and **Deep Cuts** are kept together on Discover, so removing one of them there or on its page removes all of them.

When you remove an offline copy, you have five seconds to choose **Undo** or press the button again. Until then nothing is given up. If you close the app in that time, the copy stays.

- **Album:** add it to the queue or a playlist, share it, look at its other **Editions** or delete it. In a wide browser window, **Editions** has a button of its own. Sharing, editions and deletion need the server.
- **Playlist:** edit, duplicate or delete it. Smart playlists and playlists of other listeners can only be duplicated.
- **Mix:** refresh it or save it as a playlist. A playlist of yours stays yours, even if you give it the name of a mix.

Only songs in your library can go into a playlist, because other songs of a mix leave again. **Add to Playlist** is not offered for such a song until you add it to your library. If you save a mix or add an album, those songs are left out and the menu says so.

When the window is too short for the menu, it opens as a sheet.

### Multi-Listener Deletion Guard

On shared Navidrome servers, deleting or dropping a library track runs the Multi-Listener Deletion Guard before touching disk. Any track that another household listener has in their favorites or a playlist, or rated above 1 star, is protected. When a track is protected or cannot be verified safely, the UI opens a guard preview modal explaining which listeners or checks blocked deletion.

**Delete Album** opens this check first. You cannot confirm anything until the server has answered. If the check fails, nothing is deleted. You can close the dialog while the deletion runs. It goes on, and a message tells you how it ended. **Delete Album** opens the same dialog again until then. If you reload the website during a deletion, the page forgets it: the deletion goes on, but no message tells you how it ended, and **Delete Album** asks you again. Look at the album first.

Sometimes the server gives no clear answer, for example when a proxy stops waiting during a long deletion. Soulbeet then checks the album several times for about a minute and says so in the dialog. It never sends the deletion a second time by itself. If the album is still there after that, a message says so, and you can delete it again.

When you choose **Hide from my mixes**, the music stays in the library for everyone. Soulbeet removes the song from your favorites and sets your rating to one star. If you hide an album, this applies to every song on it. While [one-star deletion](discovery.md#one-star-deletion) is on, a rating sync can delete hidden songs like any other song you rated one star.

## Native Desktop App (Linux, macOS & Windows)

The desktop client (`desktop/`) is a native offline-first studio player built with `dioxus-desktop` and the shared UI components, with custom frameless Midnight Studio window chrome on Linux.

### Architecture & features

- **UI shell:** `dioxus-desktop` window (`1360x860` default, `960x640` minimum) sharing the Midnight Studio components, URL-free instant navigation, a full **Library > Favorites** list with the newest favorite first, **Play All** and **Shuffle**, and full keyboard shortcuts (`Ctrl+K`, `/`, `?`, `ArrowUp`/`ArrowDown` volume, `Space`, `Q`/`L`/`I`, curation keys) with the web client.
- **Discover Studio & offline Track Sound Profile:** Includes all four Discover modes (**For You**, **Play a Mood**, **Living Mixes**, **Your Sound**) plus **Sound Profile & Similar** (`Sounds Like This` and `Drift From Here`), with automatic offline fallback powered by `client-core`'s synced neighbor graph and local SQLite metadata.
- **In-process `client-core`:** Local SQLite WAL library mirror, FTS5 instant search, delta-synced `track_sonic_neighbors` graph (`GET /api/client/sonic-neighbors`) for offline Endless playback and track similarity, LRU offline audio/cover-art cache, offline curation/scrobble outbox, and Soulbeet Connect WebSocket.
- **Playback** runs on a dedicated libmpv thread with gapless preloading and ReplayGain. For authenticated audio, the desktop client handles requests and seeks and passes the audio to libmpv without setting a global session header.
- **OS media controls (`souvlaki`):** Integrates with Linux MPRIS2 over D-Bus, macOS Now Playing (MediaPlayer framework), and Windows SMTC for hardware media keys, lock screen controls, and desktop notifications. On Wayland, media keys keep working when another window covers Soulbeet or you switch workspaces.
- **Floating Mini-Player:** Frameless, always-on-top `360x110` secondary window with drag handle, artwork, mono codec badge, transport controls, a seekable progress rail, a heart for your own songs, and Drop, Favorite & keep and Keep for Discovery songs. After a Drop its cover is the Undo button for the same five seconds as in the big window. `Ctrl+Z` or `Cmd+Z` works there too. While another device plays, its name stands in place of the artist and opens the list of devices.
- **macOS menu bar:** An app menu with Mini Player (`Shift+Cmd+M`), Edit (copy and paste), and Quit (`Cmd+Q`), plus a menu bar status item with Play/Pause, Next, Previous, Mini Player, Show Soulbeet, and Quit.

### Browsing albums and listening offline

In Search, click an album to see its tracks without changing the queue. Select the artist to explore more releases. When Soulbeet finds albums that were not listed yet, **Show more** beside the heading puts them on top. **Back** restores your search, and a download goes on while you look around.

Desktop and Android have **Offline only** at the top of **Library**. While it is on, the app plays only the music saved on this device and leaves the server alone. If another device is being controlled, or a song, album or share is still on its way from the server, the app says what happens to it and asks before it turns the mode on. A lost connection never turns the mode on or off. On Android, signing out and signing in again starts the next session online so the app can load the library.

While the mode is on, **Offline only** and **Go online** stand beside each other: in the header on Android, above your account in the side bar on desktop, and in the top bar when the window is too narrow for the side bar. On a narrow phone an icon or one round button stands for them. In Search on a narrow screen, **Go online** is behind the three dots at the top. **Go online** shows **Connecting...** until the server answers, and **Back online** once it has. Without an answer the mode is off all the same, and the usual message about the connection says the rest.

If nothing is saved on the device, **Library** says so. If the download folder on Android was moved or access to it was taken away, **Library** asks you to choose it again.

Desktop and Android keep a saved song when a library refresh omits it but the server still has it. A partial download cannot replace a complete copy.

With **Offline only** on, album and artist playback skips missing or incomplete downloads. If a track is missing, reconnect and finish downloading it. The lyrics panel follows the current song when you seek or change position on a connected device.

After you reconnect, **Activity > Offline changes** in the desktop app shows the changes still waiting to sync. While the player waits for your Navidrome sign-in details, it keeps your listening history queued without using up its retries. Turning **Offline only** back on pauses further submissions.

When Discovery is off for your account, **Discover** explains why **Refresh Discovery** is unavailable. Reconnect to a compatible Soulbeet server and turn on **Settings > Discovery > Discovery mixes**.

### Sign-in and offline storage

You can connect the desktop player in three ways.

1. **Browser Sign-In (native loopback SSO):** Opens your system browser to your server's OIDC login flow and listens on an ephemeral IPv4 loopback socket (`http://127.0.0.1:<port>/callback`) with S256 PKCE verification and single-use handoff code exchange. Requires **zero** additional redirect URIs in your identity provider (see [sso.md](sso.md#native-browser-sso-and-qr-device-pairing)).
2. For a **pairing code**, open **Settings > Account > Link a Device** on any device that is already signed in: a browser, the desktop app, the Android app or the iPhone app. On desktop, paste the complete pairing link or enter the server address and the eight-character code.
3. **Password:** Sign in with your Soulbeet or Navidrome username and password (or paste a session token).

Desktop saves credentials in its configuration directory with `0600` permissions on Unix. Pin music to keep it on this device. Pinned songs count toward the [audio limit](#offline-storage-limits). If the address of your server changes, sign in with the new one and your pinned songs and waiting changes are still there, as long as Desktop and the server were both up to date when they last connected.

**Shared computers.** Use a separate operating system account for each listener. Desktop keeps pending offline changes in its local database after sign-out. Reconnect and let changes finish syncing before switching accounts.

**Upgrading from beta 5 or earlier.** Stay signed in while upgrading so Desktop can keep your downloads and pending changes with your account. If you already signed out, Desktop preserves the old library on disk and starts a separate library at sign-in. It cannot verify who owned the old downloads or send those edits safely.

### System dependencies (Linux development)

Running `cargo run -p desktop` locally during development requires development headers for `libmpv`, `libxdo`, WebKitGTK 4.1, GTK 3, D-Bus, and OpenSSL:

- **Debian / Ubuntu:** `libmpv-dev libxdo-dev libwebkit2gtk-4.1-dev libgtk-3-dev libdbus-1-dev libssl-dev`
- **Fedora:** `mpv-libs-devel libxdo-devel webkit2gtk4.1-devel gtk3-devel dbus-devel openssl-devel`
- **Arch Linux:** `mpv xdotool webkit2gtk-4.1 gtk3 dbus openssl`

### Running and packaging

Run from the repository root:

```bash
cargo run -p desktop
```

Run desktop unit tests:

```bash
cargo test -p desktop
```

Package a fully self-contained Linux AppImage (builds a lean audio-only `libmpv.so.2` with static audio FFmpeg + HTTPS/TLS, bundles `libmpv.so.2`, `libxdo.so.3`, GTK 3, WebKitGTK 4.1, and WebKit helper processes via `linuxdeploy` + `linuxdeploy-plugin-gtk.sh` while excluding host display/Mesa drivers, verifies ELF linkage, and invokes `appimagetool` to produce `target/Soulbeet-x86_64.AppImage`):

```bash
./desktop/packaging/build-linux-appimage.sh
```

Package a self-contained single-file Linux Flatpak bundle (uses `org.gnome.Platform//50` for WebKitGTK 4.1 + GTK 3 + Wayland/Mesa drivers, and bundles audio-only `libmpv.so.2` + `libxdo.so.3` inside `/app/lib`):

```bash
./desktop/packaging/build-linux-flatpak.sh
```

On macOS, [build Soulbeet.app from source](development.md#building-the-macos-app) with Homebrew mpv. There is no prebuilt macOS release. After setup, use **Show Soulbeet** in the menu bar to bring back a hidden window.

Prebuilt Linux AppImage (`soulbeet-<tag>-linux-x86_64.AppImage`), Linux Flatpak bundle (`soulbeet-<tag>-linux-x86_64.flatpak`), Android APK, and Windows (`soulbeet-<tag>-windows-x86_64.zip`, bundled with `libmpv-2.dll`) binaries are attached to every GitHub Release alongside `SHA256SUMS.txt`.

- **Linux AppImage:** Fully self-contained (bundles audio-only `libmpv.so.2`, `libxdo.so.3`, GTK 3, and WebKitGTK 4.1; built against `glibc 2.35` for Ubuntu 22.04+, Debian 12+, Fedora GNOME/KDE, and Arch).
- **Linux Flatpak:** `flatpak install --user soulbeet-<tag>-linux-x86_64.flatpak` (sandboxed GNOME 50 runtime with native portal and Wayland/Mesa integration).

## Android & Android Auto

The Android client (`android/`, `minSdk = 26`, `targetSdk = 36`) is a multi-module Gradle project wrapping the same Rust `client-core` engine.

The Android mini-player and the tabs share a panel that takes its color from the cover. It has **Next** beside the heart, and **Drop** in that place for a Discovery song. On short landscape screens they sit side by side so you can still browse your library while controlling another player. While the music is on another device, one line above the mini-player and in Now Playing says **Playing on** or **Paused on** with the name of the device. Tap it to open **Devices**. Pausing keeps the song and your place visible. When this phone has no song loaded, only the tabs remain. When you control another player, its name stays visible even when idle.

Swipe left across the song to skip ahead or right to go back. The whole row lights up as you swipe. Lift your finger to finish the gesture. Tap the cover or title to open Now Playing. With a mouse, each button lights up on its own when you point to it.

Tap the line below the title to jump within a song. Drag to see the elapsed time and song length, then lift your finger to seek. The progress bar in Now Playing works the same way.

Now Playing keeps Previous, Play or Pause, and Next on screen. The three buttons above the stars are the [same everywhere](discovery.md#triage-mode-keep--drop-with-5-second-undo). On square phones the cover sits beside the song title. In landscape the controls sit to the right of the cover. On short screens or with larger text, swipe up on the song details to reach anything below them, including the volume when controlling another player.

Downloaded songs seek on the phone. For streamed songs, Android reuses buffered audio and can request missing ranges from a completed Navidrome conversion. The player shares 12 MiB of memory across recent streams, up to 6 MiB each, so seeking can also reuse the start of upcoming songs. This temporary buffer does not save songs for offline listening.

On first play, Navidrome can send audio before it knows the byte length. Android can seek within retained Opus audio when it knows the song length. It can also seek locally after receiving a complete response that fits in memory. For positions it cannot reach locally, the player may ask Navidrome to start at the selected second (`timeOffset`). The progress bar keeps the full song length. A seekable response that starts partway through the song can handle later positions directly. Moving earlier than its start requires another source.

### Architecture

- **`:core-bindings`:** Cross-compiled `libclient_core.so` JNI libraries (`arm64-v8a`, `armeabi-v7a`, `x86_64`) and generated UniFFI Kotlin bindings (`org.soulbeet.core`).
- **`:android-media`:** Media3 ExoPlayer playback service (`SoulbeetMediaLibraryService`) with ReplayGain loudness normalization (`Track`, `Album`, `Auto` with album-context detection, or `Off`, plus preamp dB), `NetworkQualityMonitor` (Smart Auto quality switching), `SleepTimerController` (service-hosted timer with smooth fade-out and `End of Track` mode), `NotificationCustomLayout` (context-aware lockscreen controls), Android Auto browse tree (`AutoBrowseTree`) and custom actions (`AutoCustomActions`), background sync worker (`OfflineSyncWorker`), scrobble tracking (`ScrobbleTracker`), local cover art provider (`CoverArtContentProvider`), and cache-aware streaming (`SoulbeetDataSourceFactory`).
- **`:app`:** Jetpack Compose phone UI (`Home`, `Discover` with `For You` / `Play a Mood` / `Living Mixes` / `Your Sound`, `Search`, `Library`, `NowPlayingSheet`, `TrackSoundSheet`, `ShareCaptureSheet`, `SleepTimerSheet`, `QrScannerSheet`, `OnboardingScreen`, `SettingsSheet`) and 4x2 Jetpack Glance Home Screen widget (`SoulbeetGlanceWidget`).

### Zero-friction sign-in & OS Share-Sheet capture

- To **pair a phone**, open **Settings > Account > Link a Device** in your browser or in an app that is already signed in. Scan the QR code during Android setup or enter the short code. The built-in CameraX and ZXing scanner works without Google Play Services.
- **Native Browser SSO:** Tap **Sign in with Browser** to authenticate via Chrome Custom Tabs and return straight to `soulbeet://auth/callback` with a single-use PKCE handoff code. Requires zero extra redirect URIs in your OIDC provider (see [sso.md](sso.md#native-browser-sso-and-qr-device-pairing)).
- **OS Share-Sheet capture (`ACTION_SEND`):** Share any track, album, or playlist link from Spotify, YouTube Music, Deezer, or ListenBrainz directly to Soulbeet from Android's system share sheet. Owned tracks play or queue immediately; missing music can be added to your library in one tap. A playlist or album opens in the same [review](#reviewing-a-playlist-before-importing-it) as **Import Playlist** in Library.
- **Shared music alerts** are on by default for new installs. Android may ask for notification permission after sign-in. Change alerts in **Settings > General** on this phone. While Android blocks them the switch shows off, and **Open Android settings** takes you to where they are allowed. Turning them off still lets you receive songs. The app checks your own server over a live connection and through a periodic background check without Firebase Cloud Messaging. Tap an alert to open the shared music without interrupting playback. Once a shared song is ready, tap **Add to Playlist** to choose one of your playlists or create a new one. For a shared album, open the menu next to the song you want.

### Mobile listening ergonomics & Discover studio

- **Discover studio modes:** Switch between **For You**, **Play a Mood**, **Living Mixes**, and **Your Sound** right from Discover, and open `TrackSoundSheet` (**Sound Profile & Similar**) on any track for human-readable energy/pace/mood traits, **Sounds Like This**, and **Drift From Here** (works both online and offline via `client-core` fallback).
- **Rich `TrackRow` actions:** Every track menu offers `Play Next`, `Add to Queue`, `Start Radio`, `Sound Profile & Similar`, `Go to Album`, and `Go to Artist`.
- **Album-grouped Artist Detail & Shuffle:** Artist views group releases into clickable albums alongside top tracks and one-tap **Shuffle**.
- **Service-hosted Sleep Timer:** Set a countdown or **End of Track** from Now Playing; `SleepTimerController` runs inside the media service with a gentle volume fade-out before pausing so it stays accurate even when the screen is off.
- **Lockscreen & Quick Settings media controls:** Context-aware 2-slot notification actions adapt automatically: the first button is **Keep** for a pending Discovery track and the heart for a library track. A song that Soulbeet downloaded for a seasonal mix has the heart too. There it is named **Add to favorites and library**, and after the press the artist line says for a moment that the song is in your library. The second follows **Android Auto shortcut** in Settings, also in the car. With **1★ & Skip** it is **Drop** for a Discovery track and **1★ & Skip** for a library track. With **Track Radio** it is **Skip** for a Discovery track and **Track Radio** for a library track. A Drop from there has no Undo. A song you keep or favorite in the app changes the buttons there at once.
- **4x2 Glance Home Screen Widget:** Control playback, view current track artwork and metadata, and jump straight into Now Playing from your launcher. While the phone controls another device on your account, the widget, the notification and the lock screen show and control the song that plays there, and name the device, also after Android has closed the app. If that device cannot be reached, nothing is changed and the widget says so. The volume keys change the volume of that device.

### Google Cast on Android

Update both the Android app and your Soulbeet server. Connect your phone and speaker to the same Wi-Fi network. In the player, open **Devices**, tap **Google Cast** and choose a speaker, TV or speaker group. The other devices listed in Soulbeet are players signed into your account through Soulbeet Connect.

The phone keeps your queue, shuffle order and repeat setting. It sends one song at a time, so keep it connected. In Now Playing you can see which speaker is playing, adjust its volume, skip or seek. To stop, open **Devices > Google Cast** again. Your phone waits at the last known position until you press Play.

- Google Cast needs Google Play services and an online library. If you’re controlling another Soulbeet player, return to this phone first.
- The speaker streams from your Soulbeet server even when the phone has a downloaded copy. Use a server address the speaker can reach and a certificate it trusts. A VPN or private DNS setting on the phone alone won’t give the speaker access.
- If the receiver can’t play the original format, Soulbeet can ask Navidrome for MP3. A server restart invalidates outstanding song links. Reconnect and play again to get a new link.

### Playback quality, offline sync and credential storage

- **Automatic quality** uses a lossless profile on unmetered connections and Opus at 160 kbps on metered connections, including metered Wi-Fi. You can also choose a fixed quality for streams and downloads. Higher quality can use more data.
- **Formats a phone cannot play**, such as Apple Lossless (ALAC) in an M4A file on most phones, are converted by your server as soon as you play the song. A downloaded copy in such a format is replaced by a converted one when you play it on an unmetered network. Without a connection Soulbeet says that the song could not be played and goes on to the next downloaded one.
- **New songs in a mix or playlist** play as soon as you tap them, even before the library on the phone has synced them. Offline they need the sync first.
- **Settings > My Library** controls downloads on this phone. A fresh install automatically downloads Drive Mix and favorites on unmetered networks. Weekly Radar and seasonal downloads start off. The network restriction applies to automatic downloads. Streaming or starting a download yourself can still use mobile data.
- **Offline storage** defaults to 4 GB of audio, including pinned songs, plus a separate 256 MB artwork cache. Lowering the limit can immediately remove temporary songs, then automatic downloads, including those Soulbeet saved in a shared folder. If manual downloads, inaccessible files or active transfers prevent the reduction, the previous limit stays in effect. **Clear temporary music** keeps pinned songs. See [offline storage limits](#offline-storage-limits).
- **Background sync** sends queued changes and refreshes the local library. Use **Retry Failed** in Settings to retry failed edits. While your server is out of reach they wait, however long it takes. On Android, reconnect and finish syncing before signing out: signing out discards unsent edits and private downloads. Files in shared folders remain. The desktop app keeps one library per server and account, so unsent edits wait there until the same account signs in again.
- **Encrypted credentials:** Session secrets (`auth_token`, `subsonic_token`, `subsonic_salt`) are encrypted with an Android Keystore AES-256-GCM key (`SecretCipher`) before being stored in DataStore Preferences.

### Android TV

Install the same Android APK on Android TV or Google TV. Open Soulbeet from the TV launcher and enter the server address you use in your browser, including any path after the hostname. On a phone or computer that is already signed in, open **Settings > Account > Link a Device**. Enter the eight characters on the TV within 90 seconds and select **Link TV**. You can get a new code without typing the address again. The TV appears in **Devices** with the name from its Android settings. If you rename it there, reopen Soulbeet on the TV to pick up the new name. You can stay signed in.

Use the arrow keys to browse playlists and mixes. Press **OK** to play one. In **Now Playing**, use Previous, Play or Pause, and Next. Press **Back** to return to the same selection while the music continues. Select **Now Playing** or the playing card to reopen the player without restarting the music. The TV stays on while music plays in Soulbeet. After a pause, its own screensaver and standby times count again.

If another device on your account is playing, choose **Play on this TV** to bring its queue and position to the TV. To pick an individual song, search, seek or change the queue, open **Devices** on your phone and tap the TV. If your phone has music too, choose the music that is already on the TV. The TV plays the audio. You can still start a playlist or mix with the remote when the phone is away.

To let another member pause or skip songs on this TV, [share its controls](#share-controls-with-another-member) from your phone or computer.

**Favorites** is the first card under **Your Playlists** and plays your favorite songs, newest first. It is there as soon as you have one.

New TV installs leave automatic downloads off. To disconnect a shared TV, move up to the device name on the browse screen and confirm that you want to disconnect. You can then pair a different account or server.

### Android Auto

Android Auto exposes a 4-tab media browser (`For You`, `Playlists`, `Library`, `Radio`) backed entirely by local SQLite queries in `client-core` so browsing works with zero network latency and continues working offline:

- **For You:** Pending Discovery triage shortcut, active Moment Mixes, and Seasonal Packs.
- **Playlists:** **Favorites** followed by synced Navidrome playlists. Open Favorites for **Play All**, **Shuffle** and your newest favorites first. Longer lists use ranges to fit car displays. Offline playback includes only downloaded songs.
- **Library:** Offline tracks, Recent albums, and A-Z artist buckets (`A-D`, `E-H`, `I-L`, `M-P`, `Q-T`, `U-Z / #`).
- **Quick moods (on Radio):** Library Shuffle and the same four moods as **Play a Mood** (`Late Night Calm`, `Upbeat & Sunny`, `Focus Instrumental`, `Deep Cuts`), with the same pictures. One tap plays, and there are no filters in the car. They are chosen on the phone from measured energy and pace, loudness, genres and play history, so they also work offline. `Focus Instrumental` appears when the library has music in genres without vocals.
- **Radio:** Quick-launch unified Start Radio stations powered by the online server engine or synced local neighbor graph and SQLite metadata when offline.

Voice search resolves against the local FTS5 index, and the last playback session is persisted in SQLite for automatic resumption on car ignition. `SoulbeetMediaLibraryService` runs **headless Endless continuation** directly inside the media service (no phone UI required), querying `/api/endless/next` with a 1.5-second timeout and seamlessly falling back to the local `track_sonic_neighbors` table or local metadata when offline.

### Building the Android app

Prerequisites: Rust Android targets, `cargo-ndk` (`cargo install cargo-ndk`), Android NDK (auto-discovered from `ANDROID_NDK_HOME` or `~/Android/Sdk/ndk/`), and Android SDK (API 36).

1. Cross-compile `client-core` JNI `.so` libraries and generate the UniFFI Kotlin bindings:

```bash
./scripts/build-android-core.sh
```

(Pass `--profile debug` or `--abis "arm64-v8a"` for faster local iteration.)

2. Run Android unit tests and build the debug APK:

```bash
cd android
./gradlew testDebugUnitTest
./gradlew :app:assembleDebug
```

The built APK lands in `android/app/build/outputs/apk/debug/`.

### Prebuilt releases, release signing, and Google Play publishing

Every GitHub Release attaches an installable Android APK alongside `SHA256SUMS.txt`. To publish release-signed APKs (`soulbeet-<tag>-android.apk`) and signed Android App Bundles (`.aab`) instead of debug-signed APKs (`soulbeet-<tag>-android-debug.apk`), configure all four signing secrets in GitHub Actions: `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, and `ANDROID_KEY_PASSWORD`. Local Gradle builds continue to work without any signing environment variables.

To enable automated Google Play uploads on every signed release, add the `GOOGLE_PLAY_SERVICE_ACCOUNT_JSON` repository secret containing the JSON key for a Google Play Console API service account with release permissions on `soulbeet.insynia.fr`:

- Prerelease tags (such as `v1.0.0-alpha-1`, `v1.0.0-beta-0`, or `v1.0.0-rc-1`) automatically upload to the `alpha` (closed testing) track while Google Play gates Open Testing behind the 12-tester closed-testing requirement, and stable tags (`v1.0.0`) default to `beta`.
- Manual `workflow_dispatch` runs accept `play_track` (`auto`, `internal`, `alpha`, `alpha,beta`, `beta`, `production`, `skip`) and `play_status` (`completed` or `draft`). Once Open Testing unlocks in Play Console, `play_track=alpha,beta` can publish to both closed and open testing together. While the app is still in Play Console's initial Draft state before first review approval, either dispatch with `play_status=draft` or set repository variable `GOOGLE_PLAY_DEFAULT_STATUS=draft`.
- Note that Google Play requires uploading the very first signed `.aab` manually in Play Console to enroll the app in Play App Signing before API uploads succeed.
