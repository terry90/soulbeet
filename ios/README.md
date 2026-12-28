# Soulbeet for iPhone

**Your own music server, at home on your iPhone.**

A native iPhone app for [Soulbeet](https://github.com/terry90/soulbeet), the self-hosted music player powered by Navidrome and beets. Play your library, keep songs for when you are offline, find new music and send it to your speakers.

[Install](#install) · [Screenshots](#screenshots) · [Features](#features) · [Build from source](#build-from-source)

<p align="center">
  <a href="screenshots/home-glass.jpg"><img src="screenshots/home-glass.jpg" alt="Home in Liquid Glass" width="300" /></a>
  <a href="screenshots/home-classic.jpg"><img src="screenshots/home-classic.jpg" alt="Home in Classic" width="300" /></a>
  <br />
  <sub>Home in Liquid Glass and in Classic</sub>
</p>

On iOS 26 and later you choose between two looks: **Liquid Glass**, made for the newest iPhones, and **Classic**, which looks like Soulbeet on Android. iOS 18 always shows Classic.

## Install

You need an iPhone with iOS 18 or later and an account on a [Soulbeet server](../README.md#quick-start) linked to Navidrome.

1. [Build the app](#build-from-source) and install it from Xcode, or sign and install the unsigned `.ipa` with a tool such as [SideStore](https://sidestore.io).
2. Enter your server address and sign in with your password or single sign-on. To pair instead, open **Settings > Account > Link a Device** on the Soulbeet website and scan the QR code with the app.

## Screenshots

The tabs in both looks, and the player, which is nearly the same in both. The music in the pictures is made up.

### Tabs

<table>
  <tr><th colspan="2">Discover</th><th colspan="2">Library</th></tr>
  <tr><td align="center"><sub>Liquid Glass</sub></td><td align="center"><sub>Classic</sub></td><td align="center"><sub>Liquid Glass</sub></td><td align="center"><sub>Classic</sub></td></tr>
  <tr>
    <td><a href="screenshots/discover-glass.jpg"><img src="screenshots/discover-glass.jpg" alt="Discover in Liquid Glass" width="200" /></a></td>
    <td><a href="screenshots/discover-classic.jpg"><img src="screenshots/discover-classic.jpg" alt="Discover in Classic" width="200" /></a></td>
    <td><a href="screenshots/library-glass.jpg"><img src="screenshots/library-glass.jpg" alt="Library in Liquid Glass" width="200" /></a></td>
    <td><a href="screenshots/library-classic.jpg"><img src="screenshots/library-classic.jpg" alt="Library in Classic" width="200" /></a></td>
  </tr>
  <tr><th colspan="2">Search</th><th colspan="2">Activity</th></tr>
  <tr><td align="center"><sub>Liquid Glass</sub></td><td align="center"><sub>Classic</sub></td><td align="center"><sub>Liquid Glass</sub></td><td align="center"><sub>Classic</sub></td></tr>
  <tr>
    <td><a href="screenshots/search-glass.jpg"><img src="screenshots/search-glass.jpg" alt="Search in Liquid Glass" width="200" /></a></td>
    <td><a href="screenshots/search-classic.jpg"><img src="screenshots/search-classic.jpg" alt="Search in Classic" width="200" /></a></td>
    <td><a href="screenshots/activity-transfers-glass.jpg"><img src="screenshots/activity-transfers-glass.jpg" alt="Activity in Liquid Glass" width="200" /></a></td>
    <td><a href="screenshots/activity-transfers-classic.jpg"><img src="screenshots/activity-transfers-classic.jpg" alt="Activity in Classic" width="200" /></a></td>
  </tr>
</table>

### Player

<table>
  <tr><th>Now Playing</th><th>Lyrics</th><th>Queue</th><th>Devices</th></tr>
  <tr>
    <td><a href="screenshots/player.jpg"><img src="screenshots/player.jpg" alt="Now Playing" width="200" /></a></td>
    <td><a href="screenshots/lyrics.jpg"><img src="screenshots/lyrics.jpg" alt="Lyrics" width="200" /></a></td>
    <td><a href="screenshots/queue.jpg"><img src="screenshots/queue.jpg" alt="Queue" width="200" /></a></td>
    <td><a href="screenshots/devices.jpg"><img src="screenshots/devices.jpg" alt="Devices" width="200" /></a></td>
  </tr>
</table>

## Features

- **Your library**: songs, albums, artists, playlists and favorites. Sort each list your way and pin playlists to the top. Hearts, ratings and play counts reach your server and your other devices.
- **Playlists**: create, rename and delete your own, add and remove songs, or import a playlist from a link.
- **Library care**: find missing covers and lyrics, duplicate songs, low-quality files and songs without a match, and fix them. Nothing is replaced or removed before you have confirmed it. Delete songs and albums from your server, with a check first and a moment to undo. **Stats** show what is in your library and what you play most.
- **Offline listening**: keep albums, playlists, songs or all your favorites on your iPhone, with up to 4 downloads at once. Changes you make offline are sent later. **Offline Only** uses nothing but what is on the phone.
- **Discover**: Daily Mixes, moments and seasonal mixes. Go through new picks and keep or drop them, choose which mixes you get, or play a mood by style, era and more.
- **Endless and radio**: similar songs go on when your queue runs low, as familiar or adventurous as you like. Start a radio from any song or artist.
- **Search**: your library, the online catalog and MusicBrainz in one place. Request songs and albums for your server, choose the source yourself, or search the download services directly.
- **Activity**: follow downloads to your iPhone, transfers on the server, imports, upgrades and history. Pick the right release when a download needs a match.
- **Speakers and devices**: play over AirPlay, Bluetooth and Google Cast. While the app is open, the iPhone's volume buttons control the Cast speaker. Move the music to another phone, computer or TV that runs Soulbeet, or control what plays there.
- **Player**: the audio quality you are hearing, lyrics that follow the song, with a search in LRCLIB for songs that have none, a queue you can rearrange, clear and save as a playlist, and controls on the Lock Screen, in the Dynamic Island and in Control Center, also for music on a Cast speaker or another device. Choose the quality for Wi-Fi and for mobile data, and balance the volume between songs.
- **Sharing**: see music that others on your server share with you.
- **Accessibility**: made for large text and VoiceOver.

Server settings and importing folders of music stay on the Soulbeet website.

## Build from source

Use a Mac with Apple silicon, Xcode 27 and [Homebrew](https://brew.sh). Run these commands from the root of your Soulbeet checkout.

```bash
brew install rustup xcodegen
export PATH="$(brew --prefix)/opt/rustup/bin:$PATH"
rustup toolchain install 1.91 --profile minimal --target aarch64-apple-ios,aarch64-apple-ios-sim
ios/scripts/build-core.sh
(cd ios/App && xcodegen)
open ios/App/Soulbeet.xcodeproj
```

Choose the **Soulbeet** scheme and an iPhone simulator. To run on a phone, put `DEVELOPMENT_TEAM = <your Apple team ID>` in the ignored file `ios/App/Local.xcconfig` and select your phone in Xcode.

- Run `ios/scripts/build-core.sh` again after changes to the Rust core or its dependencies. It builds [client-core](../lib/client-core) for the device and simulator and generates the Swift bindings in [SoulbeetCore](SoulbeetCore).
- Run `ios/scripts/test.sh` for the simulator suite. It defaults to **iPhone 17**. To select a different simulator, use its name, for example `ios/scripts/test.sh all "iPhone 16"`. Replace `all` with `logic`, `pages` or `sheets` to run a single group.
- Run `ios/scripts/build-ipa.sh 19` to produce an unsigned IPA in `ios/build/`. The argument is the build number. Both scripts regenerate the Xcode project from [project.yml](App/project.yml).

## Credits and license

Rizwan Ahsan wrote [Soulbeet for iPhone 0.6.11](https://github.com/RizwanAhsan99/Soulbeet-iOS/tree/69a3d669f5f2d8b1986fed64a550bbd7cb799fe5). This directory includes the SwiftUI app, tests and screenshots from that revision. The core, logo, colors and sample covers come from Soulbeet by Terry Raimondo.

See the [MIT license](LICENSE) and [notices](NOTICE) for Soulbeet and the icons. The app also bundles the licenses for [Space Grotesk](../web/assets/fonts/SpaceGrotesk-OFL.txt) and [Commit Mono](../web/assets/fonts/CommitMono-OFL.txt).
